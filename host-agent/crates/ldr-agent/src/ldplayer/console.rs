use std::{
    collections::HashMap,
    io::{self, ErrorKind, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use futures_util::future::BoxFuture;
use ldr_media::{Preset, Target};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tokio::process::Command;

use super::{
    Row, parse_list2,
    screen::Screen,
    script::{EVENT_SIZE, TouchDevice, rotation},
};
use crate::{
    error::Code,
    media::{EventSink, Video},
};

const TIMEOUT: Duration = Duration::from_secs(15);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Runs `ldconsole.exe` of the LDPlayer installed in `root`. Arguments are passed as an array.
pub trait Console: Send + Sync {
    /// All instances. Must be safe to call while instances start; see [`SETTLED`].
    fn list<'a>(&'a self, root: &'a Path) -> BoxFuture<'a, Result<Vec<Row>, Code>>;
    /// Opens Android's touch device of a running instance for raw events.
    fn open_touch<'a>(&'a self, root: &'a Path, index: u16) -> BoxFuture<'a, Result<Touch, Code>>;
    /// `dumpsys notification` of a running instance. `window` tells one start from the next.
    fn dump_notifications<'a>(
        &'a self,
        root: &'a Path,
        index: u16,
        window: isize,
    ) -> BoxFuture<'a, Result<String, Code>>;
    /// Streams the picture straight from Android. When it returns an error, nothing was and will
    /// be sent to `events`.
    fn open_screen<'a>(
        &'a self,
        _root: &'a Path,
        _index: u16,
        _window: isize,
        _preset: Preset,
        _events: Arc<EventSink>,
    ) -> BoxFuture<'a, Result<Box<dyn Video>, Code>> {
        Box::pin(async { Err(Code::ActionUnsupported) })
    }
    /// Whether the config of an instance can be read: not while LDPlayer may be rewriting it.
    fn config_is_quiet<'a>(&'a self, _root: &'a Path, _index: u16) -> BoxFuture<'a, bool> {
        Box::pin(async { true })
    }
    /// Any other command.
    fn run<'a>(&'a self, root: &'a Path, args: &'a [&'a str]) -> BoxFuture<'a, Result<(), Code>>;
}

/// Takes whole input events; see [`super::script`].
pub trait TouchSink: Send {
    fn write(&mut self, events: &[u8]) -> io::Result<()>;
    /// Cheap enough to ask many times a second.
    fn is_alive(&mut self) -> bool;
    /// Closes it and tells whether everything arrived.
    fn finish(self: Box<Self>) -> bool;
    /// How far Android has turned the screen against the device, in quarters. Takes a moment.
    fn rotation(&mut self) -> Option<u8> {
        self.rotation_reader()()
    }
    /// Asks the same from another thread.
    fn rotation_reader(&self) -> RotationReader {
        Box::new(|| None)
    }
}

pub type RotationReader = Box<dyn Fn() -> Option<u8> + Send>;

pub type Touch = (TouchDevice, Box<dyn TouchSink>);

/// `dd` inside Android, fed through the adb server. Used instead of window messages because those
/// know only one finger. It copies one event at a time, so an event is never cut in two.
///
/// This talks to the server itself: `adb.exe` on Windows reads its input as text, and takes a
/// 0x1A in a coordinate for the end.
struct AdbTouch(TcpStream, String);

const ADB_SERVER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 5037);

/// Starts a command inside Android. The stream is its input and output.
fn adb_exec(serial: &str, command: &str) -> io::Result<TcpStream> {
    adb_service(serial, &format!("exec:{command}"))
}

/// Connects to a service of an instance, by the names that adb gives them.
pub fn adb_service(serial: &str, service: &str) -> io::Result<TcpStream> {
    let mut server = TcpStream::connect_timeout(&ADB_SERVER, Duration::from_secs(2))?;
    server.set_nodelay(true)?;
    server.set_read_timeout(Some(Duration::from_secs(5)))?;
    server.set_write_timeout(Some(Duration::from_secs(1)))?;
    for request in [format!("host:transport:{serial}"), service.to_owned()] {
        server.write_all(format!("{:04x}{request}", request.len()).as_bytes())?;
        let mut answer = [0; 4];
        server.read_exact(&mut answer)?;
        if answer != *b"OKAY" {
            return Err(io::Error::other("the adb server refused"));
        }
    }
    Ok(server)
}

