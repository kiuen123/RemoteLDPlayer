//! Keeps one `ldr-agent.exe run --service` as a child process without a window.
use std::{
    fs::File,
    net::{SocketAddr, TcpStream},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Long enough to close the sockets and restore the window sizes.
const STOP_TIMEOUT: Duration = Duration::from_secs(8);
/// An agent that ran this long was healthy, so it is started again when it ends by itself.
const HEALTHY: Duration = Duration::from_secs(60);
/// One that did not is started again after this long, twice as long each time.
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    Starting,
    Running,
    Stopping,
    Failed(String),
}

pub struct Host {
    command: Command,
    /// What the agent prints when it cannot start.
    errors: PathBuf,
    bind: SocketAddr,
    child: Option<(Child, Instant)>,
    stopping: Option<Instant>,
    /// When to try again after a failure, and how long that was put off.
    retry_at: Option<Instant>,
    retry_delay: Duration,
    state: State,
}

impl Host {
    pub fn new(agent: &Path, config: &Path, data_dir: &Path, bind: SocketAddr) -> Self {
        let mut command = Command::new(agent);
        command.args(["run", "--service", "--config"]).arg(config);
        Self::with(command, data_dir.join("logs").join("last-error.txt"), bind)
    }

    fn with(command: Command, errors: PathBuf, bind: SocketAddr) -> Self {
        Self {
            command,
            errors,
            bind,
            child: None,
            stopping: None,
            retry_at: None,
            retry_delay: Duration::ZERO,
            state: State::Stopped,
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn is_on(&self) -> bool {
        self.child.is_some()
    }

    /// Also true between a failure and the next try.
    pub fn is_wanted(&self) -> bool {
        self.is_on() || self.retry_at.is_some()
    }

    pub fn start(&mut self) {
        if self.child.is_some() {
            return;
        }
        self.retry_at = None;
        match self.spawn() {
            Ok(child) => {
                self.child = Some((child, Instant::now()));
                self.state = State::Starting;
            }
            Err(e) => self.fail(format!("{e:#}")),
        }
    }

    /// Shows the reason until `poll` tries again: nobody may be at this PC to do it.
    fn fail(&mut self, reason: String) {
        self.retry_delay = (self.retry_delay * 2).clamp(RETRY_FIRST, RETRY_MAX);
        self.retry_at = Some(Instant::now() + self.retry_delay);
        self.state = State::Failed(reason);
    }

    fn spawn(&mut self) -> Result<Child> {
        std::fs::create_dir_all(self.errors.parent().context("no log folder")?)?;
        self.command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(File::create(&self.errors)?)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("ldr-agent.exe")
    }

    /// The agent stops when its stdin closes. `poll` sees it end.
    pub fn stop(&mut self) {
        if self.retry_at.take().is_some() {
            self.state = State::Stopped;
        }
        if let Some((child, _)) = &mut self.child {
            child.stdin = None;
            self.stopping.get_or_insert_with(Instant::now);
            self.state = State::Stopping;
        }
    }

    pub fn poll(&mut self) {
        if self.child.is_none() && self.retry_at.is_some_and(|at| Instant::now() >= at) {
            self.start();
            return;
        }
        let Some((child, started)) = &mut self.child else {
            return;
        };
        let ended = !matches!(child.try_wait(), Ok(None));
        match (ended, self.stopping) {
            (false, None) => {
                if self.state == State::Starting
                    && TcpStream::connect_timeout(&reachable(self.bind), Duration::from_millis(100))
                        .is_ok()
                {
                    self.state = State::Running;
                }
            }
            (false, Some(since)) => {
                if since.elapsed() > STOP_TIMEOUT {
                    // The agent repairs window sizes at its next start.
                    let _ = child.kill();
                }
            }
            (true, Some(_)) => {
                self.child = None;
                self.stopping = None;
                self.state = State::Stopped;
            }
            (true, None) => {
                let healthy = started.elapsed() > HEALTHY;
                self.child = None;
                if healthy {
                    self.retry_delay = Duration::ZERO;
                    self.start();
                } else {
                    self.fail(self.reason());
                }
            }
        }
    }

    pub fn stop_and_wait(&mut self) {
        self.stop();
        while self.is_on() {
            std::thread::sleep(Duration::from_millis(50));
            self.poll();
        }
    }

    fn reason(&self) -> String {
        let text = std::fs::read(&self.errors).unwrap_or_default();
        let text = String::from_utf8_lossy(&text).trim().to_owned();
        if text.is_empty() {
            "xem thư mục log".into()
        } else {
            text
        }
    }
}

/// 0.0.0.0 is an address to listen on, not one to connect to.
fn reachable(mut bind: SocketAddr) -> SocketAddr {
    if bind.ip().is_unspecified() {
        bind.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
    }
    bind
}

/// `config.toml` next to the program or in a folder above it (`host-agent` when run from `target`).
pub fn find_config(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .skip(1)
        .map(|dir| dir.join("config.toml"))
        .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn host(name: &str, program: &str, args: &[&str], bind: SocketAddr) -> Host {
        let mut command = Command::new(program);
        command.args(args);
        let folder = std::env::temp_dir().join(format!("ldr-host-{}-{name}", std::process::id()));
        Host::with(command, folder.join("last-error.txt"), bind)
    }

    fn poll_until(host: &mut Host, done: impl Fn(&State) -> bool) {
        let started = Instant::now();
        while !done(host.state()) {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "stuck in {:?}",
                host.state()
            );
            std::thread::sleep(Duration::from_millis(20));
            host.poll();
        }
    }

    #[test]
    fn runs_once_the_port_answers_and_stops_when_stdin_closes() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap();
        // Reads stdin until it closes, as the agent does.
        let mut h = host("stop", "findstr", &["x"], port.local_addr().unwrap());
        h.start();
        assert_eq!(*h.state(), State::Starting);
        poll_until(&mut h, |s| *s == State::Running);
        let started = Instant::now();
        h.stop_and_wait();
        assert_eq!(*h.state(), State::Stopped);
        assert!(started.elapsed() < STOP_TIMEOUT, "it was killed instead");
        std::fs::remove_dir_all(h.errors.parent().unwrap()).unwrap();
    }

