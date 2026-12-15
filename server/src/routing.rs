//! Only delivery creates jobs. IMAP APPEND, manual moves and rule copies cannot
//! recursively trigger rules. No provider call runs under a write transaction.
use super::*;
use rule_eval::Action;

pub(crate) fn enqueue(db: &Connection, folder: &str, box_id: i64, uid: i64) -> Result<()> {
    if folder.eq_ignore_ascii_case("INBOX") {
        db.execute("INSERT INTO rule_jobs SELECT l.id,r.owner,r.revision FROM letters l JOIN boxes b ON b.id=l.box JOIN enabled_mailboxes e ON e.email=b.email JOIN arrival_rules r ON r.mailbox=b.email AND r.owner=e.owner WHERE l.box=? AND l.uid=? AND r.active=1",params![box_id,uid])?;
    }
    Ok(())
}

fn destination(a: &Action) -> Option<&str> {
    match a.kind.as_str() {
        "copy" | "move" => Some(&a.folder),
        "archive" => Some("Archive"),
        "trash" => Some("Trash"),
        "junk" => Some("Junk"),
        _ => None,
    }
}

fn set_flag(flags: &mut String, a: &Action) {
    let flag = match a.kind.as_str() {
        "flag" | "unflag" => r"\Flagged",
        "read" | "unread" => r"\Seen",
        _ => return,
    };
    let mut parts: Vec<_> = flags
        .split_whitespace()
        .filter(|s| !s.eq_ignore_ascii_case(flag))
        .collect();
    if !a.kind.starts_with("un") {
        parts.push(flag);
    }
    *flags = parts.join(" ");
}

fn has(flags: &str, flag: &str) -> bool {
    flags
        .split_whitespace()
        .any(|s| s.eq_ignore_ascii_case(flag))
}

pub(crate) fn was_delivered(db: &Connection, owner: &str, raw: &[u8]) -> Result<bool> {
    Ok(db
        .prepare_cached(
            "SELECT 1 FROM rule_receipts WHERE account=? AND digest=? AND expires>=unixepoch()",
        )?
        .exists(params![owner, openssl::sha::sha256(raw).as_slice()])?)
}

fn external(target: &User, folder: &str, raw: &[u8], flags: &str, date: Option<i64>) -> Result<()> {
    use imap::types::Flag;
    ensure!(raw.len() <= engine::LIMIT);
    let cache = storage::account(&target.owner)?;
    if target.protocol == "pop" {
        let tx = cache.unchecked_transaction()?;
        ensure!(
            mail::folders(target, &tx)?
                .iter()
                .any(|f| f["name"] == folder)
        );
        let uid = Uuid::new_v4().to_string();
        let item = mime::summary(raw, &uid, has(flags, r"\Seen"), has(flags, r"\Flagged"));
        tx.execute(
            "INSERT INTO messages VALUES(?,?,'pop',?,?,?)",
            params![target.owner, folder, uid, item.to_string(), raw],
        )?;
        tx.commit()?;
        return Ok(());
    }
    ensure!(target.remote.is_some());
    let mut c = protocol::imap(target)?;
    let encoded = mailbox_name::encode(folder)
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    if folder.eq_ignore_ascii_case("INBOX") {
        // A linked Inbox is polled separately. Record before APPEND so a
        // simultaneous poll cannot route the same copy straight back.
        cache.execute("DELETE FROM rule_receipts WHERE expires<unixepoch()", [])?;
        cache.execute(
            "INSERT OR REPLACE INTO rule_receipts VALUES(?,?,unixepoch()+2592000)",
            params![target.owner, openssl::sha::sha256(raw).as_slice()],
        )?;
    }
    let mut cmd = c.append(&encoded, raw);
    cmd.flags(
        [
            (r"\Seen", Flag::Seen),
            (r"\Flagged", Flag::Flagged),
            (r"\Answered", Flag::Answered),
            (r"\Draft", Flag::Draft),
        ]
        .into_iter()
        .filter_map(|(s, f)| has(flags, s).then_some(f))
        .collect::<Vec<_>>(),
    );
    if let Some(ts) = date.and_then(|d| chrono::DateTime::from_timestamp(d, 0)) {
        cmd.internal_date(ts.fixed_offset());
    }
    cmd.finish()?;
    Ok(())
}

