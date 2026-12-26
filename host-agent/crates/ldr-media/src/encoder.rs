use std::{
    mem::ManuallyDrop,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
            Variant::VARIANT,
        },
    },
    core::Interface,
};

use crate::EncoderKind;

/// H.264 through Media Foundation: Microsoft's software encoder or the GPU vendor's (NVENC).
pub struct Encoder {
    mft: IMFTransform,
    codec: ICodecAPI,
    events: Option<IMFMediaEventGenerator>,
    need_input: u32,
    size: (u32, u32),
    fps: u32,
    started: Instant,
    params: Vec<u8>,
}

pub struct Packet {
    pub pts_us: u64,
    pub key: bool,
    pub data: Bytes,
}

impl Encoder {
    pub fn new(kind: EncoderKind, size: (u32, u32), fps: u32, kbps: u32) -> Result<Self> {
        unsafe {
            crate::runtime()?;
            let mft: IMFTransform = match kind {
                EncoderKind::Cpu => {
                    CoCreateInstance(&CLSID_MSH264EncoderMFT, None, CLSCTX_INPROC_SERVER)?
                }
                EncoderKind::Gpu => hardware()?,
                EncoderKind::Android => bail!("Android encodes by itself"),
            };
            let mut events = None;
            if let Ok(a) = mft.GetAttributes()
                && a.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) == 1
            {
                a.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                events = Some(mft.cast()?);
            }
            let codec: ICodecAPI = mft.cast()?;
            let set = |k, v: VARIANT| codec.SetValue(k, &v);
            // Not every encoder knows every option; the two that matter for latency are checked by the tests.
            let _ = set(
                &CODECAPI_AVEncCommonRateControlMode,
                VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
            );
            let _ = set(&CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(kbps * 1000));
            let _ = set(&CODECAPI_AVLowLatencyMode, VARIANT::from(true));
            let _ = set(&CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
            let _ = set(&CODECAPI_AVEncMPVGOPSize, VARIANT::from(fps * 10));

            let out = media_type(&MFVideoFormat_H264, size, fps)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, kbps * 1000)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
            mft.SetOutputType(0, &out, 0).context("output type")?;
            mft.SetInputType(0, &media_type(&MFVideoFormat_NV12, size, fps)?, 0)
                .context("input type")?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(Self {
                mft,
                codec,
                events,
                need_input: 0,
                size,
                fps,
                started: Instant::now(),
                params: Vec::new(),
            })
        }
    }

    pub fn encode(&mut self, nv12: &[u8], key: bool, out: &mut dyn FnMut(Packet)) -> Result<()> {
        ensure!(
            nv12.len() == (self.size.0 * self.size.1 * 3 / 2) as usize,
            "wrong frame size"
        );
        unsafe {
            if key {
                self.codec
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32))?;
            }
            let buf = MFCreateMemoryBuffer(nv12.len() as u32)?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(nv12.as_ptr(), p, nv12.len());
            buf.Unlock()?;
            buf.SetCurrentLength(nv12.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime(self.started.elapsed().as_nanos() as i64 / 100)?;
            s.SetSampleDuration(10_000_000 / self.fps as i64)?;

            if self.events.is_none() {
                self.mft.ProcessInput(0, &s, 0)?;
                while let Some(pkt) = self.pull()? {
                    out(pkt);
                }
                return Ok(());
            }
            let end = Instant::now() + Duration::from_millis(500);
            let mut sent = false;
            loop {
                if !sent && self.need_input > 0 {
                    self.need_input -= 1;
                    self.mft.ProcessInput(0, &s, 0)?;
                    sent = true;
                }
                match self.event()? {
                    Some(e) if e == METransformNeedInput.0 as u32 => self.need_input += 1,
                    Some(e) if e == METransformHaveOutput.0 as u32 => {
                        if let Some(pkt) = self.pull()? {
                            out(pkt);
                        }
                        if sent {
                            return Ok(());
                        }
                    }
                    Some(_) => {}
                    None if Instant::now() > end => bail!("the GPU encoder stopped answering"),
                    None => std::thread::sleep(Duration::from_micros(300)),
                }
            }
        }
    }

    fn event(&self) -> Result<Option<u32>> {
        let Some(g) = &self.events else {
            return Ok(None);
        };
        unsafe {
            match g.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                Ok(e) => {
                    e.GetStatus()?.ok()?;
                    Ok(Some(e.GetType()?))
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => Ok(None),
                Err(e) => Err(e.into()),
            }
        }
    }

    unsafe fn pull(&mut self) -> Result<Option<Packet>> {
        unsafe {
            loop {
                let info = self.mft.GetOutputStreamInfo(0)?;
                let own = info.dwFlags
                    & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0
                        | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32
                    != 0;
                let sample = if own {
                    None
                } else {
                    let s = MFCreateSample()?;
                    s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1 << 20))?)?;
                    Some(s)
                };
                let mut b = [MFT_OUTPUT_DATA_BUFFER {
                    pSample: ManuallyDrop::new(sample),
                    ..Default::default()
                }];
                let mut st = 0;
                let r = self.mft.ProcessOutput(0, &mut b, &mut st);
                let [b] = b;
                let sample = ManuallyDrop::into_inner(b.pSample);
                drop(ManuallyDrop::into_inner(b.pEvents));
                match r {
                    Ok(()) => {}
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        self.mft
                            .SetOutputType(0, &self.mft.GetOutputAvailableType(0, 0)?, 0)?;
                        if self.events.is_some() {
                            return Ok(None);
                        }
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                }
                let sample = sample.context("encoder gave no sample")?;
                let pts_us = sample.GetSampleTime()? as u64 / 10;
                let buf = sample.ConvertToContiguousBuffer()?;
                let (mut p, mut n) = (std::ptr::null_mut(), 0);
                buf.Lock(&mut p, None, Some(&mut n))?;
                let au = std::slice::from_raw_parts(p, n as usize).to_vec();
                buf.Unlock()?;
                return Ok(Some(self.packet(pts_us, au)));
            }
        }
    }

    /// Key frames always start with SPS and PPS, as the protocol requires.
    fn packet(&mut self, pts_us: u64, au: Vec<u8>) -> Packet {
        let (params, slices, key) = split(&au);
        if !params.is_empty() {
            self.params = params;
        }
        let data = if key {
            [&self.params[..], &slices].concat()
        } else {
            slices
        };
        Packet {
            pts_us,
            key,
            data: data.into(),
        }
    }

    pub fn params(&self) -> &[u8] {
        &self.params
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
        }
    }
}

