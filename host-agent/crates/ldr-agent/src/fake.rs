//! LDPlayer without LDPlayer, for tests and `--fake-media`. Not part of release builds.
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use ldr_media::{EncoderKind, EncoderMode, MediaEvent, Preset, Target};

use crate::{
    config::Config,
    error::Code,
    ldplayer::{
        Row,
        console::{Console, RotationReader, Touch, TouchSink},
        parse_list2,
        script::TouchDevice,
    },
    media::{EventSink, Input, Media, Video},
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Points the config at the recorded macros in `fixtures`.
pub fn configure(cfg: &mut Config) {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    cfg.ld9_path = Some(fixtures.join("ld9"));
    cfg.ld14_path = Some(fixtures.join("ld14"));
    // Only that way has a moving picture to pretend.
    cfg.window_capture = true;
}

/// 14 instances: ld9:0 to ld9:11 and ld14:0 to ld14:1. The first two of LD9 are stopped.
pub struct FakeConsole {
    boot: Duration,
    /// Window number and start time of running instances, by (is LD14, index).
    running: Mutex<HashMap<(bool, u16), (isize, Instant)>>,
    pub calls: Mutex<Vec<String>>,
    /// Whether the instances have ADB enabled.
    pub adb: AtomicBool,
    /// Raw events sent to any touch device.
    pub touches: Arc<Mutex<Vec<u8>>>,
    /// What was asked of pictures straight from Android.
    pub screens: Arc<Mutex<Vec<String>>>,
}

struct FakeScreen {
    index: u16,
    log: Arc<Mutex<Vec<String>>>,
}

impl Video for FakeScreen {
    fn request_keyframe(&self) {}
    fn set_quality(&self, preset: Preset, _: EncoderMode) {
        lock(&self.log).push(format!("{} quality {preset:?}", self.index));
    }
}

impl Drop for FakeScreen {
    fn drop(&mut self) {
        lock(&self.log).push(format!("{} stop", self.index));
    }
}

struct FakeTouch(Arc<Mutex<Vec<u8>>>);

impl TouchSink for FakeTouch {
    fn write(&mut self, events: &[u8]) -> std::io::Result<()> {
        lock(&self.0).extend_from_slice(events);
        Ok(())
    }
    fn is_alive(&mut self) -> bool {
        true
    }
    fn finish(self: Box<Self>) -> bool {
        true
    }
    fn rotation_reader(&self) -> RotationReader {
        Box::new(|| Some(0))
    }
}

impl FakeConsole {
    pub fn new(boot: Duration) -> Self {
        let long_ago = Instant::now().checked_sub(boot).unwrap_or_else(Instant::now);
        let ld9 = (2..12).map(|i| ((false, i), (isize::try_from(i).unwrap_or(0) * 10, long_ago)));
        let ld14 = (0..2).map(|i| ((true, i), (1000 + isize::from(i as i16) * 10, long_ago)));
        Self {
            boot,
            running: Mutex::new(ld9.chain(ld14).collect()),
            calls: Mutex::default(),
            adb: AtomicBool::new(true),
            touches: Arc::default(),
            screens: Arc::default(),
        }
    }

    pub fn instant() -> Self {
        Self::new(Duration::ZERO)
    }
}

impl Console for FakeConsole {
    fn open_touch<'a>(
        &'a self,
        _root: &'a Path,
        _index: u16,
    ) -> BoxFuture<'a, Result<Touch, Code>> {
        let path = "/dev/input/event2".into();
        let device =
            TouchDevice { path, max_x: 1279, max_y: 719, max_slot: 15, has_pressure: true };
        let sink: Box<dyn TouchSink> = Box::new(FakeTouch(self.touches.clone()));
        let adb = self.adb.load(Ordering::Relaxed);
        Box::pin(async move { if adb { Ok((device, sink)) } else { Err(Code::ActionUnsupported) } })
    }

    /// Without ADB it fails, as in a real instance. With it, a config and one frame come.
    fn open_screen<'a>(
        &'a self,
        _root: &'a Path,
        index: u16,
        _window: isize,
        preset: Preset,
        events: Arc<EventSink>,
    ) -> BoxFuture<'a, Result<Box<dyn Video>, Code>> {
        if !self.adb.load(Ordering::Relaxed) {
            return Box::pin(async { Err(Code::ActionUnsupported) });
        }
        lock(&self.screens).push(format!("{index} start {preset:?}"));
        events(MediaEvent::Config {
            width: 1600,
            height: 900,
            fps: 30,
            codec: "avc1.42C029".into(),
            annexb: Bytes::from_static(&[0, 0, 0, 1, 0x67, 0x42, 0xC0, 0x29]),
            encoder: EncoderKind::Android,
        });
        let data = Bytes::from_static(&[0, 0, 0, 1, 0x65]);
        events(MediaEvent::Frame { pts_us: 0, key: true, data });
        let screen = FakeScreen { index, log: self.screens.clone() };
        Box::pin(async move { Ok(Box::new(screen) as Box<dyn Video>) })
    }

    /// Only instance 3 of each LDPlayer has any.
    fn dump_notifications<'a>(
        &'a self,
        _root: &'a Path,
        index: u16,
        _window: isize,
    ) -> BoxFuture<'a, Result<String, Code>> {
        let adb = self.adb.load(Ordering::Relaxed);
        let dump = match index {
            3 => include_str!("../fixtures/notifications.txt"),
            _ => "Current Notification Manager state:\n",
        };
        Box::pin(async move { if adb { Ok(dump.into()) } else { Err(Code::ActionUnsupported) } })
    }

    fn list<'a>(&'a self, root: &'a Path) -> BoxFuture<'a, Result<Vec<Row>, Code>> {
        let ld14 = root.ends_with("ld14");
        let running = lock(&self.running);
        let count = if ld14 { 2 } else { 12 };
        let lines: String = (0..count)
            .map(|i| {
                let name = format!("{} {i:02}", if ld14 { "LD14" } else { "LD9, demo" });
                let (hwnd, up) = running
                    .get(&(ld14, i))
                    .map_or((0, false), |(h, at)| (*h, at.elapsed() >= self.boot));
                let render = if hwnd == 0 { 0 } else { hwnd + 1 };
                format!("{i},{name},{hwnd},{render},{},1,1,1280,720,240\r\n", u8::from(up))
            })
            .collect();
        Box::pin(async move { Ok(parse_list2(&lines)) })
    }

    fn run<'a>(&'a self, root: &'a Path, args: &'a [&'a str]) -> BoxFuture<'a, Result<(), Code>> {
        let ld14 = root.ends_with("ld14");
        let mut running = lock(&self.running);
        lock(&self.calls).push(args.join(" "));
        if let [command, "--index", index, ..] = args
            && let Ok(index) = index.parse()
        {
            let new_window = running.values().map(|(h, _)| *h).max().unwrap_or(0) + 10;
            match *command {
                "launch" | "reboot" => {
                    running.insert((ld14, index), (new_window, Instant::now()));
                }
                "quit" => {
                    running.remove(&(ld14, index));
                }
                _ => {}
            }
        }
        Box::pin(async { Ok(()) })
    }
}

