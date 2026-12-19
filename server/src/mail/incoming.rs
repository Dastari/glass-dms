//! Remote IMAP has no local delivery hook. Track a per-provider Inbox
//! high-water mark, including UIDVALIDITY so old mail cannot be replayed.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

fn lock(owner: &str) -> &'static Mutex<()> {
    // Serialize scans and rule activation without holding a DB transaction
    // across provider requests or allocating one lock per mailbox forever.
    static LOCKS: [Mutex<()>; 128] = [const { Mutex::new(()) }; 128];
    let mut hash = DefaultHasher::new();
    owner.hash(&mut hash);
    &LOCKS[hash.finish() as usize % LOCKS.len()]
}

fn checkpoint(db: &Connection, owner: &str, generation: u32, next: u32) -> Result<()> {
    ensure!(generation != 0 && next != 0, "invalid IMAP identifiers");
    db.execute(
        "INSERT INTO incoming_cursor VALUES(?,?,?) ON CONFLICT(account) DO UPDATE
         SET generation=excluded.generation, next_uid=excluded.next_uid
         WHERE generation<>excluded.generation OR next_uid<excluded.next_uid",
        params![owner, generation, next],
    )?;
    Ok(())
}

pub(crate) fn baseline(u: &User) -> Result<()> {
    if !engine::enabled() || u.remote.is_none() || u.protocol != "imap" {
        return Ok(());
    }
    let _guard = lock(&u.owner)
        .lock()
        .map_err(|_| anyhow::anyhow!("rule lock"))?;
    let mut c = protocol::imap(u)?;
    let selected = c.examine("INBOX")?;
    checkpoint(
        &storage::account(&u.owner)?,
        &u.owner,
        selected.uid_validity.context("UIDVALIDITY")?,
        selected.uid_next.context("UIDNEXT")?,
    )
}

fn start(db: &Connection, owner: &str, generation: u32, next: u32) -> Result<Option<u32>> {
    let first: Option<u32> = db
        .query_row(
            "SELECT next_uid FROM incoming_cursor WHERE account=? AND generation=?",
            params![owner, generation],
            |r| r.get(0),
        )
        .optional()?;
    // A new generation or lost cache is a new baseline, never a request to
    // run a destructive policy over the whole Inbox.
    if first.is_none() {
        checkpoint(db, owner, generation, next)?;
    }
    Ok(first.filter(|&n| n > 0 && n < next))
}

fn batch(found: impl IntoIterator<Item = u32>, first: u32, next: u32) -> (Vec<u32>, u32) {
    const LIMIT: usize = 50;
    let mut ids = found
        .into_iter()
        .filter(|uid| (first..next).contains(uid))
        .collect::<Vec<_>>();
    ids.sort_unstable();
    let until = ids.get(LIMIT).copied().unwrap_or(next);
    ids.truncate(LIMIT);
    (ids, until)
}

/// Use the user's existing mailboxes. Only implicit special-use targets may
/// be created, and a provider cannot redirect an action back to the Inbox.
fn destination(folders: &[Value], kind: &str, folder: &str) -> Result<(String, bool)> {
    let standard = match kind {
        "junk" => "Junk",
        "archive" => "Archive",
        "trash" => "Trash",
        "move" | "copy" => "",
        _ => bail!("unknown rule action"),
    };
    let found = folders.iter().find(|f| {
        if standard.is_empty() {
            f["name"] == folder
        } else {
            f["role"] == kind
        }
    });
    let dest = found.map_or(standard, |f| field(f, "name"));
    ensure!(
        !dest.is_empty()
            && !dest.eq_ignore_ascii_case("INBOX")
            && !dest.chars().any(char::is_control)
    );
    Ok((dest.to_owned(), found.is_none()))
}

