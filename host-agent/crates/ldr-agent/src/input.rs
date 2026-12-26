//! One thread per control lease that delivers input in order.
//!
//! Touches go straight to Android's touch device. They never go to the window: LDPlayer would take
//! them for the mouse of this PC. Without ADB there are none. Keys and text go to the window, where
//! LDPlayer's own keymapping applies.
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use ldr_media::{Target, TouchAct};
use tokio::sync::Notify;

use crate::{
    error::Code,
    ldplayer::{
        TouchOpener,
        console::TouchSink,
        script::{Encoder, Step},
    },
    media::{Input, Media},
};

/// Far more than a client can cause while the thread keeps up.
const MAX_PENDING: usize = 512;
/// Before a broken touch connection is tried again.
const REOPEN: Duration = Duration::from_secs(1);
/// The same when LDPlayer names no ADB device. That can pass, so it is not the end.
const ASK_AGAIN: Duration = Duration::from_secs(10);
/// How often it is tried to lift the fingers of somebody who left with a broken connection.
const LAST_TRIES: usize = 5;
/// How long a gesture waits for the connection. A later one would surprise people.
const PATIENCE: Duration = Duration::from_secs(3);

#[derive(Debug, PartialEq)]
pub enum InputCmd {
    Touch { act: TouchAct, pointer: u16, x: f32, y: f32 },
    Key { down: bool, scancode: u16 },
    Text(String),
    ReleaseAll,
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<InputCmd>,
    stopped: bool,
    device: Device,
}

/// Where the connection to Android's touch device is.
#[derive(Default)]
enum Device {
    /// Since then.
    Opening(Instant),
    /// Put here by `keep_open`.
    Open(Raw),
    /// The thread has it.
    Taken,
    /// There is no ADB, at least for now.
    #[default]
    Missing,
}

/// Android's touch device with what is down on it.
struct Raw {
    encoder: Encoder,
    sink: Box<dyn TouchSink>,
}

impl Raw {
    /// False when the connection is lost.
    fn send(&mut self, step: &Step) -> bool {
        let mut events = self.encoder.encode(step);
        if self.encoder.is_idle() {
            events.extend(self.encoder.release());
        }
        self.sink.is_alive() && self.sink.write(&events).is_ok()
    }

    fn release(&mut self) -> bool {
        self.sink.write(&self.encoder.release()).is_ok()
    }
}

