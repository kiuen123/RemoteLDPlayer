//! One video session per instance, shared by its viewers.
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, Instant},
};

use anyhow::Context;
use bytes::Bytes;
use ldr_media::{EncoderKind, EncoderMode, MediaEvent, Preset, Target};

use crate::{
    error::Code,
    ldplayer::{InstanceId, ScreenOpener},
    lease::ConnId,
    media::{EventSink, Media, Video},
    protocol,
    queue::ClientQueue,
};

/// How long a stream outlives its last viewer.
const LINGER: Duration = Duration::from_secs(5);
/// Clients together get at most one IDR per this time.
const KEYFRAME_GAP: Duration = Duration::from_secs(2);
/// A new viewer sees nothing until the next IDR, so joining may ask again sooner. The gap still
/// keeps a reconnect loop from turning the stream into IDRs only.
const JOIN_GAP: Duration = Duration::from_millis(500);
const RETRY_MAX: Duration = Duration::from_secs(30);
/// An instance that never showed Android's picture has its window captured after this many tries.
const TRIES: i32 = 3;
/// One that did show it gets this many more, a few minutes in all.
const BONUS: i32 = 7;
/// How long the window is captured before Android is tried again. Doubles each time.
const RECHECK: Duration = Duration::from_secs(60);
const RECHECK_MAX: Duration = Duration::from_secs(900);
const PREVIEW: (Preset, EncoderMode) = (Preset::Saver, EncoderMode::Auto);

/// Merges keyframe requests.
#[derive(Default)]
struct KeyframeGate {
    last: Option<Instant>,
    due: Option<Instant>,
}

impl KeyframeGate {
    fn request(&mut self, now: Instant, gap: Duration) {
        let at = self.last.map_or(now, |last| now.max(last + gap));
        self.due = Some(self.due.map_or(at, |due| due.min(at)));
    }
    /// True when the encoder should be asked now.
    fn poll(&mut self, now: Instant) -> bool {
        let fire = self.due.is_some_and(|due| now >= due);
        if fire {
            self.due = None;
            self.last = Some(now);
        }
        fire
    }
    /// An IDR went out to everybody, which answers what was still waiting.
    fn satisfied(&mut self) {
        self.due = None;
    }
}

struct Viewer {
    conn: ConnId,
    preview: bool,
    queue: Arc<ClientQueue>,
}

struct Stream {
    state: Mutex<StreamState>,
    /// Held while a session is being started.
    starting: tokio::sync::Mutex<()>,
}

struct StreamState {
    session: Option<Arc<dyn Video>>,
    target: Option<Target>,
    /// Events of an earlier session carry an older epoch and are ignored.
    epoch: u64,
    /// The media thread has ended; `tick` disposes of the session.
    ended: bool,
    /// No longer in the hub, so nobody would dispose of a session put here.
    removed: bool,
    retry_at: Option<Instant>,
    retry_delay: Duration,
    /// `follow_windows` has handed it out and `reopen` is not done yet.
    reopening: bool,
    /// While the window is captured in place of Android's picture.
    recheck_at: Option<Instant>,
    recheck_delay: Duration,
    preset: Preset,
    encoder: EncoderMode,
    encoder_used: EncoderKind,
    size: Option<(u16, u16)>,
    config: Option<Bytes>,
    /// Why there is no picture, for viewers that join later.
    trouble: Option<Code>,
    viewers: Vec<Viewer>,
    idle_since: Option<Instant>,
    keyframes: KeyframeGate,
    frames: u32,
    bytes: u64,
    fps_x10: u16,
    bitrate_kbps: u32,
}

impl Stream {
    fn new(preset: Preset, encoder: EncoderMode) -> Self {
        let state = StreamState {
            session: None,
            target: None,
            epoch: 0,
            ended: false,
            removed: false,
            retry_at: None,
            retry_delay: Duration::ZERO,
            reopening: false,
            recheck_at: None,
            recheck_delay: RECHECK,
            preset,
            encoder,
            encoder_used: EncoderKind::Cpu,
            size: None,
            config: None,
            trouble: None,
            viewers: Vec::new(),
            idle_since: None,
            keyframes: KeyframeGate::default(),
            frames: 0,
            bytes: 0,
            fps_x10: 0,
            bitrate_kbps: 0,
        };
        Self { state: Mutex::new(state), starting: tokio::sync::Mutex::default() }
    }

