//! SQLCipher store provisioning. Only startup may convert legacy plaintext.
use super::*;
use openssl::{hash::MessageDigest, pkey::PKey, sign::Signer};
use std::{fs, io::Read, path::Path as FilePath};

fn key(file: &str) -> Result<String> {
    let name = FilePath::new(file)
        .file_name()
        .and_then(|n| n.to_str())
        .context("store name")?;
    let root = PKey::hmac(&config::key()?)?;
    let mut mac = Signer::new(MessageDigest::sha256(), &root)?;
    mac.update(b"glass-mail/sqlcipher/v1/")?;
    mac.update(name.as_bytes())?;
    let hex: String = mac
        .sign_to_vec()?
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(format!("x'{hex}'"))
}

pub fn open(file: &str) -> Result<Connection> {
    let db = Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    unlock(&db, file)?;
    Ok(db)
}

fn unlock(db: &Connection, file: &str) -> Result<()> {
    db.pragma_update(None, "key", key(file)?)?;
    let version: String = db.query_row("PRAGMA cipher_version", [], |r| r.get(0))?;
    ensure!(version.starts_with("4."), "SQLCipher 4 required");
    db.busy_timeout(Duration::from_secs(10))?;
    db.execute_batch(
        "PRAGMA temp_store=MEMORY; PRAGMA foreign_keys=ON; SELECT count(*) FROM sqlite_schema;",
    )?;
    Ok(())
}

pub fn options(file: &str) -> Result<sqlx::sqlite::SqliteConnectOptions> {
    use sqlx::ConnectOptions;
    Ok(sqlx::sqlite::SqliteConnectOptions::new()
        .filename(file)
        .pragma("key", format!("\"{}\"", key(file)?))
        .pragma("temp_store", "MEMORY")
        .disable_statement_logging())
}

pub fn attach(db: &Connection, file: &str) -> Result<()> {
    db.execute(
        "ATTACH DATABASE ? AS cache KEY ?",
        params![file, key(file)?],
    )?;
    Ok(())
}

fn verify(db: &Connection) -> Result<()> {
    ensure!(
        !db.prepare("PRAGMA cipher_integrity_check")?.exists([])?,
        "cipher integrity failed"
    );
    ensure!(
        db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? == "ok",
        "database integrity failed"
    );
    ensure!(
        !db.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "orphaned records"
    );
    Ok(())
}

fn sync(path: &FilePath) -> Result<()> {
    fs::File::open(path)?.sync_all()?;
    Ok(())
}

// Run offline. Work on the same filesystem and replace a store only after
// verifying all its tables and syncing an independent encrypted rollback copy.
pub(crate) fn migrate(file: &str) -> Result<()> {
    let p = FilePath::new(file);
    let dir = p.parent().context("data directory")?;
    let mut header = [0u8; 16];
    if !p.try_exists()? {
        let db = Connection::open(file)?;
        unlock(&db, file)?;
        db.execute_batch("PRAGMA user_version=1")?;
        return Ok(());
    }
    fs::File::open(p)?.read_exact(&mut header)?;
    if &header != b"SQLite format 3\0" {
        open(file)?;
        return Ok(());
    }
    let db = Connection::open(p)?;
    db.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA synchronous=FULL;")?;
    ensure!(
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r
            .get::<_, i64>(0))?
            == 0,
        "stop other database writers"
    );
    ensure!(
        db.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get::<_, String>(0))? == "delete",
        "stop other database readers"
    );
    if db.table_exists(None, "domains")? {
        for row in db
            .prepare("SELECT name,dkim FROM domains")?
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })?
        {
            let (name, dkim) = row?;
            if dkim.first() == Some(&1) {
                config::open(format!("dkim/{name}").as_bytes(), &dkim)?;
            }
        }
    }
    let backup = dir.join("pre-split-v1");
    fs::create_dir_all(&backup)?;
    let snapshot = backup.join(p.file_name().unwrap());
    let stage = dir.join(format!(".{}.migrating", Uuid::new_v4()));
    let target = stage.to_str().context("stage path")?;
    attach_export(&db, target, file)?;
    drop(db);
    let check = Connection::open(&stage)?;
    unlock(&check, file)?;
    verify(&check)?;
    drop(check);
    sync(&stage)?;
    let tmp = backup.join(format!(".{}", Uuid::new_v4()));
    fs::copy(&stage, &tmp)?;
    sync(&tmp)?;
    fs::rename(tmp, &snapshot)?;
    sync(&backup)?;
    fs::rename(stage, p)?;
    sync(dir)?;
    Ok(())
}

