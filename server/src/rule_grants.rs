//! An arrival rule runs without a logged-in browser. Authorise its destinations
//! at save time and recheck both ends against current links at delivery time.
//! The worker never receives the primary login or a password wrapping key.
use super::*;
use rule_eval::Action;

pub(crate) struct Grant {
    email: String,
    protocol: String,
    sealed: Vec<u8>,
}

fn primary_scope(db: &Connection, owner: &str) -> Result<String> {
    let independent: bool = db.query_row(
        "SELECT independent FROM login_identities WHERE email=? AND enabled=1",
        [owner],
        |r| r.get(0),
    )?;
    let protocol = if independent { "account" } else { "imap" };
    Ok(format!(
        "[{}, {}, {}]",
        json!(host()),
        json!(protocol),
        json!(owner)
    ))
}

struct Context<'a> {
    db: &'a Connection,
    cache: &'a Connection,
    owner: &'a str,
    primary: &'a str,
    mailbox: &'a str,
}

impl Context<'_> {
    fn token(&self, email: &str, protocol: &str, create: bool) -> Result<Vec<u8>> {
        if email == self.owner
            && protocol == "imap"
            && serde_json::from_str::<Value>(self.primary)?[1] == "imap"
        {
            return Ok(Vec::new());
        }
        let args = params![self.primary, email, protocol];
        if create {
            self.cache.execute(
                "INSERT OR IGNORE INTO rule_link_keys(owner,email,protocol)
                 SELECT owner,email,protocol FROM linked_mailboxes WHERE owner=? AND email=? AND protocol=?",
                args,
            )?;
        }
        Ok(self.cache.query_row(
            "SELECT token FROM rule_link_keys JOIN linked_mailboxes USING(owner,email,protocol)
             WHERE owner=? AND email=? AND protocol=?",
            args,
            |r| r.get(0),
        )?)
    }

    fn binding(&self, a: &Action, create: bool) -> Result<(User, Vec<u8>)> {
        let email = a.mailbox.as_str();
        let protocol = a.protocol.as_str();
        ensure!(matches!(protocol, "imap" | "pop") && matches!(a.kind.as_str(), "move" | "copy"));
        let remote = links::remote(self.cache, self.primary, email, protocol)?;
        let mut target = User {
            email: email.into(),
            protocol: protocol.into(),
            remote,
            password: String::new(),
            owner: String::new(),
            identity: Uuid::new_v4().to_string(),
            expires: Instant::now(),
        };
        target.scope(self.primary);
        // A separately owned hosted login can change its password to revoke
        // access. Bind that hash without persisting either login password.
        let mut external_hash = None;
        if target.remote.is_none() {
            let (belongs, hash): (bool, String) = self.db.query_row(
                "SELECT owner=?,hash FROM enabled_mailboxes JOIN accounts USING(email) WHERE email=?",
                params![self.owner, email],
                |r| Ok((r.get(0)?,r.get(1)?)),
            )?;
            if !belongs {
                external_hash = Some(hash);
            }
        }

        let source_key = if self.mailbox.starts_with('[') {
            let source: Vec<String> = serde_json::from_str(self.mailbox)?;
            ensure!(source.len() == 6 && source[0] == "provider" && source[1] == self.primary);
            if let Some(r) = &target.remote {
                ensure!(
                    !(source[2] == protocol
                        && source[4].eq_ignore_ascii_case(&r.server)
                        && source[5].eq_ignore_ascii_case(&r.username)),
                    "Same provider mailbox"
                );
            }
            self.token(&source[3], &source[2], create)?
        } else {
            let (src, proto) = self
                .mailbox
                .strip_prefix("pop:")
                .map_or((self.mailbox, "imap"), |s| (s, "pop"));
            ensure!(
                self.db
                    .prepare("SELECT 1 FROM enabled_mailboxes WHERE owner=? AND email=?")?
                    .exists(params![self.owner, src])?
            );
            ensure!(target.remote.is_some() || src != email || proto != protocol);
            self.token(src, proto, create)?
        };
        let target_key = self.token(email, protocol, create)?;
        let aad = serde_json::to_vec(&(
            "arrival-target/v1",
            self.primary,
            self.mailbox,
            source_key,
            email,
            protocol,
            target_key,
            &target.remote,
            external_hash,
        ))?;
        Ok((target, aad))
    }
}

pub(crate) fn prepare(
    session: &links::Session,
    owner: &str,
    mailbox: &str,
    actions: &[&Action],
) -> Result<Vec<Grant>> {
    if actions.is_empty() {
        return Ok(vec![]);
    }
    let db = engine::store()?;
    let primary = primary_scope(&db, owner)?;
    ensure!(owner == session.primary.email && primary == session.primary.owner);
    let cache = storage::account(&primary)?;
    let context = Context {
        db: &db,
        cache: &cache,
        owner,
        primary: &primary,
        mailbox,
    };
    // When editing another mailbox, the active browser identity can itself
    // be a destination. Always load the latest link rather than a stale
    // session's credentials after a concurrent reconnect.
    let mut current = session.clone();
    current.active = current.primary.clone();
    let mut grants = vec![];
    let mut seen = std::collections::HashSet::new();
    for a in actions {
        if !seen.insert((&a.mailbox, &a.protocol)) {
            continue;
        }
        let (target, aad) = context.binding(a, true)?;
        let verified = links::settings_target(
            &current,
            &json!({"mailboxEmail":a.mailbox,"mailboxProtocol":a.protocol}),
        )?;
        ensure!(target.owner == verified.owner);
        let secret = if target.remote.is_some() && target.protocol == "imap" {
            verified.password.as_bytes()
        } else {
            &[]
        };
        grants.push(Grant {
            email: a.mailbox.clone(),
            protocol: a.protocol.clone(),
            sealed: config::seal(&aad, secret)?,
        });
    }
    Ok(grants)
}