impl TouchSink for AdbTouch {
    fn write(&mut self, events: &[u8]) -> io::Result<()> {
        self.0.write_all(events)
    }

    fn is_alive(&mut self) -> bool {
        // `dd` prints nothing and ends only when it fails, so silence is success.
        let _ = self.0.set_nonblocking(true);
        let silent = self.0.peek(&mut [0]).is_err_and(|e| e.kind() == ErrorKind::WouldBlock);
        silent && self.0.set_nonblocking(false).is_ok()
    }

    fn finish(mut self: Box<Self>) -> bool {
        std::thread::sleep(Duration::from_millis(50));
        let alive = self.is_alive();
        let _ = self.0.shutdown(Shutdown::Write);
        // Closing at once could throw away what is still on its way.
        let _ = self.0.set_read_timeout(Some(Duration::from_secs(1)));
        let _ = self.0.read(&mut [0]);
        alive
    }

    fn rotation_reader(&self) -> RotationReader {
        let serial = self.1.clone();
        Box::new(move || {
            let mut dump = Vec::new();
            adb_exec(&serial, "dumpsys input").ok()?.read_to_end(&mut dump).ok()?;
            rotation(&String::from_utf8_lossy(&dump))
        })
    }
}

fn valid_serial(serial: &str) -> bool {
    let port = serial.strip_prefix("emulator-").or_else(|| serial.strip_prefix("127.0.0.1:"));
    port.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The adb name of an instance.
async fn adb_serial(root: &Path, index: u16) -> Result<String, Code> {
    // A server started by a later call would inherit that call's pipe and keep it open.
    run_program(&root.join("adb.exe"), root, &["start-server"], false).await?;
    // LDPlayer says which device this is, so a phone on USB can never be meant.
    let index = index.to_string();
    let ask = ["adb", "--index", &index, "--command", "get-serialno"];
    let serial = run_program(&root.join("ldconsole.exe"), root, &ask, true).await?;
    let serial = String::from_utf8_lossy(&serial).trim().to_owned();
    if !valid_serial(&serial) {
        tracing::warn!("no adb device for index {index}; is ADB enabled in that instance?");
        return Err(Code::ActionUnsupported);
    }
    Ok(serial)
}

async fn open_touch(root: &Path, index: u16) -> Result<Touch, Code> {
    let serial = adb_serial(root, index).await?;
    let adb = root.join("adb.exe");
    let info = "getprop ro.product.cpu.abilist64; getevent -lp 2>/dev/null";
    let info = run_program(&adb, root, &["-s", &serial, "shell", info], true).await?;
    let info = String::from_utf8_lossy(&info).replace('\r', "");
    // 32-bit Android has shorter events.
    let is_64_bit = info.lines().next().is_some_and(|l| !l.trim().is_empty());
    let device = TouchDevice::find(&info).filter(|_| is_64_bit).ok_or(Code::ActionUnsupported)?;
    let copy = format!("exec dd bs={EVENT_SIZE} of={} 2>/dev/null", device.path);
    let touch = tokio::task::spawn_blocking(move || {
        adb_exec(&serial, &copy).map(|stream| AdbTouch(stream, serial))
    })
    .await;
    let touch = touch.map_err(|_| Code::Internal)?.map_err(|e| {
        tracing::warn!("touch device of index {index}: {e}");
        Code::LdconsoleFailed
    })?;
    Ok((device, Box::new(touch)))
}

/// `list2` reads every instance's config. LDPlayer rewrites the config of an instance about 27
/// seconds after its launch, and when `list2` runs around then, LDPlayer fails to read the file
/// and saves it almost empty: name, device identity and settings are lost. Measured on LDPlayer
/// 9.5.48. So `list2` waits until every player is at least this old, slow boots included.
const SETTLED: Duration = Duration::from_secs(180);
/// Without `list2`, Android counts as started when its player is this old.
const BOOTED: Duration = Duration::from_secs(60);
/// `ldconsole adb` waits this long after a launch, until LDPlayer has rewritten the config. It has
/// not been seen to do harm like `list2`, but nobody has measured it either.
const REWRITTEN: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct LdConsole {
    /// The last real answer of `list2` by install folder, and the players that ran then.
    known: Mutex<HashMap<PathBuf, Known>>,
    serials: Mutex<HashMap<(PathBuf, u16), Serial>>,
    unreadable: Unreadable,
    /// Where the rows are kept for the next start.
    store: Option<PathBuf>,
}

/// Since when players run that do not tell which instance they are, by process id.
type Unreadable = Arc<Mutex<HashMap<u32, Instant>>>;

/// What [`adb_serial`] said about one start of an instance.
#[derive(Clone)]
struct Serial {
    window: isize,
    name: Result<String, Code>,
    asked: Instant,
}

/// An instance without ADB is asked again after this long.
const ASK_AGAIN: Duration = Duration::from_secs(600);
/// About forty times the usual size.
const MAX_DUMP: u64 = 4 << 20;

#[derive(Clone)]
struct Known {
    rows: Vec<Row>,
    /// Process ids of the players at that time. None for rows from before this program started.
    players: Option<Vec<u32>>,
}

/// A running `dnplayer.exe`.
#[derive(Clone, Debug, PartialEq)]
struct Player {
    pid: u32,
    /// Install folder and index. None when it was started without an index or cannot be read.
    instance: Option<(PathBuf, u16)>,
    /// Without an instance, for how long the agent has seen it: never more than its real age.
    age: Duration,
    target: Option<Target>,
}

/// `index=3|monitor=65537`
fn player_index(argument: &str) -> Option<u16> {
    argument.split('|').find_map(|part| part.strip_prefix("index=")?.parse().ok())
}

/// Every running player, from the process list and the open windows. One that cannot be read is
/// among them, because it could be one that is starting.
fn players(unreadable: &Unreadable) -> Option<Vec<Player>> {
    let mut system = System::new().ok()?;
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let pids: Vec<_> = system
        .processes()
        .iter()
        .filter(|(_, p)| p.name().eq_ignore_ascii_case("dnplayer.exe"))
        .map(|(pid, _)| *pid)
        .collect();
    let details =
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always).with_exe(UpdateKind::Always);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, details);
    let windows: HashMap<u32, Target> = ldr_media::player_windows().into_iter().collect();
    let mut unreadable = unreadable.lock().unwrap_or_else(PoisonError::into_inner);
    unreadable.retain(|known, _| pids.iter().any(|pid| pid.as_u32() == *known));
    let player = |pid: &sysinfo::Pid| {
        let read = system.process(*pid).and_then(|p| {
            let index = p.cmd().iter().find_map(|a| player_index(a.to_str()?))?;
            let folder = p.exe()?.parent()?.to_owned();
            Some(((folder, index), Duration::from_secs(p.run_time())))
        });
        let pid = pid.as_u32();
        let (instance, age) = match read {
            Some((instance, age)) => {
                unreadable.remove(&pid);
                (Some(instance), age)
            }
            None => {
                let since = unreadable.entry(pid).or_insert_with(|| {
                    tracing::warn!("dnplayer.exe {pid} does not tell which instance it is");
                    Instant::now()
                });
                (None, since.elapsed())
            }
        };
        Player { pid, instance, age, target: windows.get(&pid).copied() }
    };
    Some(pids.iter().map(player).collect())
}