pub(crate) fn deliver_to(
    u: &User,
    a: &Action,
    raw: &[u8],
    flags: &str,
    date: Option<i64>,
) -> Result<()> {
    let db = engine::store()?;
    let (owner, mailbox) = behaviour::scope(&db, u)?;
    let target = rule_grants::resolve(&db, &owner, &mailbox, a)?;
    if target.protocol == "pop" || target.remote.is_some() {
        return external(&target, &a.folder, raw, flags, date);
    }
    let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)?;
    rule_grants::resolve(&tx, &owner, &mailbox, a)?;
    let id = engine::boxid(&tx, &target.email, &mailbox_name::encode(&a.folder))?;
    engine::insert(&tx, id, raw, flags, date)?;
    tx.commit()?;
    Ok(())
}

// Independent stores cannot share the hosted transaction. Claim the job
// before APPEND, and reduce a confirmed move to a local removal. If the
// process stops after APPEND, keep the original and never replay the copy.
fn dispatch(
    db: &Connection,
    id: i64,
    mailbox: &str,
    revision: i64,
    raw: &[u8],
    actions: Vec<Action>,
) -> Result<Vec<Action>> {
    if !actions.iter().any(|a| !a.mailbox.is_empty()) {
        return Ok(actions);
    }
    let (owner,mut flags,date):(String,String,i64)=db.query_row("SELECT owner,flags,received FROM rule_jobs JOIN letters ON letter=id WHERE id=? AND revision=?",params![id,revision],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    let mut hosted = vec![];
    let mut claimed = false;
    for mut action in actions {
        set_flag(&mut flags, &action);
        if !action.mailbox.is_empty() {
            let target = rule_grants::resolve(db, &owner, mailbox, &action)?;
            if target.remote.is_some() || target.protocol == "pop" {
                if !claimed {
                    ensure!(db.execute("INSERT INTO dispatched_jobs SELECT letter FROM rule_jobs j JOIN arrival_rules r USING(owner,revision) WHERE j.letter=? AND r.mailbox=? AND r.active=1",params![id,mailbox])?==1);
                    claimed = true;
                }
                external(&target, &action.folder, raw, &flags, Some(date))?;
                engine::log(db, mailbox, "Rule transfer", &action.kind, raw.len());
                if action.kind == "copy" {
                    continue;
                }
                action.kind = "delete".into();
                action.mailbox.clear();
            }
        }
        hosted.push(action);
    }
    Ok(hosted)
}
fn execute(db: &Connection, id: i64, mailbox: &str, actions: &[Action]) -> Result<()> {
    if actions.is_empty() {
        return Ok(());
    }
    let (raw,mut flags,date,brand):(Vec<u8>,String,i64,Option<String>)=db.query_row("SELECT raw,flags,received,domain FROM letters LEFT JOIN authenticated_senders ON letter=id WHERE id=?",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    for a in actions {
        if let Some(dest) = destination(a) {
            let address = if a.mailbox.is_empty() {
                mailbox
            } else {
                let owner: String =
                    db.query_row("SELECT owner FROM rule_jobs WHERE letter=?", [id], |r| {
                        r.get(0)
                    })?;
                let target = rule_grants::resolve(db, &owner, mailbox, a)?;
                ensure!(target.remote.is_none() && target.protocol == "imap");
                &a.mailbox
            };
            let target = engine::boxid(db, address, &mailbox_name::encode(dest))?;
            if a.kind != "copy" {
                db.execute("DELETE FROM letters WHERE id=?", [id])?;
            }
            let uid = engine::insert(db, target, &raw, &flags, Some(date))?;
            if let Some(domain) = &brand {
                brand::record(db, target, uid, domain)?;
            }
            if a.kind != "copy" {
                return Ok(());
            }
        } else if a.kind == "delete" {
            db.execute("DELETE FROM letters WHERE id=?", [id])?;
            return Ok(());
        } else {
            set_flag(&mut flags, a);
        }
    }
    db.execute("UPDATE letters SET flags=? WHERE id=?", params![flags, id])?;
    Ok(())
}

fn next(db: &Connection) -> Result<bool> {
    let Some(id) = db
        .query_row(
            "SELECT letter FROM rule_jobs ORDER BY letter LIMIT 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
    else {
        return Ok(false);
    };
    // Check again after evaluation in case a user moved the message, changed
    // their rules, lost access or deleted the account while Jev was responding.
    const JOB: &str = "SELECT b.email,r.config,l.raw,r.revision FROM rule_jobs j JOIN letters l ON l.id=j.letter JOIN boxes b ON b.id=l.box JOIN enabled_mailboxes e ON e.email=b.email JOIN arrival_rules r ON r.owner=j.owner AND r.owner=e.owner AND r.mailbox=b.email AND r.revision=j.revision WHERE j.letter=? AND b.name='INBOX' AND r.active=1";
    let job = db
        .query_row(JOB, [id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Vec<u8>>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .optional()?;
    if db
        .prepare("SELECT 1 FROM dispatched_jobs WHERE letter=?")?
        .exists([id])?
    {
        db.execute("DELETE FROM rule_jobs WHERE letter=?", [id])?;
        return Ok(true);
    }
    let plan = job
        .map(|(email, config, raw, revision)| {
            let rules: Vec<rule_eval::Rule> = serde_json::from_str(&config)?;
            let actions = if rules.iter().any(|r| r.enabled && r.uses_jev()) {
                let account = format!("[{}, {}, {}]", json!(host()), json!("imap"), json!(email));
                let owner: String =
                    db.query_row("SELECT owner FROM rule_jobs WHERE letter=?", [id], |r| {
                        r.get(0)
                    })?;
                behaviour::automatic(
                    &rules,
                    db,
                    &owner,
                    &email,
                    &storage::account(&account)?,
                    &account,
                    &raw,
                )?
            } else {
                rule_eval::evaluate(&rules, &raw)?
            };
            let actions = dispatch(db, id, &email, revision, &raw, actions)?;
            Ok::<_, anyhow::Error>((email, revision, actions))
        })
        .transpose();
    let mut tx =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    match plan {
        Ok(Some((email, revision, actions)))
            if tx.query_row(JOB, [id], |r| r.get::<_, i64>(3)).optional()? == Some(revision) =>
        {
            let sp = tx.savepoint()?;
            if execute(&sp, id, &email, &actions).is_ok() {
                sp.commit()?;
                if !actions.is_empty() {
                    engine::log(&tx, &email, "Rule applied", "Hosted", 0);
                }
            } else {
                drop(sp);
                engine::log(&tx, &email, "Rule failed", "Check destination and quota", 0);
                eprintln!("Mailbox rule actions rolled back. Check destinations and quota.");
            }
        }
        Err(_) => {
            tx.execute("INSERT INTO activity(mailbox,event,detail) SELECT b.email,'Rule failed','Evaluation or transfer failed' FROM letters l JOIN boxes b ON b.id=l.box WHERE l.id=?",[id])?;
        }
        _ => (),
    }
    tx.execute("DELETE FROM rule_jobs WHERE letter=?", [id])?;
    tx.commit()?;
    Ok(true)
}

pub(crate) fn start() {
    std::thread::spawn(|| {
        let mut prune = Instant::now();
        loop {
            let res = engine::store().and_then(|db| {
                if Instant::now() >= prune {
                    db.execute("DELETE FROM activity WHERE at<unixepoch()-2592000", [])?;
                    prune = Instant::now() + Duration::from_secs(3600);
                }
                while next(&db)? {}
                Ok(())
            });
            if res.is_err() {
                eprintln!("Rule queue unavailable");
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

pub(crate) fn pop_transfer(u: &User, raw: &[u8], actions: Vec<Action>) -> Result<Vec<Action>> {
    let mut local = vec![];
    let mut flags = String::new();
    for mut a in actions {
        set_flag(&mut flags, &a);
        if !a.mailbox.is_empty() {
            deliver_to(u, &a, raw, &flags, None)?;
            if a.kind == "copy" {
                continue;
            }
            a.kind = "delete".into();
        }
        local.push(a);
    }
    Ok(local)
}

// POP keeps one retrieved marker even if a rule discards the local copy.
pub(crate) fn pop(
    db: &Connection,
    owner: &str,
    uid: &str,
    raw: &[u8],
    folder: &str,
    actions: &[Action],
) -> Result<()> {
    let mut final_folder = folder;
    let mut summary = mime::summary(raw, uid, false, false);
    for a in actions {
        if let Some(dest) = destination(a) {
            if !["Archive", "Trash", "Junk", "Sent", "Drafts"].contains(&dest) {
                ensure!(
                    db.prepare("SELECT 1 FROM folders WHERE account=? AND folder=?")?
                        .exists(params![owner, dest])?
                );
            }
            if a.kind == "copy" {
                let copy = Uuid::new_v4().to_string();
                let mut item = summary.clone();
                item["id"] = json!(copy);
                db.execute(
                    "INSERT INTO messages VALUES(?,?,'pop',?,?,?)",
                    params![owner, dest, copy, item.to_string(), raw],
                )?;
            } else {
                final_folder = dest;
            }
        } else {
            match a.kind.as_str() {
                "delete" => return Ok(()),
                "flag" | "unflag" => summary["flagged"] = json!(a.kind == "flag"),
                "read" | "unread" => summary["seen"] = json!(a.kind == "read"),
                _ => (),
            }
        }
    }
    db.execute(
        "INSERT INTO messages VALUES(?,?,'pop',?,?,?)",
        params![owner, final_folder, uid, summary.to_string(), raw],
    )?;
    Ok(())
}

#[test]
fn jobs_are_atomic_and_do_not_replay_or_follow_stale_rules() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("engine/schema.sql"))?;
    db.execute_batch("INSERT INTO domains(name,dkim) VALUES('test',X'00');
      INSERT INTO accounts(email,domain,hash) VALUES('a@test','test','x');
      INSERT OR IGNORE INTO domain_grants(owner,domain) VALUES('a@test','test');
      INSERT INTO boxes(email,name) VALUES('a@test','INBOX'),('a@test','Games'),('a@test','Archive');")?;
    let config = json!([{"enabled":true,"name":"Steam","match":"all","conditions":[],"question":"","branches":[{"answer":"","threshold":0,"actions":[{"kind":"flag","folder":""},{"kind":"copy","folder":"Archive"},{"kind":"move","folder":"Games"}]}]}]);
    db.execute(
        "INSERT INTO arrival_rules VALUES('a@test','a@test',1,?,1)",
        [config.to_string()],
    )?;
    let deliver = || -> Result<()> {
        let tx = db.unchecked_transaction()?;
        let uid = engine::insert(&tx, 1, b"Subject: Steam Sale\r\n\r\nHello", "", Some(42))?;
        brand::record(&tx, 1, uid, "test")?;
        enqueue(&tx, "INBOX", 1, uid)?;
        tx.commit()?;
        Ok(())
    };
    deliver()?;
    assert!(next(&db)?);
    assert!(!next(&db)?);
    assert_eq!(db.query_row("SELECT count(*) FROM letters l JOIN authenticated_senders ON letter=l.id WHERE box IN (2,3) AND flags='\\Flagged' AND received=42",[],|r|r.get::<_,i64>(0))?,2);
    deliver()?;
    db.execute("UPDATE boxes SET name='Renamed' WHERE id=2", [])?;
    assert!(next(&db)?);
    assert_eq!(
        db.query_row("SELECT count(*) FROM letters", [], |r| r.get::<_, i64>(0))?,
        3
    );
    deliver()?;
    db.execute("UPDATE boxes SET name='Games' WHERE id=2", [])?;
    db.execute("UPDATE arrival_rules SET revision=2", [])?;
    assert!(next(&db)?);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM letters WHERE box=1 AND flags=''",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        2
    );
    Ok(())
}
