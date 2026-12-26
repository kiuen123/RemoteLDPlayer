//! LDPlayer instances: what `ldconsole` and the files under `vms/` tell us, and the launch queue.
pub mod console;
pub mod files;
pub mod groups;
pub mod notifications;
mod screen;
pub mod script;

use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    path::{Path, PathBuf},
    str::FromStr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use ldr_media::{Preset, Target};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};

use crate::{
    config::Config,
    error::Code,
    media::{EventSink, Video},
    protocol::Action,
};
use console::Console;
use notifications::Notification;

const POLL: Duration = Duration::from_secs(2);
/// The queue moves on after this long, even if Android has not come up.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    Ld9,
    Ld14,
}

/// `ld9:0`. Only this exact spelling parses, so an id has one form in the permission table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InstanceId {
    pub profile: Profile,
    pub index: u16,
}

impl fmt::Display for InstanceId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let profile = match self.profile {
            Profile::Ld9 => "ld9",
            Profile::Ld14 => "ld14",
        };
        write!(f, "{profile}:{}", self.index)
    }
}

impl FromStr for InstanceId {
    type Err = Code;
    fn from_str(s: &str) -> Result<Self, Code> {
        let (profile, index) = s.split_once(':').ok_or(Code::NotFound)?;
        let profile = match profile {
            "ld9" => Profile::Ld9,
            "ld14" => Profile::Ld14,
            _ => return Err(Code::NotFound),
        };
        let id = InstanceId { profile, index: index.parse().map_err(|_| Code::NotFound)? };
        if id.to_string() == s { Ok(id) } else { Err(Code::NotFound) }
    }
}

/// One line of `ldconsole list2`.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Row {
    pub index: u16,
    pub name: String,
    pub top_hwnd: isize,
    pub render_hwnd: isize,
    pub android_started: bool,
    pub width: u16,
    pub height: u16,
}

