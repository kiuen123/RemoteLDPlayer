//! Plays recorded macros, at most one per instance. They do not need an open page or a lease.
//!
//! People may touch the screen meanwhile. Android's touch device keeps one current slot for all who
//! write to it, so two writers would move each other's fingers. The player is then the only one.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
    time::{Duration, Instant},
};

use anyhow::Context;
use ldr_media::TouchAct;

use crate::{
    app::App,
    db::User,
    error::Code,
    input::{InputCmd, InputHandle, on_device},
    ldplayer::{
        InstanceId,
        console::{RotationReader, TouchSink},
        files,
        script::{Encoder, Script, Step},
    },
};

/// How often the player looks for a stop and for touches of people.
const CHECK: Duration = Duration::from_millis(5);
/// The most times a macro may be asked to play in a row; 0 is until somebody stops it.
pub const MAX_TIMES: u32 = 9999;
/// A macro counts as activity of the lease holder.
const KEEP_LEASE: Duration = Duration::from_secs(5);
/// A lap this late (the PC slept) starts anew instead of playing all that was missed at once.
const TOO_LATE: Duration = Duration::from_secs(1);
/// Keeps an empty recording from repeating without a pause.
const MIN_LAP: Duration = Duration::from_millis(100);
/// How long the answer how the screen is turned counts for the next gestures.
const TURN_AGE: Duration = Duration::from_secs(3);
/// How long a gesture waits for that answer. A later one would surprise people.
const PATIENCE: Duration = Duration::from_secs(1);

/// The `arg` of MACRO_ENDED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Finished = 0,
    Stopped = 1,
    Failed = 2,
}

/// What people do on the screen while a macro plays.
enum Live {
    Touch(TouchAct, u16, f32, f32),
    Lift,
}

struct Run {
    stop: Arc<AtomicBool>,
    name: String,
    user_id: i64,
    /// Which time it is playing, from 1.
    lap: Arc<AtomicU32>,
    /// 0 is endless.
    times: u32,
    /// Set once the player has the touch device.
    live: Option<Sender<Live>>,
}

/// What others see of a macro that plays.
#[derive(Debug, PartialEq)]
pub struct Progress {
    pub name: String,
    pub lap: u32,
    pub times: u32,
}

/// The macros that are playing or about to.
#[derive(Default)]
pub struct Macros {
    running: Mutex<HashMap<InstanceId, Run>>,
    ended: Condvar,
}