fn transfer(
    c: &mut protocol::Imap,
    db: &mut Connection,
    owner: &str,
    source: (&str, &str),
    ids: &[&str],
    action: &str,
    dest: &str,
) -> Result<()> {
    let (folder, g) = source;
    let set = uid_set(ids)?;
    let receipt = imap_transfer(c, &set, ids, action, dest)?;
    let tx = db.transaction()?;
    history::propagate(&tx, owner, folder, g, dest, &receipt)?;
    if action != "copy" {
        for id in ids {
            tx.execute(
                "DELETE FROM messages WHERE account=? AND folder=? AND generation=? AND uid=?",
                params![owner, folder, g, id],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[derive(Debug, PartialEq)]
enum Command {
    Flag(&'static str, &'static str),
    Transfer(&'static str, String, bool),
    Deliver(rule_eval::Action, String),
}

// Resolve same-server destinations before changing flags or copying. Track
// the transferable flags at each step, so a later unflag cannot affect a
// previous copy. Provider keywords and session-only flags stay on the source.
fn commands(
    actions: &[rule_eval::Action],
    listing: &[Value],
    original: &[Flag<'_>],
) -> Result<Vec<Command>> {
    let mut out = vec![];
    let mut seen = original.contains(&Flag::Seen);
    let mut flagged = original.contains(&Flag::Flagged);
    for action in actions {
        let kind = action.kind.as_str();
        if kind == "stop" {
            break;
        }
        if !action.mailbox.is_empty() {
            ensure!(
                matches!(kind, "move" | "copy")
                    && matches!(action.protocol.as_str(), "imap" | "pop"),
                "invalid mailbox transfer"
            );
            let flags = [
                (seen, r"\Seen"),
                (flagged, r"\Flagged"),
                (original.contains(&Flag::Answered), r"\Answered"),
                (original.contains(&Flag::Draft), r"\Draft"),
            ]
            .into_iter()
            .filter_map(|(active, name)| active.then_some(name))
            .collect::<Vec<_>>()
            .join(" ");
            out.push(Command::Deliver(action.clone(), flags));
            if kind == "move" {
                // The delivery must return success before we reach this step.
                out.push(Command::Transfer("delete", String::new(), false));
                break;
            }
        } else if let Some(change) = flag_change(kind) {
            let key = if matches!(kind, "flag" | "unflag") {
                flagged = kind == "flag";
                "$.flagged"
            } else {
                seen = kind == "read";
                "$.seen"
            };
            out.push(Command::Flag(change, key));
        } else if kind == "delete" {
            out.push(Command::Transfer("delete", String::new(), false));
            break;
        } else {
            let (dest, create) = destination(listing, kind, &action.folder)?;
            if kind == "copy" {
                out.push(Command::Transfer("copy", dest, create));
            } else {
                out.push(Command::Transfer("move", dest, create));
                break;
            }
        }
    }
    Ok(out)
}

fn run_actions(
    c: &mut protocol::Imap,
    db: &mut Connection,
    u: &User,
    source: (&str, &str),
    revision: i64,
    message: &imap::types::Fetch<'_>,
    actions: &[rule_eval::Action],
) -> Result<()> {
    let (folder, g) = source;
    let owner = &u.owner;
    let source_uid = message.uid.context("missing UID")?;
    let uid = source_uid.to_string();
    let uid = uid.as_str();
    let listing = if actions.iter().any(|a| {
        a.mailbox.is_empty()
            && matches!(
                a.kind.as_str(),
                "copy" | "move" | "junk" | "archive" | "trash"
            )
    }) {
        folders::mapped(u, db, folders::live(c)?)?
    } else {
        vec![]
    };
    let plan = commands(actions, &listing, message.flags())?;
    if plan.is_empty() {
        return Ok(());
    }
    if plan
        .iter()
        .any(|cmd| matches!(cmd, Command::Transfer("delete", _, _)))
    {
        ensure!(
            c.capabilities()?.has_str("UIDPLUS"),
            "cannot safely expunge message"
        );
    }
    select(c, folder, g)?;
    if plan.iter().any(|cmd| matches!(cmd, Command::Deliver(..))) {
        // A provider may cap a partial FETCH at fewer bytes than requested.
        // Never remove the original in exchange for a truncated copy.
        ensure!(
            message.size.map(|n| n as usize) == message.body().map(<[u8]>::len),
            "incomplete message"
        );
        ensure!(
            c.uid_search(format!("UID {uid} UNDELETED"))?
                .contains(&source_uid),
            "message no longer available"
        );
    }
    for command in plan {
        match command {
            Command::Deliver(action, flags) => {
                crate::routing::deliver_to(
                    u,
                    &action,
                    message.body().context("missing message")?,
                    &flags,
                    message.internal_date().map(|date| date.timestamp()),
                )?;
                // A slow remote APPEND gives the user time to disable a rule.
                // In that case keep both copies and stop before expunging.
                ensure!(
                    behaviour::rules(u)?.revision == revision,
                    "mailbox rules changed"
                );
                if action.kind == "move" {
                    select(c, folder, g)?;
                }
            }
            Command::Flag(change, key) => {
                c.uid_store(uid, change)?;
                db.execute("UPDATE messages SET summary=json_set(summary,?,json(?)) WHERE account=? AND folder=? AND generation=? AND uid=?",
                    params![key,change.starts_with('+').to_string(),owner,folder,g,uid])?;
            }
            Command::Transfer(kind, dest, create) => {
                if kind != "delete" && dest == folder {
                    continue;
                }
                if create {
                    c.create(encode(&dest))?;
                }
                transfer(c, db, owner, source, &[uid], kind, &dest)?;
            }
        }
    }
    Ok(())
}

// Manual runs use the same evaluator and grants without advancing the arrival cursor.
pub(super) fn manual(u: &User, db: &mut Connection, d: &Value) -> Result<Value> {
    let _guard = lock(&u.owner)
        .lock()
        .map_err(|_| anyhow::anyhow!("rule lock"))?;
    let rules = behaviour::rules(u)?;
    ensure!(rules.revision.to_string() == field(d, "revision"));
    let (f, g, id) = (field(d, "folder"), field(d, "generation"), field(d, "id"));
    ensure!(!f.is_empty() && !f.chars().any(char::is_control) && !id.is_empty());
    let evaluate = |raw: &[u8]| -> Result<Vec<rule_eval::Action>> {
        let actions = behaviour::manual(
            u,
            &rules,
            db,
            raw,
            if d["bulk"] == true {
                ai::Kind::BulkRules
            } else {
                ai::Kind::ManualRules
            },
        )?;
        ensure!(behaviour::rules(u)?.revision == rules.revision);
        Ok(actions)
    };
    let changed = if u.protocol == "imap" {
        let uid = id.parse::<u32>()?;
        ensure!(uid > 0 && uid.to_string() == id);
        let mut c = protocol::imap(u)?;
        select(&mut c, f, g)?;
        let fetched = c.uid_fetch(id, "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[])")?;
        let m = fetched
            .iter()
            .find(|m| m.uid == Some(uid) && m.body().is_some())
            .context("Message moved")?;
        let raw = m.body().context("Missing body")?;
        ensure!(
            !m.flags().contains(&Flag::Deleted) && m.size.map(|v| v as usize) == Some(raw.len())
        );
        let actions = evaluate(raw)?;
        run_actions(&mut c, db, u, (f, g), rules.revision, m, &actions)?;
        !actions.is_empty()
    } else {
        ensure!(g == "pop" && u.protocol == "pop");
        let (raw,summary):(Vec<u8>,String)=db.query_row("SELECT raw,summary FROM messages WHERE account=? AND folder=? AND generation='pop' AND uid=?",params![u.owner,f,id],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let summary: Value = serde_json::from_str(&summary)?;
        let mut flags = vec![];
        if summary["seen"] == true {
            flags.push(Flag::Seen);
        }
        if summary["flagged"] == true {
            flags.push(Flag::Flagged);
        }
        let actions = evaluate(&raw)?;
        for cmd in commands(&actions, &folders(u, db)?, &flags)? {
            match cmd {
                Command::Deliver(a, flags) => {
                    crate::routing::deliver_to(u, &a, &raw, &flags, None)?;
                    ensure!(behaviour::rules(u)?.revision == rules.revision);
                }
                Command::Flag(change, key) => {
                    let action = match (key, change.starts_with('+')) {
                        ("$.seen", true) => "read",
                        ("$.seen", false) => "unread",
                        (_, true) => "flag",
                        _ => "unflag",
                    };
                    message(u, db, f, g, &[id], action, "")?;
                }
                Command::Transfer(kind, dest, _) if dest != f => {
                    message(u, db, f, g, &[id], kind, &dest)?;
                }
                _ => {}
            }
        }
        !actions.is_empty()
    };
    Ok(json!({"matched":changed}))
}

pub(super) fn apply(
    u: &User,
    db: &mut Connection,
    c: &mut protocol::Imap,
    selected: &imap::types::Mailbox,
) -> Result<()> {
    let Ok(_guard) = lock(&u.owner).try_lock() else {
        return Ok(());
    };
    let rules = behaviour::rules(u)?;
    let custom = rules.custom.iter().any(|r| r.enabled);
    let filtering = rules.move_blocked || rules.delete_blocked;
    if !filtering && !custom {
        return Ok(());
    }
    let generation = selected.uid_validity.context("UIDVALIDITY")?;
    let next = selected.uid_next.context("UIDNEXT")?;
    let Some(first) = start(db, &u.owner, generation, next)? else {
        return Ok(());
    };

    // Bound the work on one refresh. Ignore unsolicited FETCH results and
    // arrivals after EXAMINE, even on a provider with sparse UID allocation.
    let found = c.uid_search(format!("UID {first}:{} UNDELETED", next - 1))?;
    let (ids, until) = batch(found, first, next);
    let mut matched = vec![];
    if filtering && !ids.is_empty() {
        let set = ids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        let fetched = c.uid_fetch(set, "(UID INTERNALDATE BODY.PEEK[HEADER])")?;
        for m in fetched.iter() {
            if let (Some(id), Some(raw), Some(date)) = (m.uid, m.header(), m.internal_date())
                && ids.binary_search(&id).is_ok()
                && rules.blocked_since(raw, date.timestamp())
            {
                matched.push(id.to_string());
            }
        }
    }
    let g = generation.to_string();
    if !matched.is_empty() {
        let (action, dest) = if rules.delete_blocked {
            ("delete", String::new())
        } else {
            let (dest, create) =
                destination(&folders::mapped(u, db, folders::live(c)?)?, "junk", "")?;
            if create {
                c.create(encode(&dest))?;
            }
            ("move", dest)
        };
        select(c, "INBOX", &g)?;
        let ids = matched.iter().map(String::as_str).collect::<Vec<_>>();
        transfer(c, db, &u.owner, ("INBOX", &g), &ids, action, &dest)?;
    }
    if custom {
        // Never send policy-routed messages to Jev. PEEK one message at a
        // time, never classify truncated bodies, and resume on next sync
        // when this scan has used its time or bandwidth allowance.
        const LIMIT: usize = 25 * 1024 * 1024;
        let started = Instant::now();
        let mut bytes = 0;
        for id in ids {
            if bytes >= LIMIT || started.elapsed() >= Duration::from_secs(10) {
                return checkpoint(db, &u.owner, generation, id);
            }
            let uid = id.to_string();
            if matched.contains(&uid) {
                continue;
            }
            let fetched = c.uid_fetch(
                &uid,
                format!(
                    "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[]<0.{}>)",
                    LIMIT + 1
                ),
            )?;
            let Some((message, raw)) = fetched
                .iter()
                .filter(|m| m.uid == Some(id))
                .find_map(|m| m.body().map(|raw| (m, raw)))
            else {
                continue;
            };
            bytes += raw.len();
            if raw.len() > LIMIT {
                eprintln!("Oversized remote message left in Inbox without rule processing");
                continue;
            }
            // Incoming rules must not feed a message back into a second rule
            // chain when another mailbox just delivered it here via APPEND.
            if crate::routing::was_delivered(db, &u.owner, raw)? {
                continue;
            }
            if filtering && rules.blocked(raw) {
                // A missing INTERNALDATE or a block newer than this arrival
                // must not fall through to a destructive custom rule.
                continue;
            }
            // Reserve before the first side effect. A provider disconnect
            // after COPY or Jev may lose the acknowledgement. Never replay it.
            checkpoint(db, &u.owner, generation, id + 1)?;
            let result = behaviour::incoming(u, &rules, db, raw);
            // A message can be awaiting Jev when the user disables the
            // rules. Never apply a stale plan or send subsequent arrivals.
            if behaviour::rules(u)?.revision != rules.revision {
                return Ok(());
            }
            let Ok(actions) = result else {
                engine::record(&u.email, "Rule failed", "IMAP evaluation");
                eprintln!("Could not evaluate remote mailbox rules, message left in Inbox");
                continue;
            };
            if !actions.is_empty() {
                let outcome =
                    run_actions(c, db, u, ("INBOX", &g), rules.revision, message, &actions);
                engine::record(
                    &u.email,
                    if outcome.is_ok() {
                        "Rule applied"
                    } else {
                        "Rule failed"
                    },
                    "Linked IMAP",
                );
                outcome?;
            }
        }
    }
    checkpoint(db, &u.owner, generation, until)
}

#[test]
fn only_uid_arrivals_since_activation_in_the_same_mailbox_are_candidates() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    assert_eq!(start(&db, "alice", 1, 21)?, None);
    assert_eq!(start(&db, "alice", 1, 21)?, None);
    assert_eq!(start(&db, "alice", 1, 24)?, Some(21));
    assert_eq!(start(&db, "bob", 1, 24)?, None);
    checkpoint(&db, "alice", 1, 24)?;
    checkpoint(&db, "alice", 1, 22)?;
    assert_eq!(start(&db, "alice", 1, 25)?, Some(24));
    assert_eq!(start(&db, "alice", 2, 80)?, None);
    assert_eq!(start(&db, "alice", 2, 85)?, Some(80));
    assert_eq!(start(&db, "bob", 1, 85)?, Some(24));
    assert!(checkpoint(&db, "alice", 0, 1).is_err());
    assert!(checkpoint(&db, "alice", 2, 0).is_err());
    Ok(())
}

#[test]
fn sparse_batches_resume_at_the_first_unprocessed_arrival() {
    let found = (0..150).rev().filter(|id| id % 2 == 0);
    let (ids, until) = batch(found.clone(), 5, 112);
    assert_eq!(ids, (6..106).step_by(2).collect::<Vec<_>>());
    assert_eq!(until, 106);
    assert_eq!(batch(found, until, 112), (vec![106, 108, 110], 112));
    assert_eq!(batch([1, 99], 2, 99), (vec![], 99));
}

#[test]
fn rule_destinations_follow_special_use_and_require_existing_custom_folders() -> Result<()> {
    let folders = [
        json!({"role":"junk","name":"Spam"}),
        json!({"role":"folder","name":"Games"}),
    ];
    assert_eq!(destination(&folders, "junk", "")?, ("Spam".into(), false));
    assert_eq!(destination(&folders, "trash", "")?, ("Trash".into(), true));
    assert_eq!(
        destination(&folders, "archive", "")?,
        ("Archive".into(), true)
    );
    assert_eq!(
        destination(&folders, "move", "Games")?,
        ("Games".into(), false)
    );
    assert!(destination(&folders, "copy", "Missing").is_err());
    for name in ["inbox", "INBOX", "", "Bad\nName"] {
        assert!(destination(&[json!({"role":"junk","name":name})], "junk", "").is_err());
    }
    Ok(())
}

#[test]
fn remote_plan_preserves_order_and_rejects_missing_targets_before_writes() -> Result<()> {
    use Command::{Flag, Transfer};
    let action = |kind: &str, folder: &str| rule_eval::Action {
        kind: kind.into(),
        folder: folder.into(),
        mailbox: String::new(),
        protocol: String::new(),
    };
    let list = [
        json!({"role":"folder","name":"Games"}),
        json!({"role":"archive","name":"Archive"}),
    ];
    let mut actions = vec![
        action("flag", ""),
        action("copy", "Games"),
        action("read", ""),
        action("archive", ""),
    ];
    assert_eq!(
        commands(&actions, &list, &[])?,
        vec![
            Flag(r"+FLAGS.SILENT (\Flagged)", "$.flagged"),
            Transfer("copy", "Games".into(), false),
            Flag(r"+FLAGS.SILENT (\Seen)", "$.seen"),
            Transfer("move", "Archive".into(), false)
        ]
    );
    assert!(commands(&actions, &[], &[]).is_err());
    actions.insert(0, action("stop", ""));
    assert!(commands(&actions, &list, &[])?.is_empty());
    assert_eq!(
        commands(&[action("delete", "")], &[], &[])?,
        vec![Transfer("delete", "".into(), false)]
    );
    Ok(())
}

#[test]
fn cross_mailbox_move_delivers_before_expunge_and_copies_per_step_flags() -> Result<()> {
    let local = |kind: &str| rule_eval::Action {
        kind: kind.into(),
        folder: String::new(),
        mailbox: String::new(),
        protocol: String::new(),
    };
    let copy = rule_eval::Action {
        kind: "copy".into(),
        folder: "Games".into(),
        mailbox: "games@example.test".into(),
        protocol: "pop".into(),
    };
    let moving = rule_eval::Action {
        kind: "move".into(),
        folder: "INBOX".into(),
        mailbox: "archive@example.test".into(),
        protocol: "imap".into(),
    };
    let plan = commands(
        &[
            local("flag"),
            copy.clone(),
            local("unread"),
            moving.clone(),
            local("unflag"),
        ],
        &[],
        &[Flag::Seen, Flag::Recent, Flag::Answered],
    )?;
    assert_eq!(
        plan,
        vec![
            Command::Flag(r"+FLAGS.SILENT (\Flagged)", "$.flagged"),
            Command::Deliver(copy.clone(), r"\Seen \Flagged \Answered".into()),
            Command::Flag(r"-FLAGS.SILENT (\Seen)", "$.seen"),
            Command::Deliver(moving, r"\Flagged \Answered".into()),
            Command::Transfer("delete", String::new(), false)
        ]
    );
    assert_eq!(
        commands(std::slice::from_ref(&copy), &[], &[])?,
        vec![Command::Deliver(copy, String::new())]
    );
    Ok(())
}