impl Player {
    /// None when it does not tell.
    fn is_instance(&self, root: &Path, index: u16) -> Option<bool> {
        let (folder, own) = self.instance.as_ref()?;
        Some(*own == index && folder.as_os_str().eq_ignore_ascii_case(root.as_os_str()))
    }

    /// One that does not tell is known by the window that `list2` gave the instance.
    fn plays(&self, row: &Row, root: &Path) -> bool {
        let by_window = || self.target.is_some_and(|t| t.top_hwnd == row.top_hwnd);
        self.is_instance(root, row.index).unwrap_or_else(by_window)
    }
}

/// False while the instance, or one that does not tell which it is, may still rewrite its config.
fn is_quiet(players: &[Player], root: &Path, index: u16) -> bool {
    players.iter().all(|p| p.age >= SETTLED || p.is_instance(root, index) == Some(false))
}

/// The rows of an earlier `list2`, with windows and state as they are now.
fn update(rows: &[Row], players: &[Player], root: &Path) -> Vec<Row> {
    let now = |row: &Row| {
        let player = players.iter().find(|p| p.plays(row, root));
        let target = player.and_then(|p| p.target);
        Row {
            top_hwnd: target.map_or(0, |t| t.top_hwnd),
            render_hwnd: target.map_or(0, |t| t.render_hwnd),
            android_started: target.is_some() && player.is_some_and(|p| p.age >= BOOTED),
            ..row.clone()
        }
    };
    rows.iter().map(now).collect()
}

