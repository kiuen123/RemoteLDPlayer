use std::{
    io::{IsTerminal, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use ldr_agent::{
    app::App,
    auth,
    config::Config,
    db::{self, Db, NewUser, Role},
    ldplayer::console::{Console, LdConsole},
    media::{LdrMedia, Media},
};
use tokio::net::TcpListener;
use tracing_appender::rolling;
use tracing_subscriber::EnvFilter;

/// View and control LDPlayer instances from a browser or phone.
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the agent.
    Run {
        #[arg(long, default_value = "config.toml")]
        config: PathBuf,
        /// For ldr-service: log to files in the data folder and stop when stdin closes.
        #[arg(long)]
        service: bool,
        /// Debug builds: 14 pretend instances. With a path, they show that 1280x720 H.264 file.
        #[cfg(debug_assertions)]
        #[arg(long, value_name = "CLIP", num_args = 0..=1)]
        fake_media: Option<Option<PathBuf>>,
    },
    /// Create an administrator. Asks for the password, or reads one line from piped stdin.
    CreateAdmin {
        username: String,
        #[arg(long, default_value = "config.toml")]
        config: PathBuf,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::CreateAdmin { username, config } => create_admin(&username, &config),
        #[cfg(debug_assertions)]
        Command::Run { config, service, fake_media: Some(clip) } => {
            use ldr_agent::fake::{self, FakeConsole, FakeMedia};
            let mut cfg = Config::load(&config)?;
            fake::configure(&mut cfg);
            let media = clip.map_or_else(|| Ok(FakeMedia::default()), |p| FakeMedia::with_clip(&p));
            let console = FakeConsole::new(std::time::Duration::from_secs(5));
            run(cfg, service, Arc::new(console), Arc::new(media?), || ())
        }
        Command::Run { config, service, .. } => {
            let cfg = Config::load(&config)?;
            let console = LdConsole::with_store(cfg.data_dir.join("instances.json"));
            run(cfg, service, Arc::new(console), Arc::new(LdrMedia), || {
                ldr_media::init();
                ldr_media::restore_windows();
            })
        }
    }
}

fn open_db(cfg: &Config) -> Result<Db> {
    std::fs::create_dir_all(&cfg.data_dir)
        .with_context(|| format!("cannot create {}", cfg.data_dir.display()))?;
    Db::open(&cfg.data_dir.join("ldr.db"))
}

fn init_log(cfg: &Config, service: bool) -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let log = tracing_subscriber::fmt().with_env_filter(filter);
    if service {
        let folder = cfg.data_dir.join("logs");
        std::fs::create_dir_all(&folder)?;
        let file = rolling::Builder::new()
            .rotation(rolling::Rotation::DAILY)
            .filename_prefix("ldr-agent")
            .filename_suffix("log")
            .max_log_files(14)
            .build(folder)?;
        log.with_ansi(false).with_writer(std::sync::Mutex::new(file)).init();
    } else {
        log.init();
    }
    Ok(())
}

#[tokio::main]
async fn run(
    cfg: Config,
    service: bool,
    console: Arc<dyn Console>,
    media: Arc<dyn Media>,
    prepare: impl FnOnce(),
) -> Result<()> {
    let db = open_db(&cfg)?;
    init_log(&cfg, service)?;
    // Binding first makes sure that no other agent is using the windows.
    let listener =
        TcpListener::bind(cfg.bind).await.with_context(|| format!("cannot use {}", cfg.bind))?;
    prepare();
    tracing::info!("listening on http://{}", cfg.bind);
    tokio::spawn(back_up(db.clone(), cfg.data_dir.join("backup")));
    let app = App::new(cfg, db, console, media);
    ldr_agent::serve(app, listener, stop_requested(service)).await?;
    tracing::info!("stopped");
    Ok(())
}

async fn back_up(db: Db, dir: PathBuf) {
    // Asks more often than it copies, so a PC that sleeps does not miss a day.
    let mut hourly = tokio::time::interval(std::time::Duration::from_secs(3600));
    loop {
        hourly.tick().await;
        // A failure is already logged by `call`.
        let _ = db.call(|c| db::purge_audit(c, db::now())).await;
        let (db, to) = (db.clone(), dir.clone());
        let done = tokio::task::spawn_blocking(move || db.back_up(&to)).await;
        match done.context("backup task").flatten() {
            Ok(true) => tracing::info!("accounts backed up to {}", dir.display()),
            Ok(false) => {}
            Err(e) => tracing::error!("accounts were not backed up: {e:#}"),
        }
    }
}

async fn stop_requested(service: bool) {
    if !service {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
        return;
    }
    // A plain thread: a blocked read would keep the runtime from ending.
    let (closed, on_closed) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        let _ = closed.send(());
    });
    let _ = on_closed.await;
}

fn read_password() -> Result<String> {
    if std::io::stdin().is_terminal() {
        let password = rpassword::prompt_password("Password: ")?;
        ensure!(password == rpassword::prompt_password("Again: ")?, "the passwords differ");
        return Ok(password);
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

fn create_admin(username: &str, config: &Path) -> Result<()> {
    ensure!(
        auth::valid_username(username),
        "a username has 1 to 32 letters, digits, dots, dashes or underscores"
    );
    let db = open_db(&Config::load(config)?)?;
    let password = read_password()?;
    ensure!(auth::valid_new_password(&password), "a password has 10 to 256 characters");
    let (secret, url) = auth::new_totp(username)?;
    let qr = auth::qr_lines(&url)?;
    let new = NewUser {
        username: username.to_owned(),
        password_hash: auth::hash_password(&password)?,
        role: Role::Admin,
        totp_secret: Some(secret.clone()),
        instances: Vec::new(),
    };
    if db.with(|c| db::create_user(c, &new))?.is_none() {
        bail!("{username} already exists");
    }
    print!("Quét mã này bằng ứng dụng xác thực ngay, mã không hiện lại:\n{qr}");
    println!("Hoặc nhập khóa bằng tay: {secret}");
    Ok(())
}
