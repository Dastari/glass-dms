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
    if matches!(field(d, "action"), "add" | "sync" | "resume" | "discover") {
        ensure!(ownership::allowed(&db, &email)?, "mailbox disabled");
    }
    match field(d, "action") {
        "discover" => {
            let mut src = connect(
                field(d, "host"),
                field(d, "username").trim(),
                field(d, "secret"),
            )?;
            let names = crate::mail::folders::live(&mut src)?;
            let _ = src.logout();
            return Ok(json!(names));
        }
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
            let once = d["once"] == true;
            let mut folders = vec![(remote.to_owned(), local.to_owned())];
            if remote.is_empty() {
                let mut pop = protocol::pop_login(socket(server, 995)?, login, pass)?;
                protocol::pop_ids(&pop.multiline("UIDL")?)?;
                pop.pop_cmd("QUIT")?;
            } else {
                let mut src = connect(server, login, pass)?;
                if once && let Some(selected) = d["folders"].as_array() {
                    ensure!(!selected.is_empty() && selected.len() <= 200);
                    let names = crate::mail::folders::live(&mut src)?;
                    folders.clear();
                    for value in selected {
                        let row = names
                            .iter()
                            .find(|f| f["name"] == *value)
                            .context("unknown source")?;
                        let name = field(row, "name");
                        ensure!(
                            !name.is_empty()
                                && name.len() <= 1024
                                && !name.chars().any(char::is_control)
                        );
                        let dest = match field(row, "role") {
                            "trash" => "Trash",
                            "junk" => "Junk",
                            "archive" => "Archive",
                            "sent" => "Sent",
                            "drafts" => "Drafts",
                            "inbox" => "INBOX",
                            _ => name,
                        };
                        folders.push((name.to_owned(), dest.to_owned()));
                    }
                } else {
                    src.examine(encode(remote))?;
                }
                let _ = src.logout();
            }
            let tx = rusqlite::Transaction::new_unchecked(
                &db,
                rusqlite::TransactionBehavior::Immediate,
            )?;
            for (remote, local) in folders {
                let mut nonce = [0; 12];
                openssl::rand::rand_bytes(&mut nonce)?;
                let mut tag = [0; 16];
                let cipher = encrypt_aead(
                    Cipher::aes_256_gcm(),
                    &key()?,
                    Some(&nonce),
                    &context(&email, server, login, &remote),
                    pass.as_bytes(),
                    &mut tag,
                )?;
                let sealed = [nonce.as_slice(), &tag, &cipher].concat();

                let existing:Option<(i64,String,Option<String>)>=tx.query_row("SELECT id,local,j.state FROM sources LEFT JOIN import_jobs j ON j.source=id WHERE email=? AND host=? AND username=? AND remote=?",params![email,server,login,remote],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
                if let Some((_, folder, state)) = &existing {
                    ensure!(
                        once == state.is_some()
                            && (!once
                                || *folder == local
                                    && !matches!(state.as_deref(), Some("complete" | "changed"))),
                        "source exists"
                    );
                }
                if existing.is_none() {
                    let count:i64=tx.query_row("SELECT count(*) FROM sources LEFT JOIN import_jobs ON source=id WHERE email=? AND (state IS NOT NULL)=?",params![email,once],|r|r.get(0))?;
                    ensure!(count < if once { 200 } else { 20 }, "source limit");
                }
                let id:i64=tx.query_row("INSERT INTO sources(email,host,username,remote,local,secret,revision) VALUES(?,?,?,?,?,?,?) ON CONFLICT(email,host,username,remote) DO UPDATE SET secret=excluded.secret,local=excluded.local,revision=excluded.revision,due=0,problem=0 RETURNING id",params![email,server,login,remote,local,sealed,Uuid::new_v4().to_string()],|r|r.get(0))?;
                if once {
                    tx.execute("INSERT INTO import_jobs(source) VALUES(?) ON CONFLICT(source) DO UPDATE SET state='queued'",[id])?;
                }
            }
            tx.commit()?;
        }
        "pause" | "resume" => {
            let tx = db.unchecked_transaction()?;
            let pause = d["action"] == "pause";
            ensure!(tx.execute("UPDATE import_jobs SET state=? WHERE source=? AND state NOT IN ('complete','changed') AND source IN(SELECT id FROM sources WHERE email=?)",params![if pause{"paused"}else{"queued"},id,email])?==1);
            tx.execute(
                "UPDATE sources SET revision=?,due=0,problem=0 WHERE id=?",
                params![Uuid::new_v4().to_string(), id],
            )?;
            tx.commit()?;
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
    let entries = db.prepare("SELECT id,host,username,remote,local,last_ok,problem,due,j.state,j.total,
    CASE WHEN j.state IS NOT NULL THEN (SELECT count(*) FROM pulled WHERE source=id)+(SELECT count(*) FROM pulled_pop WHERE source=id) END
    FROM sources LEFT JOIN import_jobs j ON j.source=id WHERE email=? ORDER BY id")?
        .query_map([email],|r|{
            let remote = r.get::<_,String>(3)?;
            Ok(json!({
                "id":r.get::<_,i64>(0)?, "host":r.get::<_,String>(1)?,
                "username":r.get::<_,String>(2)?, "protocol":if remote.is_empty(){"pop"}else{"imap"},
                "remote":remote,"local":r.get::<_,String>(4)?,
                "last":r.get::<_,Option<i64>>(5)?, "error":r.get::<_,bool>(6)?,
                "queued":r.get::<_,i64>(7)?==0,"state":r.get::<_,Option<String>>(8)?,"total":r.get::<_,Option<i64>>(9)?,"copied":r.get::<_,Option<i64>>(10)?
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
    let once = db
        .prepare("SELECT 1 FROM import_jobs WHERE source=?")?
        .exists([id])?;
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
        let listing = pop.multiline("UIDL")?;
        let ids = protocol::pop_ids(&listing)?;
        if once {
            db.execute(
                "UPDATE import_jobs SET total=? WHERE source=?",
                params![ids.len() as i64, id],
            )?;
        }
        for (num, uid, occurrence) in ids {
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
            let tx =
                rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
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
                if once {
                    insert(&tx, boxid(&tx, &email, &folder)?, &raw, "", None)?;
                } else if let Some(destination) = behaviour::delivery(&tx, &email, &raw, &folder)? {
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
    if once && db.execute("UPDATE import_jobs SET generation=?1 WHERE source=?2 AND (generation IS NULL OR generation=?1)",params![generation,id])?==0{
        db.execute("UPDATE import_jobs SET state='changed' WHERE source=?",[id])?;
        bail!("source UIDVALIDITY changed")
    }
    let known = db
        .prepare("SELECT uid FROM pulled WHERE source=? AND generation=?")?
        .query_map(params![id, generation], |r| r.get::<_, u32>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let mut ids = src
        .uid_search("UNDELETED")?
        .into_iter()
        .filter(|uid| !known.contains(uid))
        .collect::<Vec<_>>();
    if once {
        db.execute(
            "UPDATE import_jobs SET total=? WHERE source=?",
            params![(ids.len() + known.len()) as i64, id],
        )?;
    }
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
        let tx =
            rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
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
            && let Some(destination) = if once {
                Some(folder.as_str())
            } else {
                behaviour::delivery(&tx, &email, raw, &folder)?
            }
        {
            let target = boxid(&tx, &email, destination)?;
            let local = insert(
                &tx,
                target,
                raw,
                &flags,
                row.internal_date().map(|d| d.timestamp()),
            )?;
            if !once {
                routing::enqueue(&tx, destination, target, local)?;
            }
        }
        tx.commit()?;
    }
    let _ = src.logout();
    Ok(ids.len() > 100)
}
fn next() -> Result<bool> {
    let db = store()?;
    let Some((id,rev))=db.query_row("SELECT id,revision FROM sources JOIN enabled_mailboxes USING(email) WHERE due<=unixepoch() AND NOT EXISTS(SELECT 1 FROM import_jobs WHERE source=id AND state IN ('complete','paused','changed')) ORDER BY due,id LIMIT 1",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?else{return Ok(false)};
    db.execute("UPDATE import_jobs SET state='running' WHERE source=? AND source IN(SELECT id FROM sources WHERE revision=?)",params![id,rev])?;
    let result = sync(&db, id, &rev);
    let delay = match result {
        Ok(true) => 2,
        Ok(false) => 300,
        Err(_) => 600,
    };
    let tx = db.unchecked_transaction()?;
    let state = match result {
        Ok(false) => "complete",
        Ok(true) => "running",
        Err(_) => "retry",
    };
    if tx.execute("UPDATE import_jobs SET state=?1,finished=CASE WHEN ?1='complete' THEN unixepoch() END WHERE source=?2 AND state='running' AND source IN(SELECT id FROM sources WHERE revision=?3)",params![state,id,rev])?==1 && state=="complete"{
        tx.execute("UPDATE sources SET secret=X'' WHERE id=?",[id])?;
    }
    tx.execute("UPDATE sources SET due=unixepoch()+?1,problem=?2,last_ok=CASE WHEN ?2 THEN last_ok ELSE unixepoch() END WHERE id=?3 AND revision=?4",params![delay,result.is_err(),id,rev])?;
    tx.commit()?;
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
