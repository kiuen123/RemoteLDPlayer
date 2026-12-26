//! SQLite storage. Every statement is parameterised.
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::error::Code;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Operator,
    Viewer,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Operator => "operator",
            Role::Viewer => "viewer",
        }
    }
    fn from_row(row: &Row, i: usize) -> rusqlite::Result<Self> {
        // The CHECK constraint allows nothing else; an unknown value gets the least rights.
        Ok(match row.get_ref(i)?.as_str()? {
            "admin" => Role::Admin,
            "operator" => Role::Operator,
            _ => Role::Viewer,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub role: Role,
    /// Assigned instances. Empty for admins, who may use all of them.
    pub instances: Vec<String>,
}

pub struct Credentials {
    pub user_id: i64,
    pub username: String,
    pub password_hash: String,
    pub role: Role,
    pub totp_secret: Option<String>,
}

pub struct NewUser {
    pub username: String,
    pub password_hash: String,
    pub role: Role,
    pub totp_secret: Option<String>,
    pub instances: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Session,
    Access,
    Refresh,
}

impl TokenKind {
    fn as_str(self) -> &'static str {
        match self {
            TokenKind::Session => "session",
            TokenKind::Access => "access",
            TokenKind::Refresh => "refresh",
        }
    }
}

/// A token to store: its hash, what it is for and when it ends.
pub struct TokenRow {
    pub hash: [u8; 32],
    pub kind: TokenKind,
    pub expires_at: i64,
}

#[derive(Debug, PartialEq)]
pub enum Refresh {
    Rotated,
    /// An old token came back too late: the whole login is gone now.
    Reused {
        login_id: i64,
        username: String,
    },
    Unknown,
}

#[derive(Serialize)]
pub struct AuditEntry {
    id: i64,
    at: i64,
    username: Option<String>,
    action: String,
    target: Option<String>,
    ok: bool,
}

/// A phone that lost the answer to its refresh may ask again with the same token for this long.
const REFRESH_AGAIN_SECS: i64 = 60;
const KEEP_AUDIT_SECS: i64 = 90 * 86400;
const KEEP_BACKUPS: usize = 14;
const BACKUP_EVERY: Duration = Duration::from_secs(24 * 3600);

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        Self::init(Connection::open(path).with_context(|| format!("open {}", path.display()))?)
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> anyhow::Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
        )?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version == 0 {
            let tx = conn.transaction()?;
            tx.execute_batch(include_str!("../../../migrations/0001_init.sql"))?;
            tx.execute_batch("PRAGMA user_version=1")?;
            tx.commit()?;
        }
        if version < 2 {
            let tx = conn.transaction()?;
            tx.execute_batch(include_str!("../../../migrations/0002_settings.sql"))?;
            tx.execute_batch("PRAGMA user_version=2")?;
            tx.commit()?;
        }
        if version < 3 {
            let tx = conn.transaction()?;
            tx.execute_batch(include_str!("../../../migrations/0003_groups.sql"))?;
            tx.execute_batch("PRAGMA user_version=3")?;
            tx.commit()?;
        }
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    /// Runs `f` on a blocking thread.
    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, Code> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.with(f))
            .await
            .context("database task")?
            .context("database")
            .map_err(Code::from)
    }

    pub fn with<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Writes a copy to `dir`, unless the newest one is less than a day old, and keeps the newest
    /// `KEEP_BACKUPS`. Old copies go only after a new one is complete, so a broken database never
    /// pushes out the good ones.
    pub fn back_up(&self, dir: &Path) -> anyhow::Result<bool> {
        fs::create_dir_all(dir)?;
        let mut copies = Vec::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let name = path.file_name().and_then(OsStr::to_str).unwrap_or_default();
            if name.starts_with("ldr-") && name.ends_with(".db") {
                copies.push(path);
            }
        }
        copies.sort(); // by the time in the name
        if let Some(newest) = copies.last() {
            // A clock that was set back gives an error, which counts as old.
            let age = fs::metadata(newest)?.modified()?.elapsed();
            if age.is_ok_and(|age| age < BACKUP_EVERY) {
                return Ok(false);
            }
        }
        let part = dir.join("new.part");
        if part.exists() {
            fs::remove_file(&part)?; // VACUUM INTO wants a new file
        }
        let to = part.to_str().context("the backup folder is not valid Unicode")?;
        let name: String = self.with(|c| {
            c.execute("VACUUM INTO ?1", [to])?;
            c.query_row("SELECT strftime('ldr-%Y%m%d-%H%M%S.db', 'now')", [], |r| r.get(0))
        })?;
        let copy = dir.join(name);
        fs::rename(&part, &copy)?;
        copies.push(copy);
        let old = copies.len().saturating_sub(KEEP_BACKUPS);
        copies[..old].iter().try_for_each(fs::remove_file)?;
        Ok(true)
    }
}

