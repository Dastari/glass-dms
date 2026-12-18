//! A device grant is revoked with its browser session. Never store the cookie
//! or primary password. Linked credentials are bound to the current link.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use sha2::{Digest, Sha256};
use web_push_native::jwt_simple::algorithms::ECDSAP256PublicKeyLike;
use web_push_native::{WebPushBuilder, jwt_simple::algorithms::ES256KeyPair, p256::PublicKey};

fn vapid(db: &Connection) -> Result<ES256KeyPair> {
    const NAME: &[u8] = b"webpush/vapid/v1";
    if !db.prepare("SELECT 1 FROM push_key")?.exists([])? {
        db.execute(
            "INSERT OR IGNORE INTO push_key VALUES(1,?)",
            [config::seal(NAME, &ES256KeyPair::generate().to_bytes())?],
        )?;
    }
    let bytes: Vec<u8> =
        db.query_row("SELECT sealed FROM push_key WHERE id=1", [], |r| r.get(0))?;
    ES256KeyPair::from_bytes(&config::open(NAME, &bytes)?).map_err(|_| anyhow::anyhow!("VAPID key"))
}
fn destination(sub: &Value) -> Result<WebPushBuilder> {
    let endpoint = field(sub, "endpoint");
    let url = reqwest::Url::parse(endpoint)?;
    let host = url.host_str().context("host")?;
    ensure!(
        endpoint.len() <= 2048
            && url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && url.fragment().is_none()
            && url.path().len() > 1
            && (matches!(
                host,
                "fcm.googleapis.com"
                    | "updates.push.services.mozilla.com"
                    | "web.push.apple.com"
                    | "push.services.mozilla.com"
            ) || host.ends_with(".notify.windows.com")
                || host.ends_with(".push.apple.com"))
    );
    let public = PublicKey::from_sec1_bytes(&B64.decode(field(&sub["keys"], "p256dh"))?)
        .map_err(|_| anyhow::anyhow!("push public key"))?;
    let auth = B64
        .decode(field(&sub["keys"], "auth"))?
        .try_into()
        .map_err(|_| anyhow::anyhow!("push auth"))?;
    Ok(WebPushBuilder::new(url.as_str().parse()?, public, auth)
        .with_valid_duration(Duration::from_secs(300)))
}
fn link_id(cache: &Connection, owner: &str, email: &str, protocol: &str) -> Result<String> {
    let bytes: Vec<u8> = cache.query_row(
        "SELECT ciphertext FROM linked_mailboxes WHERE owner=? AND email=? AND protocol=?",
        params![owner, email, protocol],
        |r| r.get(0),
    )?;
    Ok(B64.encode(Sha256::digest(bytes)))
}
fn aad(id: &[u8]) -> Vec<u8> {
    [b"webpush/device/v1/".as_slice(), id].concat()
}
pub fn handle(cookie: &str, primary: &User, input: &Value) -> Result<Response> {
    let id: [u8; 32] = Sha256::digest(auth::handle(cookie)).into();
    let mut registry = db()?;
    match field(input, "action") {
        "key" => {
            let public = vapid(&registry)?.public_key();
            let key = B64.encode(public.public_key().to_bytes_uncompressed());
            return Ok(Json(json!({"key":key})).into_response());
        }
        "unsubscribe" => {
            registry.execute("DELETE FROM push_devices WHERE session=?", [id])?;
            return Ok(Json(json!({})).into_response());
        }
        "subscribe" => {}
        _ => return Ok(error(400, "Invalid push action.")),
    }
    let sub = &input["subscription"];
    if destination(sub).is_err() || input.to_string().len() > 65536 {
        return Ok(error(
            400,
            "Unsupported browser push service or invalid subscription.",
        ));
    }
    let cache = storage::account(&primary.owner)?;
    let store = engine::store()?;
    let mut baselines = vec![];
    let mut boxes = vec![];
    for entry in links::mailboxes(primary)? {
        if entry["disabled"] == true {
            continue;
        }
        let email = field(&entry, "email");
        let protocol = field(&entry, "protocol");
        let Ok(user) = links::load(&cache, primary, email, protocol) else {
            continue;
        };
        let linked = entry["primary"] != true;
        let binding = if linked {
            link_id(&cache, &primary.owner, email, protocol)?
        } else {
            String::new()
        };
        let hash = if user.remote.is_none() && linked {
            let Ok(hash) = engine::verify_account(email, &user.password) else {
                continue;
            };
            Some(hash)
        } else {
            None
        };
        let tags = input["filters"]
            .as_array()
            .and_then(|list| {
                list.iter()
                    .find(|f| f["email"] == email && f["protocol"] == protocol)
            })
            .map(|f| f["tags"].clone())
            .unwrap_or(json!(["spam", "phishing"]));
        let watch = json!({
            "email":email, "protocol":protocol, "owner":user.owner, "primary":primary.owner,
            "binding":binding, "hash":hash, "tags":tags,
            "password":user.remote.is_some().then_some(&user.password),
            "inbox":B64.encode(Sha256::digest(json!([primary.email,email,protocol]).to_string()))
        });
        if user.remote.is_none() {
            let (cursor, _) = hosted(&store, email, &Value::Null)?;
            baselines.push((json!([user.owner, binding]).to_string(), cursor.to_string()));
        }
        boxes.push(watch);
    }
    let endpoint: [u8; 32] = Sha256::digest(field(sub, "endpoint")).into();
    let sealed = config::seal(
        &aad(&id),
        &serde_json::to_vec(&json!({"subscription":sub,"boxes":boxes}))?,
    )?;
    let tx = registry.transaction()?;
    tx.execute(
        "DELETE FROM push_devices WHERE endpoint=? AND session<>?",
        params![endpoint, id],
    )?;
    tx.execute("INSERT INTO push_devices VALUES(?,?,?,?) ON CONFLICT(session) DO UPDATE SET endpoint=excluded.endpoint,sealed=excluded.sealed,revision=excluded.revision",params![id,endpoint,sealed,Uuid::new_v4().to_string()])?;
    for (scope, cursor) in baselines {
        tx.execute(
            "INSERT OR IGNORE INTO push_cursors VALUES(?,?,?)",
            params![id, scope, cursor],
        )?;
    }
    tx.commit()?;
    if let Some(worker) = PROVIDERS.get() {
        worker.unpark();
    }
    Ok(Json(json!({"count":boxes.len()})).into_response())
}

