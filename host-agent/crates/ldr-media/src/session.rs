use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::Result;
use bytes::Bytes;

use crate::{
    EncoderKind, EncoderMode, MediaEvent, Preset, Target,
    capture::Capture,
    encoder::{Encoder, codec_string},
    gpu_memory_mb,
    window::{Enlarged, alive, crop, is_wide, minimized},
};

type Events = Box<dyn Fn(MediaEvent) + Send + Sync>;

enum Cmd {
    Quality(Preset, EncoderMode),
    Stop,
}

/// Runs capture and encoding on its own thread. Dropping it stops them and restores the window size.
pub struct VideoSession {
    cmd: Sender<Cmd>,
    key: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl VideoSession {
    /// `events` is called from a media thread and must not block.
    pub fn start(t: Target, p: Preset, e: EncoderMode, events: Events) -> Result<Self> {
        crate::runtime()?;
        let (cmd, rx) = channel();
        let key = Arc::new(AtomicBool::new(true));
        let k = key.clone();
        let thread = std::thread::Builder::new()
            .name("ldr-video".into())
            .spawn(move || {
                if let Err(err) = run(t, p, e, &events, &rx, &k) {
                    events(if alive(t) {
                        MediaEvent::Failed(format!("{err:#}"))
                    } else {
                        MediaEvent::Closed
                    });
                }
            })?;
        Ok(Self {
            cmd,
            key,
            thread: Some(thread),
        })
    }

    pub fn request_keyframe(&self) {
        self.key.store(true, Ordering::Relaxed);
    }

    pub fn set_quality(&self, p: Preset, e: EncoderMode) {
        let _ = self.cmd.send(Cmd::Quality(p, e));
    }
}

impl Drop for VideoSession {
    fn drop(&mut self) {
        let _ = self.cmd.send(Cmd::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Longer side, frames per second, kbit/s. The rate is a ceiling: only detailed, moving pictures reach it.
pub fn numbers(p: Preset) -> (u32, u32, u32) {
    match p {
        Preset::Saver => (640, 30, 700),
        Preset::Standard => (1280, 30, 4000),
        Preset::Smooth => (1280, 60, 7000),
        Preset::FullHd => (1920, 30, 8000),
        Preset::FullHdSmooth => (1920, 60, 14000),
    }
}

/// Auto uses the GPU above 2.5 GB free and leaves it below 1.5 GB, so it does not flip back and forth.
fn choose(mode: EncoderMode, now: Option<EncoderKind>, free_mb: Option<u64>) -> EncoderKind {
    match (mode, free_mb) {
        (EncoderMode::Cpu, _) | (EncoderMode::Auto, None) => EncoderKind::Cpu,
        (EncoderMode::Gpu, _) => EncoderKind::Gpu,
        (EncoderMode::Auto, Some(f)) if f > 2560 => EncoderKind::Gpu,
        (EncoderMode::Auto, Some(f)) if f < 1536 => EncoderKind::Cpu,
        _ => now.unwrap_or(EncoderKind::Cpu),
    }
}

fn free_mb() -> Option<u64> {
    gpu_memory_mb().map(|(used, total)| total.saturating_sub(used))
}

/// Output size with the shape of the render area; both sides even.
fn output(t: Target, long: u32) -> Result<(u32, u32)> {
    let c = crop(t)?;
    let (w, h) = ((c.right - c.left) as u32, (c.bottom - c.top) as u32);
    // LDPlayer's area is a pixel or two off 16:9 when small; snap so that a resize does not change the size.
    let short = if is_wide(w, h) {
        long * 9 / 16
    } else {
        long * w.min(h) / w.max(h)
    };
    Ok(if w >= h {
        (long, short & !1)
    } else {
        (short & !1, long)
    })
}

fn run(
    t: Target,
    mut preset: Preset,
    mut mode: EncoderMode,
    events: &Events,
    rx: &Receiver<Cmd>,
    key: &AtomicBool,
) -> Result<()> {
    let mut big: Option<Enlarged> = None;
    let mut cap: Option<Capture> = None;
    let mut nv12 = Vec::new();
    let mut gpu_failed = false;
    'config: loop {
        let (long, fps, kbps) = numbers(preset);
        if preset == Preset::Saver {
            big = None;
        } else if !minimized(t) {
            let enough = match &mut big {
                Some(b) => !b.set_width(long as i32)?,
                None => {
                    big = Enlarged::new(t, long as i32)?;
                    false
                }
            };
            if enough {
                big = None;
            }
        }
        let mut kind = choose(mode, None, free_mb());
        if gpu_failed {
            kind = EncoderKind::Cpu;
        }
        let size = output(t, long)?;
        match &mut cap {
            Some(c) => c.set_output(size),
            None => cap = Some(Capture::new(t, size)?),
        }
        let Some(cap) = cap.as_mut() else {
            unreachable!()
        };
        let mut enc = match Encoder::new(kind, size, fps, kbps) {
            Ok(e) => e,
            Err(_) if kind == EncoderKind::Gpu => {
                gpu_failed = true;
                continue 'config;
            }
            Err(e) => return Err(e),
        };
        nv12.clear();
        let mut announced = false;
        let mut was_min = false;
        let step = Duration::from_secs(1) / fps;
        let mut next = Instant::now();
        let mut check = Instant::now();
        let mut last_sent = Instant::now();
        let mut repeats = 0;
        loop {
            next = (next + step).max(Instant::now());
            match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Ok(Cmd::Quality(p, m)) => {
                    gpu_failed &= m != EncoderMode::Gpu;
                    (preset, mode) = (p, m);
                    continue 'config;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if check.elapsed() > Duration::from_secs(1) {
                check = Instant::now();
                if !alive(t) {
                    events(MediaEvent::Closed);
                    return Ok(());
                }
                let min = minimized(t);
                if min && !was_min {
                    events(MediaEvent::Minimized);
                }
                was_min = min;
                if !min && output(t, long)? != size {
                    continue 'config; // the screen was rotated
                }
                if !gpu_failed
                    && mode == EncoderMode::Auto
                    && choose(mode, Some(kind), free_mb()) != kind
                {
                    continue 'config;
                }
            }
            if was_min {
                continue;
            }
            let fresh = cap.grab(&mut nv12)?;
            let force = key.load(Ordering::Relaxed);
            // Each repeat of a still picture lets the encoder sharpen it: a few soon after it
            // stops moving, then one a second.
            repeats = if fresh { 0 } else { repeats };
            let pause = Duration::from_millis(if repeats < 5 { 100 } else { 1000 });
            if nv12.is_empty() || !(fresh || force || last_sent.elapsed() > pause) {
                continue;
            }
            repeats += 1;
            key.store(false, Ordering::Relaxed);
            last_sent = Instant::now();
            let mut out = Vec::with_capacity(1);
            if let Err(e) = enc.encode(&nv12, force || !announced, &mut |p| out.push(p)) {
                if kind == EncoderKind::Gpu {
                    gpu_failed = true;
                    continue 'config;
                }
                return Err(e);
            }
            for p in out {
                if !announced {
                    if !p.key {
                        continue;
                    }
                    announced = true;
                    events(MediaEvent::Config {
                        width: size.0 as u16,
                        height: size.1 as u16,
                        fps: fps as u8,
                        codec: codec_string(enc.params()).unwrap_or_else(|| "avc1.42E01F".into()),
                        annexb: Bytes::copy_from_slice(enc.params()),
                        encoder: kind,
                    });
                }
                events(MediaEvent::Frame {
                    pts_us: p.pts_us,
                    key: p.key,
                    data: p.data,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_has_hysteresis() {
        use {EncoderKind::*, EncoderMode::Auto};
        assert_eq!(choose(Auto, None, Some(3000)), Gpu);
        assert_eq!(choose(Auto, Some(Gpu), Some(2000)), Gpu);
        assert_eq!(choose(Auto, Some(Cpu), Some(2000)), Cpu);
        assert_eq!(choose(Auto, Some(Gpu), Some(1000)), Cpu);
        assert_eq!(choose(EncoderMode::Gpu, None, Some(0)), Gpu);
    }
}