impl Queue {
    fn take_device(&mut self) -> Option<Raw> {
        match std::mem::replace(&mut self.device, Device::Taken) {
            Device::Open(raw) => Some(raw),
            other => {
                self.device = other;
                None
            }
        }
    }
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    /// The thread has lost its `Raw`, or has ended.
    raw_lost: Notify,
    wake: Condvar,
    failed: AtomicBool,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Blocks while the device is being opened, but not for long.
    fn wait_for_device(&self) -> Option<Raw> {
        let mut q = self.queue();
        while let Device::Opening(since) = q.device {
            let left = PATIENCE.saturating_sub(since.elapsed());
            if q.stopped || left.is_zero() {
                return None;
            }
            q = self.wake.wait_timeout(q, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        q.take_device()
    }
}

/// Sends input to an instance for as long as the lease lasts; afterwards `send` does nothing.
#[derive(Clone, Default)]
pub struct InputHandle(Arc<Shared>);

impl InputHandle {
    /// Starts the thread. If the window cannot be opened, `failed` becomes true.
    pub fn start(media: Arc<dyn Media>, target: Target, open: Option<TouchOpener>) -> Self {
        let handle = Self::default();
        if let Some(open) = open {
            handle.0.queue().device = Device::Opening(Instant::now());
            tokio::spawn(keep_open(handle.0.clone(), open));
        }
        let shared = handle.0.clone();
        let spawned = std::thread::Builder::new().name("input".into()).spawn(move || {
            match media.open_input(target) {
                Ok(input) => run(&shared, input),
                Err(e) => {
                    tracing::warn!("input is not available: {e:#}");
                    shared.failed.store(true, Ordering::Relaxed);
                }
            }
        });
        if spawned.is_err() {
            handle.0.failed.store(true, Ordering::Relaxed);
        }
        handle
    }

    /// False when touches go nowhere, because the instance has no ADB.
    pub fn can_touch(&self) -> bool {
        !matches!(self.0.queue().device, Device::Missing)
    }

    pub fn failed(&self) -> bool {
        self.0.failed.load(Ordering::Relaxed)
    }

    pub fn send(&self, cmd: InputCmd) {
        let mut q = self.0.queue();
        if q.stopped {
            return;
        }
        if q.pending.len() >= MAX_PENDING {
            // Losing an Up would leave a finger down, so drop everything and let go of it all.
            q.pending.clear();
            q.pending.push_back(InputCmd::ReleaseAll);
        }
        push_coalesced(&mut q.pending, cmd);
        self.0.wake.notify_one();
    }

    /// Drops what is pending, then the thread releases every pointer and key and ends.
    pub fn stop(&self) {
        let mut q = self.0.queue();
        q.pending.clear();
        q.stopped = true;
        self.0.wake.notify_one();
        self.0.raw_lost.notify_one();
    }
}

/// A Move replaces the pointer's previous Move if only other Moves came after it.
fn push_coalesced(pending: &mut VecDeque<InputCmd>, cmd: InputCmd) {
    if let InputCmd::Touch { act: TouchAct::Move, pointer, .. } = cmd {
        for earlier in pending.iter_mut().rev() {
            match earlier {
                InputCmd::Touch { act: TouchAct::Move, pointer: p, .. } if *p == pointer => {
                    *earlier = cmd;
                    return;
                }
                InputCmd::Touch { act: TouchAct::Move, .. } => {}
                _ => break,
            }
        }
    }
    pending.push_back(cmd);
}

/// Opens the touch device for the thread, and again whenever the connection breaks.
async fn keep_open(shared: Arc<Shared>, open: TouchOpener) {
    let mut lost = false;
    while !shared.queue().stopped {
        match open().await {
            Ok((device, mut sink)) => {
                let encoder = Encoder::new(device);
                // What was down when the connection broke is still down.
                if lost && sink.write(&encoder.clear()).is_err() {
                    continue;
                }
                shared.queue().device = Device::Open(Raw { encoder, sink });
                shared.wake.notify_one();
                shared.raw_lost.notified().await;
                lost = true;
            }
            Err(Code::ActionUnsupported) => {
                shared.queue().device = Device::Missing;
                shared.wake.notify_one();
                let _ = tokio::time::timeout(ASK_AGAIN, shared.raw_lost.notified()).await;
                continue;
            }
            Err(_) => {}
        }
        let _ = tokio::time::timeout(REOPEN, shared.raw_lost.notified()).await;
    }
    // Nobody has the control any more, but what was down when the connection broke still is.
    for _ in 0..LAST_TRIES {
        if !lost || !matches!(shared.queue().device, Device::Opening(_) | Device::Missing) {
            return;
        }
        if let Ok((device, mut sink)) = open().await
            && sink.write(&Encoder::new(device).clear()).is_ok()
        {
            let _ = tokio::task::spawn_blocking(move || sink.finish()).await;
            return;
        }
        tokio::time::sleep(REOPEN).await;
    }
}

/// The fingers of the person who has the control.
#[derive(Default)]
struct Touches {
    raw: Option<Raw>,
    down: HashSet<u16>,
    /// How far Android has turned the picture against the device, in quarters. Kept while the
    /// picture stays turned, since asking takes a tenth of a second.
    turned: Option<u8>,
}

impl Touches {
    /// `wide` is the shape of the picture now.
    fn touch(
        &mut self,
        shared: &Shared,
        wide: bool,
        (act, pointer, x, y): (TouchAct, u16, f32, f32),
    ) {
        if self.down.is_empty() && act == TouchAct::Down && !self.begin(shared, wide) {
            return;
        }
        let known = match act {
            TouchAct::Down => self.down.insert(pointer),
            TouchAct::Move => self.down.contains(&pointer),
            TouchAct::Up | TouchAct::Cancel => self.down.remove(&pointer),
        };
        let Some(raw) = self.raw.as_mut().filter(|_| known) else { return };
        let down = matches!(act, TouchAct::Down | TouchAct::Move);
        let (x, y) = on_device(self.turned.unwrap_or(0), x, y);
        if !raw.send(&Step::finger(pointer, x, y, down)) {
            self.lose(shared);
        }
    }

    /// Makes ready for a gesture. False when it has nowhere to go.
    fn begin(&mut self, shared: &Shared, wide: bool) -> bool {
        if self.raw.as_mut().is_some_and(|r| !r.sink.is_alive()) {
            self.lose(shared);
        }
        if self.raw.is_none() {
            self.raw = shared.wait_for_device();
            self.turned = None;
        }
        let Some(raw) = self.raw.as_mut() else { return false };
        if raw.encoder.device().is_wide() == wide {
            self.turned = None;
            return true;
        }
        if self.turned.is_none() {
            self.turned = raw.sink.rotation();
        }
        if self.turned.is_none() {
            tracing::warn!("a touch was dropped: Android did not tell how the screen is turned");
        }
        self.turned.is_some()
    }

    fn release(&mut self, shared: &Shared) {
        if !self.down.is_empty() && self.raw.as_mut().is_some_and(|r| !r.release()) {
            self.lose(shared);
        }
        self.down.clear();
    }

    /// The rest of the gesture goes nowhere; `keep_open` lifts its fingers.
    fn lose(&mut self, shared: &Shared) {
        tracing::warn!("the touch connection was lost and will be opened again");
        self.raw = None;
        shared.queue().device = Device::Opening(Instant::now());
        shared.raw_lost.notify_one();
    }
}

/// A place in the picture as a place on the device. Android turns what the device reports by
/// `quarters`, and this undoes it.
pub fn on_device(quarters: u8, x: f32, y: f32) -> (f32, f32) {
    match quarters {
        1 => (1.0 - y, x),
        2 => (1.0 - x, 1.0 - y),
        3 => (y, 1.0 - x),
        _ => (x, y),
    }
}

fn run(shared: &Shared, mut input: Box<dyn Input>) {
    let mut touches = Touches::default();
    loop {
        let cmd = {
            let mut q = shared.queue();
            loop {
                if q.stopped {
                    drop(q);
                    touches.release(shared);
                    input.release_all();
                    if let Some(raw) = touches.raw.or_else(|| shared.queue().take_device()) {
                        raw.sink.finish();
                    }
                    return;
                }
                match q.pending.pop_front() {
                    Some(cmd) => break cmd,
                    None => q = shared.wake.wait(q).unwrap_or_else(PoisonError::into_inner),
                }
            }
        };
        let result = match cmd {
            InputCmd::Touch { act, pointer, x, y } => {
                touches.touch(shared, input.is_wide(), (act, pointer, x, y));
                Ok(())
            }
            InputCmd::Key { down, scancode } => input.key(down, scancode),
            InputCmd::Text(text) => input.text(&text),
            InputCmd::ReleaseAll => {
                touches.release(shared);
                input.release_all();
                Ok(())
            }
        };
        if let Err(e) = result {
            tracing::debug!("input was not delivered: {e:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use TouchAct::*;

    use super::*;
    use crate::ldplayer::script::TouchDevice;

    fn touch(act: TouchAct, pointer: u16, x: f32) -> InputCmd {
        InputCmd::Touch { act, pointer, x, y: 0.0 }
    }

    fn replay(cmds: impl IntoIterator<Item = InputCmd>) -> VecDeque<InputCmd> {
        let mut q = VecDeque::new();
        for c in cmds {
            push_coalesced(&mut q, c);
        }
        q
    }

    #[test]
    fn consecutive_moves_keep_the_newest_position_per_pointer() {
        let got = replay([
            touch(Down, 1, 0.1),
            touch(Move, 1, 0.2),
            touch(Move, 2, 0.5),
            touch(Move, 1, 0.3),
            touch(Move, 2, 0.6),
            touch(Up, 1, 0.3),
        ]);
        let want =
            [touch(Down, 1, 0.1), touch(Move, 1, 0.3), touch(Move, 2, 0.6), touch(Up, 1, 0.3)];
        assert_eq!(got, want);
    }

    #[test]
    fn a_move_never_jumps_over_another_event() {
        let taps =
            [touch(Move, 1, 0.1), touch(Up, 1, 0.1), touch(Down, 1, 0.9), touch(Move, 1, 0.8)];
        assert_eq!(replay(taps).len(), 4);
        let key = InputCmd::Key { down: true, scancode: 1 };
        assert_eq!(replay([touch(Move, 1, 0.1), key, touch(Move, 1, 0.2)]).len(), 3);
    }

    #[derive(Clone, Default)]
    struct Fake {
        device: Arc<Mutex<Vec<u8>>>,
        dead: Arc<AtomicBool>,
        rotation: Option<u8>,
    }

    impl TouchSink for Fake {
        fn write(&mut self, events: &[u8]) -> std::io::Result<()> {
            self.device.lock().unwrap().extend_from_slice(events);
            Ok(())
        }
        fn is_alive(&mut self) -> bool {
            !self.dead.load(Ordering::Relaxed)
        }
        fn finish(self: Box<Self>) -> bool {
            true
        }
        fn rotation(&mut self) -> Option<u8> {
            self.rotation
        }
    }

    impl Fake {
        fn raw(&self) -> Device {
            let path = "/dev/input/event2".into();
            let device =
                TouchDevice { path, max_x: 1279, max_y: 719, max_slot: 15, has_pressure: true };
            Device::Open(Raw { encoder: Encoder::new(device), sink: Box::new(self.clone()) })
        }
        /// (fingers put down, fingers lifted) on the device.
        fn fingers(&self) -> (usize, usize) {
            let sent = self.device.lock().unwrap();
            let ids = sent.chunks(24).filter(|e| e[18] == 0x39 && e[16] == 3);
            let (up, down): (Vec<_>, Vec<_>) = ids.partition(|e| e[20..24] == [0xFF; 4]);
            (down.len(), up.len())
        }
    }

    impl Fake {
        /// Where fingers were put or moved to, as x and y of the device.
        fn places(&self) -> Vec<i32> {
            let sent = self.device.lock().unwrap();
            let axes = sent.chunks(24).filter(|e| e[16] == 3 && matches!(e[18], 0x35 | 0x36));
            axes.map(|e| i32::from_le_bytes([e[20], e[21], e[22], e[23]])).collect()
        }
    }

    fn with_device(device: Device) -> Shared {
        let shared = Shared::default();
        shared.queue().device = device;
        shared
    }

    #[test]
    fn a_tap_waits_for_the_device_and_many_fingers_reach_it() {
        let (shared, fake) = (with_device(Device::Opening(Instant::now())), Fake::default());
        let mut t = Touches::default();
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                shared.queue().device = fake.raw();
                shared.wake.notify_one();
            });
            t.touch(&shared, true, (Down, 0, 0.5, 0.5));
        });
        for (act, pointer) in [(Down, 1), (Move, 0), (Move, 1), (Up, 0), (Cancel, 1)] {
            t.touch(&shared, true, (act, pointer, 0.5, 0.5));
        }
        assert_eq!(fake.fingers(), (2, 2));
    }

    #[test]
    fn without_a_device_a_touch_is_dropped_at_once() {
        let long_ago = Instant::now().checked_sub(PATIENCE).unwrap();
        for device in [Device::Missing, Device::Opening(long_ago)] {
            let (shared, begun) = (with_device(device), Instant::now());
            let mut t = Touches::default();
            t.touch(&shared, true, (Down, 0, 0.5, 0.5));
            assert!(t.down.is_empty());
            assert!(begun.elapsed() < Duration::from_secs(1));
        }
    }

    #[test]
    fn a_turned_picture_is_turned_back_for_the_device() {
        // Near the top left corner of the picture, by how far Android has turned it.
        for (quarters, place) in [(1, [1120, 180]), (3, [160, 540])] {
            let fake = Fake { rotation: Some(quarters), ..Fake::default() };
            let shared = with_device(fake.raw());
            Touches::default().touch(&shared, false, (Down, 0, 0.25, 0.125));
            assert_eq!(fake.places(), place, "{quarters}");
        }
        let fake = Fake::default();
        let shared = with_device(fake.raw());
        Touches::default().touch(&shared, false, (Down, 0, 0.25, 0.125));
        assert_eq!(fake.fingers(), (0, 0), "better no touch than one in the wrong place");
    }

    #[test]
    fn a_dead_connection_is_opened_again_for_the_next_gesture() {
        let (old, new) = (Fake::default(), Fake::default());
        let (shared, mut t) = (with_device(old.raw()), Touches::default());
        t.touch(&shared, true, (Down, 0, 0.5, 0.5));
        old.dead.store(true, Ordering::Relaxed);
        t.touch(&shared, true, (Up, 0, 0.5, 0.5));
        assert!(matches!(shared.queue().device, Device::Opening(_)));
        shared.queue().device = new.raw();
        t.touch(&shared, true, (Down, 0, 0.5, 0.5));
        assert_eq!((old.fingers().0, new.fingers()), (1, (1, 0)));
    }

    #[tokio::test]
    async fn fingers_are_lifted_even_if_the_person_leaves_before_the_connection_is_back() {
        let (old, new) = (Fake::default(), Fake::default());
        let sinks = Mutex::new(vec![new.clone(), old.clone()]);
        let open: TouchOpener = Box::new(move || {
            let fake = sinks.lock().unwrap().pop().unwrap();
            let Device::Open(raw) = fake.raw() else { unreachable!() };
            Box::pin(async move { Ok((raw.encoder.device().clone(), raw.sink)) })
        });
        let shared = Arc::new(with_device(Device::Opening(Instant::now())));
        let kept = tokio::spawn(keep_open(shared.clone(), open));
        while !matches!(shared.queue().device, Device::Open(_)) {
            tokio::task::yield_now().await;
        }
        let mut t = Touches::default();
        t.touch(&shared, true, (Down, 0, 0.5, 0.5));
        old.dead.store(true, Ordering::Relaxed);
        t.touch(&shared, true, (Up, 0, 0.5, 0.5));
        shared.queue().stopped = true;
        shared.raw_lost.notify_one();
        tokio::time::timeout(Duration::from_secs(5), kept).await.unwrap().unwrap();
        assert_eq!((old.fingers(), new.fingers()), ((1, 0), (0, 16)), "every slot is cleared");
    }

    #[test]
    fn releasing_lifts_every_finger() {
        let fake = Fake::default();
        let (shared, mut t) = (with_device(fake.raw()), Touches::default());
        for pointer in 0..3 {
            t.touch(&shared, true, (Down, pointer, 0.5, 0.5));
        }
        t.release(&shared);
        assert_eq!(fake.fingers(), (3, 3));
    }

    #[test]
    fn overflow_releases_everything_instead_of_losing_an_up() {
        let h = InputHandle::default();
        for i in 0..=MAX_PENDING {
            h.send(InputCmd::Key { down: true, scancode: i as u16 });
        }
        let q = h.0.queue();
        assert_eq!(q.pending.len(), 2);
        assert_eq!(q.pending[0], InputCmd::ReleaseAll);
    }

    #[test]
    fn nothing_is_accepted_after_stop() {
        let h = InputHandle::default();
        h.send(InputCmd::ReleaseAll);
        h.stop();
        h.send(InputCmd::ReleaseAll);
        assert!(h.0.queue().pending.is_empty());
    }
}
