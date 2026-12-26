//! The seam in front of `ldr-media`, so that tests and `--fake-media` run without LDPlayer.
use std::sync::{Mutex, PoisonError};

use anyhow::Result;
use ldr_media::{EncoderMode, InputTarget, MediaEvent, Preset, Target, VideoSession};

pub type EventSink = Box<dyn Fn(MediaEvent) + Send + Sync>;

pub trait Media: Send + Sync {
    /// May block for a moment. Dropping the result stops the capture and may block too.
    fn start_video(
        &self,
        target: Target,
        preset: Preset,
        encoder: EncoderMode,
        events: EventSink,
    ) -> Result<Box<dyn Video>>;
    /// Called on the thread that will use the result.
    fn open_input(&self, target: Target) -> Result<Box<dyn Input>>;
    fn thumbnail(&self, target: Target, width: u32) -> Result<Vec<u8>>;
    fn gpu_memory_mb(&self) -> Option<(u64, u64)>;
}

pub trait Video: Send + Sync {
    fn request_keyframe(&self);
    fn set_quality(&self, preset: Preset, encoder: EncoderMode);
}

/// The keyboard of an instance's window. Touches do not come here; see [`crate::input`].
pub trait Input {
    fn key(&mut self, down: bool, scancode: u16) -> Result<()>;
    fn text(&mut self, text: &str) -> Result<()>;
    fn release_all(&mut self);
    /// Whether the picture is wider than high.
    fn is_wide(&self) -> bool;
}

pub struct LdrMedia;

impl Media for LdrMedia {
    fn start_video(
        &self,
        target: Target,
        preset: Preset,
        encoder: EncoderMode,
        events: EventSink,
    ) -> Result<Box<dyn Video>> {
        let session = VideoSession::start(target, preset, encoder, events)?;
        Ok(Box::new(LdrVideo(Mutex::new(session))))
    }
    fn open_input(&self, target: Target) -> Result<Box<dyn Input>> {
        Ok(Box::new(InputTarget::new(target)?))
    }
    fn thumbnail(&self, target: Target, width: u32) -> Result<Vec<u8>> {
        ldr_media::thumbnail(target, width)
    }
    fn gpu_memory_mb(&self) -> Option<(u64, u64)> {
        ldr_media::gpu_memory_mb()
    }
}

/// The mutex only makes it shareable between threads.
struct LdrVideo(Mutex<VideoSession>);

impl Video for LdrVideo {
    fn request_keyframe(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).request_keyframe();
    }
    fn set_quality(&self, preset: Preset, encoder: EncoderMode) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).set_quality(preset, encoder);
    }
}

impl Input for InputTarget {
    fn key(&mut self, down: bool, scancode: u16) -> Result<()> {
        self.key(down, scancode)
    }
    fn text(&mut self, text: &str) -> Result<()> {
        self.text(text)
    }
    fn release_all(&mut self) {
        self.release_all();
    }
    fn is_wide(&self) -> bool {
        self.is_wide()
    }
}
