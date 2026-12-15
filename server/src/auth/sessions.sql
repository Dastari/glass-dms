-- The signing secret lives in the encrypted server cache. No raw bearer
-- cookies or plaintext mailbox passwords are written to the session store.
CREATE TABLE IF NOT EXISTS browser_signing_key(
  singleton INTEGER PRIMARY KEY CHECK(singleton=1), secret TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS browser_sessions(
  digest BLOB PRIMARY KEY NOT NULL, expires INTEGER NOT NULL,
  principal TEXT COLLATE NOCASE NOT NULL, active TEXT COLLATE NOCASE NOT NULL,
  protocol TEXT NOT NULL, identity TEXT NOT NULL, sealed BLOB NOT NULL);
CREATE INDEX IF NOT EXISTS browser_expiry ON browser_sessions(expires);
