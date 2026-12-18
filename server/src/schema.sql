    PRAGMA journal_mode=WAL;
    CREATE TABLE IF NOT EXISTS messages(
      account TEXT, folder TEXT, generation TEXT, uid TEXT, summary TEXT, raw BLOB,
      PRIMARY KEY(account,folder,generation,uid));
    CREATE TABLE IF NOT EXISTS message_checks(account TEXT, folder TEXT, generation TEXT, uid TEXT, provider TEXT, result TEXT,
      PRIMARY KEY(account,folder,generation,uid,provider),
      FOREIGN KEY(account,folder,generation,uid) REFERENCES messages(account,folder,generation,uid) ON DELETE CASCADE ON UPDATE CASCADE);
    CREATE TABLE IF NOT EXISTS folder_cache(account TEXT PRIMARY KEY, listing TEXT);
    CREATE TABLE IF NOT EXISTS retrieved(account TEXT, uid TEXT, PRIMARY KEY(account,uid));
    CREATE TABLE IF NOT EXISTS folders(account TEXT, folder TEXT, PRIMARY KEY(account,folder));
    CREATE TABLE IF NOT EXISTS draft_files(account TEXT,draft TEXT,id TEXT,filename TEXT,body BLOB,PRIMARY KEY(account,draft,id));
    CREATE TABLE IF NOT EXISTS submissions(account TEXT, draft TEXT, warning TEXT, PRIMARY KEY(account,draft));
    CREATE TABLE IF NOT EXISTS drafts(account TEXT, id TEXT, content TEXT, PRIMARY KEY(account,id));
CREATE TABLE IF NOT EXISTS decisions(account TEXT,digest TEXT,result TEXT,PRIMARY KEY(account,digest));
CREATE TABLE IF NOT EXISTS linked_mailboxes(
  owner TEXT NOT NULL, email TEXT COLLATE NOCASE NOT NULL, protocol TEXT NOT NULL,
  salt BLOB NOT NULL, nonce BLOB NOT NULL, ciphertext BLOB NOT NULL, tag BLOB NOT NULL,
  PRIMARY KEY(owner,email,protocol));
CREATE TABLE IF NOT EXISTS mailbox_preferences(account TEXT PRIMARY KEY,sealed BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS user_preferences(email TEXT PRIMARY KEY,appearance BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS sent_recipients(
  account TEXT NOT NULL, message_id TEXT NOT NULL, contacts TEXT NOT NULL,
  PRIMARY KEY(account,message_id));
CREATE TABLE IF NOT EXISTS linked_servers(
 owner TEXT NOT NULL,email TEXT COLLATE NOCASE NOT NULL,protocol TEXT NOT NULL,
 server TEXT NOT NULL,username TEXT NOT NULL,smtp TEXT NOT NULL,
 PRIMARY KEY(owner,email,protocol));
CREATE TABLE IF NOT EXISTS message_sort_keys(
  account TEXT, folder TEXT, generation TEXT, uid INTEGER,
  sender TEXT NOT NULL, recipient TEXT NOT NULL, subject TEXT NOT NULL,
  PRIMARY KEY(account,folder,generation,uid));
CREATE TABLE IF NOT EXISTS oauth_tokens(
 owner TEXT NOT NULL,email TEXT COLLATE NOCASE NOT NULL,protocol TEXT NOT NULL,
 provider TEXT NOT NULL,sealed BLOB NOT NULL,PRIMARY KEY(owner,email,protocol));
CREATE TABLE IF NOT EXISTS vip_senders(
 account TEXT NOT NULL,address TEXT NOT NULL,PRIMARY KEY(account,address));
CREATE TABLE IF NOT EXISTS incoming_cursor(
 account TEXT PRIMARY KEY, generation INTEGER NOT NULL, next_uid INTEGER NOT NULL);

-- A reconnect replaces the link and revokes grants, even for the same address.
-- Rewrapping the existing credentials after a password change keeps the link.
CREATE TABLE IF NOT EXISTS rule_link_keys(
 owner TEXT NOT NULL, email TEXT COLLATE NOCASE NOT NULL, protocol TEXT NOT NULL,
 token BLOB NOT NULL DEFAULT(randomblob(32)), PRIMARY KEY(owner,email,protocol),
 FOREIGN KEY(owner,email,protocol) REFERENCES linked_mailboxes(owner,email,protocol) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS rule_receipts(
 account TEXT NOT NULL,digest BLOB NOT NULL,expires INTEGER NOT NULL,
 PRIMARY KEY(account,digest));

CREATE TABLE IF NOT EXISTS reaction_preferences(
  email TEXT PRIMARY KEY, confirm_send INTEGER NOT NULL CHECK(confirm_send IN (0,1)));

CREATE TABLE IF NOT EXISTS send_preferences(
  email TEXT PRIMARY KEY, delay INTEGER NOT NULL CHECK(delay IN (0,5,10,20,30)));

CREATE TABLE IF NOT EXISTS swipe_preferences(email TEXT PRIMARY KEY, actions TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS folder_mapping(account TEXT PRIMARY KEY, mapping TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS calendar_categories(
 account TEXT NOT NULL, name TEXT NOT NULL COLLATE NOCASE, color TEXT NOT NULL, PRIMARY KEY(account,name));
CREATE TABLE IF NOT EXISTS organizer(account TEXT, kind TEXT, id TEXT, data TEXT NOT NULL, PRIMARY KEY(account,kind,id));
CREATE TABLE IF NOT EXISTS inbox_badge(account TEXT PRIMARY KEY, unread INTEGER NOT NULL);

CREATE TABLE IF NOT EXISTS dav_sources(
 id TEXT PRIMARY KEY, owner TEXT NOT NULL, email TEXT NOT NULL COLLATE NOCASE,
 protocol TEXT NOT NULL, kind TEXT NOT NULL, label TEXT NOT NULL,
 url TEXT NOT NULL, secret BLOB NOT NULL, UNIQUE(owner,email,protocol,kind,url));
CREATE TRIGGER IF NOT EXISTS unlink_dav AFTER DELETE ON linked_mailboxes BEGIN
 DELETE FROM dav_sources WHERE owner=old.owner AND email=old.email AND protocol=old.protocol;
END;

-- Per-account DAV journal. Retain resource names, never old vCards or event bodies.
CREATE TABLE IF NOT EXISTS dav_changes(
 seq INTEGER PRIMARY KEY, account TEXT NOT NULL, kind TEXT NOT NULL, id TEXT NOT NULL,
 path TEXT, token TEXT UNIQUE NOT NULL DEFAULT(lower(hex(randomblob(16)))));
CREATE INDEX IF NOT EXISTS dav_history ON dav_changes(account,kind,seq);
CREATE TRIGGER IF NOT EXISTS dav_saved AFTER INSERT ON organizer BEGIN
 INSERT INTO dav_changes(account,kind,id,path) VALUES(new.account,new.kind,new.id,json_extract(new.data,'$.davPath'));
END;
CREATE TRIGGER IF NOT EXISTS dav_removed AFTER DELETE ON organizer BEGIN
 INSERT INTO dav_changes(account,kind,id,path) VALUES(old.account,old.kind,old.id,json_extract(old.data,'$.davPath'));
END;
CREATE TRIGGER IF NOT EXISTS dav_expire AFTER INSERT ON dav_changes BEGIN
 DELETE FROM dav_changes WHERE account=new.account AND kind=new.kind
   AND seq<=(SELECT seq FROM dav_changes WHERE account=new.account AND kind=new.kind
             ORDER BY seq DESC LIMIT 1 OFFSET 10000);
END;
