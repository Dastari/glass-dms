//! Only a client holding the original signed cookie can unlock the IMAP and
//! POP credentials. SQLCipher protects the file including revocation metadata.
use super::*;
use crate::links::Session;
use openssl::{
    rand::rand_bytes,
    symm::{Cipher, decrypt_aead, encrypt_aead},
};
use sha2::{Digest, Sha256};

pub struct Sessions;

// The random browser secret stays stable across renewals. A previous release
// used the signed cookie itself as this secret, so a still-valid legacy login
// can migrate without rekeying credentials, push grants or browser snapshots.
pub(crate) fn handle(cookie: &str) -> &str {
    cookie.split_once('~').map_or(cookie, |(secret, _)| secret)
}

fn subject(secret: &str, owner: &str) -> String {
    json!([owner, format!("{:x}", Sha256::digest(secret))]).to_string()
}

fn signed_cookie(signer: &Service, secret: &str, owner: &str) -> Result<String> {
    Ok(format!(
        "{secret}~{}",
        issue(signer, &subject(secret, owner))?
    ))
}

fn digest(cookie: &str) -> [u8; 32] {
    Sha256::digest(handle(cookie).as_bytes()).into()
}

fn key(cookie: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"Glass Mail browser credentials v1\0")
        .chain_update(handle(cookie))
        .finalize()
        .into()
}

fn seal(cookie: &str, s: &Session) -> Result<Vec<u8>> {
    let mut nonce = [0; 12];
    let mut tag = [0; 16];
    rand_bytes(&mut nonce)?;
    fn user(u: &User, hash: &str) -> Value {
        json!([u.email, u.protocol, u.identity, u.password, hash, u.remote])
    }
    let data = serde_json::to_vec(&[
        user(&s.primary, &s.primary_hash),
        user(&s.active, &s.active_hash),
    ])?;
    let ciphertext = encrypt_aead(
        Cipher::aes_256_gcm(),
        &key(cookie),
        Some(&nonce),
        &digest(cookie),
        &data,
        &mut tag,
    )?;
    Ok([&nonce[..], &tag, &ciphertext].concat())
}

fn unseal(cookie: &str, sealed: &[u8], expires: Instant) -> Result<Session> {
    ensure!(sealed.len() >= 28);
    let data = decrypt_aead(
        Cipher::aes_256_gcm(),
        &key(cookie),
        Some(&sealed[..12]),
        &digest(cookie),
        &sealed[28..],
        &sealed[12..28],
    )?;
    let [a, b]: [Value; 2] = serde_json::from_slice(&data)?;
    let user = |mut v: Value, primary: &str| -> Result<(Arc<User>, String)> {
        let values = v.as_array_mut().context("session")?;
        let remote = if values.len() == 6 {
            serde_json::from_value(values.pop().unwrap())?
        } else {
            None
        };
        let [email, protocol, identity, password, hash]: [String; 5] = serde_json::from_value(v)?;
        let mut u = User {
            remote,
            email,
            protocol,
            identity,
            password,
            owner: String::new(),
            expires,
        };
        u.scope(primary);
        Ok((Arc::new(u), hash))
    };
    let (primary, primary_hash) = user(a, "")?;
    let (active, active_hash) = user(b, &primary.owner)?;
    Ok(Session {
        primary,
        active,
        primary_hash,
        active_hash,
    })
}

impl Sessions {
    pub fn purge(db: &Connection) -> Result<()> {
        db.execute(
            "DELETE FROM browser_sessions WHERE expires<=unixepoch()",
            [],
        )?;
        Ok(())
    }

    pub fn login(
        db: &Connection,
        signer: &Service,
        old: &str,
        user: Arc<User>,
        hash: String,
    ) -> Result<String> {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        let mut secret = [0u8; 32];
        rand_bytes(&mut secret)?;
        let token = signed_cookie(signer, &URL_SAFE_NO_PAD.encode(secret), &user.owner)?;
        let s = Session {
            primary: user.clone(),
            active: user,
            primary_hash: hash.clone(),
            active_hash: hash,
        };
        let tx = db.unchecked_transaction()?;
        Self::logout(&tx, old)?;
        tx.execute(
            "INSERT INTO browser_sessions VALUES(?,unixepoch()+?,?,?,?,?,?)",
            params![
                digest(&token),
                TTL as i64,
                s.primary.email,
                s.active.email,
                s.active.protocol,
                s.active.identity,
                seal(&token, &s)?
            ],
        )?;
        tx.commit()?;
        Ok(token)
    }

