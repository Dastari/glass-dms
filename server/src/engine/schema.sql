PRAGMA journal_mode=WAL;
CREATE TABLE IF NOT EXISTS domains(name TEXT PRIMARY KEY, enabled INTEGER NOT NULL DEFAULT 1, dkim BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS accounts(email TEXT PRIMARY KEY, domain TEXT NOT NULL REFERENCES domains(name), hash TEXT NOT NULL, description TEXT NOT NULL DEFAULT '', quota INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS local_redirects(
 source TEXT PRIMARY KEY REFERENCES accounts(email) ON DELETE CASCADE,
 target TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
 CHECK(source<>target));
CREATE TABLE IF NOT EXISTS aliases(address TEXT PRIMARY KEY, email TEXT NOT NULL REFERENCES accounts(email));
CREATE TABLE IF NOT EXISTS boxes(id INTEGER PRIMARY KEY AUTOINCREMENT,email TEXT NOT NULL REFERENCES accounts(email),name TEXT NOT NULL,next INTEGER NOT NULL DEFAULT 1,subscribed INTEGER NOT NULL DEFAULT 1, UNIQUE(email,name));
CREATE TABLE IF NOT EXISTS letters(id INTEGER PRIMARY KEY AUTOINCREMENT,box INTEGER NOT NULL REFERENCES boxes(id) ON DELETE CASCADE,uid INTEGER NOT NULL, flags TEXT NOT NULL,received INTEGER NOT NULL DEFAULT(unixepoch()),raw BLOB NOT NULL, UNIQUE(box,uid));
CREATE TABLE IF NOT EXISTS spool(id INTEGER PRIMARY KEY AUTOINCREMENT,sender TEXT NOT NULL,rcpt TEXT NOT NULL,raw BLOB NOT NULL, created INTEGER NOT NULL DEFAULT(unixepoch()), retry INTEGER NOT NULL DEFAULT(unixepoch()), attempts INTEGER NOT NULL DEFAULT 0);
-- One SMTP submission can leave several independently retried recipients.
-- Keep the batch id stable even when its first recipient has been delivered.
CREATE INDEX IF NOT EXISTS spool_owner ON spool(lower(sender),id);
CREATE TABLE IF NOT EXISTS spool_message(
 id INTEGER PRIMARY KEY REFERENCES spool(id) ON DELETE CASCADE,
 batch INTEGER NOT NULL, subject TEXT NOT NULL, reserved INTEGER NOT NULL DEFAULT 0);
CREATE TRIGGER IF NOT EXISTS spool_reservation AFTER UPDATE OF retry ON spool BEGIN
 UPDATE spool_message SET reserved=(new.attempts=old.attempts AND new.retry>unixepoch()) WHERE id=new.id;
END;
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS sources(
 id INTEGER PRIMARY KEY AUTOINCREMENT,email TEXT NOT NULL REFERENCES accounts(email),
 host TEXT NOT NULL,username TEXT NOT NULL,remote TEXT NOT NULL,local TEXT NOT NULL,
 secret BLOB NOT NULL,revision TEXT NOT NULL,due INTEGER NOT NULL DEFAULT 0,
 last_ok INTEGER,problem INTEGER NOT NULL DEFAULT 0,
 UNIQUE(email,host,username,remote));
CREATE TABLE IF NOT EXISTS pulled(
 source INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
 generation INTEGER NOT NULL,uid INTEGER NOT NULL, PRIMARY KEY(source,generation,uid));
CREATE TABLE IF NOT EXISTS flag_changes (
  version INTEGER PRIMARY KEY AUTOINCREMENT,
  letter INTEGER NOT NULL UNIQUE REFERENCES letters(id) ON DELETE CASCADE
);
CREATE TRIGGER IF NOT EXISTS changed_flags AFTER UPDATE OF flags ON letters WHEN old.flags<>new.flags
BEGIN
  INSERT OR REPLACE INTO flag_changes(letter) VALUES(new.id);
END;
CREATE TABLE IF NOT EXISTS pulled_pop(
 source INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
 uidl TEXT NOT NULL, occurrence INTEGER NOT NULL,
 PRIMARY KEY(source,uidl,occurrence));
CREATE TABLE IF NOT EXISTS sts_cache(
 domain TEXT PRIMARY KEY, policy_id TEXT NOT NULL, body TEXT NOT NULL, expires INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS user_preferences(
 email TEXT PRIMARY KEY REFERENCES accounts(email) ON DELETE CASCADE,
 appearance BLOB NOT NULL);

-- A subscription is to a mailbox name. LSUB retains a deleted name until
-- UNSUBSCRIBE, but LIST only enumerates actual mailboxes and ancestors.
CREATE TABLE IF NOT EXISTS missing_subscriptions(
 email TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
 name TEXT NOT NULL, PRIMARY KEY(email,name));
CREATE TRIGGER IF NOT EXISTS subscription_recreated AFTER INSERT ON boxes BEGIN
 DELETE FROM missing_subscriptions WHERE email=new.email AND name=new.name;
END;
CREATE TRIGGER IF NOT EXISTS subscription_renamed AFTER UPDATE OF name ON boxes
WHEN EXISTS (SELECT 1 FROM missing_subscriptions WHERE email=new.email AND name=new.name)
BEGIN
 UPDATE boxes SET subscribed=1 WHERE id=new.id;
 DELETE FROM missing_subscriptions WHERE email=new.email AND name=new.name;
END;

-- A standalone account is both a login and a mailbox. Additional hosted
-- mailboxes have protocol credentials, but never a second web identity.
CREATE TABLE IF NOT EXISTS login_users(
 email TEXT PRIMARY KEY, hash TEXT NOT NULL, description TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS mailbox_owners(
 email TEXT PRIMARY KEY REFERENCES accounts(email) ON DELETE CASCADE,
 owner TEXT NOT NULL CHECK(owner<>email));
CREATE INDEX IF NOT EXISTS owned_mailboxes ON mailbox_owners(owner);
CREATE TABLE IF NOT EXISTS domain_grants(
 owner TEXT NOT NULL, domain TEXT NOT NULL REFERENCES domains(name) ON DELETE CASCADE,
 PRIMARY KEY(owner,domain));
CREATE TABLE IF NOT EXISTS suspended_accounts(email TEXT PRIMARY KEY);
DROP VIEW IF EXISTS enabled_mailboxes;
DROP VIEW IF EXISTS login_identities;
CREATE VIEW IF NOT EXISTS accessible_accounts AS
 SELECT a.*, (d.enabled AND NOT EXISTS (
   SELECT 1 FROM suspended_accounts s WHERE s.email=a.email OR s.email=m.owner
 )) AS enabled FROM accounts a JOIN domains d ON d.name=a.domain
 LEFT JOIN mailbox_owners m ON m.email=a.email;
CREATE VIEW login_identities AS
 SELECT email, hash, 1 AS independent, NOT EXISTS(SELECT 1 FROM suspended_accounts s WHERE s.email=l.email) AS enabled FROM login_users l
 UNION ALL
 SELECT email, hash, 0, enabled FROM accessible_accounts a
 WHERE NOT EXISTS (SELECT 1 FROM mailbox_owners m WHERE m.email=a.email);
CREATE VIEW IF NOT EXISTS enabled_mailboxes AS
 SELECT a.email,a.domain,g.owner FROM accessible_accounts a
 LEFT JOIN mailbox_owners m ON m.email=a.email
 JOIN domain_grants g ON g.owner=coalesce(m.owner,a.email) AND g.domain=a.domain AND a.enabled=1;

-- Seed the previous standalone accounts exactly once. Restarting must
-- never restore permissions that an administrator explicitly revoked.
SAVEPOINT migrate_grants;
CREATE TABLE IF NOT EXISTS ownership_migrations(version INTEGER PRIMARY KEY);
INSERT OR IGNORE INTO domain_grants(owner,domain)
 SELECT email,domain FROM accounts
 WHERE NOT EXISTS (SELECT 1 FROM ownership_migrations WHERE version=1);
INSERT OR IGNORE INTO ownership_migrations VALUES(1);
RELEASE migrate_grants;
CREATE TRIGGER IF NOT EXISTS standalone_grant AFTER INSERT ON accounts BEGIN
 INSERT INTO domain_grants(owner,domain) VALUES(new.email,new.domain);
END;
CREATE TRIGGER IF NOT EXISTS owned_grant AFTER INSERT ON mailbox_owners BEGIN
 DELETE FROM domain_grants WHERE owner=new.email;
END;
CREATE TRIGGER IF NOT EXISTS unique_alias BEFORE INSERT ON aliases
WHEN EXISTS(SELECT 1 FROM login_users WHERE email=new.address)
 OR EXISTS(SELECT 1 FROM accounts WHERE email=new.address)
BEGIN SELECT RAISE(ABORT,'address in use'); END;
CREATE TRIGGER IF NOT EXISTS unique_account BEFORE INSERT ON accounts
WHEN EXISTS(SELECT 1 FROM login_users WHERE email=new.email)
 OR EXISTS(SELECT 1 FROM aliases WHERE address=new.email)
BEGIN SELECT RAISE(ABORT,'address in use'); END;
CREATE TRIGGER IF NOT EXISTS unique_login BEFORE INSERT ON login_users
WHEN EXISTS(SELECT 1 FROM accounts WHERE email=new.email)
 OR EXISTS(SELECT 1 FROM aliases WHERE address=new.email)
BEGIN SELECT RAISE(ABORT,'address in use'); END;

-- Keep authentication provenance separate from MIME, including on IMAP APPEND.
CREATE TABLE IF NOT EXISTS authenticated_senders(
 letter INTEGER PRIMARY KEY REFERENCES letters(id) ON DELETE CASCADE,
 domain TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS mailbox_sender_logos(
 email TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
 domain TEXT NOT NULL, png BLOB NOT NULL, PRIMARY KEY(email,domain));

-- Empty mailbox is the login-wide block list. The physical mailbox key is
-- independent of credentials and distinct for external IMAP and POP.
CREATE TABLE IF NOT EXISTS mailbox_behaviour(
 owner TEXT NOT NULL, mailbox TEXT NOT NULL, move_blocked INTEGER NOT NULL,
 move_spam INTEGER NOT NULL, delete_blocked INTEGER NOT NULL,
 PRIMARY KEY(owner,mailbox), CHECK(NOT(move_blocked AND delete_blocked)));
CREATE TABLE IF NOT EXISTS blocked_senders(
 owner TEXT NOT NULL, mailbox TEXT NOT NULL, address TEXT NOT NULL, created INTEGER NOT NULL DEFAULT(unixepoch()),
 PRIMARY KEY(owner,mailbox,address));

CREATE TABLE IF NOT EXISTS arrival_rules(
 owner TEXT NOT NULL, mailbox TEXT NOT NULL, revision INTEGER NOT NULL,
 config TEXT NOT NULL, active INTEGER NOT NULL,
 PRIMARY KEY(owner,mailbox));
CREATE TABLE IF NOT EXISTS rule_jobs(
 letter INTEGER PRIMARY KEY REFERENCES letters(id) ON DELETE CASCADE,
 owner TEXT NOT NULL, revision INTEGER NOT NULL);

-- Only rules explicitly targeting another mailbox get an unattended grant.
CREATE TABLE IF NOT EXISTS rule_grants(
 owner TEXT NOT NULL, mailbox TEXT NOT NULL, email TEXT NOT NULL, protocol TEXT NOT NULL,
 sealed BLOB NOT NULL, PRIMARY KEY(owner,mailbox,email,protocol),
 FOREIGN KEY(owner,mailbox) REFERENCES arrival_rules(owner,mailbox) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS safe_senders(
 owner TEXT NOT NULL, mailbox TEXT NOT NULL,address TEXT NOT NULL,
 PRIMARY KEY(owner,mailbox,address));
CREATE TABLE IF NOT EXISTS dispatched_jobs(
 letter INTEGER PRIMARY KEY REFERENCES rule_jobs(letter) ON DELETE CASCADE);

-- Metadata only. Never store message content, credentials or AI inputs here.
CREATE TABLE IF NOT EXISTS activity(
 id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL DEFAULT(unixepoch()),
 mailbox TEXT NOT NULL DEFAULT '',event TEXT NOT NULL,detail TEXT NOT NULL DEFAULT '',
 bytes INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS activity_time ON activity(at DESC,id DESC);
CREATE TRIGGER IF NOT EXISTS activity_insert AFTER INSERT ON letters BEGIN
 INSERT INTO activity(mailbox,event,bytes) SELECT email,'Message stored',length(new.raw) FROM boxes WHERE id=new.box;
END;
CREATE TRIGGER IF NOT EXISTS activity_remove BEFORE DELETE ON letters BEGIN
 INSERT INTO activity(mailbox,event,bytes) SELECT email,'Message removed',length(old.raw) FROM boxes WHERE id=old.box;
END;
CREATE TRIGGER IF NOT EXISTS activity_flags AFTER UPDATE OF flags ON letters WHEN new.flags<>old.flags BEGIN
 INSERT INTO activity(mailbox,event) SELECT email,'Flags changed' FROM boxes WHERE id=new.box;
END;
CREATE TRIGGER IF NOT EXISTS activity_queue AFTER INSERT ON spool BEGIN
 INSERT INTO activity(mailbox,event,bytes) VALUES(new.sender,'Outbound queued',length(new.raw));
END;
CREATE TRIGGER IF NOT EXISTS activity_retry AFTER UPDATE OF attempts ON spool WHEN new.attempts<>old.attempts BEGIN
 INSERT INTO activity(mailbox,event,detail,bytes) VALUES(new.sender,CASE WHEN new.attempts>=12 THEN 'Outbound held' WHEN new.attempts=0 THEN 'Outbound requeued' ELSE 'Outbound deferred' END,'Attempts '||new.attempts,length(new.raw));
END;
CREATE TRIGGER IF NOT EXISTS activity_rules AFTER INSERT ON arrival_rules BEGIN
 INSERT INTO activity(mailbox,event,detail) VALUES(new.owner,'Rules saved','Revision '||new.revision);
END;
CREATE TRIGGER IF NOT EXISTS activity_rule_change AFTER UPDATE ON arrival_rules BEGIN
 INSERT INTO activity(mailbox,event,detail) VALUES(new.owner,'Rules saved','Revision '||new.revision);
END;
CREATE TRIGGER IF NOT EXISTS activity_account AFTER INSERT ON accounts BEGIN
 INSERT INTO activity(mailbox,event) VALUES(new.email,'Mailbox created');
END;
CREATE TRIGGER IF NOT EXISTS activity_account_removed AFTER DELETE ON accounts BEGIN
 INSERT INTO activity(mailbox,event) VALUES(old.email,'Mailbox deleted');
END;
CREATE TRIGGER IF NOT EXISTS activity_domain AFTER UPDATE OF enabled ON domains BEGIN
 INSERT INTO activity(event,detail) VALUES(CASE WHEN new.enabled THEN 'Domain enabled' ELSE 'Domain disabled' END,new.name);
END;

CREATE TABLE IF NOT EXISTS app_passwords(
 id TEXT PRIMARY KEY, digest BLOB UNIQUE NOT NULL,
 email TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
 owner TEXT NOT NULL, label TEXT NOT NULL, protocols TEXT NOT NULL,
 created INTEGER NOT NULL DEFAULT(unixepoch()), last_used INTEGER, last_protocol TEXT);
CREATE INDEX IF NOT EXISTS devices_by_owner ON app_passwords(owner,email);
CREATE TRIGGER IF NOT EXISTS reset_mail_devices AFTER UPDATE OF hash ON accounts BEGIN
 DELETE FROM app_passwords WHERE email=new.email OR owner=new.email;
END;
CREATE TRIGGER IF NOT EXISTS reset_login_devices AFTER UPDATE OF hash ON login_users BEGIN
 DELETE FROM app_passwords WHERE owner=new.email;
END;
CREATE TRIGGER IF NOT EXISTS remove_login_devices AFTER DELETE ON login_users BEGIN
 DELETE FROM app_passwords WHERE owner=old.email;
END;
CREATE TRIGGER IF NOT EXISTS remove_owner_devices AFTER DELETE ON accounts BEGIN
 DELETE FROM app_passwords WHERE owner=old.email;
END;
CREATE TABLE IF NOT EXISTS import_jobs(
 source INTEGER PRIMARY KEY REFERENCES sources(id) ON DELETE CASCADE,
 state TEXT NOT NULL DEFAULT 'queued', total INTEGER, generation INTEGER,
 started INTEGER NOT NULL DEFAULT(unixepoch()), finished INTEGER);