unsafe fn media_type(
    sub: &windows::core::GUID,
    size: (u32, u32),
    fps: u32,
) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, (size.0 as u64) << 32 | size.1 as u64)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, (fps as u64) << 32 | 1)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(t)
    }
}

unsafe fn hardware() -> Result<IMFTransform> {
    unsafe {
        let want = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };
        let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            None,
            Some(&want),
            &mut list,
            &mut n,
        )?;
        let mut found = None;
        for i in 0..n as usize {
            // SAFETY: MFTEnumEx returned n initialised pointers; read moves each out exactly once.
            let a = std::ptr::read(list.add(i));
            if found.is_none() {
                found = a.and_then(|a| a.ActivateObject().ok());
            }
        }
        CoTaskMemFree(Some(list as *const _));
        found.context("no hardware H.264 encoder")
    }
}

/// Splits an Annex-B access unit into (SPS+PPS, slices, is IDR), dropping delimiters.
fn split(au: &[u8]) -> (Vec<u8>, Vec<u8>, bool) {
    let mut starts: Vec<usize> = Vec::new();
    let mut i = 0;
    while i + 3 <= au.len() {
        if au[i..i + 3] == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let (mut params, mut slices, mut key) = (Vec::new(), Vec::new(), false);
    for (n, &s) in starts.iter().enumerate() {
        let mut e = starts.get(n + 1).map_or(au.len(), |x| x - 3);
        while e > s && au[e - 1] == 0 {
            e -= 1;
        }
        if e == s {
            continue;
        }
        let kind = au[s] & 31;
        let to = match kind {
            7 | 8 => &mut params,
            9 => continue,
            _ => &mut slices,
        };
        key |= kind == 5;
        to.extend_from_slice(&[0, 0, 0, 1]);
        to.extend_from_slice(&au[s..e]);
    }
    (params, slices, key)
}

/// `avc1.PPCCLL` from the SPS.
pub fn codec_string(params: &[u8]) -> Option<String> {
    let i = params
        .windows(4)
        .position(|w| w[..3] == [0, 0, 1] && w[3] & 31 == 7)?
        + 4;
    let p = params.get(i..i + 3)?;
    Some(format!("avc1.{:02X}{:02X}{:02X}", p[0], p[1], p[2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_access_units() {
        let au = [
            &[0, 0, 0, 1, 9, 0x10][..],
            &[0, 0, 0, 1, 0x67, 0x42, 0xC0, 0x1F, 5],
            &[0, 0, 1, 0x68, 7],
            &[0, 0, 1, 0x65, 1, 2],
        ]
        .concat();
        let (p, s, key) = split(&au);
        assert!(key);
        assert_eq!(s, [0, 0, 0, 1, 0x65, 1, 2]);
        assert_eq!(codec_string(&p).as_deref(), Some("avc1.42C01F"));
        assert!(!split(&[0, 0, 0, 1, 0x41, 3]).2);
    }

    #[test]
    fn cpu_encoder_gives_one_packet_per_frame_and_forced_keys() {
        crate::runtime().unwrap();
        let mut e = Encoder::new(EncoderKind::Cpu, (640, 360), 30, 800).unwrap();
        let mut keys = Vec::new();
        for i in 0..20u8 {
            let mut n = 0;
            e.encode(&vec![i * 4 + 40; 640 * 360 * 3 / 2], i == 10, &mut |p| {
                n += 1;
                if p.key {
                    keys.push(i);
                    assert!(codec_string(&p.data).is_some());
                }
            })
            .unwrap();
            assert_eq!(n, 1, "frame {i} must come out at once");
        }
        assert_eq!(keys, [0, 10]);
    }
}