    pub fn logout(db: &Connection, cookie: &str) -> Result<()> {
        db.execute(
            "DELETE FROM browser_sessions WHERE digest=?",
            [digest(cookie)],
        )?;
        Ok(())
    }

    fn read(db: &Connection, signer: &Service, cookie: &str) -> Result<Option<Session>> {
        let parts = cookie.split_once('~');
        let Ok(claims) = signer.authenticate_access_token(parts.map_or(cookie, |(_, jwt)| jwt))
        else {
            return Ok(None);
        };
        let Some((seconds, sealed)) = db.query_row(
            "SELECT expires-unixepoch(),sealed FROM browser_sessions WHERE digest=? AND expires>unixepoch()",
            [digest(cookie)],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
        ).optional()? else { return Ok(None) };
        let s = unseal(
            cookie,
            &sealed,
            Instant::now() + Duration::from_secs((seconds as u64).min(TTL)),
        )?;
        let matches = match parts {
            Some((secret, _)) => claims.user_id == subject(secret, &s.primary.owner),
            None => claims.user_id == s.primary.owner,
        };
        Ok(matches.then_some(s))
    }

    // Password revisions prevent a concurrent password reset from racing
    // login or mailbox switching. Never rerun a password KDF on each request.
    fn valid(store: &Connection, s: &Session) -> Result<bool> {
        let mut check = store.prepare_cached(
            "SELECT 1 FROM accessible_accounts a
             WHERE a.email=? AND a.hash=? AND a.enabled=1",
        )?;
        Ok(store.prepare_cached("SELECT 1 FROM login_identities WHERE email=? AND hash=? AND enabled=1 AND independent=?")?.exists(params![s.primary.email,s.primary_hash,s.primary.protocol=="account"])?
            && (s.active.remote.is_some() || s.primary.email == s.active.email && s.primary_hash == s.active_hash
                || check.exists(params![s.active.email, s.active_hash])?))
    }

    pub fn resolve(cookie: &str) -> Result<Option<Session>> {
        if cookie.is_empty() {
            return Ok(None);
        }
        let cache = db()?;
        let Some(s) = Self::read(&cache, service(), cookie)? else {
            return Ok(None);
        };
        // A concurrent unlink can finish while another tab authenticates a switch.
        let linked = s.active.owner == s.primary.owner
            || storage::account(&s.primary.owner)?
                .prepare("SELECT 1 FROM linked_mailboxes WHERE owner=? AND email=? AND protocol=?")?
                .exists(params![s.primary.owner, s.active.email, s.active.protocol])?;
        if !linked
            || (engine::enabled() && !Self::valid(&engine::store()?, &s)?)
            || (!engine::enabled() && !s.primary_hash.is_empty())
        {
            cache.execute(
                "DELETE FROM browser_sessions WHERE digest=? AND identity=?",
                params![digest(cookie), s.active.identity],
            )?;
            return Ok(None);
        }
        Ok(Some(s))
    }

    // Called only after resolving a valid session. Keep other tabs and
    // in-flight requests working with their existing, individually expiring JWTs.
    pub fn due(cookie: &str, s: &Session) -> bool {
        !cookie.contains('~')
            || s.primary.expires.saturating_duration_since(Instant::now())
                <= Duration::from_secs(TTL - RENEW_AFTER)
    }

    pub fn renew(
        db: &Connection,
        signer: &Service,
        cookie: &str,
        s: &Session,
    ) -> Result<Option<String>> {
        let renewed = signed_cookie(signer, handle(cookie), &s.primary.owner)?;
        let updated = db.execute(
            "UPDATE browser_sessions SET expires=unixepoch()+? WHERE digest=? AND identity=? AND expires>unixepoch()",
            params![TTL as i64, digest(cookie), s.active.identity],
        )?;
        Ok((updated == 1).then_some(renewed))
    }