pub(crate) fn save(db: &Connection, owner: &str, mailbox: &str, grants: &[Grant]) -> Result<()> {
    db.execute(
        "DELETE FROM rule_grants WHERE owner=? AND mailbox=?",
        params![owner, mailbox],
    )?;
    for g in grants {
        db.execute(
            "INSERT INTO rule_grants VALUES(?,?,?,?,?)",
            params![owner, mailbox, g.email, g.protocol, g.sealed],
        )?;
    }
    Ok(())
}

pub(crate) fn resolve(db: &Connection, owner: &str, mailbox: &str, a: &Action) -> Result<User> {
    let primary = primary_scope(db, owner)?;
    let cache = storage::account(&primary)?;
    let context = Context {
        db,
        cache: &cache,
        owner,
        primary: &primary,
        mailbox,
    };
    let (mut user, aad) = context.binding(a, false)?;
    let sealed: Vec<u8> = db.query_row(
        "SELECT sealed FROM rule_grants WHERE owner=? AND mailbox=? AND email=? AND protocol=?",
        params![owner, mailbox, a.mailbox, a.protocol],
        |r| r.get(0),
    )?;
    user.password = String::from_utf8(config::open(&aad, &sealed)?)?;
    Ok(user)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grants_follow_rewrap_but_not_reconnect_or_reassignment() -> Result<()> {
        let db = open_db(":memory:")?;
        db.execute_batch(include_str!("engine/schema.sql"))?;
        db.execute_batch("INSERT INTO domains(name,dkim) VALUES('test',X'00');
            INSERT INTO accounts(email,domain,hash) VALUES('a@test','test','one'),('b@test','test','two');
            INSERT INTO arrival_rules VALUES('a@test','a@test',1,'[]',1);")?;
        let cache = open_db(":memory:")?;
        cache.execute_batch(include_str!("schema.sql"))?;
        let owner = "a@test";
        let primary = primary_scope(&db, owner)?;
        let p = User {
            email: owner.into(),
            protocol: "imap".into(),
            owner: primary.clone(),
            remote: None,
            password: "original".into(),
            identity: String::new(),
            expires: Instant::now(),
        };
        let mut m = p.clone();
        m.email = "b@test".into();
        m.password = "mailbox-password".into();
        let ctx = Context {
            db: &db,
            cache: &cache,
            primary: &primary,
            owner,
            mailbox: owner,
        };
        let a = Action {
            kind: "move".into(),
            folder: "INBOX".into(),
            protocol: "imap".into(),
            mailbox: m.email.clone(),
        };
        assert!(ctx.binding(&a, true).is_err()); // known address, never linked
        assert!(
            ctx.binding(
                &Action {
                    mailbox: owner.into(),
                    ..a.clone()
                },
                true
            )
            .is_err()
        );
        links::save(&cache, &p, &m)?;
        let (_, aad) = ctx.binding(&a, true)?;
        let sealed = config::seal(&aad, b"")?;
        let read = || -> Result<()> {
            config::open(&ctx.binding(&a, false)?.1, &sealed)?;
            Ok(())
        };
        read()?;
        links::rekey(&cache, &p, "new")?;
        read()?;
        db.execute("INSERT INTO suspended_accounts VALUES('b@test')", [])?;
        assert!(read().is_err());
        db.execute("DELETE FROM suspended_accounts", [])?;
        db.execute(
            "UPDATE accounts SET hash='rotated' WHERE email='b@test'",
            [],
        )?;
        assert!(read().is_err());
        db.execute("UPDATE accounts SET hash='two' WHERE email='b@test'", [])?;
        read()?;
        links::save(&cache, &p, &m)?;
        assert!(read().is_err());
        assert_ne!(ctx.binding(&a, true)?.1, aad);
        cache.execute("DELETE FROM linked_mailboxes", [])?;
        assert!(ctx.binding(&a, false).is_err());
        m.remote = Some(Remote {
            server: "imap.example.test".into(),
            username: "remote".into(),
            smtp: String::new(),
            oauth: None,
        });
        links::save(&cache, &p, &m)?;
        let (_, remote_aad) = ctx.binding(&a, true)?;
        let remote_secret = config::seal(&remote_aad, b"remote-secret")?;
        assert!(config::open(&aad, &remote_secret).is_err());
        cache.execute("UPDATE linked_servers SET server='new.example.test'", [])?;
        assert!(config::open(&ctx.binding(&a, false)?.1, &remote_secret).is_err());
        save(
            &db,
            owner,
            owner,
            &[Grant {
                email: m.email,
                protocol: m.protocol,
                sealed,
            }],
        )?;
        db.execute("DELETE FROM arrival_rules", [])?;
        assert!(!db.prepare("SELECT 1 FROM rule_grants")?.exists([])?);
        Ok(())
    }
}
