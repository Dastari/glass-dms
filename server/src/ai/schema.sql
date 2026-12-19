CREATE TABLE IF NOT EXISTS ai_policy(id INTEGER PRIMARY KEY CHECK(id=1), policy TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS ai_consent(
 owner TEXT NOT NULL, mailbox TEXT NOT NULL, scope TEXT NOT NULL,
 PRIMARY KEY(owner,mailbox));
-- UTC aggregates only. Never store subjects, prompts, identities or provider responses here.
CREATE TABLE IF NOT EXISTS ai_usage(
 day TEXT NOT NULL, provider TEXT NOT NULL, region TEXT NOT NULL, kind TEXT NOT NULL,
 requests INTEGER NOT NULL DEFAULT 0, completed INTEGER NOT NULL DEFAULT 0,
 failed INTEGER NOT NULL DEFAULT 0, excluded INTEGER NOT NULL DEFAULT 0,
 cached INTEGER NOT NULL DEFAULT 0, limited INTEGER NOT NULL DEFAULT 0,
 input INTEGER NOT NULL DEFAULT 0, output INTEGER NOT NULL DEFAULT 0,
 unknown INTEGER NOT NULL DEFAULT 0, usd REAL NOT NULL DEFAULT 0,
 last_failure TEXT, failed_at INTEGER,
 PRIMARY KEY(day,provider,region,kind));
