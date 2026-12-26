//! Passwords, TOTP, tokens, the login rate limit and one-time WebSocket tickets.
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use anyhow::{Context, anyhow};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use qrcodegen::{QrCode, QrCodeEcc};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use totp_rs::{Builder, Secret, Totp};

use crate::{
    db::{TokenKind, TokenRow},
    error::Code,
    ldplayer::InstanceId,
};

pub const SESSION_SECS: i64 = 12 * 3600;
/// A browser session when the user asked to stay signed in.
pub const REMEMBER_SECS: i64 = 30 * 86400;
pub const ACCESS_SECS: i64 = 15 * 60;
pub const REFRESH_SECS: i64 = 30 * 86400;
pub const TICKET_SECS: u64 = 30;

const MIN_PASSWORD: usize = 10;
const MAX_PASSWORD: usize = 256;

pub fn valid_username(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn valid_new_password(password: &str) -> bool {
    (MIN_PASSWORD..=MAX_PASSWORD).contains(&password.len())
}

/// Argon2id with the crate defaults (19 MiB, 2 passes).
pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let hash = Argon2::default().hash_password(password.as_bytes());
    Ok(hash.map_err(|e| anyhow!("argon2: {e}"))?.to_string())
}

/// Checks a password. With no stored hash it does the same work and fails, so that the response
/// time does not tell whether the user exists. RATE_LIMITED means that it was not checked, because
/// too many are waiting: a flood of guesses must not keep people waiting for minutes.
pub async fn verify_password(password: String, stored: Option<String>) -> Result<bool, Code> {
    static DUMMY: LazyLock<Option<String>> = LazyLock::new(|| hash_password("no such user").ok());
    static SLOTS: Semaphore = Semaphore::const_new(2);
    static WAITING: Semaphore = Semaphore::const_new(16);
    if password.len() > MAX_PASSWORD {
        return Ok(false);
    }
    let _place = WAITING.try_acquire().map_err(|_| Code::RateLimited)?;
    let _slot = SLOTS.acquire().await.context("argon2 slots")?;
    let ok = tokio::task::spawn_blocking(move || {
        let known = stored.is_some();
        let Some(hash) = stored.or_else(|| DUMMY.clone()) else {
            return false;
        };
        let matches = PasswordHash::new(&hash)
            .is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok());
        matches && known
    })
    .await
    .context("argon2 task")?;
    Ok(ok)
}

fn totp(username: &str, secret: Secret) -> anyhow::Result<Totp> {
    Builder::new()
        .with_secret(secret)
        .with_issuer(Some("MyLDRemote"))
        .with_account_name(username)
        .build()
        .map_err(|e| anyhow!("totp: {e}"))
}

/// A new secret as base32, and the otpauth URL for the authenticator app.
pub fn new_totp(username: &str) -> anyhow::Result<(String, String)> {
    let secret = Secret::generate();
    let base32 = secret.to_base32();
    let url = totp(username, secret)?.to_url().map_err(|e| anyhow!("totp: {e}"))?;
    Ok((base32, url))
}