/// `index,name,top_hwnd,render_hwnd,android_started,pid,vbox_pid,width,height,dpi`. The name may
/// contain commas, so the other fields are taken from both ends. Bad lines are skipped.
pub fn parse_list2(out: &str) -> Vec<Row> {
    fn row(line: &str) -> Option<Row> {
        let (index, rest) = line.split_once(',')?;
        let mut from_end = rest.rsplitn(9, ',');
        let mut tail = [""; 8];
        for field in tail.iter_mut().rev() {
            *field = from_end.next()?;
        }
        let name = from_end.next()?;
        let [top, render, started, _pid, _vbox_pid, width, height, _dpi] = tail;
        Some(Row {
            index: index.trim().parse().ok()?,
            name: name.to_owned(),
            top_hwnd: top.parse().ok()?,
            render_hwnd: render.parse().ok()?,
            android_started: started == "1",
            width: width.parse().ok()?,
            height: height.trim().parse().ok()?,
        })
    }
    out.lines().filter_map(row).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InstanceState {
    Stopped,
    Queued,
    Starting,
    Running,
}

#[derive(Default)]
struct State {
    rows: BTreeMap<InstanceId, Row>,
    queue: VecDeque<InstanceId>,
    launching: Option<InstanceId>,
}

impl State {
    fn state_of(&self, id: InstanceId, row: &Row) -> InstanceState {
        if row.android_started {
            InstanceState::Running
        } else if self.queue.contains(&id) {
            InstanceState::Queued
        } else if row.top_hwnd != 0 || self.launching == Some(id) {
            InstanceState::Starting
        } else {
            InstanceState::Stopped
        }
    }
}

pub type TouchOpener = Box<
    dyn Fn() -> futures_util::future::BoxFuture<'static, Result<console::Touch, Code>>
        + Send
        + Sync,
>;

/// Starts the picture of an instance straight from Android; see [`Console::open_screen`].
pub type ScreenOpener =
    Box<dyn Fn(InstanceId, Target, Preset, Arc<EventSink>) -> ScreenFuture + Send + Sync>;
type ScreenFuture = futures_util::future::BoxFuture<'static, Result<Box<dyn Video>, Code>>;

pub struct LdPlayer {
    console: Arc<dyn Console>,
    roots: BTreeMap<Profile, PathBuf>,
    backup_dir: PathBuf,
    state: Mutex<State>,
    refresh_soon: Notify,
    queue_changed: Notify,
    /// Bumped after every refresh.
    pub refreshed: watch::Sender<u64>,
}

impl LdPlayer {
    pub fn new(cfg: &Config, console: Arc<dyn Console>) -> Self {
        let roots = [(Profile::Ld9, &cfg.ld9_path), (Profile::Ld14, &cfg.ld14_path)];
        Self {
            console,
            roots: roots.into_iter().filter_map(|(p, r)| Some((p, r.clone()?))).collect(),
            backup_dir: cfg.data_dir.join("config-backup"),
            state: Mutex::default(),
            refresh_soon: Notify::new(),
            queue_changed: Notify::new(),
            refreshed: watch::Sender::new(0),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn list(&self) -> Vec<(InstanceId, Row, InstanceState)> {
        let s = self.state();
        s.rows.iter().map(|(id, row)| (*id, row.clone(), s.state_of(*id, row))).collect()
    }

    pub fn exists(&self, id: InstanceId) -> bool {
        self.state().rows.contains_key(&id)
    }

    /// The windows of an instance and its Android resolution, while both windows exist.
    pub fn target(&self, id: InstanceId) -> Option<(Target, u16, u16)> {
        let s = self.state();
        let row = s.rows.get(&id).filter(|r| r.top_hwnd != 0 && r.render_hwnd != 0)?;
        let target = Target { top_hwnd: row.top_hwnd, render_hwnd: row.render_hwnd };
        Some((target, row.width, row.height))
    }

    pub fn root(&self, id: InstanceId) -> Result<&Path, Code> {
        self.roots.get(&id.profile).map(PathBuf::as_path).ok_or(Code::NotFound)
    }

    /// Runs `ldconsole <command> --index N <extra...>`.
    pub async fn command(&self, id: InstanceId, command: &str, extra: &[&str]) -> Result<(), Code> {
        let index = id.index.to_string();
        let args = [&[command, "--index", &index], extra].concat();
        let result = self.console.run(self.root(id)?, &args).await;
        if matches!(command, "launch" | "quit" | "reboot") {
            self.refresh_soon.notify_one();
        }
        result.map(|_| ())
    }

    pub async fn open_touch(&self, id: InstanceId) -> Result<console::Touch, Code> {
        self.console.open_touch(self.root(id)?, id.index).await
    }

    /// What apps have posted in a running instance. Fails without ADB.
    pub async fn notifications(&self, id: InstanceId) -> Result<Vec<Notification>, Code> {
        let (target, ..) = self.target(id).ok_or(Code::InstanceNotRunning)?;
        let root = self.root(id)?;
        let dump = self.console.dump_notifications(root, id.index, target.top_hwnd).await?;
        notifications::parse(&dump).ok_or(Code::LdconsoleFailed)
    }

    /// Opens the touch device again and again, for as long as somebody holds the result.
    pub fn touch_opener(&self, id: InstanceId) -> Option<TouchOpener> {
        let (console, root) = (self.console.clone(), self.root(id).ok()?.to_owned());
        Some(Box::new(move || {
            let (console, root) = (console.clone(), root.clone());
            Box::pin(async move { console.open_touch(&root, id.index).await })
        }))
    }

    pub fn screen_opener(&self) -> ScreenOpener {
        let (console, roots) = (self.console.clone(), self.roots.clone());
        Box::new(move |id, target, preset, events| {
            let (console, root) = (console.clone(), roots.get(&id.profile).cloned());
            Box::pin(async move {
                let root = root.ok_or(Code::NotFound)?;
                console.open_screen(&root, id.index, target.top_hwnd, preset, events).await
            })
        })
    }

    pub async fn action(&self, id: InstanceId, action: Action) -> Result<(), Code> {
        let (key, value) = match action {
            Action::Back => ("call.keyboard", "back"),
            Action::Home => ("call.keyboard", "home"),
            Action::VolumeUp => ("call.keyboard", "volumeup"),
            Action::VolumeDown => ("call.keyboard", "volumedown"),
            Action::Shake => ("call.shake", "null"),
            // Has no action key.
            Action::Recent => {
                let recent = ["--command", "shell input keyevent 187"];
                return self.command(id, "adb", &recent).await;
            }
        };
        self.command(id, "action", &["--key", key, "--value", value]).await
    }

    /// Adds the instance to the launch queue; does nothing when it is up or already waiting.
    pub fn launch(&self, id: InstanceId) {
        let mut s = self.state();
        let stopped = s.rows.get(&id).is_some_and(|r| s.state_of(id, r) == InstanceState::Stopped);
        if stopped {
            s.queue.push_back(id);
            self.queue_changed.notify_one();
        }
    }

    pub async fn quit(&self, id: InstanceId) -> Result<(), Code> {
        self.forget_launch(id);
        self.command(id, "quit", &[]).await
    }

    /// Rewrites the config like a launch does, so it is copied first. Unlike a launch it goes on
    /// without a copy, since it is how people bring back an instance that hangs.
    pub async fn reboot(&self, id: InstanceId) -> Result<(), Code> {
        let quiet = self.console.config_is_quiet(self.root(id)?, id.index).await;
        if !quiet || self.back_up_config(id).await.is_err() {
            tracing::warn!("{id}: reboots without a new copy of its config");
        }
        self.command(id, "reboot", &[]).await
    }

    async fn back_up_config(&self, id: InstanceId) -> Result<(), Code> {
        let (root, dir) = (self.root(id)?.to_owned(), self.backup_dir.clone());
        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let copy =
            tokio::task::spawn_blocking(move || files::backup_config(&root, &dir, id, now_ms));
        copy.await.context("backup task")?.context("config backup")?;
        Ok(())
    }

    fn forget_launch(&self, id: InstanceId) {
        let mut s = self.state();
        s.queue.retain(|q| *q != id);
        if s.launching == Some(id) {
            s.launching = None;
        }
    }

    pub async fn refresh(&self) {
        for (profile, root) in &self.roots {
            // On failure the previous rows stay: one slow answer must not end live sessions.
            let Ok(rows) = self.console.list(root).await else {
                continue;
            };
            let mut s = self.state();
            s.rows.retain(|id, _| id.profile != *profile);
            s.rows.extend(
                rows.into_iter().map(|r| (InstanceId { profile: *profile, index: r.index }, r)),
            );
        }
        self.refreshed.send_modify(|n| *n += 1);
    }

    pub async fn poll_loop(&self) {
        loop {
            self.refresh().await;
            let _ = tokio::time::timeout(POLL, self.refresh_soon.notified()).await;
        }
    }

    /// Launches one instance at a time: starting several at once overloads the PC. `config_lost`
    /// is called when LDPlayer shrank the instance's config to less than half during a launch.
    pub async fn launch_loop(&self, config_lost: impl Fn(InstanceId)) {
        loop {
            let next = {
                let mut s = self.state();
                s.launching = s.queue.pop_front();
                s.launching
            };
            let Some(id) = next else {
                self.queue_changed.notified().await;
                continue;
            };
            match self.launch_now(id).await {
                Ok(false) => {}
                Ok(true) => {
                    tracing::warn!("{id}: LDPlayer has reset the config, see config-backup");
                    config_lost(id);
                }
                Err(_) => tracing::warn!("launch of {id} failed"),
            }
        }
    }

    /// Returns whether the config was lost.
    async fn launch_now(&self, id: InstanceId) -> Result<bool, Code> {
        let root = self.root(id)?.to_owned();
        let before = files::config_len(&root, id);
        // Without a copy a reset would be final, so a failed backup stops the launch.
        self.back_up_config(id).await?;
        self.command(id, "launch", &[]).await?;
        if tokio::time::timeout(LAUNCH_TIMEOUT, self.wait_launched(id)).await.is_err() {
            tracing::warn!("{id} did not start within {LAUNCH_TIMEOUT:?}");
        }
        let after = files::config_len(&root, id);
        Ok(before.is_some_and(|b| after.unwrap_or(0) < b / 2))
    }

    /// Until Android is up or `quit` took the instance back.
    async fn wait_launched(&self, id: InstanceId) {
        let mut refreshed = self.refreshed.subscribe();
        loop {
            {
                let s = self.state();
                if s.launching != Some(id) || s.rows.get(&id).is_none_or(|r| r.android_started) {
                    return;
                }
            }
            if refreshed.changed().await.is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use futures_util::future::BoxFuture;

    use super::*;

    #[test]
    fn list2_from_ldplayer_9() {
        let rows = parse_list2(include_str!("../../fixtures/ld9-list2.txt"));
        assert_eq!(rows.len(), 6);
        assert_eq!(
            rows[3],
            Row {
                index: 3,
                name: "May 03".into(),
                top_hwnd: 464114,
                render_hwnd: 590184,
                android_started: true,
                width: 1280,
                height: 720,
            }
        );
        assert_eq!(rows[4].name, "Tầng 2, bàn 5, máy dự phòng");
        assert_eq!((rows[4].index, rows[4].top_hwnd), (4, 790396));
        assert_eq!(rows[5].name, "1,2,3");
        assert!(!rows[0].android_started);
    }

    #[test]
    fn list2_skips_lines_it_does_not_understand() {
        let out = "\r\nplayer not found\r\n1,A,0,0\r\nx,A,0,0,0,-1,-1,1280,720,240\r\n\
                   2,,0,0,0,-1,-1,1280,720,240\r\n";
        let rows = parse_list2(out);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].index, rows[0].name.as_str()), (2, ""));
    }

    #[test]
    fn instance_ids_have_one_spelling() {
        for good in ["ld9:0", "ld14:12"] {
            assert_eq!(good.parse::<InstanceId>().unwrap().to_string(), good);
        }
        for bad in [
            "",
            "ld9",
            "ld9:",
            "ld9:00",
            "ld9:+1",
            "ld9:-1",
            "LD9:1",
            "ld5:1",
            "ld9:1 ",
            "ld9:99999",
        ] {
            assert_eq!(bad.parse::<InstanceId>(), Err(Code::NotFound), "{bad:?}");
        }
    }

    /// Instances 0 and 1; `launch` creates the window at once, Android starts when `boot` is set.
    #[derive(Default)]
    struct Script {
        calls: Mutex<Vec<String>>,
        launched: Mutex<Vec<String>>,
        boot: AtomicBool,
        rewriting: AtomicBool,
    }

    impl Console for Script {
        fn config_is_quiet<'a>(&'a self, _root: &'a Path, _index: u16) -> BoxFuture<'a, bool> {
            Box::pin(async { !self.rewriting.load(Ordering::Relaxed) })
        }

        fn run<'a>(
            &'a self,
            _root: &'a Path,
            args: &'a [&'a str],
        ) -> BoxFuture<'a, Result<(), Code>> {
            self.calls.lock().unwrap().push(args.join(" "));
            if args[0] == "launch" {
                self.launched.lock().unwrap().push(args[2].to_owned());
            }
            Box::pin(async { Ok(()) })
        }

        fn open_touch<'a>(
            &'a self,
            _root: &'a Path,
            _index: u16,
        ) -> BoxFuture<'a, Result<console::Touch, Code>> {
            Box::pin(async { Err(Code::ActionUnsupported) })
        }

        fn dump_notifications<'a>(
            &'a self,
            _root: &'a Path,
            _index: u16,
            _window: isize,
        ) -> BoxFuture<'a, Result<String, Code>> {
            Box::pin(async { Err(Code::ActionUnsupported) })
        }

        fn list<'a>(&'a self, _root: &'a Path) -> BoxFuture<'a, Result<Vec<Row>, Code>> {
            Box::pin(async move {
                let launched = self.launched.lock().unwrap();
                let boot = u8::from(self.boot.load(Ordering::Relaxed));
                let line = |i: &str| match launched.contains(&i.to_owned()) {
                    true => format!("{i},n,1,1,{boot},1,1,1280,720,240\n"),
                    false => format!("{i},n,0,0,0,-1,-1,1280,720,240\n"),
                };
                Ok(parse_list2(&(line("0") + &line("1"))))
            })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn launches_run_one_after_the_other() {
        let console = Arc::new(Script::default());
        let cfg = Config { ld9_path: Some("x".into()), ..Config::default() };
        let ld = Arc::new(LdPlayer::new(&cfg, console.clone()));
        ld.refresh().await;
        let (a, b) = ("ld9:0".parse().unwrap(), "ld9:1".parse().unwrap());
        ld.launch(a);
        ld.launch(b);
        ld.launch(b);
        tokio::spawn({
            let ld = ld.clone();
            async move { ld.poll_loop().await }
        });
        tokio::spawn({
            let ld = ld.clone();
            async move { ld.launch_loop(|_| ()).await }
        });
        tokio::time::sleep(Duration::from_secs(10)).await;

        let states = || ld.list().into_iter().map(|(_, _, s)| s).collect::<Vec<_>>();
        assert_eq!(states(), [InstanceState::Starting, InstanceState::Queued]);
        assert_eq!(*console.calls.lock().unwrap(), ["launch --index 0"]);

        console.boot.store(true, Ordering::Relaxed);
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(states(), [InstanceState::Running, InstanceState::Running]);
        assert_eq!(*console.calls.lock().unwrap(), ["launch --index 0", "launch --index 1"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_launch_backs_up_the_config_and_reports_a_reset() {
        let tmp = std::env::temp_dir().join(format!("ldr-launch-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("vms/config")).unwrap();
        let config = tmp.join("vms/config/leidian0.config");
        std::fs::write(&config, "x".repeat(100)).unwrap();
        let console = Arc::new(Script::default());
        let cfg =
            Config { ld9_path: Some(tmp.clone()), data_dir: tmp.join("data"), ..Config::default() };
        let ld = Arc::new(LdPlayer::new(&cfg, console.clone()));
        ld.refresh().await;
        let id = "ld9:0".parse().unwrap();
        ld.state().launching = Some(id);
        let launch = tokio::spawn({
            let ld = ld.clone();
            async move { ld.launch_now(id).await }
        });
        // The test plays LDPlayer: the config shrinks while the instance boots.
        while console.launched.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
        std::fs::write(&config, "x".repeat(40)).unwrap();
        ld.forget_launch(id);
        assert_eq!(launch.await.unwrap(), Ok(true));
        let copy = std::fs::read_dir(tmp.join("data/config-backup")).unwrap().next().unwrap();
        assert_eq!(copy.unwrap().metadata().unwrap().len(), 100);
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[tokio::test]
    async fn a_reboot_backs_up_the_config_unless_it_is_being_rewritten() {
        let tmp = std::env::temp_dir().join(format!("ldr-reboot-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("vms/config")).unwrap();
        std::fs::write(tmp.join("vms/config/leidian0.config"), "x".repeat(100)).unwrap();
        let console = Arc::new(Script::default());
        let cfg =
            Config { ld9_path: Some(tmp.clone()), data_dir: tmp.join("data"), ..Config::default() };
        let ld = LdPlayer::new(&cfg, console.clone());
        let id = "ld9:0".parse().unwrap();
        console.rewriting.store(true, Ordering::Relaxed);
        ld.reboot(id).await.unwrap();
        assert!(!tmp.join("data/config-backup").exists());
        console.rewriting.store(false, Ordering::Relaxed);
        ld.reboot(id).await.unwrap();
        assert_eq!(std::fs::read_dir(tmp.join("data/config-backup")).unwrap().count(), 1);
        assert_eq!(*console.calls.lock().unwrap(), ["reboot --index 0"; 2]);
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[tokio::test]
    async fn actions_become_fixed_ldconsole_calls() {
        let console = Arc::new(Script::default());
        let cfg = Config { ld9_path: Some("x".into()), ..Config::default() };
        let ld = LdPlayer::new(&cfg, console.clone());
        let id = "ld9:7".parse().unwrap();
        ld.action(id, Action::Back).await.unwrap();
        ld.action(id, Action::Recent).await.unwrap();
        ld.action(id, Action::Shake).await.unwrap();
        assert_eq!(
            *console.calls.lock().unwrap(),
            [
                "action --index 7 --key call.keyboard --value back",
                "adb --index 7 --command shell input keyevent 187",
                "action --index 7 --key call.shake --value null",
            ]
        );
    }

    #[tokio::test]
    async fn quit_takes_an_instance_out_of_the_queue() {
        let console = Arc::new(Script::default());
        let cfg = Config { ld9_path: Some("x".into()), ..Config::default() };
        let ld = LdPlayer::new(&cfg, console);
        ld.refresh().await;
        let id = "ld9:0".parse().unwrap();
        ld.launch(id);
        assert_eq!(ld.list()[0].2, InstanceState::Queued);
        ld.quit(id).await.unwrap();
        assert_eq!(ld.list()[0].2, InstanceState::Stopped);
    }
}
