use super::*;
use openssl::{
    hash::MessageDigest,
    pkcs5::pbkdf2_hmac,
    rand::rand_bytes,
    symm::{Cipher, decrypt_aead, encrypt_aead},
};

#[derive(Clone)]
pub struct Session {
    pub primary: Arc<User>,
    pub active: Arc<User>,
    pub primary_hash: String,
    pub active_hash: String,
}

fn key(primary: &User, salt: &[u8]) -> Result<[u8; 32]> {
    let mut k = [0; 32];
    pbkdf2_hmac(
        primary.password.as_bytes(),
        salt,
        600_000,
        MessageDigest::sha256(),
        &mut k,
    )?;
    Ok(k)
}
pub(super) fn remote(
    db: &Connection,
    owner: &str,
    email: &str,
    protocol: &str,
) -> Result<Option<Remote>> {
    let values:Option<(String,String,String,Option<String>)>=db.query_row(
        "SELECT server,username,smtp,provider FROM linked_servers LEFT JOIN oauth_tokens USING (owner,email,protocol) WHERE owner=? AND email=? AND protocol=?",
        params![owner,email,protocol],
        |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))
    ).optional()?;
    values
        .map(|(server, username, smtp, provider)| {
            Ok(Remote {
                server,
                username,
                smtp,
                oauth: provider.map(|p| oauth::Link::new(owner, &p)).transpose()?,
            })
        })
        .transpose()
}
fn aad(primary: &User, email: &str, protocol: &str, provider: Option<&Remote>) -> Vec<u8> {
    if let Some(r) = provider {
        return json!([primary.owner, email, protocol, r])
            .to_string()
            .into_bytes();
    }
    json!([primary.owner, email, protocol])
        .to_string()
        .into_bytes()
}
pub(super) fn save(db: &Connection, primary: &User, mail: &User) -> Result<()> {
    write_link(db, primary, mail, false)
}
fn write_link(db: &Connection, primary: &User, mail: &User, rewrap: bool) -> Result<()> {
    let mut salt = [0; 16];
    let mut nonce = [0; 12];
    let mut tag = [0; 16];
    rand_bytes(&mut salt)?;
    rand_bytes(&mut nonce)?;
    let encrypted = encrypt_aead(
        Cipher::aes_256_gcm(),
        &key(primary, &salt)?,
        Some(&nonce),
        &aad(primary, &mail.email, &mail.protocol, mail.remote.as_ref()),
        mail.password.as_bytes(),
        &mut tag,
    )?;
    if rewrap {
        // Keep the existing link identity and OAuth/provider bindings.
        ensure!(db.execute(
            "UPDATE linked_mailboxes SET salt=?,nonce=?,ciphertext=?,tag=? WHERE owner=? AND email=? AND protocol=?",
            params![salt, nonce, encrypted, tag, primary.owner, mail.email, mail.protocol],
        )? == 1);
        return Ok(());
    }
    let tx = db
        .is_autocommit()
        .then(|| db.unchecked_transaction())
        .transpose()?;
    db.execute(
        "DELETE FROM linked_servers WHERE owner=? AND email=? AND protocol=?",
        params![primary.owner, mail.email, mail.protocol],
    )?;
    if mail.remote.as_ref().is_none_or(|r| r.oauth.is_none()) {
        oauth::clear(db, &primary.owner, &mail.email, &mail.protocol)?;
    }
    if let Some(r) = &mail.remote {
        db.execute(
            "INSERT INTO linked_servers VALUES(?,?,?,?,?,?)",
            params![
                primary.owner,
                mail.email,
                mail.protocol,
                r.server,
                r.username,
                r.smtp
            ],
        )?;
    }
    db.execute(
        "INSERT OR REPLACE INTO linked_mailboxes VALUES(?,?,?,?,?,?,?)",
        params![
            primary.owner,
            mail.email,
            mail.protocol,
            salt,
            nonce,
            encrypted,
            tag
        ],
    )?;
    if let Some(tx) = tx {
        tx.commit()?;
    }
    Ok(())
}
pub(crate) fn load(db: &Connection, primary: &User, email: &str, protocol: &str) -> Result<User> {
    ensure!(matches!(protocol, "imap" | "pop"));
    if primary.email == email && primary.protocol == protocol {
        return Ok(primary.clone());
    }
    let (salt,nonce,data,tag):(Vec<u8>,Vec<u8>,Vec<u8>,Vec<u8>)=db.query_row("SELECT salt,nonce,ciphertext,tag FROM linked_mailboxes WHERE owner=? AND email=? AND protocol=?",params![primary.owner,email,protocol],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    ensure!(tag.len() == 16 && nonce.len() == 12 && salt.len() == 16);
    let provider = remote(db, &primary.owner, email, protocol)?;
    let bytes = decrypt_aead(
        Cipher::aes_256_gcm(),
        &key(primary, &salt)?,
        Some(&nonce),
        &aad(primary, email, protocol, provider.as_ref()),
        &data,
        &tag,
    )?;
    let mut mail = User {
        remote: provider,
        email: email.into(),
        password: String::from_utf8(bytes)?,
        protocol: protocol.into(),
        identity: Uuid::new_v4().to_string(),
        owner: format!("[{}, {}, {}]", json!(host()), json!(protocol), json!(email)),
        expires: primary.expires,
    };
    mail.scope(&primary.owner);
    Ok(mail)
}
pub fn can_send(mail: &User) -> Result<bool> {
    if let Some(r) = &mail.remote {
        return Ok(oauth::can_send(r));
    }
    Ok(mail.protocol != "account"
        && (!engine::enabled() || engine::ownership::allowed(&engine::store()?, &mail.email)?))
}
pub fn mailboxes(primary: &User) -> Result<Vec<Value>> {
    let db = storage::account(&primary.owner)?;
    let mut entries =
        vec![json!({"email":primary.email,"protocol":primary.protocol,"primary":true})];
    let mut stmt = db.prepare(
        "SELECT email,protocol FROM linked_mailboxes WHERE owner=? ORDER BY email,protocol",
    )?;
    for record in stmt.query_map([&primary.owner], |r| {
        Ok(json!({"email":r.get::<_,String>(0)?,"protocol":r.get::<_,String>(1)?,"primary":false}))
    })? {
        entries.push(record?)
    }
    entries.retain(|m| m["protocol"] != "account");
    let store = engine::enabled().then(engine::store).transpose()?;
    for m in &mut entries {
        let email = field(m, "email");
        let r = remote(&db, &primary.owner, email, field(m, "protocol"))?;
        let disabled = match &store {
            Some(store) if r.is_none() => !engine::ownership::allowed(store, email)?,
            _ => false,
        };
        if let Some(db) = &store
            && r.is_none()
            && !disabled
        {
            m["sendingAliases"] = json!(engine::ownership::sending_aliases(db, email)?);
        }
        m["disabled"] = json!(disabled);
        m["canSend"] = json!(!disabled && r.as_ref().is_none_or(oauth::can_send));
        m["oauth"] = json!(
            r.as_ref()
                .and_then(|r| r.oauth.as_ref())
                .map(|o| o.provider)
        );
        m["smtp"] = json!(r.as_ref().map(|r| &r.smtp));
        m["username"] = json!(r.as_ref().map(|r| &r.username));
        m["server"] = json!(r.map(|r| r.server));
    }
    Ok(entries)
}
// Caller has attached the cache and holds a write transaction on both stores.
pub fn rekey(db: &Connection, primary: &User, password: &str) -> Result<()> {
    let mut updated = primary.clone();
    updated.password = password.into();
    let entries = db
        .prepare("SELECT email,protocol FROM linked_mailboxes WHERE owner=?")?
        .query_map([&primary.owner], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (email, protocol) in entries {
        // A prior administrator reset may already have invalidated a link.
        let Ok(mut linked) = load(db, primary, &email, &protocol) else {
            continue;
        };
        if primary.protocol != "account"
            && linked.remote.is_none()
            && linked.email.eq_ignore_ascii_case(&primary.email)
        {
            linked.password = password.into();
        }
        write_link(db, &updated, &linked, true)?;
    }
    Ok(())
}
// Settings are addressed independently of the active mailbox. Resolve only
// a complete address/protocol pair through the authenticated owner's links.
pub fn settings_target(session: &Session, input: &Value) -> Result<Arc<User>> {
    if input.get("mailboxEmail").is_none() && input.get("mailboxProtocol").is_none() {
        return Ok(session.active.clone());
    }
    let email = field(input, "mailboxEmail");
    let protocol = field(input, "mailboxProtocol");
    ensure!(!email.is_empty() && matches!(protocol, "imap" | "pop"));
    if email == session.active.email && protocol == session.active.protocol {
        return Ok(session.active.clone());
    }
    let target = load(
        &storage::account(&session.primary.owner)?,
        &session.primary,
        email,
        protocol,
    )?;
    if target.remote.is_none() {
        engine::verify_account(&target.email, &target.password)?;
    }
    Ok(Arc::new(target))
}
pub fn sender(session: &Session, d: &Value) -> Result<Arc<User>> {
    let email = field(d, "From");
    let protocol = field(d, "fromProtocol");
    if email.is_empty()
        || (email == session.active.email
            && (protocol.is_empty() || protocol == session.active.protocol))
    {
        return Ok(session.active.clone());
    }
    Ok(Arc::new(load(
        &storage::account(&session.primary.owner)?,
        &session.primary,
        email,
        protocol,
    )?))
}
pub async fn change(
    app: &App,
    ip: IpAddr,
    cookie: &str,
    session: Session,
    d: Value,
) -> Result<Response> {
    let action = field(&d, "action");
    let primary = session.primary.clone();
    let email = field(&d, "email").trim();
    let protocol = field(&d, "protocol");
    if matches!(action, "folders" | "transfer") {
        if session.active.protocol == "account" {
            return Ok(error(403, "Open a mailbox first."));
        }
        return tokio::task::spawn_blocking(move || {
            let Ok(target) = load(
                &storage::account(&primary.owner)?,
                &primary,
                field(&d, "email"),
                field(&d, "protocol"),
            ) else {
                return Ok(error(403, "Reconnect the target mailbox."));
            };
            if target.owner == session.active.owner
                || (engine::enabled()
                    && target.remote.is_none()
                    && engine::verify_account(&target.email, &target.password).is_err())
            {
                return Ok(error(403, "Choose another connected mailbox."));
            }
            if field(&d, "action") == "folders" {
                return Ok(
                    Json(mail::folders(&target, &storage::account(&target.owner)?)?)
                        .into_response(),
                );
            }
            if target.remote.is_none() && !can_send(&target)? {
                return Ok(error(403, "This mailbox is disabled."));
            }
            mail::transfer::transfer(&session.active, &target, &d)
        })
        .await?;
    }
    if action == "remove" {
        let db = storage::account(&primary.owner)?;
        let tx = db.unchecked_transaction()?;
        if engine::enabled() {
            ai::forget_link(&ai::store()?, &primary.email, email, protocol)?;
        }
        oauth::clear(&tx, &primary.owner, email, protocol)?;
        tx.execute(
            "DELETE FROM linked_servers WHERE owner=? AND email=? AND protocol=?",
            params![primary.owner, email, protocol],
        )?;
        tx.execute(
            "DELETE FROM linked_mailboxes WHERE owner=? AND email=? AND protocol=?",
            params![primary.owner, email, protocol],
        )?;
        tx.commit()?;
        auth::Sessions::unlink(cookie, &primary.email, email, protocol)?;
        if session.active.email != email || session.active.protocol != protocol {
            return Ok(Json(json!({})).into_response());
        }
    } else if matches!(action, "add" | "create" | "external") {
        let provider = if action == "external" {
            let server = field(&d, "server");
            let smtp = field(&d, "smtp");
            let username = field(&d, "username").trim();
            let allowed = engine::pull::allowed();
            if !engine::enabled()
                || !allowed.iter().any(|s| s == server)
                || (!smtp.is_empty() && !allowed.iter().any(|s| s == smtp))
                || username.chars().any(char::is_control)
                || username.len() > 320
            {
                return Ok(error(
                    400,
                    "Choose an approved server and a valid username.",
                ));
            }
            Some((
                primary.owner.as_str(),
                Remote {
                    oauth: None,
                    server: server.into(),
                    username: if username.is_empty() { email } else { username }.into(),
                    smtp: smtp.into(),
                },
            ))
        } else {
            None
        };
        if (email.eq_ignore_ascii_case(&primary.email)
            || (engine::enabled() && engine::canonical(email) == primary.email))
            && protocol == primary.protocol
        {
            return Ok(error(409, "This is your primary mailbox."));
        }
        if action == "create" {
            let address = engine::canonical(email);
            let password = field(&d, "password").to_owned();
            let owner = primary.email.clone();
            if !engine::enabled()
                || protocol != "imap"
                || password.contains(['\r', '\n', '\0'])
                || tokio::task::spawn_blocking(move || {
                    engine::ownership::create(&engine::store()?, &owner, &address, &password)
                })
                .await?
                .is_err()
            {
                return Ok(error(
                    400,
                    "Check the address, domain permission and password length. The address may already be taken.",
                ));
            }
        }
        let (mail, hash) = match authenticate(app, ip, &d, false, provider).await? {
            Ok(mail) => mail,
            Err(response) => return Ok(response),
        };
        let linked = mail.clone();
        tokio::task::spawn_blocking(move || {
            save(&storage::account(&primary.owner)?, &primary, &linked)
        })
        .await??;
        auth::Sessions::unlink(cookie, &session.primary.email, &mail.email, &mail.protocol)?;
        let response = json!({"email":mail.email,"protocol":mail.protocol});
        if session.active.email == mail.email && session.active.protocol == mail.protocol {
            let previous = session.active.identity.clone();
            let mut updated = session;
            updated.active = mail;
            updated.active_hash = hash;
            if !auth::Sessions::switch(&db()?, cookie, &previous, &updated)? {
                return Ok(error(409, "The active mailbox changed."));
            }
        }
        return Ok(Json(response).into_response());
    } else if action != "switch" {
        return Ok(error(400, "Unknown mailbox action."));
    }
    let (mut next, hash) = if action == "remove" {
        ((*primary).clone(), session.primary_hash.clone())
    } else {
        let address = email.to_owned();
        let kind = protocol.to_owned();
        let Ok(mail) = tokio::task::spawn_blocking(move || {
            load(
                &storage::account(&primary.owner)?,
                &primary,
                &address,
                &kind,
            )
        })
        .await?
        else {
            return Ok(error(403, "Reconnect this mailbox with its password."));
        };
        if mail.remote.is_some() {
            (mail, String::new())
        } else {
            let credentials =
                json!({"email":mail.email,"protocol":mail.protocol,"password":mail.password});
            match authenticate(app, ip, &credentials, false, None).await? {
                Ok((u, hash)) => ((*u).clone(), hash),
                Err(res) => return Ok(res),
            }
        }
    };
    let previous = session.active.identity.clone();
    let mut s = session;
    next.identity = Uuid::new_v4().to_string();
    next.expires = s.primary.expires;
    s.active = Arc::new(next);
    s.active_hash = hash;
    if !auth::Sessions::switch(&db()?, cookie, &previous, &s)? {
        return Ok(error(409, "The active mailbox changed."));
    }
    Ok(Json(json!({})).into_response())
}
#[test]
fn link_scope() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("schema.sql"))?;
    let mut p = User {
        remote: None,
        email: "a@test".into(),
        owner: "a".into(),
        identity: String::new(),
        protocol: "imap".into(),
        password: "pw".into(),
        expires: Instant::now(),
    };
    let mut m = p.clone();
    m.email = "b@test".into();
    m.password = "linked".into();
    save(&db, &p, &m)?;
    assert_eq!(load(&db, &p, &m.email, "imap")?.password, m.password);
    p.owner = "other".into();
    assert!(load(&db, &p, &m.email, "imap").is_err());
    p.owner = "a".into();
    p.password = "wrong".into();
    assert!(load(&db, &p, &m.email, "imap").is_err());
    Ok(())
}