fn user_by_id(c: &Connection, id: i64) -> rusqlite::Result<Option<User>> {
    let user = c
        .prepare_cached("SELECT id, username, role FROM users WHERE id = ?1")?
        .query_row([id], |r| {
            Ok(User {
                id: r.get(0)?,
                username: r.get(1)?,
                role: Role::from_row(r, 2)?,
                instances: Vec::new(),
            })
        })
        .optional()?;
    let Some(mut user) = user else {
        return Ok(None);
    };
    user.instances = c
        .prepare_cached("SELECT instance_id FROM permissions WHERE user_id = ?1 ORDER BY 1")?
        .query_map([id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(Some(user))
}

/// `None` when the username is taken.
pub fn create_user(c: &mut Connection, new: &NewUser) -> rusqlite::Result<Option<User>> {
    let tx = c.transaction()?;
    let inserted = tx.execute(
        "INSERT INTO users (username, password_hash, role, totp_secret, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT DO NOTHING",
        params![new.username, new.password_hash, new.role.as_str(), new.totp_secret, now()],
    )?;
    if inserted == 0 {
        return Ok(None);
    }
    let id = tx.last_insert_rowid();
    grant(&tx, id, &new.instances)?;
    let user = user_by_id(&tx, id)?;
    tx.commit()?;
    Ok(user)
}

fn grant(c: &Connection, user_id: i64, instances: &[String]) -> rusqlite::Result<()> {
    for instance in instances {
        c.execute(
            "INSERT OR IGNORE INTO permissions (user_id, instance_id) VALUES (?1, ?2)",
            params![user_id, instance],
        )?;
    }
    Ok(())
}

pub fn list_users(c: &Connection) -> rusqlite::Result<Vec<User>> {
    let ids: Vec<i64> = c
        .prepare("SELECT id FROM users ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let users: Result<Vec<_>, _> = ids.into_iter().map(|id| user_by_id(c, id)).collect();
    Ok(users?.into_iter().flatten().collect())
}

/// Replaces the assigned instances. Returns the user as it is now.
pub fn set_instances(
    c: &mut Connection,
    user_id: i64,
    instances: &[String],
) -> rusqlite::Result<Option<User>> {
    let tx = c.transaction()?;
    if user_by_id(&tx, user_id)?.is_none() {
        return Ok(None);
    }
    tx.execute("DELETE FROM permissions WHERE user_id = ?1", [user_id])?;
    grant(&tx, user_id, instances)?;
    let user = user_by_id(&tx, user_id)?;
    tx.commit()?;
    Ok(user)
}

pub fn setting(c: &Connection, name: &str) -> rusqlite::Result<Option<String>> {
    c.query_row("SELECT value FROM settings WHERE name = ?1", [name], |r| r.get(0)).optional()
}

pub fn set_setting(c: &Connection, name: &str, value: &str) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO settings (name, value) VALUES (?1, ?2)
           ON CONFLICT (name) DO UPDATE SET value = excluded.value",
        [name, value],
    )?;
    Ok(())
}

/// The source a user chose and their own groups as JSON.
pub fn groups(c: &Connection, user_id: i64) -> rusqlite::Result<Option<(String, String)>> {
    c.query_row("SELECT source, own FROM user_groups WHERE user_id = ?1", [user_id], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .optional()
}

pub fn set_groups(c: &Connection, user_id: i64, source: &str, own: &str) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO user_groups (user_id, source, own) VALUES (?1, ?2, ?3)
           ON CONFLICT (user_id) DO UPDATE SET source = excluded.source, own = excluded.own",
        params![user_id, source, own],
    )?;
    Ok(())
}

