use super::*;
use crate::mailbox_name::encode;
use imap::types::Flag;
use openssl::symm::{Cipher, decrypt_aead, encrypt_aead};
fn key() -> Result<[u8; 32]> {
    std::fs::read(env::var("GLASS_SYNC_KEY_FILE")?)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("sync key"))
}
pub(crate) fn allowed() -> Vec<String> {
    config::get("IMPORT_HOSTS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|h| {
            !h.is_empty()
                && *h != host()
                && h.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b':'))
        })
        .map(str::to_string)
        .collect()
}
pub(crate) fn socket(server: &str, default_port: u16) -> Result<protocol::Socket> {
    ensure!(allowed().iter().any(|h| h == server));
    let (hostname, port) = match server.split_once(':') {
        Some((h, p)) => (h, p.parse()?),
        None => (server, default_port),
    };
    protocol::source_tls_port(hostname, port)
}
fn connect(server: &str, user: &str, pass: &str) -> Result<protocol::Imap> {
    protocol::imap_login(socket(server, 993)?, user, pass)
}
fn context(email: &str, server: &str, user: &str, remote: &str) -> Vec<u8> {
    json!([email, server, user, remote])
        .to_string()
        .into_bytes()
}
pub fn handle(user: &User, d: &Value) -> Result<Value> {
    let db = store()?;
    let email = user.email.to_ascii_lowercase();
    let id = d["id"].as_i64().unwrap_or(0);
    if matches!(field(d, "action"), "add" | "sync") {
        ensure!(ownership::allowed(&db, &email)?, "mailbox disabled");
    }
    match field(d, "action") {
        "add" => {
            let server = field(d, "host");
            let login = field(d, "username").trim();
            let pass = field(d, "secret");
            // Empty remote is reserved for POP's single maildrop. Existing IMAP
            // sources always have a nonempty name bound into the encryption AAD.
            let remote = match d.get("protocol").map(Value::as_str) {
                None | Some(Some("imap")) => {
                    let name = field(d, "remote").trim();
                    ensure!(!name.is_empty());
                    name
                }
                Some(Some("pop")) => "",
                _ => bail!("invalid protocol"),
            };
            ensure!(remote.len() <= 1024 && !remote.chars().any(char::is_control));
            let local = field(d, "local").trim();
            for s in [local, login, pass] {
                ensure!(!s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control))
            }
            ensure!(
                db.query_row(
                    "SELECT count(*) FROM sources WHERE email=?",
                    [&email],
                    |r| r.get::<_, i64>(0)
                )? < 20
            );
            if remote.is_empty() {
                let mut pop = protocol::pop_login(socket(server, 995)?, login, pass)?;
                protocol::pop_ids(&pop.multiline("UIDL")?)?;
                pop.pop_cmd("QUIT")?;
            } else {
                let mut src = connect(server, login, pass)?;
                src.examine(encode(remote))?;
                let _ = src.logout();
            }
            let mut nonce = [0; 12];
            openssl::rand::rand_bytes(&mut nonce)?;
            let mut tag = [0; 16];
            let cipher = encrypt_aead(
                Cipher::aes_256_gcm(),
                &key()?,
                Some(&nonce),
                &context(&email, server, login, remote),
                pass.as_bytes(),
                &mut tag,
            )?;
            let sealed = [nonce.as_slice(), &tag, &cipher].concat();
            db.execute("INSERT INTO sources(email,host,username,remote,local,secret,revision) VALUES(?,?,?,?,?,?,?) ON CONFLICT(email,host,username,remote) DO UPDATE SET secret=excluded.secret,local=excluded.local,revision=excluded.revision,due=0,problem=0",params![email,server,login,remote,local,sealed,Uuid::new_v4().to_string()])?;
        }
        "remove" => {
            ensure!(
                db.execute(
                    "DELETE FROM sources WHERE id=? AND email=?",
                    params![id, email]
                )? == 1
            );
        }
        "sync" => {
            ensure!(
                db.execute(
                    "UPDATE sources SET due=0 WHERE id=? AND email=?",
                    params![id, email]
                )? == 1
            );
        }
        "list" => {}
        _ => bail!("unknown operation"),
    }
    let entries = db.prepare("SELECT id,host,username,remote,local,last_ok,problem,due FROM sources WHERE email=? ORDER BY id")?
        .query_map([email],|r|{
            let remote = r.get::<_,String>(3)?;
            Ok(json!({
                "id":r.get::<_,i64>(0)?, "host":r.get::<_,String>(1)?,
                "username":r.get::<_,String>(2)?, "protocol":if remote.is_empty(){"pop"}else{"imap"},
                "remote":remote,"local":r.get::<_,String>(4)?,
                "last":r.get::<_,Option<i64>>(5)?, "error":r.get::<_,bool>(6)?,
                "queued":r.get::<_,i64>(7)?==0
            }))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"hosts":allowed(),"entries":entries}))
}
fn sync(db: &Connection, id: i64, revision: &str) -> Result<bool> {
    let (email, server, login, remote, local, sealed) = db.query_row(
        "SELECT email,host,username,remote,local,secret FROM sources JOIN enabled_mailboxes USING(email) WHERE id=? AND revision=?",
        params![id, revision],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Vec<u8>>(5)?,
            ))
        },
    )?;
    ensure!(sealed.len() > 28);
    let password = decrypt_aead(
        Cipher::aes_256_gcm(),
        &key()?,
        Some(&sealed[..12]),
        &context(&email, &server, &login, &remote),
        &sealed[28..],
        &sealed[12..28],
    )?;
    let password = std::str::from_utf8(&password)?;
    if remote.is_empty() {
        let mut pop = protocol::pop_login(socket(&server, 995)?, &login, password)?;
        let folder = encode(&local);
        let mut copied = 0;
        let mut more = false;
        for (num, uid, occurrence) in protocol::pop_ids(&pop.multiline("UIDL")?)? {
            if db
                .prepare_cached(
                    "SELECT 1 FROM pulled_pop WHERE source=? AND uidl=? AND occurrence=?",
                )?
                .exists(params![id, uid, occurrence])?
            {
                continue;
            }
            if copied == 100 {
                more = true;
                break;
            }
            let raw = pop.multiline(&format!("RETR {num}"))?;
            let tx = db.unchecked_transaction()?;
            ensure!(tx.prepare("SELECT 1 FROM sources JOIN enabled_mailboxes USING(email) WHERE id=? AND revision=?")?.exists(params![id, revision])?);
            tx.execute(
                "INSERT OR IGNORE INTO boxes(email,name) VALUES(?,?)",
                params![email, folder],
            )?;
            if tx.execute(
                "INSERT OR IGNORE INTO pulled_pop VALUES(?,?,?)",
                params![id, uid, occurrence],
            )? == 1
            {
                if let Some(destination) = behaviour::delivery(&tx, &email, &raw, &folder)? {
                    let target = boxid(&tx, &email, destination)?;
                    let local = insert(&tx, target, &raw, "", None)?;
                    routing::enqueue(&tx, destination, target, local)?;
                }
                copied += 1;
            }
            tx.commit()?;
        }
        pop.pop_cmd("QUIT")?;
        return Ok(more);
    }
    let mut src = connect(&server, &login, password)?;
    let info = src.examine(encode(&remote))?;
    let generation = info.uid_validity.context("missing UIDVALIDITY")?;
    let known = db
        .prepare("SELECT uid FROM pulled WHERE source=? AND generation=?")?
        .query_map(params![id, generation], |r| r.get::<_, u32>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let mut ids = src
        .uid_search("UNDELETED")?
        .into_iter()
        .filter(|uid| !known.contains(uid))
        .collect::<Vec<_>>();
    ids.sort_unstable();
    let folder = encode(&local);
    for &uid in ids.iter().take(100) {
        let result = src.uid_fetch(uid.to_string(), "(UID FLAGS INTERNALDATE BODY.PEEK[])")?;
        let Some(row) = result.iter().find(|m| m.uid == Some(uid)) else {
            continue;
        };
        let raw = row.body().context("no message")?;
        ensure!(raw.len() <= LIMIT);
        let flags = row
            .flags()
            .iter()
            .filter_map(|f| match f {
                Flag::Seen => Some("\\Seen"),
                Flag::Flagged => Some("\\Flagged"),
                Flag::Answered => Some("\\Answered"),
                Flag::Draft => Some("\\Draft"),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        let tx = db.unchecked_transaction()?;
        ensure!(
            tx.prepare("SELECT 1 FROM sources JOIN enabled_mailboxes USING(email) WHERE id=? AND revision=?")?
                .exists(params![id, revision])?
        );
        tx.execute(
            "INSERT OR IGNORE INTO boxes(email,name) VALUES(?,?)",
            params![email, folder],
        )?;
        if tx.execute(
            "INSERT OR IGNORE INTO pulled VALUES(?,?,?)",
            params![id, generation, uid],
        )? == 1
            && let Some(destination) = behaviour::delivery(&tx, &email, raw, &folder)?
        {
            let target = boxid(&tx, &email, destination)?;
            let local = insert(
                &tx,
                target,
                raw,
                &flags,
                row.internal_date().map(|d| d.timestamp()),
            )?;
            routing::enqueue(&tx, destination, target, local)?;
        }
        tx.commit()?;
    }
    let _ = src.logout();
    Ok(ids.len() > 100)
}
fn next() -> Result<bool> {
    let db = store()?;
    let Some((id,rev))=db.query_row("SELECT id,revision FROM sources JOIN enabled_mailboxes USING(email) WHERE due<=unixepoch() ORDER BY due,id LIMIT 1",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?else{return Ok(false)};
    let result = sync(&db, id, &rev);
    let delay = match result {
        Ok(true) => 2,
        Ok(false) => 300,
        Err(_) => 600,
    };
    db.execute("UPDATE sources SET due=unixepoch()+?1,problem=?2,last_ok=CASE WHEN ?2 THEN last_ok ELSE unixepoch() END WHERE id=?3 AND revision=?4",params![delay,result.is_err(),id,rev])?;
    Ok(true)
}
pub fn start() {
    thread::spawn(|| {
        loop {
            if !matches!(next(), Ok(true)) {
                thread::sleep(Duration::from_secs(3))
            }
        }
    });
}