    fn state(&self) -> MutexGuard<'_, StreamState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Called from a media thread. Must not call into the session: it may be waiting for us.
    fn on_event(&self, epoch: u64, event: MediaEvent) {
        let mut s = self.state();
        if s.epoch != epoch {
            return;
        }
        match event {
            MediaEvent::Config { width, height, fps, codec, annexb, encoder } => {
                let message = protocol::config(width, height, fps, &codec, &annexb);
                s.size = Some((width, height));
                s.encoder_used = encoder;
                for v in &s.viewers {
                    v.queue.push_config(message.clone());
                }
                s.config = Some(message);
            }
            MediaEvent::Frame { pts_us, key, data } => {
                s.trouble = None;
                s.retry_delay = Duration::ZERO;
                s.frames += 1;
                s.bytes += data.len() as u64;
                if key {
                    s.keyframes.satisfied();
                }
                let message = protocol::frame(key, pts_us, &data);
                let mut overflow = false;
                for v in &s.viewers {
                    overflow |= v.queue.push_frame(key, &message);
                }
                if overflow {
                    s.keyframes.request(Instant::now(), KEYFRAME_GAP);
                }
            }
            MediaEvent::Minimized => s.trouble(Code::WindowMinimized),
            MediaEvent::Closed => s.end(Code::InstanceNotRunning),
            MediaEvent::Failed(why) => {
                tracing::warn!("capture failed: {why}");
                s.end(Code::CaptureFailed);
            }
        }
    }
}

impl StreamState {
    /// Viewers without the previews.
    fn watched_by(&self) -> usize {
        self.viewers.iter().filter(|v| !v.preview).count()
    }

    fn tell(&self, message: &Bytes) {
        for v in &self.viewers {
            v.queue.push_control(message.clone());
        }
    }

    fn remove(&mut self) {
        self.removed = true;
        dispose(self.session.take());
    }

    fn trouble(&mut self, code: Code) {
        self.trouble = Some(code);
        self.tell(&protocol::status(code, 0));
    }

    fn end(&mut self, code: Code) {
        self.epoch += 1;
        self.ended = true;
        self.config = None;
        self.back_off();
        self.trouble(code);
    }

    fn back_off(&mut self) {
        self.retry_delay = (self.retry_delay * 2).clamp(Duration::from_secs(1), RETRY_MAX);
        self.retry_at = Some(Instant::now() + self.retry_delay);
    }
}

/// Stopping a session joins its thread and restores the window, so it happens off the executor.
/// The runtime waits for blocking tasks when the process ends.
fn dispose(session: Option<Arc<dyn Video>>) {
    if let Some(session) = session {
        tokio::task::spawn_blocking(move || drop(session));
    }
}

/// What a viewer learns in ServerHello.
#[derive(Debug, PartialEq)]
pub struct Joined {
    pub preset: Preset,
    pub encoder: EncoderMode,
    pub size: Option<(u16, u16)>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct StreamInfo {
    pub viewers: usize,
    pub fps: u16,
    pub bitrate_kbps: u32,
    pub encoder: Option<EncoderKind>,
}

pub struct Hub {
    media: Arc<dyn Media>,
    streams: Mutex<HashMap<InstanceId, Arc<Stream>>>,
    /// What viewers who leave the encoder on Auto get. The host's setting; see `set_encoder`.
    encoder: Mutex<EncoderMode>,
    screens: ScreenOpener,
    /// Whether windows may be captured at all; see `Config::window_capture`.
    windows: bool,
    /// Instances whose picture comes straight from Android instead of their window.
    android: Mutex<BTreeSet<InstanceId>>,
    /// How often Android's picture failed in a row, starting at -[`BONUS`] once it has worked.
    tries: Mutex<HashMap<InstanceId, i32>>,
}

impl Hub {
    pub fn new(
        media: Arc<dyn Media>,
        screens: ScreenOpener,
        windows: bool,
        encoder: EncoderMode,
        android: BTreeSet<InstanceId>,
    ) -> Self {
        let (encoder, android) = (Mutex::new(encoder), Mutex::new(android));
        let (streams, tries) = Default::default();
        Self { media, streams, encoder, screens, windows, android, tries }
    }