impl LdConsole {
    /// Reads and keeps the list in `store`. Without it nothing is known after a start until every
    /// player has settled, which takes minutes while instances are being launched.
    pub fn with_store(store: PathBuf) -> Self {
        let rows: HashMap<PathBuf, Vec<Row>> = std::fs::read(&store)
            .ok()
            .and_then(|f| serde_json::from_slice(&f).ok())
            .unwrap_or_default();
        let known = rows.into_iter().map(|(root, rows)| (root, Known { rows, players: None }));
        Self { known: Mutex::new(known.collect()), store: Some(store), ..Self::default() }
    }

    fn remember(&self, root: &Path, rows: &[Row], players: Vec<u32>) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let new = Known { rows: rows.to_vec(), players: Some(players) };
        let old = known.insert(root.to_owned(), new);
        let Some(store) = self.store.as_ref().filter(|_| old.is_none_or(|o| o.rows != rows)) else {
            return;
        };
        let all: HashMap<&PathBuf, &Vec<Row>> = known.iter().map(|(r, k)| (r, &k.rows)).collect();
        let written = serde_json::to_vec(&all).map_err(io::Error::from).and_then(|json| {
            let part = store.with_extension("part");
            std::fs::write(&part, json)?;
            std::fs::rename(part, store)
        });
        if let Err(e) = written {
            tracing::warn!("the list of instances was not stored: {e}");
        }
    }

    /// For what somebody waits for: an error while the instance has only just been launched.
    async fn check_rewritten(&self, root: &Path, index: u16) -> Result<(), Code> {
        let players = self.players().await?;
        let new = |p: &Player| p.age < REWRITTEN && p.is_instance(root, index) == Some(true);
        if players.iter().any(new) { Err(Code::LdconsoleFailed) } else { Ok(()) }
    }

    async fn players(&self) -> Result<Vec<Player>, Code> {
        let unreadable = self.unreadable.clone();
        let players = tokio::task::spawn_blocking(move || players(&unreadable));
        players.await.map_err(|_| Code::Internal)?.ok_or(Code::LdconsoleFailed)
    }

    /// The instances of one install, asking `list2` only when that is safe and something changed.
    async fn list(&self, root: &Path) -> Result<Vec<Row>, Code> {
        let players = self.players().await?;
        let mut pids: Vec<u32> = players.iter().map(|p| p.pid).collect();
        pids.sort_unstable();
        let known = self.known.lock().unwrap_or_else(PoisonError::into_inner).get(root).cloned();
        let settled = players.iter().all(|p| p.age >= SETTLED);
        match known {
            Some(k) if !settled || k.players.as_ref() == Some(&pids) => {
                Ok(update(&k.rows, &players, root))
            }
            None if !settled => {
                tracing::info!("waiting for LDPlayer to finish starting before reading the list");
                Err(Code::LdconsoleFailed)
            }
            _ => {
                let rows = parse_list2(&String::from_utf8_lossy(&call(root, &["list2"]).await?));
                self.remember(root, &rows, pids);
                Ok(rows)
            }
        }
    }
}