/// An H.264 clip as access units, each IDR starting with SPS and PPS.
struct Clip {
    parameter_sets: Bytes,
    codec: String,
    frames: Vec<(bool, Bytes)>,
}

fn nal_units(stream: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> =
        stream.windows(3).enumerate().filter(|(_, w)| *w == [0, 0, 1]).map(|(i, _)| i).collect();
    let ends = starts.iter().skip(1).copied().chain([stream.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(start, end)| {
            let nal = &stream[start + 3..end];
            // What is left of a four-byte start code, or padding.
            let len = nal.iter().rposition(|b| *b != 0).map_or(0, |p| p + 1);
            &nal[..len]
        })
        .filter(|nal| !nal.is_empty())
        .collect()
}

impl Clip {
    fn parse(stream: &[u8]) -> Result<Self> {
        const START: &[u8] = &[0, 0, 0, 1];
        let nals = nal_units(stream);
        let find = |kind| nals.iter().find(|n| n[0] & 31 == kind).copied();
        let sps = find(7).filter(|s| s.len() >= 4).context("the clip has no SPS")?;
        let pps = find(8).context("the clip has no PPS")?;
        let parameter_sets = [START, sps, START, pps].concat();
        let codec = format!("avc1.{:02X}{:02X}{:02X}", sps[1], sps[2], sps[3]);

        let mut frames: Vec<(bool, Vec<u8>)> = Vec::new();
        for nal in nals.iter().filter(|n| matches!(n[0] & 31, 1 | 5) && n.len() > 1) {
            let key = nal[0] & 31 == 5;
            // first_mb_in_slice = 0 is a single 1 bit: the slice begins a new picture.
            if nal[1] & 0x80 != 0 || frames.is_empty() {
                frames.push((key, if key { parameter_sets.clone() } else { Vec::new() }));
            }
            if let Some((_, unit)) = frames.last_mut() {
                unit.extend_from_slice(START);
                unit.extend_from_slice(nal);
            }
        }
        ensure!(frames.first().is_some_and(|f| f.0), "the clip must start with an IDR");
        Ok(Self {
            parameter_sets: parameter_sets.into(),
            codec,
            frames: frames.into_iter().map(|(key, unit)| (key, unit.into())).collect(),
        })
    }

    fn config(&self) -> MediaEvent {
        MediaEvent::Config {
            width: 1280,
            height: 720,
            fps: 30,
            codec: self.codec.clone(),
            annexb: self.parameter_sets.clone(),
            encoder: EncoderKind::Cpu,
        }
    }

    /// Plays in a loop; a keyframe request starts it again.
    fn play(&self, events: &EventSink, control: &Control) {
        events(self.config());
        let (mut next, mut pts_us) = (0, 0);
        while !control.stop.load(Ordering::Relaxed) {
            if control.config.swap(false, Ordering::Relaxed) {
                events(self.config());
                next = 0;
            }
            if control.keyframe.swap(false, Ordering::Relaxed) {
                next = 0;
            }
            let (key, data) = self.frames[next].clone();
            events(MediaEvent::Frame { pts_us, key, data });
            next = (next + 1) % self.frames.len();
            pts_us += 33_333;
            std::thread::sleep(Duration::from_micros(33_333));
        }
    }
}

#[derive(Default)]
struct Control {
    stop: AtomicBool,
    keyframe: AtomicBool,
    config: AtomicBool,
}

#[derive(Default)]
struct Shared {
    /// Event sinks of the running sessions, by top window.
    sessions: Mutex<HashMap<isize, Arc<EventSink>>>,
    log: Mutex<Vec<String>>,
}

/// Plays a 1280x720 clip in every instance, or no video at all. Tests can send events by hand.
#[derive(Clone, Default)]
pub struct FakeMedia {
    clip: Option<Arc<Clip>>,
    shared: Arc<Shared>,
}

impl FakeMedia {
    pub fn with_clip(path: &Path) -> Result<Self> {
        let stream = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        Ok(Self { clip: Some(Arc::new(Clip::parse(&stream)?)), ..Self::default() })
    }

    /// Sends an event as the session of this window would. False when there is no session.
    pub fn emit(&self, top_hwnd: isize, event: MediaEvent) -> bool {
        let sink = lock(&self.shared.sessions).get(&top_hwnd).cloned();
        sink.map(|sink| sink(event)).is_some()
    }

    pub fn sessions(&self) -> usize {
        lock(&self.shared.sessions).len()
    }

    /// Everything the backend was asked to do so far.
    pub fn log(&self) -> Vec<String> {
        lock(&self.shared.log).clone()
    }
}

impl Media for FakeMedia {
    fn start_video(
        &self,
        target: Target,
        preset: Preset,
        encoder: EncoderMode,
        events: EventSink,
    ) -> Result<Box<dyn Video>> {
        let hwnd = target.top_hwnd;
        lock(&self.shared.log).push(format!("{hwnd} start {preset:?} {encoder:?}"));
        let events = Arc::new(events);
        lock(&self.shared.sessions).insert(hwnd, events.clone());
        let control = Arc::new(Control::default());
        if let Some(clip) = self.clip.clone() {
            let control = control.clone();
            std::thread::spawn(move || clip.play(&events, &control));
        }
        Ok(Box::new(FakeVideo { hwnd, control, shared: self.shared.clone() }))
    }

    fn open_input(&self, target: Target) -> Result<Box<dyn Input>> {
        Ok(Box::new(FakeInput { hwnd: target.top_hwnd, shared: self.shared.clone() }))
    }

    fn thumbnail(&self, _target: Target, _width: u32) -> Result<Vec<u8>> {
        Ok(include_bytes!("../fixtures/thumbnail.jpg").to_vec())
    }

    fn gpu_memory_mb(&self) -> Option<(u64, u64)> {
        Some((4096, 12288))
    }
}

struct FakeVideo {
    hwnd: isize,
    control: Arc<Control>,
    shared: Arc<Shared>,
}

impl Video for FakeVideo {
    fn request_keyframe(&self) {
        lock(&self.shared.log).push(format!("{} keyframe", self.hwnd));
        self.control.keyframe.store(true, Ordering::Relaxed);
    }
    fn set_quality(&self, preset: Preset, encoder: EncoderMode) {
        lock(&self.shared.log).push(format!("{} quality {preset:?} {encoder:?}", self.hwnd));
        self.control.config.store(true, Ordering::Relaxed);
    }
}

impl Drop for FakeVideo {
    fn drop(&mut self) {
        self.control.stop.store(true, Ordering::Relaxed);
        lock(&self.shared.sessions).remove(&self.hwnd);
        lock(&self.shared.log).push(format!("{} stop", self.hwnd));
    }
}

struct FakeInput {
    hwnd: isize,
    shared: Arc<Shared>,
}

impl FakeInput {
    fn log(&self, what: String) -> Result<()> {
        lock(&self.shared.log).push(format!("{} {what}", self.hwnd));
        Ok(())
    }
}

impl Input for FakeInput {
    fn key(&mut self, down: bool, scancode: u16) -> Result<()> {
        self.log(format!("key {down} {scancode}"))
    }
    fn text(&mut self, text: &str) -> Result<()> {
        self.log(format!("text {text}"))
    }
    fn release_all(&mut self) {
        let _ = self.log("release_all".into());
    }
    fn is_wide(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_clip_into_access_units() {
        let mut stream = Vec::new();
        let nals: [&[u8]; 7] = [
            &[0x67, 0x42, 0xE0, 0x1F, 0x8D],
            &[0x68, 0xCE],
            &[0x06, 0x05, 0x01], // SEI, dropped
            &[0x65, 0x88, 0x01], // IDR, two slices
            &[0x65, 0x40, 0x02],
            &[0x41, 0x9A, 0x03], // two pictures
            &[0x41, 0x9A, 0x04],
        ];
        for nal in nals {
            stream.extend_from_slice(&[0, 0, 0, 1]);
            stream.extend_from_slice(nal);
        }
        let clip = Clip::parse(&stream).unwrap();
        assert_eq!(clip.codec, "avc1.42E01F");
        assert_eq!(clip.frames.iter().map(|f| f.0).collect::<Vec<_>>(), [true, false, false]);
        assert!(clip.frames[0].1.starts_with(&clip.parameter_sets));
        assert!(clip.frames[0].1.ends_with(&[0, 0, 0, 1, 0x65, 0x40, 0x02]));
        assert_eq!(&clip.frames[2].1[..], [0, 0, 0, 1, 0x41, 0x9A, 0x04]);
        assert!(Clip::parse(b"not a clip").is_err());
    }
}