    // Compare-and-swap so a stale switch cannot revive a revoked session.
    pub fn switch(db: &Connection, cookie: &str, previous: &str, s: &Session) -> Result<bool> {
        Ok(db.execute(
            "UPDATE browser_sessions SET active=?,protocol=?,identity=?,sealed=?
            WHERE digest=? AND identity=? AND expires>unixepoch()",
            params![
                s.active.email,
                s.active.protocol,
                s.active.identity,
                seal(cookie, s)?,
                digest(cookie),
                previous
            ],
        )? == 1)
    }

    pub fn unlink(cookie: &str, primary: &str, email: &str, protocol: &str) -> Result<()> {
        db()?.execute("DELETE FROM browser_sessions WHERE digest<>? AND principal=? AND active=? AND protocol=?", params![digest(cookie),primary,email,protocol])?;
        Ok(())
    }

    pub fn revoke(&self, email: &str) -> Result<()> {
        db()?.execute(
            "DELETE FROM browser_sessions WHERE principal=?1 OR active=?1",
            [email],
        )?;
        Ok(())
    }

    pub fn revoke_domain(&self, domain: &str) -> Result<()> {
        db()?.execute("DELETE FROM browser_sessions WHERE substr(principal,-length(?1)) = ?1 COLLATE NOCASE OR substr(active,-length(?1)) = ?1 COLLATE NOCASE",[format!("@{domain}")])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(email: &str) -> Arc<User> {
        Arc::new(User {
            remote: None,
            email: email.to_owned(),
            owner: format!("[{}, \"imap\", {}]", json!(host()), json!(email)),
            password: "synthetic mailbox password".into(),
            protocol: "imap".into(),
            identity: Uuid::new_v4().to_string(),
            expires: Instant::now() + Duration::from_secs(TTL),
        })
    }

    #[test]
    fn renewal_preserves_devices_and_respects_revocation() -> Result<()> {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        let db = Connection::open_in_memory()?;
        db.execute_batch("PRAGMA foreign_keys=ON")?;
        let signer = signer(&db)?;
        let cookie = Sessions::login(&db, &signer, "", user("one@test"), "one".into())?;
        let s = Sessions::read(&db, &signer, &cookie)?.unwrap();
        assert!(!Sessions::due(&cookie, &s));
        let jwt = cookie.split_once('~').unwrap().1;
        let claims: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(jwt.split('.').nth(1).unwrap())?)?;
        let remaining = claims["exp"].as_i64().unwrap() - Date::now_utc().unix_timestamp();
        assert!((2591990..=2592000).contains(&remaining));
        let other = signed_cookie(&signer, "other", &s.primary.owner)?;
        let forged = format!("{}~{}", handle(&cookie), other.split_once('~').unwrap().1);
        assert!(Sessions::read(&db, &signer, &forged)?.is_none());
        db.execute_batch(
            "INSERT INTO push_devices SELECT digest,X'01',X'02','1' FROM browser_sessions;
            INSERT INTO push_cursors SELECT session,'inbox','3' FROM push_devices;
            UPDATE browser_sessions SET expires=unixepoch()+86400;",
        )?;
        let stale = Sessions::read(&db, &signer, &cookie)?.unwrap();
        assert!(Sessions::due(&cookie, &stale));
        let renewed = Sessions::renew(&db, &signer, &cookie, &stale)?.unwrap();
        assert_eq!(handle(&cookie), handle(&renewed));
        let fresh = Sessions::read(&db, &signer, &renewed)?.unwrap();
        assert!(!Sessions::due(&renewed, &fresh));
        assert_eq!(fresh.primary.password, s.primary.password);
        assert!(
            db.prepare("SELECT 1 FROM push_cursors WHERE session=? AND cursor='3'")?
                .exists([digest(&renewed)])?
        );
        Sessions::logout(&db, &renewed)?;
        assert!(!db.prepare("SELECT 1 FROM push_cursors")?.exists([])?);
        assert!(Sessions::read(&db, &signer, &cookie)?.is_none());
        assert!(Sessions::renew(&db, &signer, &cookie, &stale)?.is_none());
        Ok(())
    }