    pub fn android(&self) -> BTreeSet<InstanceId> {
        self.android.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Ends the streams whose source changes. `follow_windows` starts them again.
    pub fn set_android(&self, ids: BTreeSet<InstanceId>) {
        let mut android = self.android.lock().unwrap_or_else(PoisonError::into_inner);
        let before = std::mem::replace(&mut *android, ids.clone());
        drop(android);
        for (id, stream) in self.all() {
            let mut s = stream.state();
            if before.contains(&id) != ids.contains(&id) && s.session.is_some() && !s.ended {
                s.end(Code::SourceChanged);
                s.retry_at = None;
            }
        }
    }

    pub fn encoder(&self) -> EncoderMode {
        *self.encoder.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn resolve(&self, chosen: EncoderMode) -> EncoderMode {
        if chosen == EncoderMode::Auto { self.encoder() } else { chosen }
    }

    /// Changes the host's encoder, also for the streams that follow it.
    pub fn set_encoder(&self, encoder: EncoderMode) {
        *self.encoder.lock().unwrap_or_else(PoisonError::into_inner) = encoder;
        for (_, stream) in self.all() {
            let s = stream.state();
            let (session, preset, follows) =
                (s.session.clone(), s.preset, s.encoder == EncoderMode::Auto);
            drop(s);
            if let Some(session) = session.filter(|_| follows) {
                session.set_quality(preset, encoder);
            }
        }
    }

    // Lock order: `streams`, then the state of one stream.
    fn streams(&self) -> MutexGuard<'_, HashMap<InstanceId, Arc<Stream>>> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn all(&self) -> Vec<(InstanceId, Arc<Stream>)> {
        self.streams().iter().map(|(id, s)| (*id, s.clone())).collect()
    }

    fn get(&self, id: InstanceId) -> Option<Arc<Stream>> {
        self.streams().get(&id).cloned()
    }

    /// Adds a viewer and starts the stream if there is none. The first viewer chooses the quality;
    /// without a preset it is a preview.
    pub async fn join(
        &self,
        id: InstanceId,
        conn: ConnId,
        queue: Arc<ClientQueue>,
        target: Target,
        quality: Option<(Preset, EncoderMode)>,
    ) -> Result<Joined, Code> {
        let preview = quality.is_none();
        let (preset, encoder) = quality.unwrap_or(PREVIEW);
        let stream = {
            let mut streams = self.streams();
            let stream =
                streams.entry(id).or_insert_with(|| Arc::new(Stream::new(preset, encoder))).clone();
            let mut s = stream.state();
            if let Some(config) = &s.config {
                queue.push_config(config.clone());
            }
            if let Some(code) = s.trouble {
                queue.push_control(protocol::status(code, 0));
            }
            if s.watched_by() == 0 && (s.session.is_none() || s.ended) {
                (s.preset, s.encoder) = (preset, encoder);
            }
            s.viewers.push(Viewer { conn, preview, queue });
            s.idle_since = None;
            drop(s);
            stream
        };

        match self.ensure_started(id, &stream, target).await {
            Ok(true) => {}
            Ok(false) => {
                let mut s = stream.state();
                let alone = !s.viewers.iter().any(|v| v.conn != conn && !v.preview);
                if alone && (s.preset, s.encoder) != (preset, encoder) {
                    (s.preset, s.encoder) = (preset, encoder);
                    let session = s.session.clone();
                    drop(s);
                    if let Some(session) = session {
                        session.set_quality(preset, self.resolve(encoder));
                    }
                } else {
                    s.keyframes.request(Instant::now(), JOIN_GAP);
                    drop(s);
                    poll_keyframe(&stream);
                }
            }
            Err(code) => {
                self.leave(id, conn);
                let mut streams = self.streams();
                if streams.get(&id).is_some_and(|s| s.state().viewers.is_empty())
                    && let Some(s) = streams.remove(&id)
                {
                    s.state().remove();
                }
                return Err(code);
            }
        }
        let s = stream.state();
        Ok(Joined { preset: s.preset, encoder: s.encoder, size: s.size })
    }

    fn tries(&self) -> MutexGuard<'_, HashMap<InstanceId, i32>> {
        self.tries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a failure. False when it has had its chances; without ADB it has none, unless it
    /// has worked before.
    fn android_may_come(&self, id: InstanceId, code: Code) -> bool {
        let mut tries = self.tries();
        let n = tries.entry(id).or_insert(0);
        *n = n.saturating_add(1);
        *n < TRIES && (*n <= 0 || code != Code::ActionUnsupported)
    }

    /// Returns true when it started a session, which then begins with Config and an IDR.
    async fn ensure_started(
        &self,
        id: InstanceId,
        stream: &Arc<Stream>,
        target: Target,
    ) -> Result<bool, Code> {
        let _starting = stream.starting.lock().await;
        let (old, epoch, preset, encoder) = {
            let mut s = stream.state();
            if s.session.is_some() && !s.ended {
                return Ok(false);
            }
            s.epoch += 1;
            s.ended = false;
            s.retry_at = None;
            s.recheck_at = None;
            (s.session.take(), s.epoch, s.preset, s.encoder)
        };
        let used = (preset, self.resolve(encoder));
        let weak: Weak<Stream> = Arc::downgrade(stream);
        let events = move || -> EventSink {
            let weak = weak.clone();
            Box::new(move |event| {
                if let Some(stream) = weak.upgrade() {
                    stream.on_event(epoch, event);
                }
            })
        };
        // Gives the window back before it is captured again.
        let _ = tokio::task::spawn_blocking(move || drop(old)).await;
        let screen = if !self.windows || self.android().contains(&id) {
            match (self.screens)(id, target, preset, Arc::new(events())).await {
                Ok(screen) => {
                    self.tries().insert(id, -BONUS);
                    Some(screen)
                }
                // Capturing a window takes the mouse pointer away from programs such as Parsec, so
                // an instance that is only slow is asked again instead.
                Err(code) if !self.windows || self.android_may_come(id, code) => {
                    let mut s = stream.state();
                    s.back_off();
                    // Without ADB people are told so, since they have to turn it on.
                    let known = code == Code::ActionUnsupported;
                    let code = if known { code } else { Code::CaptureFailed };
                    s.trouble(code);
                    return Err(code);
                }
                Err(_) => {
                    tracing::warn!("{id}: capturing the window instead");
                    let mut s = stream.state();
                    s.recheck_at = Some(Instant::now() + s.recheck_delay);
                    s.recheck_delay = (s.recheck_delay * 2).min(RECHECK_MAX);
                    None
                }
            }
        } else {
            None
        };
        let started = match screen {
            Some(screen) => Ok(screen),
            None => {
                let (media, encoder) = (self.media.clone(), used.1);
                tokio::task::spawn_blocking(move || {
                    media.start_video(target, preset, encoder, events())
                })
                .await
                .context("start video task")
                .flatten()
            }
        };

        let mut s = stream.state();
        match started {
            Ok(session) if s.removed => {
                dispose(Some(session.into()));
                Err(Code::CaptureFailed)
            }
            Ok(session) => {
                let session: Arc<dyn Video> = session.into();
                s.session = Some(session.clone());
                s.target = Some(target);
                let (preset, encoder) = (s.preset, s.encoder);
                drop(s);
                // Somebody chose another quality while there was no session to tell.
                let wanted = (preset, self.resolve(encoder));
                if wanted != used {
                    session.set_quality(wanted.0, wanted.1);
                }
                Ok(true)
            }
            Err(e) => {
                tracing::warn!("video did not start: {e:#}");
                s.back_off();
                Err(Code::CaptureFailed)
            }
        }
    }

    pub fn leave(&self, id: InstanceId, conn: ConnId) {
        if let Some(stream) = self.get(id) {
            let mut s = stream.state();
            s.viewers.retain(|v| v.conn != conn);
            if s.viewers.is_empty() {
                s.idle_since.get_or_insert_with(Instant::now);
            } else if s.watched_by() == 0 && (s.preset, s.encoder) != PREVIEW {
                // Only previews are left, for which the window need not stay enlarged.
                (s.preset, s.encoder) = PREVIEW;
                let session = s.session.clone();
                drop(s);
                if let Some(session) = session {
                    session.set_quality(PREVIEW.0, self.resolve(PREVIEW.1));
                }
            }
        }
    }

    pub fn request_keyframe(&self, id: InstanceId) {
        if let Some(stream) = self.get(id) {
            stream.state().keyframes.request(Instant::now(), KEYFRAME_GAP);
            poll_keyframe(&stream);
        }
    }

    pub fn set_quality(&self, id: InstanceId, preset: Preset, encoder: EncoderMode) {
        let Some(stream) = self.get(id) else { return };
        let session = {
            let mut s = stream.state();
            if (s.preset, s.encoder) == (preset, encoder) {
                return;
            }
            (s.preset, s.encoder) = (preset, encoder);
            let arg = u32::from_be_bytes([
                0,
                0,
                protocol::preset_id(preset),
                protocol::encoder_id(encoder),
            ]);
            s.tell(&protocol::status(Code::QualityChanged, arg));
            s.session.clone()
        };
        if let Some(session) = session {
            session.set_quality(preset, self.resolve(encoder));
        }
    }

    /// Sends keyframe requests that are due and stops streams nobody has watched for a while.
    pub fn tick(&self, now: Instant) {
        self.streams().retain(|_, stream| {
            let mut s = stream.state();
            if s.ended {
                dispose(s.session.take());
            }
            let over = s.idle_since.is_some_and(|t| now.saturating_duration_since(t) >= LINGER);
            if over {
                s.remove();
            }
            !over
        });
        for (_, stream) in self.all() {
            poll_keyframe(&stream);
        }
    }

    /// Sends Stats to every viewer. `elapsed` is the time since the last call.
    pub fn send_stats(&self, elapsed: Duration) {
        let secs = elapsed.as_secs_f64().max(0.001);
        for (_, stream) in self.all() {
            let mut s = stream.state();
            s.fps_x10 = (f64::from(s.frames) * 10.0 / secs).round() as u16;
            s.bitrate_kbps = (s.bytes as f64 * 8.0 / 1000.0 / secs).round() as u32;
            s.frames = 0;
            s.bytes = 0;
            for v in &s.viewers {
                v.queue.push_control(protocol::stats(&protocol::Stats {
                    fps_x10: s.fps_x10,
                    bitrate_kbps: s.bitrate_kbps,
                    dropped: v.queue.dropped(),
                    encoder: s.encoder_used,
                    viewers: s.watched_by().try_into().unwrap_or(u8::MAX),
                }));
            }
        }
    }

    /// After the instance list was refreshed: follows windows that were closed, replaced or came
    /// back, so that viewers can stay connected while an instance restarts. Returns the streams
    /// to `reopen`.
    pub fn follow_windows(
        &self,
        target_of: impl Fn(InstanceId) -> Option<Target>,
    ) -> Vec<(InstanceId, Target)> {
        let mut due = Vec::new();
        for (id, stream) in self.all() {
            let target = target_of(id);
            {
                let mut s = stream.state();
                if s.session.is_some() && !s.ended && s.target != target {
                    s.end(if target.is_some() {
                        Code::SourceChanged
                    } else {
                        Code::InstanceNotRunning
                    });
                    s.retry_at = None;
                }
                let again = s.recheck_at.is_some_and(|t| Instant::now() >= t);
                if again && s.session.is_some() && !s.ended && !s.viewers.is_empty() {
                    s.end(Code::SourceChanged);
                    s.retry_at = None;
                }
                let wait = s.retry_at.is_some_and(|t| Instant::now() < t);
                if (s.session.is_some() && !s.ended) || s.viewers.is_empty() || wait || s.reopening
                {
                    continue;
                }
                s.reopening = target.is_some();
            }
            due.extend(target.map(|target| (id, target)));
        }
        due
    }

    /// Starts a stream again that `follow_windows` returned.
    pub async fn reopen(&self, id: InstanceId, target: Target) {
        let Some(stream) = self.get(id) else { return };
        if !stream.state().viewers.is_empty() {
            // A failure is logged and tried again later.
            let _ = self.ensure_started(id, &stream, target).await;
        }
        stream.state().reopening = false;
    }

    pub fn info(&self) -> HashMap<InstanceId, StreamInfo> {
        let info = |stream: Arc<Stream>| {
            let s = stream.state();
            StreamInfo {
                viewers: s.watched_by(),
                fps: s.fps_x10.saturating_add(5) / 10,
                bitrate_kbps: s.bitrate_kbps,
                encoder: s.config.is_some().then_some(s.encoder_used),
            }
        };
        self.all().into_iter().map(|(id, stream)| (id, info(stream))).collect()
    }

    /// Stops every stream.
    pub fn shutdown(&self) {
        for (_, stream) in self.streams().drain() {
            stream.state().remove();
        }
    }
}

fn poll_keyframe(stream: &Stream) {
    let session = {
        let mut s = stream.state();
        if !s.keyframes.poll(Instant::now()) {
            return;
        }
        s.session.clone()
    };
    if let Some(session) = session {
        session.request_keyframe();
    }
}

#[cfg(test)]
mod tests {
    #[cfg(debug_assertions)]
    use tokio::sync::Semaphore;

