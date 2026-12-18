use super::*;
use sha2::{Digest, Sha256};

pub(crate) fn verify(
    db: &Connection,
    email: &str,
    pass: &str,
    protocol: &str,
) -> Result<Option<String>> {
    // Only random 192-bit device secrets use this fast digest. Never hash human passwords this way.
    let Some(id) = db
        .query_row(
            "SELECT p.id FROM app_passwords p JOIN enabled_mailboxes m USING(email,owner)
        WHERE p.email=? AND digest=? AND instr(','||protocols||',',','||?||',')>0",
            params![email, Sha256::digest(pass.as_bytes()).as_slice(), protocol],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    db.execute(
        "UPDATE app_passwords SET last_used=unixepoch(),last_protocol=? WHERE id=? AND
        (last_used IS NULL OR last_used<=unixepoch()-60 OR last_protocol<>?)",
        params![protocol, id, protocol],
    )?;
    Ok(Some(id))
}

pub fn handle(db: &mut Connection, primary: &User, body: &Value) -> Result<Response> {
    let owner = &primary.email;
    let action = field(body, "action");
    if action == "app-passwords" {
        let mailboxes = db
            .prepare("SELECT email FROM enabled_mailboxes WHERE owner=? ORDER BY email")?
            .query_map([owner], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let devices = db
            .prepare(
                "SELECT id,email,label,protocols,created,last_used,last_protocol
             FROM app_passwords WHERE owner=? ORDER BY created DESC",
            )?
            .query_map([owner], |r| {
                Ok(json!({
                    "id":r.get::<_,String>(0)?,
                    "email":r.get::<_,String>(1)?,
                    "label":r.get::<_,String>(2)?,
                    "protocols":r.get::<_,String>(3)?,
                    "created":r.get::<_,i64>(4)?,
                    "lastUsed":r.get::<_,Option<i64>>(5)?,
                    "lastProtocol":r.get::<_,Option<String>>(6)?
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        return Ok(Json(json!({"mailboxes":mailboxes,"devices":devices})).into_response());
    }
    if action == "app-password-revoke" {
        let tx = db.transaction()?;
        if tx.execute(
            "DELETE FROM app_passwords WHERE owner=? AND id=?",
            params![owner, field(body, "id")],
        )? != 1
        {
            return Ok(error(404, "Device not found."));
        }
        log(&tx, owner, "App password revoked", "Device access", 0);
        tx.commit()?;
        return Ok(Json(json!({"ok":true})).into_response());
    }
    ensure!(action == "app-password-create");
    let email = field(body, "email");
    let label = field(body, "label").trim();
    let scopes = ["IMAP", "POP3", "SMTP", "CalDAV", "CardDAV"]
        .into_iter()
        .filter(|p| body[*p] == true)
        .collect::<Vec<_>>()
        .join(",");
    if label.is_empty()
        || label.chars().count() > 64
        || label.chars().any(char::is_control)
        || scopes.is_empty()
    {
        return Ok(error(
            400,
            "Enter a device name and choose at least one service.",
        ));
    }
    let hash = verify_login(owner, &primary.password)?.0;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if !tx
        .prepare(
            "SELECT 1 FROM enabled_mailboxes m JOIN login_identities l ON l.email=m.owner
        WHERE m.email=? AND m.owner=? AND l.enabled AND l.hash=?",
        )?
        .exists(params![email, owner, hash])?
    {
        return Ok(error(403, "Choose an active mailbox you own."));
    }
    if tx.query_row(
        "SELECT count(*) FROM app_passwords WHERE owner=?",
        [owner],
        |r| r.get::<_, i64>(0),
    )? >= 20
    {
        return Ok(error(
            400,
            "Revoke an app password before adding another device.",
        ));
    }
    let mut bytes = [0; 24];
    openssl::rand::rand_bytes(&mut bytes)?;
    let secret = format!(
        "gdms_{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    );
    tx.execute(
        "INSERT INTO app_passwords(id,digest,email,owner,label,protocols) VALUES(?,?,?,?,?,?)",
        params![
            Uuid::new_v4().to_string(),
            Sha256::digest(secret.as_bytes()).as_slice(),
            email,
            owner,
            label,
            scopes
        ],
    )?;
    log(&tx, owner, "App password created", &scopes, 0);
    tx.commit()?;
    Ok((
        [("cache-control", "no-store")],
        Json(json!({"secret":secret})),
    )
        .into_response())
}

#[test]
fn devices_follow_ownership_grants_and_password_reset() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("schema.sql"))?;
    db.execute_batch(
        "INSERT INTO domains(name,dkim) VALUES('example.org',x'');
        INSERT INTO login_users VALUES('owner@example.net','old','');
        INSERT INTO accounts(email,domain,hash) VALUES('box@example.org','example.org','old');
        INSERT INTO mailbox_owners VALUES('box@example.org','owner@example.net');
        INSERT INTO domain_grants VALUES('owner@example.net','example.org');",
    )?;
    let email = "box@example.org";
    let insert = || {
        db.execute("INSERT INTO app_passwords(id,digest,email,owner,label,protocols) VALUES('test',?,?,'owner@example.net','phone','IMAP,SMTP')",
        params![Sha256::digest(b"device").as_slice(),email])
    };
    insert()?;
    assert!(verify(&db, email, "device", "IMAP")?.is_some());
    assert!(verify(&db, email, "device", "POP3")?.is_none());
    assert!(verify(&db, email, "wrong", "SMTP")?.is_none());
    assert!(verify(&db, "owner@example.net", "device", "SMTP")?.is_none());
    db.execute("DELETE FROM domain_grants", [])?;
    assert!(verify(&db, email, "device", "IMAP")?.is_none());
    db.execute(
        "INSERT INTO domain_grants VALUES('owner@example.net','example.org')",
        [],
    )?;
    assert!(verify(&db, email, "device", "SMTP")?.is_some());
    for table in ["login_users", "accounts"] {
        db.execute(&format!("UPDATE {table} SET hash='new'"), [])?;
        assert!(verify(&db, email, "device", "IMAP")?.is_none());
        insert()?;
    }
    Ok(())
}