fn attach_export(db: &Connection, target: &str, file: &str) -> Result<()> {
    db.execute(
        "ATTACH DATABASE ? AS sealed KEY ?",
        params![target, key(file)?],
    )?;
    db.execute_batch("BEGIN EXCLUSIVE; SELECT sqlcipher_export('sealed');")?;
    for setting in ["user_version", "application_id"] {
        let n: i64 = db.pragma_query_value(None, setting, |r| r.get(0))?;
        db.execute_batch(&format!("PRAGMA sealed.{setting}={n}"))?;
    }
    let tables = db
        .prepare("SELECT name FROM main.sqlite_schema WHERE type='table'")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for name in tables {
        let name = name.replace('"', "\"\"");
        compare(
            db,
            &format!("SELECT * FROM main.\"{name}\" ORDER BY rowid"),
            &format!("SELECT * FROM sealed.\"{name}\" ORDER BY rowid"),
            &[],
        )?;
    }
    db.execute_batch("COMMIT; DETACH DATABASE sealed;")?;
    Ok(())
}

// Compare complete BLOBs in row order without materializing an EXCEPT
// temporary table containing another copy of the entire mail store.
fn compare(
    db: &Connection,
    source: &str,
    target: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<()> {
    let mut left = db.prepare(source)?;
    let mut right = db.prepare(target)?;
    let columns = left.column_count();
    ensure!(columns == right.column_count());
    let mut a = left.query(args)?;
    let mut b = right.query(args)?;
    loop {
        match (a.next()?, b.next()?) {
            (Some(x), Some(y)) => {
                for i in 0..columns {
                    ensure!(x.get_ref(i)? == y.get_ref(i)?, "migration value mismatch");
                }
            }
            (None, None) => return Ok(()),
            _ => bail!("migration row count mismatch"),
        }
    }
}

const TABLES: &[&str] = &[
    "messages",
    "message_checks",
    "folder_cache",
    "retrieved",
    "folders",
    "draft_files",
    "submissions",
    "drafts",
    "decisions",
    "linked_mailboxes",
    "mailbox_preferences",
];
fn column(table: &str) -> &'static str {
    if table == "linked_mailboxes" {
        "owner"
    } else {
        "account"
    }
}

fn resolve(registry: &Connection, owner: &str) -> Result<String> {
    ensure!(!owner.is_empty());
    let lookup = || {
        registry
            .query_row("SELECT id FROM stores WHERE owner=?", [owner], |r| {
                r.get::<_, String>(0)
            })
            .optional()
    };
    let dir = FilePath::new(registry.path().context("registry")?)
        .parent()
        .context("data directory")?
        .join("accounts");
    let filename = |id: &str| -> Result<String> {
        Ok(dir
            .join(format!("{}.sqlite", Uuid::parse_str(id)?))
            .to_str()
            .context("account path")?
            .to_owned())
    };
    if let Some(id) = lookup()? {
        let file = filename(&id)?;
        ensure!(FilePath::new(&file).is_file(), "missing account database");
        return Ok(file);
    }
    let tx =
        rusqlite::Transaction::new_unchecked(registry, rusqlite::TransactionBehavior::Immediate)?;
    if let Some(id) = lookup()? {
        return filename(&id);
    }
    let id = Uuid::new_v4().to_string();
    let file = filename(&id)?;
    fs::create_dir_all(&dir)?;
    let store = Connection::open(&file)?;
    unlock(&store, &file)?;
    store.execute_batch(include_str!("schema.sql"))?;
    drop(store);
    sync(&dir)?;
    tx.execute("INSERT INTO stores VALUES(?,?)", params![owner, id])?;
    tx.commit()?;
    Ok(file)
}
pub fn account_file(owner: &str) -> Result<String> {
    resolve(&db()?, owner)
}
pub fn account(owner: &str) -> Result<Connection> {
    open(&account_file(owner)?)
}