impl LdConsole {
    /// Somebody waits for this, so a name that is known is used, and asked for again if it fails.
    async fn open_screen(
        &self,
        root: &Path,
        index: u16,
        window: isize,
        preset: Preset,
        events: Arc<EventSink>,
    ) -> Result<Box<dyn Video>, Code> {
        let serials = || self.serials.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (root.to_owned(), index);
        loop {
            let known = serials().get(&key).filter(|s| s.window == window).cloned();
            let known = known.and_then(|s| s.name.ok());
            let fresh = known.is_none();
            let serial = match known {
                Some(serial) => serial,
                None => {
                    self.check_rewritten(root, index).await?;
                    let name = adb_serial(root, index).await;
                    let serial = Serial { window, name: name.clone(), asked: Instant::now() };
                    serials().insert(key.clone(), serial);
                    name?
                }
            };
            let (events, begun) = (events.clone(), Instant::now());
            let start = move || Screen::start(serial, preset, events);
            match tokio::task::spawn_blocking(start).await.map_err(|_| Code::Internal)? {
                Ok(screen) => return Ok(Box::new(screen)),
                Err(e) => {
                    tracing::warn!("picture of index {index} from Android: {e:#}");
                    serials().remove(&key);
                    // A name that is no longer true fails at once; a busy instance does not.
                    if fresh || begun.elapsed() > Duration::from_secs(3) {
                        return Err(Code::CaptureFailed);
                    }
                }
            }
        }
    }

    /// [`adb_serial`], remembered because it is asked for again and again.
    async fn serial(&self, root: &Path, index: u16, window: isize) -> Result<String, Code> {
        let serials = || self.serials.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (root.to_owned(), index);
        let known = serials().get(&key).cloned();
        if let Some(s) = known
            && s.window == window
            && (s.name.is_ok() || s.asked.elapsed() < ASK_AGAIN)
        {
            return s.name;
        }
        // Nobody waits for this, so it keeps clear of configs that are being rewritten.
        if !self.players().await?.iter().all(|p| p.age >= SETTLED) {
            return Err(Code::LdconsoleFailed);
        }
        let name = adb_serial(root, index).await;
        serials().insert(key, Serial { window, name: name.clone(), asked: Instant::now() });
        name
    }

    async fn dump_notifications(
        &self,
        root: &Path,
        index: u16,
        window: isize,
    ) -> Result<String, Code> {
        let serial = self.serial(root, index, window).await?;
        let dump = tokio::task::spawn_blocking(move || {
            let mut dump = Vec::new();
            let stream = adb_exec(&serial, "dumpsys notification --noredact")?;
            stream.take(MAX_DUMP).read_to_end(&mut dump)?;
            io::Result::Ok(String::from_utf8_lossy(&dump).into_owned())
        });
        dump.await.map_err(|_| Code::Internal)?.map_err(|e| {
            tracing::warn!("notifications of index {index}: {e}");
            // Perhaps the adb server is gone; the next question starts it.
            let mut serials = self.serials.lock().unwrap_or_else(PoisonError::into_inner);
            serials.remove(&(root.to_owned(), index));
            Code::LdconsoleFailed
        })
    }
}

impl Console for LdConsole {
    fn list<'a>(&'a self, root: &'a Path) -> BoxFuture<'a, Result<Vec<Row>, Code>> {
        Box::pin(self.list(root))
    }

    fn open_touch<'a>(&'a self, root: &'a Path, index: u16) -> BoxFuture<'a, Result<Touch, Code>> {
        Box::pin(async move {
            self.check_rewritten(root, index).await?;
            open_touch(root, index).await
        })
    }