/// Also ends the user's other logins, and returns them: whoever knew the old password is out.
pub fn change_password(
    c: &mut Connection,
    user_id: i64,
    password_hash: &str,
    keep_login: i64,
) -> rusqlite::Result<Vec<i64>> {
    let tx = c.transaction()?;
    tx.execute(
        "UPDATE users SET password_hash = ?2 WHERE id = ?1",
        params![user_id, password_hash],
    )?;
    let ended = tx
        .prepare("DELETE FROM logins WHERE user_id = ?1 AND id <> ?2 RETURNING id")?
        .query_map([user_id, keep_login], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    tx.commit()?;
    Ok(ended)
}

/// Never removes the last admin.
pub fn delete_user(c: &Connection, user_id: i64) -> rusqlite::Result<bool> {
    Ok(c.execute(
        "DELETE FROM users WHERE id = ?1 AND (role <> 'admin'
           OR (SELECT COUNT(*) FROM users WHERE role = 'admin') > 1)",
        [user_id],
    )? == 1)
}

pub fn credentials(c: &Connection, username: &str) -> rusqlite::Result<Option<Credentials>> {
    c.query_row(
        "SELECT id, username, password_hash, role, totp_secret FROM users WHERE username = ?1",
        [username],
        |r| {
            Ok(Credentials {
                user_id: r.get(0)?,
                username: r.get(1)?,
                password_hash: r.get(2)?,
                role: Role::from_row(r, 3)?,
                totp_secret: r.get(4)?,
            })
        },
    )
    .optional()
}

/// Marks a TOTP step as used. False when it, or a later one, was used before.
pub fn use_totp_step(c: &Connection, user_id: i64, step: i64) -> rusqlite::Result<bool> {
    Ok(c.execute(
        "UPDATE users SET totp_last_step = ?2 WHERE id = ?1 AND totp_last_step < ?2",
        [user_id, step],
    )? == 1)
}

fn insert_tokens(c: &Connection, login_id: i64, tokens: &[TokenRow]) -> rusqlite::Result<()> {
    for t in tokens {
        c.execute(
            "INSERT INTO tokens (hash, login_id, kind, expires_at) VALUES (?1, ?2, ?3, ?4)",
            params![t.hash, login_id, t.kind.as_str(), t.expires_at],
        )?;
    }
    Ok(())
}

fn last_expiry(tokens: &[TokenRow]) -> i64 {
    tokens.iter().map(|t| t.expires_at).max().unwrap_or(0)
}

/// The login lasts as long as its longest token.
pub fn start_login(
    c: &mut Connection,
    user_id: i64,
    tokens: &[TokenRow],
) -> rusqlite::Result<Option<User>> {
    let tx = c.transaction()?;
    let Some(user) = user_by_id(&tx, user_id)? else {
        return Ok(None);
    };
    tx.execute(
        "INSERT INTO logins (user_id, expires_at) VALUES (?1, ?2)",
        [user_id, last_expiry(tokens)],
    )?;
    insert_tokens(&tx, tx.last_insert_rowid(), tokens)?;
    tx.commit()?;
    Ok(Some(user))
}