fn split(registry: &Connection) -> Result<()> {
    registry.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS stores(owner TEXT PRIMARY KEY,id TEXT NOT NULL UNIQUE);")?;
    let files = registry
        .prepare("SELECT owner FROM stores")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for owner in files {
        open(&resolve(registry, &owner)?)?.execute_batch(include_str!("schema.sql"))?;
    }
    if !registry.table_exists(None, "messages")? {
        return Ok(());
    }
    let union = TABLES
        .iter()
        .filter(|t| registry.table_exists(None, **t).unwrap_or(true))
        .map(|t| format!("SELECT {} FROM {t}", column(t)))
        .collect::<Vec<_>>()
        .join(" UNION ");
    let owners = registry
        .prepare(&union)?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // Keep every source row until all destination transactions are durable.
    for owner in owners {
        let file = resolve(registry, &owner)?;
        attach(registry, &file)?;
        let tx = registry.unchecked_transaction()?;
        for t in TABLES {
            if !tx.table_exists(None, *t)? {
                continue;
            }
            let c = column(t);
            tx.execute(
                &format!("INSERT OR IGNORE INTO cache.{t} SELECT * FROM main.{t} WHERE {c}=?"),
                [&owner],
            )?;
            let order:String=tx.query_row("SELECT group_concat(name,',') FROM (SELECT name FROM pragma_table_info(?) WHERE pk>0 ORDER BY pk)",[t],|r|r.get(0))?;
            compare(
                &tx,
                &format!("SELECT * FROM main.{t} WHERE {c}=? ORDER BY {order}"),
                &format!("SELECT * FROM cache.{t} WHERE {c}=? ORDER BY {order}"),
                &[&owner],
            )?;
        }
        tx.commit()?;
        registry.execute_batch("DETACH DATABASE cache")?;
        verify(&open(&file)?)?;
    }
    let tx = registry.unchecked_transaction()?;
    for t in TABLES.iter().rev() {
        tx.execute_batch(&format!("DROP TABLE IF EXISTS main.{t}"))?;
    }
    tx.commit()?;
    registry.execute_batch("VACUUM")?;
    Ok(())
}

pub fn initialize() -> Result<()> {
    config::key()?;
    let marker = FilePath::new(&path()).with_file_name("sqlcipher-v1");
    if marker.try_exists()? {
        // Never recreate missing stores or accept a plaintext replacement.
        if engine::enabled() {
            open(&engine::file())?;
        }
        open(&path())?;
    } else {
        if engine::enabled() {
            migrate(&engine::file())?;
        }
        migrate(&path())?;
    }
    split(&db()?)?;
    if !marker.try_exists()? {
        fs::write(&marker, "SQLCipher 4\n")?;
        sync(&marker)?;
        sync(marker.parent().context("data directory")?)?;
    }
    Ok(())
}

pub fn check(revoke: bool) -> Result<()> {
    let registry = db()?;
    verify(&registry)?;
    if engine::enabled() {
        verify(&engine::store()?)?;
    }
    let mut stmt = registry.prepare("SELECT owner FROM stores")?;
    let mut count = 0;
    for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
        verify(&open(&resolve(&registry, &row?)?)?)?;
        count += 1;
    }
    if revoke && registry.table_exists(None, "browser_sessions")? {
        registry.execute_batch("BEGIN IMMEDIATE; DELETE FROM browser_sessions; DELETE FROM browser_signing_key; COMMIT;")?;
    }
    println!("Verified SQLCipher storage including {count} account databases");
    Ok(())
}

pub fn move_preferences(mail: &Connection) -> Result<()> {
    let users = mail
        .prepare("SELECT email,appearance FROM user_preferences")?
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (email, data) in users {
        let owner = format!("[{}, {}, {}]", json!(host()), json!("imap"), json!(email));
        let target = account(&owner)?;
        target.execute(
            "INSERT OR IGNORE INTO user_preferences VALUES(?,?)",
            params![email, data],
        )?;
        ensure!(
            target
                .prepare("SELECT 1 FROM user_preferences WHERE email=? AND appearance=?")?
                .exists(params![email, data])?
        );
        mail.execute("DELETE FROM user_preferences WHERE email=?", [email])?;
    }
    Ok(())
}