    fn open_screen<'a>(
        &'a self,
        root: &'a Path,
        index: u16,
        window: isize,
        preset: Preset,
        events: Arc<EventSink>,
    ) -> BoxFuture<'a, Result<Box<dyn Video>, Code>> {
        Box::pin(self.open_screen(root, index, window, preset, events))
    }

    fn dump_notifications<'a>(
        &'a self,
        root: &'a Path,
        index: u16,
        window: isize,
    ) -> BoxFuture<'a, Result<String, Code>> {
        Box::pin(self.dump_notifications(root, index, window))
    }

    fn config_is_quiet<'a>(&'a self, root: &'a Path, index: u16) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.players().await.is_ok_and(|p| is_quiet(&p, root, index)) })
    }

    fn run<'a>(&'a self, root: &'a Path, args: &'a [&'a str]) -> BoxFuture<'a, Result<(), Code>> {
        Box::pin(async move {
            if let ["adb", "--index", index, ..] = args {
                self.check_rewritten(root, index.parse().map_err(|_| Code::BadRequest)?).await?;
            }
            call(root, args).await.map(|_| ())
        })
    }
}

async fn call(root: &Path, args: &[&str]) -> Result<Vec<u8>, Code> {
    // Only list2 has output we need. `launch` leaves a player behind that would inherit
    // the pipe and keep it open for as long as it runs.
    run_program(&root.join("ldconsole.exe"), root, args, args == ["list2"]).await
}

async fn run_program(
    program: &Path,
    dir: &Path,
    args: &[&str],
    output: bool,
) -> Result<Vec<u8>, Code> {
    let stdout = if output { Stdio::piped() } else { Stdio::null() };
    let child = Command::new(program)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn();
    let name = program.file_stem().unwrap_or_default().to_string_lossy();
    let command = format!("{name} {}", args.first().copied().unwrap_or_default());
    let child = child.map_err(|e| {
        tracing::error!("{command} did not start: {e}");
        Code::LdconsoleFailed
    })?;
    match tokio::time::timeout(TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(out)) if out.status.success() => Ok(out.stdout),
        Ok(Ok(out)) => {
            tracing::warn!("{command}: {}", out.status);
            Err(Code::LdconsoleFailed)
        }
        Ok(Err(e)) => {
            tracing::warn!("{command}: {e}");
            Err(Code::LdconsoleFailed)
        }
        Err(_) => {
            tracing::warn!("{command}: no answer in {TIMEOUT:?}");
            Err(Code::LdconsoleFailed)
        }
    }
}