/// The QR code for a dark console, two rows per line: light squares are drawn, dark ones are blank.
pub fn qr_lines(text: &str) -> anyhow::Result<String> {
    const MARGIN: i32 = 4;
    let qr = QrCode::encode_text(text, QrCodeEcc::Low).map_err(|e| anyhow!("QR code: {e}"))?;
    let range = -MARGIN..qr.size() + MARGIN;
    let mut lines = String::new();
    for y in range.clone().step_by(2) {
        for x in range.clone() {
            // The size is odd, so the last line has only one row.
            let below = range.contains(&(y + 1)) && !qr.get_module(x, y + 1);
            lines.push(match (!qr.get_module(x, y), below) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
        lines.push('\n');
    }
    Ok(lines)
}

/// The matching time step, one step of clock drift allowed. The caller must use each step once.
pub fn totp_step(username: &str, base32: &str, code: &str, now: i64) -> Result<Option<i64>, Code> {
    let secret = Secret::try_from_base32(base32).map_err(|e| anyhow!("totp secret: {e}"))?;
    Ok(totp(username, secret)?.check(code, now as u64).map(|s| s as i64))
}

pub fn new_token() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

/// Tokens carry 256 random bits, so a plain hash is enough.
pub fn token_hash(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

pub fn token_row(token: &str, kind: TokenKind, now: i64) -> TokenRow {
    let ttl = match kind {
        TokenKind::Session => SESSION_SECS,
        TokenKind::Access => ACCESS_SECS,
        TokenKind::Refresh => REFRESH_SECS,
    };
    TokenRow { hash: token_hash(token), kind, expires_at: now + ttl }
}

/// Allows 5 failed logins per username and address in 15 minutes.
#[derive(Default)]
pub struct LoginLimiter(Mutex<HashMap<(String, IpAddr), (u32, Instant)>>);

impl LoginLimiter {
    const MAX: u32 = 5;
    const WINDOW: Duration = Duration::from_secs(15 * 60);

    /// Counts the attempt before the password is checked, so parallel guesses do not slip through.
    pub fn attempt(&self, username: &str, ip: IpAddr, now: Instant) -> Result<(), Code> {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        map.retain(|_, (_, start)| now.duration_since(*start) < Self::WINDOW);
        let (count, _) = map.entry((username.to_ascii_lowercase(), ip)).or_insert((0, now));
        if *count >= Self::MAX {
            return Err(Code::RateLimited);
        }
        *count += 1;
        Ok(())
    }

    /// The password was right but the TOTP code is still missing: not a failure.
    pub fn undo(&self, username: &str, ip: IpAddr) {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((count, _)) = map.get_mut(&(username.to_ascii_lowercase(), ip)) {
            *count = count.saturating_sub(1);
        }
    }

    pub fn clear(&self, username: &str, ip: IpAddr) {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        map.remove(&(username.to_ascii_lowercase(), ip));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ticket {
    pub user_id: i64,
    pub login_id: i64,
    pub instance: InstanceId,
    /// Issued to a browser, which always sends an Origin.
    pub web: bool,
}

#[derive(Default)]
pub struct Tickets(Mutex<HashMap<[u8; 32], (Ticket, Instant)>>);

impl Tickets {
    const TTL: Duration = Duration::from_secs(TICKET_SECS);

    pub fn issue(&self, ticket: Ticket, now: Instant) -> String {
        let token = new_token();
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        map.retain(|_, (_, at)| now.duration_since(*at) < Self::TTL);
        map.insert(token_hash(&token), (ticket, now));
        token
    }

    /// Works once.
    pub fn take(&self, token: &str, now: Instant) -> Option<Ticket> {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (ticket, at) = map.remove(&token_hash(token))?;
        (now.duration_since(at) < Self::TTL).then_some(ticket)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    #[test]
    fn qr_code_is_a_light_square_with_a_margin() {
        let text = qr_lines("otpauth://totp/x").unwrap();
        let lines: Vec<Vec<char>> = text.lines().map(|l| l.chars().collect()).collect();
        let width = lines[0].len();
        assert!(lines.iter().all(|l| l.len() == width) && lines.len() == width.div_ceil(2));
        assert!(lines[..2].iter().flatten().all(|c| *c == '█'));
        // The top left corner mark: a dark ring around a light one.
        assert_eq!(lines[2][4..11].iter().collect::<String>(), " ▄▄▄▄▄ ");
    }

    #[tokio::test]
    async fn password_round_trip() {
        let hash = hash_password("correct horse").unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("correct horse".into(), Some(hash.clone())).await.unwrap());
        assert!(!verify_password("wrong horse".into(), Some(hash)).await.unwrap());
        assert!(!verify_password("no such user".into(), None).await.unwrap());
    }

    #[test]
    fn totp_accepts_the_current_code_and_reports_its_step() {
        let (secret, url) = new_totp("root").unwrap();
        assert!(url.starts_with("otpauth://totp/MyLDRemote:root?"), "{url}");
        let now = 1_800_000_000;
        let code = totp("root", Secret::try_from_base32(&secret).unwrap())
            .unwrap()
            .generate(now as u64)
            .to_string();
        assert_eq!(totp_step("root", &secret, &code, now).unwrap(), Some(now / 30));
        assert_eq!(totp_step("root", &secret, &code, now + 30).unwrap(), Some(now / 30));
        assert_eq!(totp_step("root", &secret, &code, now + 90).unwrap(), None);
        assert_eq!(totp_step("root", &secret, "", now).unwrap(), None);
        assert_eq!(totp_step("root", &secret, "abcdef", now).unwrap(), None);
    }

    #[test]
    fn limiter_blocks_the_sixth_attempt_for_that_user_and_address_only() {
        let l = LoginLimiter::default();
        let t = Instant::now();
        for _ in 0..5 {
            l.attempt("An", IP, t).unwrap();
        }
        assert_eq!(l.attempt("aN", IP, t), Err(Code::RateLimited));
        assert_eq!(l.attempt("other", IP, t), Ok(()));
        assert_eq!(l.attempt("An", "10.0.0.9".parse().unwrap(), t), Ok(()));
        assert_eq!(l.attempt("An", IP, t + LoginLimiter::WINDOW), Ok(()));
    }

    #[test]
    fn success_clears_the_limiter() {
        let l = LoginLimiter::default();
        let t = Instant::now();
        for _ in 0..20 {
            l.attempt("an", IP, t).unwrap();
            l.clear("an", IP);
        }
    }

    #[test]
    fn tickets_work_once_and_expire() {
        let tickets = Tickets::default();
        let t = Instant::now();
        let ticket =
            Ticket { user_id: 1, login_id: 1, instance: "ld9:3".parse().unwrap(), web: true };
        let a = tickets.issue(ticket.clone(), t);
        let b = tickets.issue(ticket.clone(), t);
        assert_eq!(tickets.take(&a, t), Some(ticket));
        assert_eq!(tickets.take(&a, t), None);
        assert_eq!(tickets.take(&b, t + Tickets::TTL), None);
    }
}