    #[test]
    fn an_agent_that_cannot_start_shows_its_reason() {
        let nowhere = "127.0.0.1:1".parse().unwrap();
        let mut h = host(
            "fail",
            "cmd",
            &["/c", "echo port in use 1>&2 & exit 1"],
            nowhere,
        );
        h.start();
        poll_until(&mut h, |s| matches!(s, State::Failed(_)));
        assert_eq!(*h.state(), State::Failed("port in use".into()));
        assert!(!h.is_on());

        h.poll();
        assert!(!h.is_on(), "not at once");
        h.retry_at = Some(Instant::now());
        h.poll();
        assert_eq!(*h.state(), State::Starting, "tried again");
        poll_until(&mut h, |s| matches!(s, State::Failed(_)));
        assert_eq!(h.retry_delay, 2 * RETRY_FIRST);

        assert!(h.is_wanted());
        h.stop();
        assert_eq!(*h.state(), State::Stopped);
        assert!(!h.is_wanted(), "people can end the tries");
        std::fs::remove_dir_all(h.errors.parent().unwrap()).unwrap();
    }

    #[test]
    fn config_is_found_in_a_folder_above() {
        let root = std::env::temp_dir().join(format!("ldr-host-{}-config", std::process::id()));
        std::fs::create_dir_all(root.join("target/release")).unwrap();
        std::fs::write(root.join("config.toml"), "").unwrap();
        let found = find_config(&root.join("target/release/ldr-host.exe"));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, Some(root.join("config.toml")));
    }

    #[test]
    fn a_wildcard_address_is_checked_on_loopback() {
        assert_eq!(
            reachable("0.0.0.0:8443".parse().unwrap()).to_string(),
            "127.0.0.1:8443"
        );
    }
}
