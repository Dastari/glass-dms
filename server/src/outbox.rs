// A queued message is bound to a live session. Never persist its bearer cookie.
// Once claimed, an interrupted SMTP exchange requires manual reconciliation.
use super::*;
use sha2::{Digest, Sha256};
fn aad(owner: &str, id: &str) -> Vec<u8> {
    json!(["outbox/v1", owner, id]).to_string().into_bytes()
}
// A spool sender is the authenticated SMTP account, even for an alias.
// Never infer ownership from message headers or a client-supplied address.
fn deliveries(db: &Connection, email: &str, enabled: bool) -> Result<Vec<Value>> {
    let mut stmt = db.prepare(
        "SELECT coalesce(m.batch,s.id), s.rcpt,s.created,s.retry,s.attempts,
                coalesce(m.reserved,0) AND s.retry>unixepoch(),m.subject,
                CASE WHEN m.id IS NULL THEN substr(s.raw,1,65536) END
         FROM spool s LEFT JOIN spool_message m ON m.id=s.id
         WHERE lower(s.sender)=lower(?) ORDER BY 1 DESC,s.id",
    )?;
    let mut cursor = stmt.query([email])?;
    let mut result: Vec<Value> = Vec::new();
    let mut previous = None;
    while let Some(row) = cursor.next()? {
        let batch: i64 = row.get(0)?;
        let recipient: String = row.get(1)?;
        let attempts: u32 = row.get(4)?;
        let state = if attempts >= 12 {
            "held"
        } else if row.get::<_, bool>(5)? {
            "delivering"
        } else if !enabled {
            "paused"
        } else if attempts > 0 {
            "deferred"
        } else {
            "queued"
        };
        if previous != Some(batch) {
            // Older queues predate batching. Read only a bounded header prefix.
            let subject = match row.get::<_, Option<String>>(6)? {
                Some(s) => s,
                None => mail_parser::MessageParser::default()
                    .parse_headers(row.get_ref(7)?.as_blob()?)
                    .and_then(|m| m.subject().map(str::to_owned))
                    .unwrap_or_default(),
            };
            result.push(
                json!({"id":batch.to_string(),"state":"delivery","due":row.get::<_,i64>(2)?,
                "subject":subject,"to":recipient,"recipients":[]}),
            );
            previous = Some(batch);
        }
        let message = result.last_mut().unwrap();
        message["recipients"].as_array_mut().unwrap().push(json!({
            "address":recipient, "state":state, "retry":row.get::<_,i64>(3)?, "attempts":attempts
        }));
    }
    Ok(result)
}
fn queued_detail(db: &Connection, email: &str, batch: &str) -> Result<Option<Value>> {
    let raw: Option<Vec<u8>> = db
        .query_row(
            "SELECT s.raw FROM spool s LEFT JOIN spool_message m ON m.id=s.id
         WHERE lower(s.sender)=lower(?) AND coalesce(m.batch,s.id)=? LIMIT 1",
            params![email, batch.parse::<i64>()?],
            |r| r.get(0),
        )
        .optional()?;
    raw.map(|bytes| mime::detail(&bytes, batch)).transpose()
}
fn pending_detail(registry: &Connection, owner: &str, id: &str) -> Result<Option<Value>> {
    let Some(payload) = registry
        .query_row(
            "SELECT payload FROM outbox WHERE account=? AND draft=? AND payload IS NOT NULL",
            params![owner, id],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let (_, sender, d): (User, User, Value) =
        serde_json::from_slice(&config::open(&aad(owner, id), &payload)?)?;
    let files = storage::account(owner)?.prepare(
        "SELECT filename,length(body) FROM draft_files WHERE account=? AND draft=? ORDER BY rowid"
    )?.query_map(params![owner,id],|r|Ok(json!({"name":r.get::<_,String>(0)?,"size":r.get::<_,i64>(1)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let html = field(&d, "html");
    let alias = field(&d, "sendAs");
    Ok(Some(json!({
        "sender":if alias.is_empty(){&sender.email}else{alias},
        "to":field(&d,"To"),"cc":field(&d,"Cc"),"bcc":field(&d,"Bcc"),
        "html":!html.is_empty(),"body":if html.is_empty(){field(&d,"body")}else{html},
        "attachments":files
    })))
}

pub fn handle(session: &links::Session, d: &Value, cookie: &str) -> Result<Response> {
    let registry = db()?;
    let u = &session.active;
    let id = field(d, "id");
    let native = engine::enabled() && u.remote.is_none() && u.protocol != "account";
    match field(d, "action") {
        "detail" => {
            let message = match field(d, "kind") {
                "delivery" if native => queued_detail(&engine::store()?, &u.email, id)?,
                "draft" => pending_detail(&registry, &u.owner, id)?,
                _ => None,
            };
            return Ok(match message {
                Some(value) => Json(value).into_response(),
                None => error(404, "This message is no longer waiting in Outbox."),
            });
        }
        "schedule" => {
            let delay = preferences::send_delay(&session.primary)?.clamp(0, 60);
            let sender = links::sender(session, d)?;
            if id.is_empty() || !links::can_send(&sender)? {
                return Ok(error(403, "Choose a connected sender."));
            }
            let cache = storage::account(&u.owner)?;
            ensure!(
                cache
                    .prepare("SELECT 1 FROM drafts WHERE account=? AND id=?")?
                    .exists(params![u.owner, id])?
            );
            let key = Sha256::digest(auth::handle(cookie).as_bytes());
            let payload = config::seal(
                &aad(&u.owner, id),
                &serde_json::to_vec(&(u.as_ref(), sender.as_ref(), d))?,
            )?;
            if registry.execute(
                "INSERT OR IGNORE INTO outbox VALUES(?,?,?,unixepoch()+?+1,'waiting',?,?,?,NULL)",
                params![
                    u.owner,
                    id,
                    key.as_slice(),
                    delay,
                    field(d, "Subject"),
                    ["To", "Cc", "Bcc"]
                        .iter()
                        .map(|k| field(d, k))
                        .find(|v| !v.trim().is_empty())
                        .unwrap_or_default(),
                    payload
                ],
            )? == 0
            {
                return Ok(error(409, "This message is already in Outbox."));
            }
        }
        "now" => {
            if registry.execute(
                "UPDATE outbox SET due=unixepoch() WHERE account=? AND draft=? AND state='waiting'",
                params![u.owner, id],
            )? != 1
            {
                return Ok(error(
                    409,
                    "The message has already changed. Refresh Outbox.",
                ));
            }
        }
        "cancel" | "dismiss" => {
            let state = if d["action"] == "cancel" {
                "waiting"
            } else {
                "attention"
            };
            if registry.execute(
                "DELETE FROM outbox WHERE account=? AND draft=? AND state=?",
                params![u.owner, id, state],
            )? != 1
            {
                return Ok(error(
                    409,
                    "The message has already changed. Refresh Outbox.",
                ));
            }
        }
        "status" => {
            let sent = storage::account(&u.owner)?
                .prepare(
                    "SELECT 1 FROM submissions WHERE account=? AND draft=? AND warning IS NOT NULL",
                )?
                .exists(params![u.owner, id])?;
            return Ok(Json(json!({"sent":sent})).into_response());
        }
        "list" => {}
        _ => return Ok(error(400, "Unknown Outbox action.")),
    }
    let mut rows = registry.prepare(
        "SELECT draft,subject,recipients,due,state,note FROM outbox WHERE account=? ORDER BY due"
    )?.query_map([&u.owner],|r|Ok(json!({
        "id":r.get::<_,String>(0)?, "subject":r.get::<_,String>(1)?,
        "to":r.get::<_,String>(2)?, "due":r.get::<_,i64>(3)?,
        "state":r.get::<_,String>(4)?, "note":r.get::<_,Option<String>>(5)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    if native {
        let store = engine::store()?;
        let enabled = engine::outbound::enabled()
            && !config::sandbox()
            && engine::ownership::allowed(&store, &u.email)?;
        rows.extend(deliveries(&store, &u.email, enabled)?);
    }
    Ok(Json(rows).into_response())
}
fn submit(owner: &str, id: &str, payload: &[u8]) -> Result<String> {
    let (u, sender, d): (User, User, Value) =
        serde_json::from_slice(&config::open(&aad(owner, id), payload)?)?;
    ensure!(u.owner == owner && field(&d, "id") == id && links::can_send(&sender)?);
    let db = storage::account(owner)?;
    let draft: String = db.query_row(
        "SELECT content FROM drafts WHERE account=? AND id=?",
        params![owner, id],
        |r| r.get(0),
    )?;
    let saved: Value = serde_json::from_str(&draft)?;
    let response = mail::send(&u, &sender, &db, &d, vec![], false)?;
    ensure!(response.status().is_success());
    let mut warning: String = db.query_row(
        "SELECT warning FROM submissions WHERE account=? AND draft=?",
        params![owner, id],
        |r| r.get(0),
    )?;
    let folder = field(&saved, "originalFolder");
    if !folder.is_empty()
        && (|| -> Result<()> {
            ensure!(
                mail::folders(&u, &db)?
                    .iter()
                    .any(|f| f["role"] == "drafts" && f["name"] == folder)
            );
            mail::message(
                &u,
                &db,
                folder,
                field(&saved, "originalGeneration"),
                &[field(&saved, "originalId")],
                "delete",
                "",
            )?;
            Ok(())
        })()
        .is_err()
    {
        warning.push_str(" The original mailbox draft remains.")
    }
    let tx = db.unchecked_transaction()?;
    if tx.execute(
        "DELETE FROM drafts WHERE account=? AND id=? AND content=?",
        params![owner, id, draft],
    )? == 1
    {
        tx.execute(
            "DELETE FROM draft_files WHERE account=? AND draft=?",
            params![owner, id],
        )?;
    }
    tx.commit()?;
    Ok(warning)
}
pub fn pending(owner: &str, id: &str) -> Result<bool> {
    Ok(db()?
        .prepare(
            "SELECT 1 FROM outbox WHERE account=? AND draft=? AND state IN ('waiting','sending')",
        )?
        .exists(params![owner, id])?)
}
fn next(db: &Connection) -> Result<bool> {
    if !db
        .prepare_cached("SELECT 1 FROM outbox WHERE state='waiting' AND due<=unixepoch()")?
        .exists([])?
    {
        return Ok(false);
    }
    let Some((account,id,payload))=db.query_row("UPDATE outbox SET state='sending' WHERE rowid=(SELECT o.rowid FROM outbox o JOIN browser_sessions s ON o.session=s.digest WHERE s.expires>unixepoch() AND o.state='waiting' AND o.due<=unixepoch() ORDER BY o.due LIMIT 1) RETURNING account,draft,payload",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Vec<u8>>(2)?))).optional()? else{return Ok(false)};
    let warning = submit(&account, &id, &payload).unwrap_or_else(|_| {
        "Could not confirm delivery. Check Sent before retrying from Drafts.".into()
    });
    if warning.is_empty() {
        db.execute(
            "DELETE FROM outbox WHERE account=? AND draft=?",
            params![account, id],
        )?;
    } else {
        db.execute(
            "UPDATE outbox SET state='attention',payload=NULL,note=? WHERE account=? AND draft=?",
            params![warning, account, id],
        )?;
    }
    Ok(true)
}
pub fn start() -> Result<()> {
    db()?.execute("UPDATE outbox SET state='attention',payload=NULL,note='Sending was interrupted. Check Sent before retrying.' WHERE state='sending'",[])?;
    let registry = db()?;
    std::thread::spawn(move || {
        loop {
            if !matches!(next(&registry), Ok(true)) {
                std::thread::sleep(Duration::from_secs(1))
            }
        }
    });
    Ok(())
}

#[test]
fn per_sender_queue_tracks_each_recipient_and_preserves_batch_id() -> Result<()> {
    let db = open_db(":memory:")?;
    db.execute_batch(include_str!("engine/schema.sql"))?;
    let raw = b"From: alias@test\r\nSubject: Outgoing\r\n\r\nHello";
    for sender in ["owner@test", "owner@test", "other@test"] {
        db.execute(
            "INSERT INTO spool(sender,rcpt,raw) VALUES(?,'to@test',?)",
            params![sender, raw.as_slice()],
        )?;
    }
    db.execute_batch(
        "INSERT INTO spool_message(id,batch,subject) VALUES(1,1,'Outgoing'),(2,1,'Outgoing');
                      UPDATE spool SET retry=unixepoch()+3600 WHERE id=1;
                      UPDATE spool SET attempts=1,retry=unixepoch()+1800 WHERE id=2;",
    )?;
    let rows = deliveries(&db, "owner@test", true)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["recipients"][0]["state"], "delivering");
    assert_eq!(rows[0]["recipients"][1]["state"], "deferred");
    assert_eq!(
        deliveries(&db, "other@test", true)?[0]["subject"],
        "Outgoing"
    );
    assert!(queued_detail(&db, "alias@test", "1")?.is_none());
    assert!(queued_detail(&db, "owner@test", "3")?.is_none());
    db.execute_batch("DELETE FROM spool WHERE id=1; UPDATE spool SET attempts=12 WHERE id=2;")?;
    assert_eq!(
        deliveries(&db, "owner@test", true)?[0]["recipients"][0]["state"],
        "held"
    );
    assert_eq!(
        queued_detail(&db, "owner@test", "1")?.unwrap()["body"],
        "Hello"
    );
    db.execute("DELETE FROM spool WHERE id=2", [])?;
    assert!(deliveries(&db, "owner@test", true)?.is_empty());
    assert!(!db.prepare("SELECT 1 FROM spool_message")?.exists([])?);
    Ok(())
}