pub fn authenticate(
    c: &Connection,
    hash: &[u8; 32],
    kind: TokenKind,
    now: i64,
) -> rusqlite::Result<Option<(User, i64)>> {
    let found: Option<(i64, i64)> = c
        .prepare_cached(
            "SELECT l.user_id, l.id FROM tokens t JOIN logins l ON l.id = t.login_id
             WHERE t.hash = ?1 AND t.kind = ?2 AND t.used = 0 AND t.expires_at > ?3",
        )?
        .query_row(params![hash, kind.as_str(), now], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((user_id, login_id)) = found else {
        return Ok(None);
    };
    Ok(user_by_id(c, user_id)?.map(|u| (u, login_id)))
}

/// `tokens.used` holds the time at which a refresh token was used, or 1 for a token that was
/// replaced before anybody used it.
pub fn refresh(
    c: &mut Connection,
    old: &[u8; 32],
    new: &[TokenRow],
    now: i64,
) -> rusqlite::Result<Refresh> {
    let tx = c.transaction()?;
    let found: Option<(i64, i64, String)> = tx
        .query_row(
            "SELECT l.id, t.used, u.username FROM tokens t
             JOIN logins l ON l.id = t.login_id JOIN users u ON u.id = l.user_id
             WHERE t.hash = ?1 AND t.kind = 'refresh' AND t.expires_at > ?2",
            params![old, now],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let reused = match &found {
        Some((login_id, used, _)) if *used != 0 => {
            // Once a later token was used, the answer did arrive.
            let arrived: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM tokens
                 WHERE login_id = ?1 AND kind = 'refresh' AND hash <> ?2 AND used >= ?3)",
                params![login_id, old, used],
                |r| r.get(0),
            )?;
            arrived || now - used > REFRESH_AGAIN_SECS
        }
        _ => false,
    };
    let outcome = match found {
        None => Refresh::Unknown,
        Some((login_id, _, username)) if reused => {
            tx.execute("DELETE FROM logins WHERE id = ?1", [login_id])?;
            Refresh::Reused { login_id, username }
        }
        Some((login_id, used, _)) => {
            if used != 0 {
                // The tokens of the lost answer. Should somebody have them after all, using them
                // ends the login.
                tx.execute(
                    "UPDATE tokens SET used = 1 WHERE login_id = ?1 AND used = 0",
                    [login_id],
                )?;
            } else {
                tx.execute("UPDATE tokens SET used = ?2 WHERE hash = ?1", params![old, now])?;
            }
            insert_tokens(&tx, login_id, new)?;
            tx.execute(
                "UPDATE logins SET expires_at = ?2 WHERE id = ?1",
                [login_id, last_expiry(new)],
            )?;
            Refresh::Rotated
        }
    };
    tx.commit()?;
    Ok(outcome)
}

pub fn end_login(c: &Connection, login_id: i64) -> rusqlite::Result<()> {
    c.execute("DELETE FROM logins WHERE id = ?1", [login_id])?;
    Ok(())
}

/// The user of a login that is still valid.
pub fn login_user(c: &Connection, login_id: i64, now: i64) -> rusqlite::Result<Option<User>> {
    let user_id: Option<i64> = c
        .query_row(
            "SELECT user_id FROM logins WHERE id = ?1 AND expires_at > ?2",
            [login_id, now],
            |r| r.get(0),
        )
        .optional()?;
    user_id.map_or(Ok(None), |id| user_by_id(c, id))
}

/// Deletes expired logins and tokens and returns the ids of the logins that are left.
pub fn purge_expired(c: &Connection, now: i64) -> rusqlite::Result<HashSet<i64>> {
    c.execute("DELETE FROM logins WHERE expires_at <= ?1", [now])?;
    c.execute("DELETE FROM tokens WHERE expires_at <= ?1", [now])?;
    c.prepare("SELECT id FROM logins")?.query_map([], |r| r.get(0))?.collect()
}

pub fn audit(
    c: &Connection,
    username: Option<&str>,
    action: &str,
    target: Option<&str>,
    ok: bool,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO audit_logs (at, username, action, target, ok) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![now(), username, action, target, ok],
    )?;
    Ok(())
}