    #[test]
    fn upgrade_legacy_cookie_without_rekeying() -> Result<()> {
        let db = Connection::open_in_memory()?;
        let signer = signer(&db)?;
        let cookie = Sessions::login(&db, &signer, "", user("one@test"), "one".into())?;
        let s = Sessions::read(&db, &signer, &cookie)?.unwrap();
        let legacy = issue(&signer, &s.primary.owner)?;
        db.execute(
            "UPDATE browser_sessions SET digest=?,sealed=?,expires=unixepoch()+86400",
            params![digest(&legacy), seal(&legacy, &s)?],
        )?;
        let old = Sessions::read(&db, &signer, &legacy)?.unwrap();
        assert!(Sessions::due(&legacy, &old));
        let upgraded = Sessions::renew(&db, &signer, &legacy, &old)?.unwrap();
        let fresh = Sessions::read(&db, &signer, &upgraded)?.unwrap();
        assert_eq!(key(&legacy), key(&upgraded));
        assert!(!Sessions::due(&upgraded, &fresh));
        let next = Sessions::renew(&db, &signer, &upgraded, &fresh)?.unwrap();
        assert_eq!(next.matches('~').count(), 1);
        assert_eq!(digest(&legacy), digest(&next));
        db.execute("UPDATE browser_sessions SET expires=unixepoch()", [])?;
        assert!(Sessions::renew(&db, &signer, &next, &fresh)?.is_none());
        Ok(())
    }

    #[test]
    fn restart_switch_logout_and_expiry() -> Result<()> {
        let path = env::temp_dir().join(format!("glass-session-{}.sqlite", Uuid::new_v4()));
        let cookie = {
            let db = Connection::open(&path)?;
            let signer = signer(&db)?;
            Sessions::login(&db, &signer, "", user("one@test"), "one".into())?
        };
        let db = Connection::open(&path)?;
        let signer = signer(&db)?;
        let mut s = Sessions::read(&db, &signer, &cookie)?.unwrap();
        assert_eq!(s.primary.password, "synthetic mailbox password");
        let sealed: Vec<u8> =
            db.query_row("SELECT sealed FROM browser_sessions", [], |r| r.get(0))?;
        assert!(!String::from_utf8_lossy(&sealed).contains(&s.primary.password));
        assert!(unseal("wrong cookie", &sealed, Instant::now()).is_err());
        let previous = s.active.identity.clone();
        s.active = user("two@test");
        s.active_hash = "two".into();
        assert!(Sessions::switch(&db, &cookie, &previous, &s)?);
        assert!(!Sessions::switch(&db, &cookie, &previous, &s)?);
        let switched = Sessions::read(&db, &signer, &cookie)?.unwrap();
        assert_eq!(switched.active.email, "two@test");

        db.execute_batch(include_str!("../engine/schema.sql"))?;
        db.execute_batch("INSERT INTO domains(name,dkim) VALUES('test',X'00');
            INSERT INTO accounts(email,domain,hash) VALUES('one@test','test','one'),('two@test','test','two');")?;
        assert!(Sessions::valid(&db, &switched)?);
        db.execute(
            "UPDATE accounts SET hash='reset' WHERE email='two@test'",
            [],
        )?;
        assert!(!Sessions::valid(&db, &switched)?);
        db.execute("UPDATE accounts SET hash='two' WHERE email='two@test'", [])?;
        db.execute("UPDATE domains SET enabled=0", [])?;
        assert!(!Sessions::valid(&db, &switched)?);
        Sessions::logout(&db, &cookie)?;
        assert!(Sessions::read(&db, &signer, &cookie)?.is_none());
        assert!(!Sessions::switch(
            &db,
            &cookie,
            &switched.active.identity,
            &s
        )?);

        let again = Sessions::login(&db, &signer, "", user("one@test"), "one".into())?;
        let fresh = Sessions::login(&db, &signer, &again, user("one@test"), "one".into())?;
        assert!(Sessions::read(&db, &signer, &again)?.is_none());
        db.execute("UPDATE browser_sessions SET expires=unixepoch()", [])?;
        assert!(Sessions::read(&db, &signer, &fresh)?.is_none());
        Sessions::purge(&db)?;
        assert!(!db.prepare("SELECT 1 FROM browser_sessions")?.exists([])?);
        drop(db);
        std::fs::remove_file(path)?;
        Ok(())
    }
}