impl Macros {
    fn running(&self) -> MutexGuard<'_, HashMap<InstanceId, Run>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_running(&self, id: InstanceId) -> bool {
        self.running().contains_key(&id)
    }

    pub fn progress(&self, id: InstanceId) -> Option<Progress> {
        self.running().get(&id).map(|run| Progress {
            name: run.name.clone(),
            lap: run.lap.load(Ordering::Relaxed),
            times: run.times,
        })
    }

    /// Delivers what a person does: touches through the macro that plays, the rest to `input`.
    pub fn deliver(&self, id: InstanceId, cmd: InputCmd, input: &InputHandle) {
        // Held until it is delivered, so that no touch goes the old way after `start` took over.
        let running = self.running();
        match (running.get(&id).and_then(|run| run.live.as_ref()), cmd) {
            (Some(live), InputCmd::Touch { act, pointer, x, y }) => {
                let _ = live.send(Live::Touch(act, pointer, x, y));
            }
            (_, cmd) => input.send(cmd),
        }
    }

    /// Lifts the fingers of a person who no longer has the control.
    pub fn lift(&self, id: InstanceId) {
        if let Some(live) = self.running().get(&id).and_then(|run| run.live.as_ref()) {
            let _ = live.send(Live::Lift);
        }
    }

    /// Who started the macro on `id`.
    pub fn user(&self, id: InstanceId) -> Option<i64> {
        self.running().get(&id).map(|run| run.user_id)
    }

    /// Stops the macros that `matches` picks by instance and user.
    pub fn stop(&self, matches: impl Fn(InstanceId, i64) -> bool) {
        for (id, run) in self.running().iter() {
            if matches(*id, run.user_id) {
                run.stop.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Waits until every stopped macro has let go of the screen.
    pub fn wait_ended(&self, at_most: Duration) {
        let running = self.running();
        let _ = self.ended.wait_timeout_while(running, at_most, |r| !r.is_empty());
    }

    fn remove(&self, id: InstanceId) {
        self.running().remove(&id);
        self.ended.notify_all();
    }
}

/// Keeps the instance marked as playing, however the macro or its start ends.
struct Playing {
    app: Arc<App>,
    id: InstanceId,
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.app.macros.remove(self.id);
    }
}

/// Starts macro `name` for `user`, whom the caller has authorised. It plays `times` times, or
/// until it is stopped when that is 0.
pub async fn start(
    app: &Arc<App>,
    user: &User,
    id: InstanceId,
    name: &str,
    times: u32,
) -> Result<(), Code> {
    if times > MAX_TIMES {
        return Err(Code::BadRequest);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let lap = Arc::new(AtomicU32::new(1));
    let playing = {
        let mut running = app.macros.running();
        if running.contains_key(&id) {
            return Err(Code::MacroRunning);
        }
        let run = Run {
            stop: stop.clone(),
            name: name.to_owned(),
            user_id: user.id,
            lap: lap.clone(),
            times,
            live: None,
        };
        running.insert(id, run);
        Playing { app: app.clone(), id }
    };
    let (script, encoder, sink) = open(app, id, name).await?;
    let (send, live) = channel();
    let holder = app.leases.holder(id);
    if let Some(run) = app.macros.running().get_mut(&id) {
        run.live = Some(send);
        // Touches come to the player from here on, so nothing may stay down the other way.
        if let Some(lease) = holder {
            lease.input.send(InputCmd::ReleaseAll);
        }
    }
    let runtime = tokio::runtime::Handle::current();
    let player = move || {
        let app = playing.app.clone();
        let keep = || app.leases.touch(id, Instant::now());
        let run = Player::new(encoder, sink, &stop, live);
        let (end, release) = run.play(&script, times, &lap, keep);
        if end == End::Failed {
            // Fingers may still be down in Android, which only a new connection can change.
            let freed = runtime
                .block_on(app.ld.open_touch(id))
                .is_ok_and(|(_, mut sink)| sink.write(&release).is_ok() && sink.finish());
            tracing::warn!("{id}: the macro lost its connection; fingers released: {freed}");
        }
        drop(playing);
        app.notify_viewers(id, Code::MacroEnded, end as u32);
    };
    app.audit(Some(&user.username), "macro.run", Some(format!("{id} {name} x{times}")), true);
    app.notify_viewers(id, Code::MacroRunning, 0);
    std::thread::Builder::new().name("macro".into()).spawn(player).map_err(anyhow::Error::from)?;
    Ok(())
}

async fn open(
    app: &App,
    id: InstanceId,
    name: &str,
) -> Result<(Script, Encoder, Box<dyn TouchSink>), Code> {
    let (root, name) = (app.ld.root(id)?.to_owned(), name.to_owned());
    let script = tokio::task::spawn_blocking(move || {
        let file = files::read_macro(&root, &name).ok_or(Code::NotFound)?;
        Script::parse(&file).map_err(|e| {
            tracing::warn!("macro: {e:#}");
            Code::ActionUnsupported
        })
    });
    let script = script.await.context("macro file task")??;
    let (device, sink) = app.ld.open_touch(id).await?;
    if !script.fits(&device) {
        return Err(Code::ActionUnsupported);
    }
    Ok((script, Encoder::new(device), sink))
}

struct Player<'a> {
    encoder: Encoder,
    sink: Box<dyn TouchSink>,
    stop: &'a AtomicBool,
    live: Receiver<Live>,
    /// Pointers of people that are down. A gesture that began before the macro is not among them.
    touching: HashSet<u16>,
    turn: Turn,
    /// What people did since a gesture began, until it is known how the screen is turned.
    held: Vec<Live>,
}

/// How Android has turned the screen. Asking takes a tenth of a second, for which a macro cannot
/// wait, so another thread does it.
struct Turn {
    ask: Sender<()>,
    answers: Receiver<Option<u8>>,
    quarters: u8,
    known_at: Option<Instant>,
    asked_at: Instant,
}

impl Turn {
    fn new(read: RotationReader) -> Self {
        let (ask, asked) = channel();
        let (answer, answers) = channel();
        let work = move || {
            while asked.recv().is_ok() && answer.send(read()).is_ok() {}
        };
        // Without the thread `ask` fails, and touches go on as if the screen were not turned.
        let _ = std::thread::Builder::new().name("macro-turn".into()).spawn(work);
        Self { ask, answers, quarters: 0, known_at: None, asked_at: Instant::now() }
    }

    /// True when a gesture has to wait for the answer.
    fn begin(&mut self) -> bool {
        if self.known_at.is_some_and(|at| at.elapsed() < TURN_AGE) {
            return false;
        }
        // An answer that came too late for an earlier gesture.
        while self.answers.try_recv().is_ok() {}
        self.asked_at = Instant::now();
        self.ask.send(()).is_ok()
    }

    /// Whether the gesture can go on. None while there is no answer yet.
    fn poll(&mut self) -> Option<bool> {
        match self.answers.try_recv() {
            Ok(Some(quarters)) => {
                (self.quarters, self.known_at) = (quarters, Some(Instant::now()));
                return Some(true);
            }
            Err(TryRecvError::Empty) if self.asked_at.elapsed() < PATIENCE => return None,
            _ => {}
        }
        tracing::warn!("a touch was dropped: Android did not tell how the screen is turned");
        Some(false)
    }
}

impl<'a> Player<'a> {
    fn new(
        encoder: Encoder,
        sink: Box<dyn TouchSink>,
        stop: &'a AtomicBool,
        live: Receiver<Live>,
    ) -> Self {
        let turn = Turn::new(sink.rotation_reader());
        Self { encoder, sink, stop, live, touching: HashSet::new(), turn, held: Vec::new() }
    }
    /// Blocks until the macro is over, and always lets go of every finger and key. Also returns the
    /// events that do so, in case they did not arrive.
    fn play(
        mut self,
        script: &Script,
        times: u32,
        lap: &AtomicU32,
        keep_lease: impl Fn(),
    ) -> (End, Vec<u8>) {
        let played = self.laps(script, times, lap, keep_lease);
        let release = self.encoder.release();
        let released = self.sink.write(&release).is_ok();
        let end = played.err().unwrap_or(End::Finished);
        (if released && self.sink.finish() { end } else { End::Failed }, release)
    }

    fn laps(
        &mut self,
        script: &Script,
        times: u32,
        lap: &AtomicU32,
        keep_lease: impl Fn(),
    ) -> Result<(), End> {
        let length = script.length.max(MIN_LAP);
        let mut begin = Instant::now();
        let mut kept = begin;
        let mut n = 1;
        loop {
            lap.store(n, Ordering::Relaxed);
            for (at, step) in &script.steps {
                self.wait(begin + *at, &mut kept, &keep_lease)?;
                let events = self.encoder.encode(step);
                self.write(&events)?;
            }
            if n == times {
                return Ok(());
            }
            n = n.saturating_add(1);
            // Not counted from now, so that small delays do not add up over many laps.
            begin += length;
            self.wait(begin, &mut kept, &keep_lease)?;
            if begin.elapsed() > TOO_LATE {
                begin = Instant::now();
            }
            let events = self.encoder.release_macro();
            self.write(&events)?;
        }
    }

    fn write(&mut self, events: &[u8]) -> Result<(), End> {
        self.sink.write(events).map_err(|_| End::Failed)
    }

    /// Until `at`, passing on what people do.
    fn wait(&mut self, at: Instant, kept: &mut Instant, keep: &impl Fn()) -> Result<(), End> {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err(End::Stopped);
            }
            if !self.sink.is_alive() {
                return Err(End::Failed);
            }
            if !self.held.is_empty()
                && let Some(known) = self.turn.poll()
            {
                let held = std::mem::take(&mut self.held);
                for live in held.into_iter().filter(|_| known) {
                    self.join_in(live)?;
                }
            }
            while let Ok(live) = self.live.try_recv() {
                let begins = matches!(live, Live::Touch(TouchAct::Down, ..));
                let first = begins && self.touching.is_empty();
                if !self.held.is_empty() || (first && self.turn.begin()) {
                    self.held.push(live);
                } else {
                    self.join_in(live)?;
                }
            }
            if kept.elapsed() >= KEEP_LEASE {
                *kept = Instant::now();
                keep();
            }
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            // std's sleep is precise to a millisecond on Windows; waiting on the channel is not.
            std::thread::sleep(left.min(CHECK));
        }
    }

    fn join_in(&mut self, live: Live) -> Result<(), End> {
        let step = match live {
            Live::Touch(act, pointer, x, y) => {
                let known = match act {
                    TouchAct::Down => {
                        self.touching.insert(pointer);
                        true
                    }
                    TouchAct::Move => self.touching.contains(&pointer),
                    TouchAct::Up | TouchAct::Cancel => self.touching.remove(&pointer),
                };
                if !known {
                    return Ok(());
                }
                let (x, y) = on_device(self.turn.quarters, x, y);
                Step::live(pointer, x, y, matches!(act, TouchAct::Down | TouchAct::Move))
            }
            Live::Lift => {
                for pointer in std::mem::take(&mut self.touching) {
                    let events = self.encoder.encode(&Step::live(pointer, 0.0, 0.0, false));
                    self.write(&events)?;
                }
                return Ok(());
            }
        };
        let events = self.encoder.encode(&step);
        self.write(&events)
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::ldplayer::script::TouchDevice;

    /// What was written, whether the connection is dead, and how the screen is turned.
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<Sent>>>, Arc<AtomicBool>, Option<u8>);
    type Sent = (Instant, Vec<u8>);

    impl TouchSink for Log {
        fn write(&mut self, events: &[u8]) -> io::Result<()> {
            if self.1.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.0.lock().unwrap().push((Instant::now(), events.to_vec()));
            Ok(())
        }
        fn is_alive(&mut self) -> bool {
            !self.1.load(Ordering::Relaxed)
        }
        fn finish(self: Box<Self>) -> bool {
            true
        }
        fn rotation_reader(&self) -> RotationReader {
            let quarters = self.2;
            Box::new(move || {
                std::thread::sleep(Duration::from_millis(20));
                quarters
            })
        }
    }

    fn script() -> Script {
        let op = |t: u64, state: u8| {
            format!(
                r#"{{"timing":{t},"operationId":"PutMultiTouch","points":[{{"id":0,"x":9600,"y":5400,"state":{state}}}]}}"#
            )
        };
        let json = format!(
            r#"{{"operations":[{},{},{}],"recordInfo":{{"resolutionWidth":1280,"resolutionHeight":720,"circleDuration":300}}}}"#,
            op(10, 1),
            op(110, 1),
            op(210, 0)
        );
        Script::parse(json.as_bytes()).unwrap()
    }

    fn encoder() -> Encoder {
        let path = "/dev/input/event2".into();
        Encoder::new(TouchDevice {
            path,
            max_x: 1279,
            max_y: 719,
            max_slot: 15,
            has_pressure: true,
        })
    }

    fn play(log: Log, times: u32, stop: &AtomicBool, live: Receiver<Live>) -> End {
        let sink = Box::new(log);
        let player = Player::new(encoder(), sink, stop, live);
        player.play(&script(), times, &AtomicU32::new(0), || ()).0
    }

    /// (slot, tracking id) of every finger that went down or up.
    fn fingers(log: &Log) -> Vec<(i32, i32)> {
        let (mut slot, mut out) = (0, Vec::new());
        for (_, bytes) in log.0.lock().unwrap().iter() {
            for e in bytes.chunks(24) {
                let value = i32::from_le_bytes([e[20], e[21], e[22], e[23]]);
                match (e[16], e[18]) {
                    (3, 0x2f) => slot = value,
                    (3, 0x39) => out.push((slot, value.min(0))),
                    _ => {}
                }
            }
        }
        out
    }

    fn released() -> Vec<u8> {
        encoder().release()
    }

    #[test]
    fn keeps_the_recorded_times() {
        let log = Log::default();
        let begin = Instant::now();
        let end = play(log.clone(), 1, &AtomicBool::new(false), channel().1);
        assert_eq!(end, End::Finished);
        let sent = log.0.lock().unwrap();
        for ((at, _), want) in sent.iter().zip([10, 110, 210]) {
            let late = (*at - begin).as_millis() as i64 - want;
            assert!((0..40).contains(&late), "{late} ms late");
        }
        assert_eq!(sent.last().unwrap().1, released());
    }

    #[test]
    fn stopping_lets_go_at_once() {
        let (log, stop) = (Log::default(), Arc::new(AtomicBool::new(false)));
        let flag = stop.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            flag.store(true, Ordering::Relaxed);
        });
        let begin = Instant::now();
        assert_eq!(play(log.clone(), 1, &stop, channel().1), End::Stopped);
        assert!(begin.elapsed() < Duration::from_millis(105));
        stopper.join().unwrap();
        let sent = log.0.lock().unwrap();
        assert_eq!(sent.len(), 2, "one touch, then the release");
        assert!(sent[1].1.len() > released().len(), "the finger was still down");
    }

    #[test]
    fn a_lost_connection_is_reported() {
        let log = Log::default();
        log.1.store(true, Ordering::Relaxed);
        let end = play(log, 1, &AtomicBool::new(false), channel().1);
        assert_eq!(end, End::Failed);
    }

    #[test]
    fn repeats_after_the_whole_length_of_the_recording() {
        let log = Log::default();
        let begin = Instant::now();
        assert_eq!(play(log.clone(), 3, &AtomicBool::new(false), channel().1), End::Finished);
        let sent = log.0.lock().unwrap();
        let downs: Vec<_> = sent.iter().filter(|(_, b)| b.len() > 6 * 24).collect();
        assert_eq!(downs.len(), 3);
        for ((at, _), want) in downs.iter().zip([10, 310, 610]) {
            let late = (*at - begin).as_millis() as i64 - want;
            assert!((0..40).contains(&late), "{late} ms late");
        }
    }

    #[test]
    fn zero_times_repeats_until_it_is_stopped() {
        let (log, stop, lap) = (Log::default(), AtomicBool::new(false), AtomicU32::new(0));
        let end = std::thread::scope(|scope| {
            let sink = Box::new(log.clone());
            let live = channel().1;
            let player = Player::new(encoder(), sink, &stop, live);
            let player = scope.spawn(|| player.play(&script(), 0, &lap, || ()).0);
            std::thread::sleep(Duration::from_millis(1000));
            stop.store(true, Ordering::Relaxed);
            player.join().unwrap()
        });
        assert_eq!((end, lap.load(Ordering::Relaxed)), (End::Stopped, 4));
        assert_eq!(fingers(&log).last(), Some(&(0, -1)), "nothing stays down");
    }

    #[test]
    fn a_person_touches_the_right_place_of_a_turned_picture() {
        let (log, stop) = (Log(Arc::default(), Arc::default(), Some(1)), AtomicBool::new(false));
        let (send, live) = channel();
        for act in [TouchAct::Down, TouchAct::Up] {
            send.send(Live::Touch(act, 0, 0.25, 0.125)).unwrap();
        }
        assert_eq!(play(log.clone(), 1, &stop, live), End::Finished);
        let sent = log.0.lock().unwrap();
        let axes = sent.iter().flat_map(|(_, b)| b.chunks(24)).filter(|e| e[16] == 3);
        let places: Vec<i32> = axes
            .filter(|e| matches!(e[18], 0x35 | 0x36))
            .map(|e| i32::from_le_bytes([e[20], e[21], e[22], e[23]]))
            .collect();
        // The macro at 10 ms, then the person once the answer has come, then the macro again.
        assert_eq!(places, [640, 360, 1120, 180, 640, 360]);
    }

    #[test]
    fn a_touch_is_dropped_when_nobody_knows_its_place() {
        let (log, stop) = (Log::default(), AtomicBool::new(false));
        let (send, live) = channel();
        send.send(Live::Touch(TouchAct::Down, 0, 0.2, 0.2)).unwrap();
        assert_eq!(play(log.clone(), 1, &stop, live), End::Finished);
        assert_eq!(fingers(&log), [(0, 0), (0, -1)], "only the macro's finger");
    }

    #[test]
    fn a_person_touches_with_other_fingers_than_the_macro() {
        let stop = AtomicBool::new(false);
        let log = Log(Arc::default(), Arc::default(), Some(0));
        let (send, live) = channel();
        let end = std::thread::scope(|scope| {
            let player = scope.spawn(|| play(log.clone(), 2, &stop, live));
            let pause = |ms| std::thread::sleep(Duration::from_millis(ms));
            let touch = |act, pointer| send.send(Live::Touch(act, pointer, 0.2, 0.2)).unwrap();
            touch(TouchAct::Move, 7); // began before the macro
            pause(60);
            touch(TouchAct::Down, 0);
            pause(20);
            touch(TouchAct::Up, 0);
            pause(20);
            touch(TouchAct::Down, 1); // stays down over the end of the lap
            pause(260);
            send.send(Live::Lift).unwrap();
            player.join().unwrap()
        });
        assert_eq!(end, End::Finished);
        // Macro in slot 0, the person in slot 1; the second lap starts while they still touch.
        let want = [(0, 0), (1, 0), (1, -1), (1, 0), (0, -1), (0, 0), (1, -1), (0, -1)];
        assert_eq!(fingers(&log), want);
    }
}