    use super::*;

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn client_requests_give_at_most_one_idr_per_two_seconds() {
        let t = Instant::now();
        let mut g = KeyframeGate::default();
        g.request(t, KEYFRAME_GAP);
        assert!(g.poll(t), "the first one is immediate");
        for ms in [100, 500, 900] {
            g.request(t + Duration::from_millis(ms), KEYFRAME_GAP);
        }
        assert!(!g.poll(t + S));
        assert!(g.poll(t + 2 * S), "the rest is merged into one");
        assert!(!g.poll(t + 9 * S));
    }

    #[test]
    fn a_joining_viewer_waits_half_a_second_at_most() {
        let t = Instant::now();
        let mut g = KeyframeGate::default();
        g.request(t, KEYFRAME_GAP);
        assert!(g.poll(t));
        g.request(t, KEYFRAME_GAP);
        g.request(t, JOIN_GAP);
        assert!(!g.poll(t + JOIN_GAP / 2));
        assert!(g.poll(t + JOIN_GAP));
    }

    #[test]
    fn an_idr_that_comes_anyway_answers_waiting_requests() {
        let t = Instant::now();
        let mut g = KeyframeGate::default();
        g.request(t, KEYFRAME_GAP);
        assert!(g.poll(t));
        g.request(t, KEYFRAME_GAP);
        g.satisfied();
        assert!(!g.poll(t + 9 * S));
    }

