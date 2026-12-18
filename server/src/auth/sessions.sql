-- The signing secret lives in the encrypted server cache. No raw bearer
-- cookies or plaintext mailbox passwords are written to the session store.
CREATE TABLE IF NOT EXISTS browser_signing_key(
  singleton INTEGER PRIMARY KEY CHECK(singleton=1), secret TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS browser_sessions(
  digest BLOB PRIMARY KEY NOT NULL, expires INTEGER NOT NULL,
  principal TEXT COLLATE NOCASE NOT NULL, active TEXT COLLATE NOCASE NOT NULL,
  protocol TEXT NOT NULL, identity TEXT NOT NULL, sealed BLOB NOT NULL);
CREATE INDEX IF NOT EXISTS browser_expiry ON browser_sessions(expires);

CREATE TABLE IF NOT EXISTS push_key(id INTEGER PRIMARY KEY CHECK(id=1), sealed BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS push_devices(
 session BLOB PRIMARY KEY REFERENCES browser_sessions(digest) ON DELETE CASCADE,
 endpoint BLOB UNIQUE NOT NULL, sealed BLOB NOT NULL, revision TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS push_cursors(
 session BLOB REFERENCES push_devices(session) ON DELETE CASCADE,
 scope TEXT NOT NULL, cursor TEXT NOT NULL, PRIMARY KEY(session,scope));
CREATE TABLE IF NOT EXISTS outbox(
 account TEXT, draft TEXT, session BLOB NOT NULL REFERENCES browser_sessions(digest) ON DELETE CASCADE,
 due INTEGER NOT NULL, state TEXT NOT NULL, subject TEXT, recipients TEXT, payload BLOB, note TEXT,
 PRIMARY KEY(account,draft));
CREATE INDEX IF NOT EXISTS outbox_due ON outbox(state,due);