/// An Android package name: two or more dot-separated parts of `[A-Za-z][A-Za-z0-9_]*`.
pub fn valid_package(name: &str) -> bool {
    let part = |p: &str| {
        p.starts_with(|c: char| c.is_ascii_alphabetic())
            && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    name.len() <= 255 && name.contains('.') && name.split('.').all(part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_names() {
        for good in ["com.example.game", "a.b", "vn.Game_2.x1"] {
            assert!(valid_package(good), "{good}");
        }
        for bad in [
            "",
            "game",
            "com..x",
            ".com.x",
            "com.x.",
            "com.1x",
            "com.x y",
            "com.x;rm",
            "com.x\n",
            "--index.a",
            "com.é",
        ] {
            assert!(!valid_package(bad), "{bad:?}");
        }
        assert!(!valid_package(&format!("a.{}", "b".repeat(300))));
    }

    #[test]
    fn rows_follow_the_players_without_list2() {
        let root = Path::new("H:\\LDPlayer\\LDPlayer9");
        let row = |index, top_hwnd, android_started| Row {
            index,
            name: format!("May {index}"),
            top_hwnd,
            render_hwnd: top_hwnd,
            android_started,
            width: 1280,
            height: 720,
        };
        let player = |dir: &str, index, hwnd: Option<isize>, secs| Player {
            pid: 1,
            instance: Some((dir.into(), index)),
            age: Duration::from_secs(secs),
            target: hwnd.map(|h| Target { top_hwnd: h, render_hwnd: h }),
        };
        let players = [
            player("h:\\ldplayer\\ldplayer9", 1, Some(11), 30),
            player("H:\\LDPlayer\\LDPlayer9", 2, Some(22), 90),
            player("H:\\LDPlayer\\LDPlayer9", 3, None, 2),
            player("H:\\LDPlayer\\LDPlayer14", 0, Some(99), 900),
        ];
        let before = [row(0, 5, true), row(1, 0, false), row(2, 0, false), row(3, 0, false)];
        let after = [row(0, 0, false), row(1, 11, false), row(2, 22, true), row(3, 0, false)];
        assert_eq!(update(&before, &players, root), after);

        assert!(!is_quiet(&players, root, 1), "it may be rewriting its config");
        assert!(is_quiet(&players, root, 7), "others that start do not matter");
        assert!(is_quiet(&players, Path::new("H:\\LDPlayer\\LDPlayer14"), 0));

        // One that does not tell its index keeps the row whose window it has; the others go on.
        let silent = |hwnd| Player { instance: None, ..player("", 0, hwnd, 200) };
        let players = [silent(Some(5)), silent(None), players[0].clone()];
        let after = [row(0, 5, true), row(1, 11, false), row(2, 0, false), row(3, 0, false)];
        assert_eq!(update(&before, &players, root), after);
        let new = [Player { instance: None, ..player("", 0, None, 10) }];
        assert!(!is_quiet(&new, root, 7), "it could be any instance");
    }

    #[test]
    fn the_list_is_known_again_after_a_restart() {
        let store = std::env::temp_dir().join(format!("ldr-list-{}.json", std::process::id()));
        let root = Path::new("H:\\LDPlayer\\LDPlayer9");
        let row = Row {
            index: 3,
            name: "Máy 3, dự phòng".into(),
            top_hwnd: 5,
            render_hwnd: 6,
            android_started: true,
            width: 1280,
            height: 720,
        };
        LdConsole::with_store(store.clone()).remember(root, std::slice::from_ref(&row), vec![7]);
        let again = LdConsole::with_store(store.clone());
        let known = again.known.lock().unwrap()[root].clone();
        assert_eq!((known.rows, known.players), (vec![row], None), "asked anew once it is safe");
        std::fs::write(&store, "broken").unwrap();
        assert!(LdConsole::with_store(store.clone()).known.lock().unwrap().is_empty());
        std::fs::remove_file(store).unwrap();
    }

    #[test]
    fn the_index_comes_from_the_command_line() {
        assert_eq!(player_index("index=14|"), Some(14));
        assert_eq!(player_index("index=3|monitor=65537"), Some(3));
        assert_eq!(player_index("H:\\LDPlayer\\dnplayer.exe"), None);
    }

    #[test]
    fn only_emulators_are_touched() {
        for good in ["emulator-5558", "127.0.0.1:5555"] {
            assert!(valid_serial(good), "{good}");
        }
        for bad in ["", "R5CT000TEST", "emulator-", "emulator-5558 x", "192.168.1.5:5555"] {
            assert!(!valid_serial(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn a_missing_program_is_ldconsole_failed() {
        let r = call(Path::new("Z:\\nowhere"), &["list2"]).await;
        assert_eq!(r, Err(Code::LdconsoleFailed));
    }

    /// Read only. Run it after an LDPlayer update: `LDPLAYER_DIR=... cargo test -- --ignored`.
    #[tokio::test]
    #[ignore = "needs LDPlayer"]
    async fn list2_of_the_installed_ldplayer_parses() {
        let root = std::env::var_os("LDPLAYER_DIR").unwrap();
        let out = String::from_utf8(call(root.as_ref(), &["list2"]).await.unwrap());
        let out = out.unwrap();
        assert!(out.lines().count() > 0);
        assert_eq!(super::super::parse_list2(&out).len(), out.lines().count());
    }
}