#[test]
fn migrate_split_restore_and_reject_substitution() -> Result<()> {
    let dir = env::temp_dir().join(format!("migration-{}", Uuid::new_v4()));
    fs::create_dir(&dir)?;
    let path = dir.join("cache.sqlite");
    let file = path.to_str().unwrap();
    let legacy = Connection::open(file)?;
    legacy.execute_batch(include_str!("schema.sql"))?;
    legacy.execute_batch("CREATE TABLE seq(id INTEGER PRIMARY KEY AUTOINCREMENT); INSERT INTO seq DEFAULT VALUES; DELETE FROM seq; INSERT INTO drafts VALUES('a','1','private draft one'),('b','1','private draft two'); INSERT INTO messages VALUES('b','Inbox','pop','42','{}',X'00FA'); INSERT INTO message_checks VALUES('b','Inbox','pop','42','Jev','{}');")?;
    drop(legacy);
    migrate(file)?;
    migrate(file)?;
    let db = open(file)?;
    split(&db)?;
    split(&db)?;
    let a = resolve(&db, "a")?;
    let b = resolve(&db, "b")?;
    ensure!(a != b);
    ensure!(!db.table_exists(None, "drafts")?);
    for (store, text) in [(&a, "private draft one"), (&b, "private draft two")] {
        let conn = open(store)?;
        ensure!(
            conn.query_row("SELECT content FROM drafts", [], |r| r.get::<_, String>(0))? == text
        );
        ensure!(conn.query_row("SELECT count(*) FROM drafts", [], |r| r.get::<_, i64>(0))? == 1);
        ensure!(
            !fs::read(store)?
                .windows(text.len())
                .any(|w| w == text.as_bytes())
        );
    }
    let other = Connection::open(&a)?;
    ensure!(unlock(&other, &b).is_err());
    drop(other);
    let backup = dir.join("pre-split-v1/cache.sqlite");
    let restored = open(backup.to_str().unwrap())?;
    ensure!(restored.query_row("SELECT count(*) FROM drafts", [], |r| r.get::<_, i64>(0))? == 2);
    ensure!(
        restored.query_row(
            "SELECT seq FROM sqlite_sequence WHERE name='seq'",
            [],
            |r| r.get::<_, i64>(0)
        )? == 1
    );
    ensure!(
        open(&b)?.query_row("SELECT raw FROM messages", [], |r| r.get::<_, Vec<u8>>(0))?
            == [0, 250]
    );
    drop(restored);
    drop(db);
    fs::remove_dir_all(dir)?;
    Ok(())
}

// Retire the principal's stores and any provider caches nested under it.
// Only remove local link records from other users. Never contact providers.
pub(crate) fn forget_account(email: &str) -> Result<()> {
    let registry = db()?;
    let dir = FilePath::new(registry.path().context("registry")?)
        .parent()
        .context("directory")?
        .join("accounts");
    let tx = registry.unchecked_transaction()?;
    let rows = tx
        .prepare("SELECT owner,id FROM stores")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut retired = Vec::new();
    for (owner, id) in rows {
        let Ok(scope) = serde_json::from_str::<Vec<String>>(&owner) else {
            continue;
        };
        let parent = if scope.first().is_some_and(|s| s == "provider") && scope.len() > 3 {
            scope
                .get(1)
                .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
        } else {
            None
        };
        let address = parent.as_ref().unwrap_or(&scope).get(2);
        let path = dir.join(format!("{}.sqlite", Uuid::parse_str(&id)?));
        if address.is_some_and(|s| s == email) {
            tx.execute("DELETE FROM stores WHERE owner=?", [owner])?;
            retired.push(path);
        } else if parent.is_none() {
            let cache = open(path.to_str().context("cache")?)?;
            cache.execute("DELETE FROM linked_mailboxes AS l WHERE email=? AND NOT EXISTS(SELECT 1 FROM linked_servers s WHERE s.owner=l.owner AND s.email=l.email AND s.protocol=l.protocol)",[email])?;
        }
    }
    tx.commit()?;
    for file in retired {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let path = format!("{}{suffix}", file.display());
            if let Err(e) = fs::remove_file(path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!("Failed to remove retired account file: {}", e.kind());
            }
        }
    }
    Ok(())
}
