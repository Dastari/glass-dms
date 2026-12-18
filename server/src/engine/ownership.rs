use super::*;

pub fn allowed(db: &Connection, mailbox: &str) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM enabled_mailboxes WHERE email=?")?
        .exists([canonical(mailbox)])?)
}

// Forwarding destinations do not inherit an alias's sending rights.
pub fn sending_aliases(db: &Connection, mailbox: &str) -> Result<Vec<String>> {
    Ok(db.prepare_cached("SELECT a.address FROM aliases a
        JOIN enabled_mailboxes m ON m.email=a.email
        JOIN domain_grants g ON g.owner=m.owner AND g.domain=substr(a.address,instr(a.address,'@')+1)
        JOIN domains d ON d.name=g.domain AND d.enabled=1
        WHERE a.email=? ORDER BY a.address")?
        .query_map([mailbox],|row|row.get(0))?.collect::<rusqlite::Result<_>>()?)
}
pub fn can_send_as(db: &Connection, mailbox: &str, sender: &str) -> Result<bool> {
    if mailbox.eq_ignore_ascii_case(sender) {
        return allowed(db, mailbox);
    }
    Ok(sending_aliases(db, mailbox)?
        .iter()
        .any(|a| a.eq_ignore_ascii_case(sender)))
}

pub fn domains(db: &Connection, owner: &str) -> Result<Vec<String>> {
    Ok(db.prepare("SELECT domain FROM domain_grants JOIN domains ON name=domain WHERE owner=? AND enabled=1 ORDER BY domain")?
        .query_map([owner], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

// Admin provisioning may insert the login and grant domains together.
pub fn set_domains(db: &Connection, owner: &str, names: &[String]) -> Result<()> {
    let tx = db
        .is_autocommit()
        .then(|| db.unchecked_transaction())
        .transpose()?;
    ensure!(
        db.prepare("SELECT 1 FROM login_identities WHERE email=?")?
            .exists([owner])?,
        "unknown login"
    );
    db.execute("DELETE FROM domain_grants WHERE owner=?", [owner])?;
    for domain in names {
        ensure!(
            db.execute(
                "INSERT INTO domain_grants(owner,domain) SELECT ?, name FROM domains WHERE name=?",
                params![owner, domain]
            )? == 1,
            "unknown domain"
        );
    }
    if let Some(tx) = tx {
        tx.commit()?;
    }
    Ok(())
}

fn validate(email: &str) -> Result<()> {
    ensure!(
        smtp::mailbox(email).as_deref() == Some(email) && email == canonical(email),
        "invalid address"
    );
    Ok(())
}

pub fn login_add(db: &Connection, email: &str, password: &str, description: &str) -> Result<()> {
    validate(email)?;
    db.execute(
        "INSERT INTO login_users(email,hash,description) VALUES(?,?,?)",
        params![email, hash(password)?, description],
    )?;
    Ok(())
}

pub fn create(db: &Connection, owner: &str, email: &str, password: &str) -> Result<()> {
    add_account(db, Some(owner), email, password, "", 0)
}

pub(super) fn add_account(
    db: &Connection,
    owner: Option<&str>,
    email: &str,
    password: &str,
    description: &str,
    quota: i64,
) -> Result<()> {
    validate(email)?;
    let domain = email.rsplit_once('@').context("domain")?.1;
    let digest = hash(password)?;
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    if let Some(owner) = owner {
        ensure!(tx.prepare("SELECT 1 FROM login_identities l JOIN domain_grants g ON g.owner=l.email JOIN domains d ON d.name=g.domain WHERE l.email=? AND g.domain=? AND l.enabled=1 AND d.enabled=1")?.exists(params![owner,domain])?, "domain not granted");
    }
    tx.execute(
        "INSERT INTO accounts(email,domain,hash,description,quota) VALUES(?,?,?,?,?)",
        params![email, domain, digest, description, quota],
    )?;
    if let Some(owner) = owner {
        tx.execute(
            "INSERT INTO mailbox_owners(email,owner) VALUES(?,?)",
            params![email, owner],
        )?;
    }
    for name in ["INBOX", "Sent", "Drafts", "Trash", "Junk", "Archive"] {
        tx.execute(
            "INSERT INTO boxes(email,name) VALUES(?,?)",
            params![email, name],
        )?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_runs_once_and_revocation_keeps_history() -> Result<()> {
        let db = Connection::open_in_memory()?;
        let schema = include_str!("schema.sql");
        db.execute_batch(schema.split_once("-- A standalone").unwrap().0)?;
        db.execute_batch(
            "INSERT INTO domains(name,dkim) VALUES('test',X'00'),('other',X'00');
            INSERT INTO accounts VALUES('me@test','test','x','',0);
            INSERT INTO boxes(email,name) VALUES('me@test','INBOX');
            INSERT INTO letters(box,uid,flags,raw) VALUES(1,1,'',X'FF');",
        )?;
        db.execute_batch(schema)?;
        assert_eq!(domains(&db, "me@test")?, ["test"]);
        assert!(allowed(&db, "me@test")?);
        assert!(set_domains(&db, "me@test", &["unknown".into()]).is_err());
        assert!(allowed(&db, "me@test")?);
        set_domains(&db, "me@test", &[])?;
        db.execute_batch(schema)?;
        assert!(!allowed(&db, "me@test")?);
        assert!(
            db.prepare("SELECT 1 FROM letters WHERE box=1")?
                .exists([])?
        );
        assert!(
            db.prepare("SELECT 1 FROM login_identities WHERE email='me@test' AND enabled")?
                .exists([])?
        );
        Ok(())
    }

    #[test]
    fn external_owner_gets_only_granted_mailboxes() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(
            "INSERT INTO domains(name,dkim) VALUES('team.test',X'00'),('other.test',X'00');",
        )?;
        let owner = "me@outside.test";
        let pass = "unique-test-password";
        let child = "work@team.test";
        let tx = db.unchecked_transaction()?;
        login_add(&tx, owner, pass, "Me")?;
        set_domains(&tx, owner, &["team.test".into()])?;
        tx.commit()?;
        assert!(create(&db, owner, "work@other.test", pass).is_err());
        create(&db, owner, child, pass)?;
        assert!(allowed(&db, child)?);
        assert!(domains(&db, child)?.is_empty());
        assert!(set_domains(&db, child, &["other.test".into()]).is_err());
        assert_eq!(
            db.query_row("SELECT count(*) FROM boxes WHERE email=?", [child], |r| r
                .get::<_, i32>(
                0
            ))?,
            6
        );
        assert!(
            !db.prepare("SELECT 1 FROM login_identities WHERE email=?")?
                .exists([child])?
        );
        assert!(
            db.execute("INSERT INTO aliases VALUES(?,?)", params![owner, child])
                .is_err()
        );
        assert!(login_add(&db, child, pass, "").is_err());
        set_domains(&db, owner, &[])?;
        assert!(!allowed(&db, child)?);
        Ok(())
    }
}