fn hosted(store: &Connection, email: &str, previous: &Value) -> Result<(Value, Vec<Value>)> {
    let (id, next): (i64, i64) = store.query_row(
        "SELECT id,next FROM boxes WHERE email=? AND name='INBOX'",
        [email],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let generation = id.to_string();
    let mut after = if previous["generation"] == generation {
        previous["after"].as_i64().unwrap_or(next - 1)
    } else {
        next - 1
    };
    let mut items = vec![];
    if after < next - 1 {
        // Wait for arrival rules before announcing a new message.
        let mut stmt = store.prepare(
            "SELECT uid,flags,substr(raw,1,32768),j.letter,l.id
           FROM letters l LEFT JOIN rule_jobs j ON j.letter=l.id
           WHERE box=? AND uid>? AND uid<? ORDER BY uid LIMIT 100",
        )?;
        let mut rows = stmt.query(params![id, after, next])?;
        while let Some(r) = rows.next()? {
            if r.get::<_, Option<i64>>(3)?.is_some() {
                break;
            }
            after = r.get(0)?;
            let flags: String = r.get(1)?;
            if !flags.to_ascii_lowercase().contains("\\seen")
                && !flags.to_ascii_lowercase().contains("\\deleted")
            {
                let mut item =
                    mime::summary(&r.get::<_, Vec<u8>>(2)?, &after.to_string(), false, false);
                item["pop"] = json!(format!("G{}", r.get::<_, i64>(4)?));
                items.push(item);
            }
        }
        if !store
            .prepare("SELECT 1 FROM letters WHERE box=? AND uid>? AND uid<?")?
            .exists(params![id, after, next])?
        {
            after = next - 1;
        }
    }
    Ok((json!({"generation":generation,"after":after}), items))
}

fn provider(user: &User, cache: &mut Connection, previous: &Value) -> Result<(Value, Vec<Value>)> {
    if user.protocol == "pop" {
        protocol::retrieve(user, cache)?;
        // UIDLs are opaque and message dates may be old. Track retrieval order.
        let high: i64 = cache.query_row(
            "SELECT coalesce(max(rowid),0) FROM retrieved WHERE account=?",
            [&user.owner],
            |r| r.get(0),
        )?;
        let after = previous["after"].as_i64().unwrap_or(high);
        let mut items = vec![];
        let mut last = high;
        let mut stmt = cache.prepare(
            "SELECT r.rowid,m.summary FROM retrieved r JOIN messages m USING(account,uid)
             WHERE r.account=? AND m.folder='INBOX' AND m.generation='pop'
             AND r.rowid>? AND r.rowid<=? ORDER BY r.rowid LIMIT 100",
        )?;
        let mut rows = stmt.query(params![user.owner, after, high])?;
        while let Some(row) = rows.next()? {
            items.push(serde_json::from_str::<Value>(&row.get::<_, String>(1)?)?);
            if items.len() == 100 {
                last = row.get(0)?;
            }
        }
        return Ok((json!({"generation":"pop","after":last}), items));
    }
    let mut page = mail::listing(user, cache, "INBOX", "", "all", 0, "newest")?;
    ensure!(page["cached"] == false);
    let generation = page["generation"].clone();
    let after = previous["after"].as_i64().unwrap_or_default();
    let mut high = after;
    let mut items = vec![];
    let mut index = 0;
    loop {
        let rows = page["items"].as_array().context("listing")?;
        for m in rows {
            let uid = field(m, "id").parse::<i64>()?;
            high = high.max(uid);
            if uid > after && previous["generation"] == generation {
                items.push(m.clone())
            }
        }
        index += 1;
        if rows.len() < 50
            || previous["generation"] != generation
            || items.len() < index * 50
            || index >= 20
        {
            break;
        }
        page = mail::listing(user, cache, "INBOX", "", "all", index, "newest")?;
        ensure!(page["cached"] == false && page["generation"] == generation);
    }
    if previous["generation"] != generation {
        high = page["items"][0]["id"].as_str().unwrap_or("0").parse()?;
    }
    Ok((json!({"generation":generation,"after":high}), items))
}

fn deliver(
    registry: &Connection,
    id: &[u8],
    revision: &str,
    sub: &Value,
    payload: Value,
) -> Result<()> {
    let key = vapid(registry)?;
    let req = destination(sub)?
        .with_vapid(&key, &format!("mailto:postmaster@{}", host()))
        .build(serde_json::to_vec(&payload)?)?;
    let (parts, body) = req.into_parts();
    let result = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()?
        .post(parts.uri.to_string())
        .headers(parts.headers)
        .body(body)
        .send()?;
    if matches!(result.status().as_u16(), 404 | 410) {
        registry.execute(
            "DELETE FROM push_devices WHERE session=? AND revision=?",
            params![id, revision],
        )?;
    }
    ensure!(
        result.status().is_success(),
        "push provider rejected delivery"
    );
    Ok(())
}

fn poll(registry: &Connection, id: &[u8], revision: &str, sub: &Value, w: &Value) -> Result<()> {
    let email = field(w, "email");
    let primary = field(w, "primary");
    let protocol = field(w, "protocol");
    let owner = field(w, "owner");
    let scope = json!([owner, w["binding"]]).to_string();
    let valid = || -> Result<bool> {
        Ok(registry.prepare("SELECT 1 FROM push_devices d JOIN browser_sessions s ON s.digest=d.session WHERE session=? AND revision=? AND expires>unixepoch()")?.exists(params![id,revision])?)
    };
    if !valid()? {
        return Ok(());
    }
    let previous: Option<String> = registry
        .query_row(
            "SELECT cursor FROM push_cursors WHERE session=? AND scope=?",
            params![id, scope],
            |r| r.get(0),
        )
        .optional()?;
    let previous: Value = serde_json::from_str(previous.as_deref().unwrap_or("null"))?;
    let check_link = || -> Result<bool> {
        Ok(field(w, "binding").is_empty()
            || link_id(&storage::account(primary)?, primary, email, protocol)? == w["binding"])
    };
    if !check_link()? {
        return Ok(());
    }
    let store = engine::store()?;
    let mut cache = storage::account(owner)?;
    let (cursor, mut items) = if w["password"].is_string() {
        let remote = links::remote(&storage::account(primary)?, primary, email, protocol)?
            .context("disconnected")?;
        let mut user = User {
            remote: Some(remote),
            email: email.into(),
            protocol: protocol.into(),
            owner: String::new(),
            identity: Uuid::new_v4().to_string(),
            password: field(w, "password").into(),
            expires: Instant::now() + Duration::from_secs(120),
        };
        user.scope(primary);
        ensure!(user.owner == owner);
        provider(&user, &mut cache, &previous)?
    } else {
        if !engine::ownership::allowed(&store, email)? {
            return Ok(());
        }
        if let Some(hash) = w["hash"].as_str() {
            ensure!(
                store
                    .prepare("SELECT 1 FROM accounts WHERE email=? AND hash=?")?
                    .exists(params![email, hash])?
            )
        }
        hosted(&store, email, &previous)?
    };
    if cursor == previous {
        return Ok(());
    }
    if !items.is_empty() {
        if protocol == "pop" && !w["password"].is_string() {
            for item in &mut items {
                item["id"] = item["pop"].take();
            }
        }
        let excluded = mail::folders::cleanup_matches(
            &cache,
            owner,
            "INBOX",
            if protocol == "pop" {
                "pop"
            } else {
                field(&cursor, "generation")
            },
            w,
        )?;
        items.retain(|m| m["seen"] == false && !excluded.contains(field(m, "id")));
    }
    if !items.is_empty() && valid()? && check_link()? {
        let first = &items[0];
        let short = |text: &str| {
            text.chars()
                .filter(|c| !c.is_control())
                .take(150)
                .collect::<String>()
        };
        let tag = B64.encode(Sha256::digest(json!([scope, cursor]).to_string()));
        let (title, body) = if items.len() == 1 {
            (
                short(field(first, "sender")),
                short(field(first, "subject")),
            )
        } else {
            (format!("{} new messages", items.len()), String::new())
        };
        let payload = json!({
            "title":title,"body":body,"tag":tag,
            "mailbox":short(email),"inbox":w["inbox"]
        });
        deliver(registry, id, revision, sub, payload)?;
    }
    registry.execute("INSERT INTO push_cursors SELECT session,?,? FROM push_devices WHERE session=? AND revision=? ON CONFLICT(session,scope) DO UPDATE SET cursor=excluded.cursor",params![scope,cursor.to_string(),id,revision])?;
    Ok(())
}

fn cycle(remote: bool) -> Result<()> {
    let registry = db()?;
    let devices = registry
        .prepare(
            "SELECT session,revision,d.sealed FROM push_devices d
         JOIN browser_sessions s ON s.digest=d.session WHERE expires>unixepoch()",
        )?
        .query_map([], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, revision, sealed) in devices {
        let device: Value = serde_json::from_slice(&config::open(&aad(&id), &sealed)?)?;
        for w in device["boxes"].as_array().context("mailboxes")? {
            if w["password"].is_string() == remote
                && poll(&registry, &id, &revision, &device["subscription"], w).is_err()
            {
                eprintln!("Mailbox notification check failed. Will retry.");
            }
        }
    }
    Ok(())
}
static PROVIDERS: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();
pub fn start() {
    for remote in [false, true] {
        std::thread::spawn(move || {
            if remote {
                let _ = PROVIDERS.set(std::thread::current());
            }
            loop {
                if cycle(remote).is_err() {
                    eprintln!("Push service unavailable. Will retry.")
                }
                std::thread::park_timeout(Duration::from_secs(if remote { 60 } else { 10 }));
            }
        });
    }
}

// Keep provider sessions out of the badge polling path. IMAP counts are
// refreshed by LIST/STATUS and by background checks.
pub fn badge(primary: &User) -> Result<Response> {
    let cache = storage::account(&primary.owner)?;
    let native = engine::enabled().then(engine::store).transpose()?;
    let mut unread = 0i64;
    for entry in links::mailboxes(primary)? {
        if entry["disabled"] == true {
            continue;
        }
        let Ok(user) = links::load(
            &cache,
            primary,
            field(&entry, "email"),
            field(&entry, "protocol"),
        ) else {
            continue;
        };
        if let Some(db) = &native
            && user.remote.is_none()
            && user.protocol == "imap"
        {
            if entry["primary"] != true
                && engine::verify_account(&user.email, &user.password).is_err()
            {
                continue;
            }
            unread+=db.query_row(r"SELECT count(*) FROM boxes b JOIN letters l ON l.box=b.id WHERE b.email=? AND b.name='INBOX' AND instr(' ' || lower(l.flags) || ' ', ' \seen ') = 0",[&user.email],|r|r.get::<_,i64>(0))?;
        } else {
            let db = storage::account(&user.owner)?;
            unread += if user.protocol == "pop" {
                db.query_row("SELECT count(*) FROM messages WHERE account=? AND folder='INBOX' AND generation='pop' AND NOT json_extract(summary,'$.seen')",[&user.owner],|r|r.get::<_,i64>(0))?
            } else {
                db.query_row("SELECT coalesce((SELECT unread FROM inbox_badge WHERE account=?1),max(json_extract(j.value,'$.unread')),0) FROM folder_cache f,json_each(f.listing) j WHERE account=?1 AND json_extract(j.value,'$.role')='inbox'",[&user.owner],|r|r.get::<_,i64>(0))?
            };
        }
    }
    Ok(Json(json!({"unread":unread})).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encrypted_request_and_revocation() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("PRAGMA foreign_keys=ON;")?;
        db.execute_batch(include_str!("auth/sessions.sql"))?;
        let key = vapid(&db)?;
        let public =
            |key: &ES256KeyPair| B64.encode(key.public_key().public_key().to_bytes_uncompressed());
        assert_eq!(public(&key), public(&vapid(&db)?));
        let mut sub = json!({"endpoint":"https://fcm.googleapis.com/fcm/send/example","keys":{"auth":B64.encode([42;16]),"p256dh":public(&ES256KeyPair::generate())}});
        let request = destination(&sub)?
            .with_vapid(&key, "mailto:postmaster@example.test")
            .build("private subject")?;
        assert_eq!(request.headers()["content-encoding"], "aes128gcm");
        assert!(
            request.headers()["authorization"]
                .to_str()?
                .starts_with("vapid t=")
        );
        assert!(!request.body().windows(15).any(|b| b == b"private subject"));
        for url in [
            "https://localhost/test",
            "http://fcm.googleapis.com/test",
            "https://fcm.googleapis.com.example.test/abc",
            "https://fcm.googleapis.com@127.0.0.1/send",
            "https://web.push.apple.com:8443/foo",
        ] {
            sub["endpoint"] = json!(url);
            assert!(destination(&sub).is_err());
        }
        db.execute_batch("INSERT INTO browser_sessions VALUES(x'01',unixepoch()+30,'me','me','imap','one',x'00');
 INSERT INTO push_devices VALUES(x'01',x'02',x'03','rev');
 INSERT INTO push_cursors VALUES(x'01','inbox','{}');
 DELETE FROM browser_sessions;")?;
        for table in ["push_devices", "push_cursors"] {
            assert!(!db.prepare(&format!("SELECT 1 FROM {table}"))?.exists([])?);
        }
        Ok(())
    }
    #[test]
    fn inbox_cursor_waits_for_rules_and_skips_old_and_read_mail() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("engine/schema.sql"))?;
        db.execute_batch("INSERT INTO domains VALUES('a.test',1,x'00');INSERT INTO accounts(email,domain,hash) VALUES('me@a.test','a.test','fake');INSERT INTO boxes(id,email,name) VALUES(1,'me@a.test','INBOX');")?;
        let add = |flags| engine::insert(&db, 1, b"Subject: New arrival\r\n\r\nBody", flags, None);
        add("")?;
        let poll = |p: &Value| hosted(&db, "me@a.test", p);
        let (initial, items) = poll(&Value::Null)?;
        assert!(items.is_empty());
        add("\\Seen")?;
        add("")?;
        db.execute_batch("INSERT INTO rule_jobs VALUES(3,'me@a.test',1)")?;
        let (waiting, items) = poll(&initial)?;
        assert!(items.is_empty());
        assert_eq!(waiting["after"], 2);
        db.execute_batch("DELETE FROM rule_jobs")?;
        let (next, items) = poll(&waiting)?;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["subject"], "New arrival");
        assert_eq!(items[0]["id"], "3");
        assert!(poll(&next)?.1.is_empty());
        Ok(())
    }
}