/// Deletes entries that are older than `KEEP_AUDIT_SECS`.
pub fn purge_audit(c: &Connection, now: i64) -> rusqlite::Result<usize> {
    c.execute("DELETE FROM audit_logs WHERE at < ?1", [now - KEEP_AUDIT_SECS])
}

pub fn latest_audit(c: &Connection, limit: u32) -> rusqlite::Result<Vec<AuditEntry>> {
    c.prepare(
        "SELECT id, at, username, action, target, ok FROM audit_logs ORDER BY id DESC LIMIT ?1",
    )?
    .query_map([limit], |r| {
        Ok(AuditEntry {
            id: r.get(0)?,
            at: r.get(1)?,
            username: r.get(2)?,
            action: r.get(3)?,
            target: r.get(4)?,
            ok: r.get(5)?,
        })
    })?
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(db: &Db, name: &str, role: Role) -> User {
        let new = NewUser {
            username: name.into(),
            password_hash: "x".into(),
            role,
            totp_secret: None,
            instances: vec!["ld9:3".into()],
        };
        db.with(|c| create_user(c, &new)).unwrap().unwrap()
    }

    fn token(n: u8, kind: TokenKind) -> TokenRow {
        TokenRow { hash: [n; 32], kind, expires_at: 100 }
    }

    #[test]
    fn backups_are_daily_complete_and_limited() {
        let dir = std::env::temp_dir().join(format!("ldr-db-{}", std::process::id()));
        let backups = dir.join("backup");
        fs::create_dir_all(&backups).unwrap();
        let day_old = SystemTime::now() - BACKUP_EVERY;
        for n in 10..10 + KEEP_BACKUPS {
            let file = fs::File::create(backups.join(format!("ldr-202001{n}-000000.db"))).unwrap();
            file.set_modified(day_old).unwrap();
        }
        fs::write(backups.join("mine.txt"), "x").unwrap();
        fs::write(backups.join("new.part"), "left by a crash").unwrap();

        let db = Db::open(&dir.join("ldr.db")).unwrap();
        user(&db, "An", Role::Admin);
        assert!(db.back_up(&backups).unwrap());
        assert!(!db.back_up(&backups).unwrap(), "the last one is new");

        let mut names: Vec<_> =
            fs::read_dir(&backups).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names.len(), KEEP_BACKUPS + 1);
        assert_eq!(names[0], "ldr-20200111-000000.db", "the oldest is gone");
        let copy = Db::open(&backups.join(&names[KEEP_BACKUPS - 1])).unwrap();
        assert_eq!(copy.with(|c| list_users(c)).unwrap()[0].username, "An");
        drop((db, copy));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn usernames_are_unique_ignoring_case() {
        let db = Db::open_in_memory().unwrap();
        user(&db, "An", Role::Viewer);
        let again = NewUser {
            username: "aN".into(),
            password_hash: "x".into(),
            role: Role::Viewer,
            totp_secret: None,
            instances: vec![],
        };
        assert_eq!(db.with(|c| create_user(c, &again)).unwrap(), None);
    }

    #[test]
    fn a_totp_step_works_once_and_never_goes_back() {
        let db = Db::open_in_memory().unwrap();
        let id = user(&db, "a", Role::Admin).id;
        let use_step = |s| db.with(|c| use_totp_step(c, id, s)).unwrap();
        assert!(use_step(10));
        assert!(!use_step(10));
        assert!(!use_step(9));
        assert!(use_step(11));
    }

    #[test]
    fn refresh_rotates_and_reuse_kills_the_family() {
        let db = Db::open_in_memory().unwrap();
        let id = user(&db, "a", Role::Operator).id;
        let first = [token(1, TokenKind::Access), token(2, TokenKind::Refresh)];
        db.with(|c| start_login(c, id, &first)).unwrap().unwrap();
        let second = [token(3, TokenKind::Access), token(4, TokenKind::Refresh)];
        assert_eq!(db.with(|c| refresh(c, &[2; 32], &second, 50)).unwrap(), Refresh::Rotated);
        let auth = |n: u8| {
            db.with(|c| authenticate(c, &[n; 32], TokenKind::Access, 50)).unwrap().is_some()
        };
        assert!(auth(3));
        let third = [token(5, TokenKind::Access), token(6, TokenKind::Refresh)];
        assert_eq!(db.with(|c| refresh(c, &[4; 32], &third, 51)).unwrap(), Refresh::Rotated);
        let fourth = [token(7, TokenKind::Refresh)];
        assert!(matches!(
            db.with(|c| refresh(c, &[2; 32], &fourth, 52)).unwrap(),
            Refresh::Reused { .. }
        ));
        assert!(!auth(1) && !auth(3) && !auth(5), "all access tokens of the family are revoked");
        assert_eq!(db.with(|c| refresh(c, &[6; 32], &fourth, 52)).unwrap(), Refresh::Unknown);
    }

    #[test]
    fn a_refresh_whose_answer_was_lost_may_be_repeated_for_a_minute() {
        let family = |again_at: i64| {
            let db = Db::open_in_memory().unwrap();
            let id = user(&db, "a", Role::Operator).id;
            let lasting = |n: u8| TokenRow { expires_at: 1000, ..token(n, TokenKind::Refresh) };
            db.with(|c| start_login(c, id, &[lasting(1)])).unwrap().unwrap();
            let refresh = |old: u8, new: u8, at: i64| {
                db.with(|c| refresh(c, &[old; 32], &[lasting(new)], at)).unwrap()
            };
            assert_eq!(refresh(1, 2, 50), Refresh::Rotated);
            [refresh(1, 3, again_at), refresh(3, 4, again_at), refresh(2, 5, again_at)]
        };
        let [again, goes_on, lost] = family(50 + REFRESH_AGAIN_SECS);
        assert_eq!((again, goes_on), (Refresh::Rotated, Refresh::Rotated));
        assert!(matches!(lost, Refresh::Reused { .. }), "the lost tokens do not work any more");
        let [again, ..] = family(51 + REFRESH_AGAIN_SECS);
        assert!(matches!(again, Refresh::Reused { .. }), "too late");
    }

    #[test]
    fn old_audit_entries_are_deleted() {
        let db = Db::open_in_memory().unwrap();
        db.with(|c| audit(c, Some("a"), "login", None, true)).unwrap();
        assert_eq!(db.with(|c| purge_audit(c, now())).unwrap(), 0);
        assert_eq!(db.with(|c| purge_audit(c, now() + KEEP_AUDIT_SECS + 60)).unwrap(), 1);
        assert!(db.with(|c| latest_audit(c, 10)).unwrap().is_empty());
    }

    #[test]
    fn a_token_is_only_valid_for_its_kind_and_time() {
        let db = Db::open_in_memory().unwrap();
        let id = user(&db, "a", Role::Operator).id;
        db.with(|c| start_login(c, id, &[token(1, TokenKind::Refresh)])).unwrap();
        db.with(|c| start_login(c, id, &[token(2, TokenKind::Session)])).unwrap();
        let auth = |n: u8, k, t| db.with(|c| authenticate(c, &[n; 32], k, t)).unwrap().is_some();
        assert!(!auth(1, TokenKind::Access, 50));
        assert!(auth(2, TokenKind::Session, 99));
        assert!(!auth(2, TokenKind::Session, 100));
        assert!(!auth(2, TokenKind::Access, 50));
    }

    #[test]
    fn deleting_a_user_removes_logins_but_never_the_last_admin() {
        let db = Db::open_in_memory().unwrap();
        let admin = user(&db, "root", Role::Admin).id;
        let op = user(&db, "op", Role::Operator).id;
        db.with(|c| start_login(c, op, &[token(1, TokenKind::Session)])).unwrap();
        assert!(db.with(|c| delete_user(c, op)).unwrap());
        assert!(db.with(|c| purge_expired(c, 0)).unwrap().is_empty());
        assert!(!db.with(|c| delete_user(c, admin)).unwrap());
    }
}
