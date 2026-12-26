CREATE TABLE users (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  username TEXT NOT NULL UNIQUE COLLATE NOCASE,
  password_hash TEXT NOT NULL,
  role TEXT NOT NULL CHECK (role IN ('admin', 'operator', 'viewer')),
  totp_secret TEXT,
  totp_last_step INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL
);

CREATE TABLE permissions (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  instance_id TEXT NOT NULL,
  PRIMARY KEY (user_id, instance_id)
);

-- One row per login. For Android this is the refresh token family.
CREATE TABLE logins (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  expires_at INTEGER NOT NULL
);
CREATE INDEX logins_user ON logins(user_id);

-- Only SHA-256 hashes of the 256-bit random tokens are stored.
CREATE TABLE tokens (
  hash BLOB PRIMARY KEY,
  login_id INTEGER NOT NULL REFERENCES logins(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('session', 'access', 'refresh')),
  expires_at INTEGER NOT NULL,
  used INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX tokens_login ON tokens(login_id);

CREATE TABLE audit_logs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  at INTEGER NOT NULL,
  username TEXT,
  action TEXT NOT NULL,
  target TEXT,
  ok INTEGER NOT NULL
);
