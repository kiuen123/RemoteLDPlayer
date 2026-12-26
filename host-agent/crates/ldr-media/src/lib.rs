//! Capture, encode and input for one LDPlayer window. Knows nothing about users, leases or sockets.
//! Windows only. The process must be per-monitor DPI aware: call [`init`] once at startup.
mod capture;
mod encoder;
mod input;
mod session;
mod window;

use bytes::Bytes;

pub use encoder::codec_string;
pub use input::InputTarget;
pub use session::{VideoSession, numbers};
pub use window::{player_windows, restore_windows, thumbnail};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Saver,
    Standard,
    Smooth,
    FullHd,
    FullHdSmooth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncoderMode {
    Auto,
    Cpu,
    Gpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncoderKind {
    Cpu,
    Gpu,
    /// Inside the instance, not by this crate.
    Android,
}

/// The LDPlayer windows, taken from `ldconsole list2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub top_hwnd: isize,
    pub render_hwnd: isize,
}

#[derive(Clone, Debug)]
pub enum MediaEvent {
    /// Always followed by a key frame.
    Config {
        width: u16,
        height: u16,
        fps: u8,
        codec: String,
        annexb: Bytes,
        encoder: EncoderKind,
    },
    Frame {
        pts_us: u64,
        key: bool,
        data: Bytes,
    },
    Minimized,
    Closed,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchAct {
    Down,
    Move,
    Up,
    Cancel,
}

/// Makes window sizes and coordinates real pixels. Call once, before any other function.
pub fn init() {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    // Fails when a manifest already set it, which is fine.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Keeps COM's multithreaded apartment and Media Foundation alive until the process ends.
/// Tying them to the capture thread crashed the next session: when the last such thread ended,
/// Windows unloaded libraries that capture and the GPU encoder were still using.
fn runtime() -> anyhow::Result<()> {
    use std::sync::OnceLock;
    use windows::Win32::{
        Media::MediaFoundation::{MF_VERSION, MFSTARTUP_LITE, MFStartup},
        System::Com::CoIncrementMTAUsage,
    };
    static STARTED: OnceLock<windows::core::Result<()>> = OnceLock::new();
    let start =
        || unsafe { CoIncrementMTAUsage().and_then(|_| MFStartup(MF_VERSION, MFSTARTUP_LITE)) };
    Ok(STARTED.get_or_init(start).clone()?)
}

/// Used and total GPU memory in MB, or None without an NVIDIA GPU.
pub fn gpu_memory_mb() -> Option<(u64, u64)> {
    use std::sync::OnceLock;
    static NVML: OnceLock<Option<nvml_wrapper::Nvml>> = OnceLock::new();
    let nvml = NVML
        .get_or_init(|| nvml_wrapper::Nvml::init().ok())
        .as_ref()?;
    let m = nvml.device_by_index(0).ok()?.memory_info().ok()?;
    Some((m.used >> 20, m.total >> 20))
}