#[test]
fn provider_binding_survives_login_password_change() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("schema.sql"))?;
    let mut p = User {
        remote: None,
        email: "login@example.org".into(),
        owner: "account".into(),
        identity: String::new(),
        protocol: "account".into(),
        password: "old".into(),
        expires: Instant::now(),
    };
    let mut mail = p.clone();
    mail.protocol = "imap".into();
    mail.password = "provider login".into();
    mail.remote = Some(Remote {
        oauth: None,
        server: "imap.example.org".into(),
        username: "person".into(),
        smtp: "smtp.example.org".into(),
    });
    save(&db, &p, &mail)?;
    rekey(&db, &p, "new")?;
    assert!(load(&db, &p, &p.email, "imap").is_err());
    p.password = "new".into();
    let restored = load(&db, &p, &p.email, "imap")?;
    assert_eq!(restored.password, mail.password);
    assert_ne!(restored.owner, p.owner);
    db.execute("UPDATE linked_servers SET smtp='changed.example.org'", [])?;
    assert!(load(&db, &p, &p.email, "imap").is_err());
    Ok(())
}

#[test]
fn oauth_grant_survives_password_rotation_and_is_cleared_by_password_link() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("schema.sql"))?;
    let mut owner = User {
        email: "me@example.org".into(),
        owner: "owner".into(),
        password: "old".into(),
        identity: String::new(),
        protocol: "account".into(),
        remote: None,
        expires: Instant::now(),
    };
    let mut linked = owner.clone();
    linked.protocol = "imap".into();
    linked.password = "grant binding".into();
    linked.remote = Some(Remote {
        server: "imap.gmail.com".into(),
        smtp: "smtp.gmail.com".into(),
        username: linked.email.clone(),
        oauth: Some(oauth::Link::new(&owner.owner, "google")?),
    });
    linked.scope(&owner.owner);
    save(&db, &owner, &linked)?;
    db.execute(
        "INSERT INTO oauth_tokens VALUES(?,?,?,'google',X'FF')",
        params![owner.owner, owner.email, linked.protocol],
    )?;
    rekey(&db, &owner, "new")?;
    owner.password = "new".into();
    let restored = load(&db, &owner, &owner.email, "imap")?;
    assert_eq!(linked.password, restored.password);
    assert_eq!(linked.owner, restored.owner);
    assert!(oauth::saves_sent(&restored));
    linked.remote.as_mut().unwrap().oauth = None;
    linked.password = "password substitute".into();
    save(&db, &owner, &linked)?;
    assert!(!db.prepare("SELECT 1 FROM oauth_tokens")?.exists([])?);
    let restored = load(&db, &owner, &owner.email, "imap")?;
    assert!(!oauth::saves_sent(&restored));
    Ok(())
}