    /// Logs the qualities it is told.
    #[cfg(debug_assertions)]
    struct Told(Arc<Mutex<Vec<Preset>>>);

    #[cfg(debug_assertions)]
    impl Video for Told {
        fn request_keyframe(&self) {}
        fn set_quality(&self, preset: Preset, _: EncoderMode) {
            self.0.lock().unwrap().push(preset);
        }
    }

    #[cfg(debug_assertions)]
    #[tokio::test]
    async fn a_quality_chosen_while_the_stream_starts_is_not_lost() {
        let (begun, go) = (Arc::new(Semaphore::new(0)), Arc::new(Semaphore::new(0)));
        let told: Arc<Mutex<Vec<Preset>>> = Arc::default();
        let screens: ScreenOpener = Box::new({
            let (begun, go, told) = (begun.clone(), go.clone(), told.clone());
            move |_, _, _, _| {
                let (begun, go, told) = (begun.clone(), go.clone(), told.clone());
                Box::pin(async move {
                    begun.add_permits(1);
                    go.acquire().await.unwrap().forget();
                    Ok(Box::new(Told(told)) as Box<dyn Video>)
                })
            }
        });
        let media = Arc::new(crate::fake::FakeMedia::default());
        let hub = Arc::new(Hub::new(media, screens, false, EncoderMode::Cpu, BTreeSet::new()));
        let id: InstanceId = "ld9:3".parse().unwrap();
        let target = Target { top_hwnd: 1, render_hwnd: 2 };
        let preview = tokio::spawn({
            let hub = hub.clone();
            async move { hub.join(id, 1, Arc::default(), target, None).await }
        });
        begun.acquire().await.unwrap().forget();
        // The picture of the preview is on its way when a person opens the instance.
        let person = tokio::spawn({
            let hub = hub.clone();
            let quality = Some((Preset::FullHd, EncoderMode::Auto));
            async move { hub.join(id, 2, Arc::default(), target, quality).await }
        });
        while hub.info()[&id].viewers == 0 {
            tokio::task::yield_now().await;
        }
        go.add_permits(1);
        preview.await.unwrap().unwrap();
        assert_eq!(person.await.unwrap().unwrap().preset, Preset::FullHd);
        assert_eq!(*told.lock().unwrap(), [Preset::FullHd]);
    }

    #[test]
    fn events_of_a_replaced_session_are_ignored() {
        let stream = Stream::new(Preset::Standard, EncoderMode::Auto);
        stream.state().epoch = 2;
        stream.on_event(1, MediaEvent::Closed);
        assert!(!stream.state().ended);
        stream.on_event(2, MediaEvent::Closed);
        assert!(stream.state().ended);
    }
}
