use anyhow::{Context, Result};
use windows::{
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{HMODULE, RECT},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIDevice},
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
    core::{Interface, factory},
};

use crate::{
    Target,
    window::{crop, hwnd},
};

/// Captures the window and gives back the render area as NV12 in system memory.
pub struct Capture {
    t: Target,
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    vdev: ID3D11VideoDevice,
    vctx: ID3D11VideoContext,
    rt: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    out: (u32, u32),
    conv: Option<Converter>,
}

struct Converter {
    input: (u32, u32),
    en: ID3D11VideoProcessorEnumerator,
    vp: ID3D11VideoProcessor,
    view: ID3D11VideoProcessorOutputView,
    nv12: ID3D11Texture2D,
    staging: ID3D11Texture2D,
}

const FMT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

impl Capture {
    pub fn new(t: Target, out: (u32, u32)) -> Result<Self> {
        unsafe {
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )?;
            let (dev, ctx) = (
                dev.context("no D3D11 device")?,
                ctx.context("no D3D11 context")?,
            );
            let rt: IDirect3DDevice =
                CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>()?)?.cast()?;
            let item: GraphicsCaptureItem =
                factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?
                    .CreateForWindow(hwnd(t.top_hwnd))?;
            let size = item.Size()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt, FMT, 2, size)?;
            let session = pool.CreateCaptureSession(&item)?;
            session.SetIsCursorCaptureEnabled(false)?;
            session.StartCapture()?;
            Ok(Self {
                t,
                vdev: dev.cast()?,
                vctx: ctx.cast()?,
                dev,
                ctx,
                rt,
                pool,
                session,
                size,
                out,
                conv: None,
            })
        }
    }

    pub fn set_output(&mut self, out: (u32, u32)) {
        self.out = out;
        self.conv = None;
    }

    /// Fills `nv12` with the newest frame. False when the picture has not changed.
    pub fn grab(&mut self, nv12: &mut Vec<u8>) -> Result<bool> {
        let mut last = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            last = Some(f);
        }
        let Some(frame) = last else { return Ok(false) };
        let size = frame.ContentSize()?;
        if size != self.size {
            drop(frame);
            self.size = size;
            self.pool.Recreate(&self.rt, FMT, 2, size)?;
            return Ok(false);
        }
        let tex: ID3D11Texture2D = unsafe {
            frame
                .Surface()?
                .cast::<IDirect3DDxgiInterfaceAccess>()?
                .GetInterface()?
        };
        let mut src = crop(self.t)?;
        src.right = src.right.min(size.Width);
        src.bottom = src.bottom.min(size.Height);
        self.convert(&tex, src, nv12)?;
        let _ = frame.Close();
        Ok(true)
    }

    fn convert(&mut self, tex: &ID3D11Texture2D, src: RECT, buf: &mut Vec<u8>) -> Result<()> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { tex.GetDesc(&mut d) };
        let input = (d.Width, d.Height);
        if self.conv.as_ref().is_none_or(|c| c.input != input) {
            self.conv = Some(self.converter(input)?);
        }
        let c = self.conv.as_ref().context("no converter")?;
        let (w, h) = (self.out.0 as usize, self.out.1 as usize);
        unsafe {
            let mut view = None;
            let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            self.vdev
                .CreateVideoProcessorInputView(tex, &c.en, &desc, Some(&mut view))?;
            self.vctx
                .VideoProcessorSetStreamSourceRect(&c.vp, 0, true, Some(&src));
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: std::mem::ManuallyDrop::new(view),
                ..Default::default()
            };
            let r = self
                .vctx
                .VideoProcessorBlt(&c.vp, &c.view, 0, std::slice::from_ref(&stream));
            std::mem::ManuallyDrop::drop(&mut stream.pInputSurface);
            r?;
            self.ctx.CopyResource(&c.staging, &c.nv12);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx
                .Map(&c.staging, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            // SAFETY: a mapped NV12 texture holds h luma rows then h/2 chroma rows, RowPitch bytes apart.
            let pitch = m.RowPitch as usize;
            let all = std::slice::from_raw_parts(m.pData as *const u8, pitch * (h * 3 / 2 - 1) + w);
            buf.clear();
            for row in all.chunks(pitch) {
                buf.extend_from_slice(&row[..w]);
            }
            self.ctx.Unmap(&c.staging, 0);
        }
        Ok(())
    }

    fn converter(&self, input: (u32, u32)) -> Result<Converter> {
        let rate = DXGI_RATIONAL {
            Numerator: 60,
            Denominator: 1,
        };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: input.0,
            InputHeight: input.1,
            OutputFrameRate: rate,
            OutputWidth: self.out.0,
            OutputHeight: self.out.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        let mut td = D3D11_TEXTURE2D_DESC {
            Width: self.out.0,
            Height: self.out.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        unsafe {
            let en = self.vdev.CreateVideoProcessorEnumerator(&desc)?;
            let vp = self.vdev.CreateVideoProcessor(&en, 0)?;
            let (mut nv12, mut staging, mut view) = (None, None, None);
            self.dev.CreateTexture2D(&td, None, Some(&mut nv12))?;
            td.Usage = D3D11_USAGE_STAGING;
            td.BindFlags = 0;
            td.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            self.dev.CreateTexture2D(&td, None, Some(&mut staging))?;
            let (nv12, staging) = (
                nv12.context("no NV12 texture")?,
                staging.context("no staging texture")?,
            );
            let vd = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            self.vdev
                .CreateVideoProcessorOutputView(&nv12, &en, &vd, Some(&mut view))?;
            // Full-range RGB in, limited-range BT.709 out (YCbCr_Matrix = bit 2, Nominal_Range 16-235 = 1 at bit 4).
            self.vctx.VideoProcessorSetStreamColorSpace(
                &vp,
                0,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 },
            );
            self.vctx.VideoProcessorSetOutputColorSpace(
                &vp,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    _bitfield: (1 << 2) | (1 << 4),
                },
            );
            self.vctx
                .VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
            Ok(Converter {
                input,
                en,
                vp,
                view: view.context("no output view")?,
                nv12,
                staging,
            })
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
