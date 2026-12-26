use std::{
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppMode {
    #[default]
    Local,
    Remote,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub app_mode: AppMode,
    pub bind: SocketAddr,
    pub allowed_origins: Vec<String>,
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    pub ld9_path: Option<PathBuf>,
    pub ld14_path: Option<PathBuf>,
    pub lease_idle_secs: u64,
    /// The old way: captures the LDPlayer windows, except of the instances in the setting
    /// `android`. It takes the mouse pointer away from programs such as Parsec.
    pub window_capture: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            app_mode: AppMode::Local,
            bind: SocketAddr::from((Ipv4Addr::LOCALHOST, 8443)),
            allowed_origins: Vec::new(),
            data_dir: "data".into(),
            web_dir: "../web-client/dist/web-client/browser".into(),
            ld9_path: None,
            ld14_path: None,
            lease_idle_secs: 60,
            window_capture: false,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let mut cfg = Self::parse(&text).with_context(|| format!("in {}", path.display()))?;
        let base = std::path::absolute(path)?.parent().map(Path::to_path_buf).unwrap_or_default();
        cfg.data_dir = base.join(cfg.data_dir);
        cfg.web_dir = base.join(cfg.web_dir);
        Ok(cfg)
    }

    fn parse(text: &str) -> Result<Self> {
        let mut cfg: Config = toml::from_str(text)?;
        if cfg.app_mode == AppMode::Local && cfg.allowed_origins.is_empty() {
            let port = cfg.bind.port();
            cfg.allowed_origins =
                vec![format!("http://localhost:{port}"), format!("http://127.0.0.1:{port}")];
        }
        cfg.validate()?;
        Ok(cfg)
    }

    fn validate(&self) -> Result<()> {
        ensure!(self.lease_idle_secs > 0, "lease_idle_secs must be at least 1");
        for origin in &self.allowed_origins {
            let host = origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://"));
            // These strings end up in the CSP header, so only plain origins may pass.
            ensure!(
                host.is_some_and(|h| !h.is_empty()
                    && h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))),
                "allowed_origins: {origin:?} must look like https://host or http://host:port"
            );
        }
        if self.app_mode == AppMode::Remote {
            ensure!(self.bind.ip().is_loopback(), "app_mode=remote needs a loopback bind address");
            ensure!(
                !self.allowed_origins.is_empty()
                    && self.allowed_origins.iter().all(|o| o.starts_with("https://")),
                "app_mode=remote needs allowed_origins, all https"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_a_loopback_default() {
        let c = Config::parse("").unwrap();
        assert_eq!(c.bind.to_string(), "127.0.0.1:8443");
        assert_eq!(c.lease_idle_secs, 60);
        assert!(c.allowed_origins.contains(&"http://localhost:8443".into()));
    }

    #[test]
    fn example_file_is_valid() {
        Config::parse(include_str!("../../../config.example.toml")).unwrap();
    }

    #[test]
    fn remote_mode_refuses_anything_but_loopback_and_https() {
        let ok = "app_mode='remote'\nallowed_origins=['https://pc.ts.net']\n";
        assert!(Config::parse(ok).is_ok());
        assert!(Config::parse(&format!("{ok}bind='0.0.0.0:8443'")).is_err());
        assert!(Config::parse(&format!("{ok}bind='192.168.1.5:8443'")).is_err());
        assert!(Config::parse("app_mode='remote'").is_err());
        assert!(Config::parse("app_mode='remote'\nallowed_origins=['http://pc.ts.net']").is_err());
    }

    #[test]
    fn rejects_typos_and_origins_that_could_break_the_csp() {
        assert!(Config::parse("lease_idle_sec = 2").is_err());
        assert!(Config::parse("allowed_origins=['https://a.b; script-src *']").is_err());
        assert!(Config::parse("allowed_origins=['*']").is_err());
    }
}
