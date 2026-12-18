use super::*;

pub(crate) fn live(c: &mut protocol::Imap) -> Result<Vec<Value>> {
    let names = c.list(Some(""), Some("*"))?;
    let subscribed = c.lsub(Some(""), Some("*")).ok();
    let mut result = vec![];
    for n in names.iter() {
        if n.attributes().contains(&NameAttribute::NoSelect) {
            continue;
        }
        let name = decode(n.name()).unwrap_or_else(|| n.name().into());
        let mut entry = folder(&name, n.attributes());
        if entry["role"] == "folder"
            && let Some((prefix, leaf)) = name.split_once('/')
            && matches!(prefix, "[Gmail]" | "[Google Mail]")
        {
            entry["role"] = json!(match leaf {
                "Sent Mail" | "Sent Items" => "sent",
                "Drafts" => "drafts",
                "Spam" => "junk",
                "Trash" | "Bin" => "trash",
                "All Mail" | "Important" | "Starred" => "special",
                _ => "folder",
            });
        }
        entry["delimiter"] = json!(n.delimiter());
        entry["canNest"] =
            json!(n.delimiter().is_some() && !n.attributes().contains(&NameAttribute::NoInferiors));
        entry["subscribed"] = json!(
            subscribed
                .as_ref()
                .map(|list| list.iter().any(|s| s.name() == n.name()))
        );
        result.push(entry);
    }
    // Prefer explicit SPECIAL-USE flags over an ordinary folder with a
    // matching English name. Some servers only advertise Gmail's paths.
    for role in ROLES {
        let priority = result
            .iter()
            .position(|row| row["role"] == role && !field(row, "name").eq_ignore_ascii_case(role));
        if let Some(index) = priority {
            for (n, row) in result.iter_mut().enumerate() {
                if n != index && row["role"] == role {
                    row["role"] = json!("special");
                }
            }
        }
    }
    Ok(result)
}

// Count all hosted folders in a single snapshot. The IMAP server stores modified
// UTF-7 names and space-delimited flags, including arbitrary user keywords.
pub(crate) fn hosted(db: &Connection, email: &str) -> Result<Vec<Value>> {
    let mut stmt = db.prepare(
        r"SELECT b.name, b.subscribed, count(l.id),
          count(l.id) FILTER (WHERE instr(' ' || lower(l.flags) || ' ', ' \seen ') = 0)
          FROM boxes b LEFT JOIN letters l ON l.box=b.id
          WHERE b.email=? GROUP BY b.id ORDER BY b.id",
    )?;
    Ok(stmt
        .query_map([email], |row| {
            let encoded = row.get::<_, String>(0)?;
            let name = decode(&encoded).unwrap_or(encoded);
            let mut item = folder(&name, &[]);
            item["subscribed"] = json!(row.get::<_, bool>(1)?);
            item["total"] = json!(row.get::<_, u32>(2)?);
            item["unread"] = json!(row.get::<_, u32>(3)?);
            Ok(item)
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub(super) fn pop_counts(db: &Connection, owner: &str, folders: &mut [Value]) -> Result<()> {
    let mut stmt = db.prepare(
        "SELECT folder, count(*), count(*) FILTER (WHERE NOT json_extract(summary,'$.seen'))
         FROM messages WHERE account=? AND generation='pop' GROUP BY folder",
    )?;
    let counts = stmt
        .query_map([owner], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (r.get::<_, u32>(1)?, r.get::<_, u32>(2)?),
            ))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;
    for item in folders {
        let (total, unread) = counts.get(field(item, "name")).copied().unwrap_or_default();
        item["total"] = json!(total);
        item["unread"] = json!(unread);
    }
    Ok(())
}

pub(super) fn remote(user: &User) -> Result<Vec<Value>> {
    let mut c = protocol::imap(user)?;
    let mut entries = live(&mut c)?;
    for item in &mut entries {
        // STATUS UNSEEN is a count. SELECT's UNSEEN is the first unseen sequence number.
        match c.status(encode(field(item, "name")), "(MESSAGES UNSEEN)") {
            Ok(status) => {
                item["total"] = json!(status.exists);
                item["unread"] = json!(status.unseen);
            }
            Err(e @ (imap::error::Error::ConnectionLost | imap::error::Error::Io(_))) => {
                return Err(e.into());
            }
            // A provider can refuse STATUS on a shared folder or after a concurrent
            // rename. Keep the rest of the list and omit this badge.
            Err(_) => {}
        }
    }
    Ok(entries)
}

fn valid(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && !name.chars().any(char::is_control)
}

// Use the same score threshold as the visible warning badges. Only consider
// persisted decisions for this exact account, folder and UIDVALIDITY.
pub(crate) fn cleanup_matches(
    db: &Connection,
    owner: &str,
    folder: &str,
    generation: &str,
    d: &Value,
) -> Result<HashSet<String>> {
    let defaults = json!(["spam", "phishing"]);
    let tags = d
        .get("tags")
        .unwrap_or(&defaults)
        .as_array()
        .context("invalid tags")?;
    ensure!(
        !tags.is_empty()
            && tags.len() <= 11
            && tags.iter().all(|t| matches!(
                t.as_str(),
                Some(
                    "spam"
                        | "phishing"
                        | "promotional"
                        | "newsletter"
                        | "notification"
                        | "other"
                        | "personal"
                        | "work"
                        | "receipt"
                        | "finance"
                        | "travel"
                )
            )),
        "invalid tags"
    );
    let mut stmt = db.prepare(
        "SELECT DISTINCT uid FROM message_checks, json_each(?4) tag
         WHERE account=?1 AND folder=?2 AND generation=?3 AND (
           json_extract(result,'$.category')=tag.value OR
           (tag.value IN ('spam','phishing') AND json_extract(result,'$.'||tag.value)>=0.7)
         )",
    )?;
    Ok(stmt
        .query_map(
            params![owner, folder, generation, serde_json::to_string(tags)?],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?)
}

fn move_folder_messages(
    u: &User,
    db: &Connection,
    mut client: Option<protocol::Imap>,
    entries: &[Value],
    d: &Value,
) -> Result<Value> {
    let from = field(d, "folder");
    let cleanup = d["action"] == "cleanup";
    let role = if cleanup { "junk" } else { "trash" };
    let dest = entries
        .iter()
        .find(|e| e["role"] == role)
        .map(|e| field(e, "name"));
    let (generation, mut ids) = if let Some(c) = client.as_mut() {
        let g = c
            .examine(encode(from))?
            .uid_validity
            .context("missing UIDVALIDITY")?
            .to_string();
        (
            g,
            c.uid_search("ALL")?
                .into_iter()
                .map(|n| n.to_string())
                .collect::<Vec<_>>(),
        )
    } else {
        let mut stmt = db.prepare(
            "SELECT uid FROM messages WHERE account=? AND folder=? AND generation='pop'",
        )?;
        (
            "pop".into(),
            stmt.query_map(params![u.owner, from], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?,
        )
    };
    if cleanup {
        let matches = cleanup_matches(db, &u.owner, from, &generation, d)?;
        ids.retain(|uid| matches.contains(uid));
    }
    let target = dest.unwrap_or(if cleanup { "Junk" } else { "Trash" });
    ensure!(target != from && !target.is_empty());
    if dest.is_none() && !ids.is_empty() {
        client
            .as_mut()
            .context("missing destination")?
            .create(encode(target))?;
    }
    drop(client);
    let mut receipts = vec![];
    let mut count = 0;
    for chunk in ids.chunks(50) {
        let set = chunk.iter().map(String::as_str).collect::<Vec<_>>();
        let Ok((_, receipt)) = message(u, db, from, &generation, &set, "move", target) else {
            break;
        };
        receipts.push(receipt);
        count += chunk.len();
    }
    Ok(
        json!({"ok":count==ids.len(),"moved":count,"generation":generation,"dest":target,"receipts":receipts}),
    )
}

pub(super) fn change(u: &User, db: &mut Connection, d: &Value) -> Result<Value> {
    let mut op = field(d, "action");
    let from = field(d, "folder");
    let to = field(d, "name").trim();
    let mut client = if u.protocol == "imap" {
        Some(protocol::imap(u)?)
    } else {
        None
    };
    // Mutations must always use a live LIST, never the offline fallback.
    let entries = match &mut client {
        Some(c) => mapped(u, db, live(c)?)?,
        None => super::folders(u, db)?,
    };
    let mut renames = vec![];
    let mut children = Vec::new();
    let mut changed = Vec::<String>::new();
    let mut generation = "pop".to_string();
    if matches!(op, "" | "create" | "rename") {
        ensure!(valid(to), "invalid name");
        ensure!(
            !entries.iter().any(|e| e["name"] == to
                || e["role"] != "folder" && field(e, "name").eq_ignore_ascii_case(to)),
            "duplicate folder"
        );
    }
    if !matches!(op, "" | "create") {
        let entry = entries
            .iter()
            .find(|e| e["name"] == from)
            .context("unknown folder")?;
        let role = field(entry, "role");
        match op {
            "cleanup" if matches!(role, "inbox" | "folder") => {
                return move_folder_messages(u, db, client, &entries, d);
            }
            "empty" if role == "junk" => return move_folder_messages(u, db, client, &entries, d),
            "empty" if role == "trash" => {
                if let Some(delim) = entry["delimiter"].as_str().filter(|d| !d.is_empty()) {
                    let prefix = format!("{from}{delim}");
                    for child in &entries {
                        let name = field(child, "name");
                        if name.starts_with(&prefix) {
                            ensure!(child["role"] == "folder", "system folder");
                            children.push(name);
                        }
                    }
                    children.sort_by_key(|name| std::cmp::Reverse(name.len()));
                }
            }
            "empty-bypass" if role == "junk" => op = "empty",
            "empty-bypass" | "cleanup" => bail!("system folder"),
            "rename" | "delete" | "empty" => ensure!(role == "folder", "system folder"),
            _ => (),
        }
        if matches!(op, "rename" | "delete") {
            let prefix = entry["delimiter"]
                .as_str()
                .map(|delim| format!("{from}{delim}"));
            if op == "rename" {
                ensure!(
                    folder(to, &[])["role"] == "folder"
                        && !prefix.as_ref().is_some_and(|p| to.starts_with(p)),
                    "invalid name"
                );
            }
            for item in &entries {
                let name = field(item, "name");
                if name == from || prefix.as_ref().is_some_and(|p| name.starts_with(p)) {
                    ensure!(item["role"] == "folder", "system folder");
                    ensure!(op != "delete" || name == from, "has children");
                    let new = format!("{to}{}", &name[from.len()..]);
                    ensure!(
                        op != "rename" || !entries.iter().any(|e| e["name"] == new),
                        "duplicate folder"
                    );
                    renames.push((name, new));
                }
            }
        }
    }
    if op == "status" {
        if let Some(c) = &mut client {
            let info = c.examine(encode(from))?;
            return Ok(
                json!({"total":info.exists,"unread":c.uid_search("UNSEEN")?.len(),"uidValidity":info.uid_validity,"nextUid":info.uid_next}),
            );
        }
        let (total,unread):(i64,i64)=db.query_row("SELECT count(*),count(*) FILTER(WHERE NOT json_extract(summary,'$.seen')) FROM messages WHERE account=? AND folder=?",params![u.owner,from],|row|Ok((row.get(0)?,row.get(1)?)))?;
        return Ok(json!({"total":total,"unread":unread}));
    }
    if let Some(c) = &mut client {
        let name = encode(from);
        match op {
            "" | "create" => c.create(encode(to))?,
            "rename" => c.rename(name, encode(to))?,
            "delete" => c.delete(name)?,
            "subscribe" => c.subscribe(name)?,
            "unsubscribe" => c.unsubscribe(name)?,
            "read" | "unread" | "empty" => {
                let selected = c.select(name)?;
                if op == "empty" {
                    if selected.exists > 0 {
                        ensure!(c.capabilities()?.has_str("UIDPLUS"), "no uidplus");
                    }
                    // IMAP DELETE removes the mailbox and its messages. Keep Trash selected.
                    for child in &children {
                        c.delete(encode(child))?;
                    }
                }
                if selected.exists > 0 {
                    if op == "empty" {
                        // Only expunge UIDs present when the action began, even on busy folders.
                        let ids = c
                            .uid_search("ALL")?
                            .into_iter()
                            .map(|i| i.to_string())
                            .collect::<Vec<_>>();
                        for chunk in ids.chunks(300) {
                            let set = chunk.join(",");
                            c.uid_store(&set, "+FLAGS.SILENT (\\Deleted)")?;
                            c.uid_expunge(&set)?;
                        }
                    } else {
                        generation = selected
                            .uid_validity
                            .context("missing UIDVALIDITY")?
                            .to_string();
                        changed = c
                            .uid_search(if op == "read" { "UNSEEN" } else { "SEEN" })?
                            .into_iter()
                            .map(|uid| uid.to_string())
                            .collect();
                        for chunk in changed.chunks(300) {
                            c.uid_store(
                                chunk.join(","),
                                if op == "read" {
                                    "+FLAGS.SILENT (\\Seen)"
                                } else {
                                    "-FLAGS.SILENT (\\Seen)"
                                },
                            )?;
                        }
                    }
                }
            }
            _ => bail!("invalid action"),
        }
    }
    let tx = db.transaction()?;
    let local = client.is_none();
    match op {
        "" | "create" => {
            if local {
                tx.execute("INSERT INTO folders VALUES(?,?)", params![u.owner, to])?;
            }
        }
        "rename" => {
            for (old, new) in renames {
                if local {
                    tx.execute(
                        "UPDATE folders SET folder=? WHERE account=? AND folder=?",
                        params![new, u.owner, old],
                    )?;
                } else {
                    tx.execute(
                        "DELETE FROM messages WHERE account=? AND folder=?",
                        params![u.owner, new],
                    )?;
                }
                tx.execute(
                    "DELETE FROM message_sort_keys WHERE account=? AND folder IN (?,?)",
                    params![u.owner, old, new],
                )?;
                tx.execute(
                    "UPDATE messages SET folder=? WHERE account=? AND folder=?",
                    params![new, u.owner, old],
                )?;
            }
        }
        "delete" | "empty" => {
            for target in children.into_iter().chain([from]) {
                tx.execute(
                    "DELETE FROM message_sort_keys WHERE account=? AND folder=?",
                    params![u.owner, target],
                )?;
                tx.execute(
                    "DELETE FROM messages WHERE account=? AND folder=?",
                    params![u.owner, target],
                )?;
                if local && (op == "delete" || target != from) {
                    tx.execute(
                        "DELETE FROM folders WHERE account=? AND folder=?",
                        params![u.owner, target],
                    )?;
                }
            }
        }
        "read" | "unread" => {
            if local {
                changed=tx.prepare("SELECT uid FROM messages WHERE account=? AND folder=? AND json_extract(summary,'$.seen')<>?")?.query_map(params![u.owner,from,op=="read"],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?;
            }
            let mut update=tx.prepare("UPDATE messages SET summary=json_set(summary,'$.seen',json(?)) WHERE account=? AND folder=? AND generation=? AND uid=?")?;
            for uid in &changed {
                update.execute(params![
                    (op == "read").to_string(),
                    u.owner,
                    from,
                    generation,
                    uid
                ])?;
            }
        }
        "subscribe" | "unsubscribe" if !local => (),
        _ => bail!("invalid action"),
    }
    tx.execute("DELETE FROM folder_cache WHERE account=?", [&u.owner])?;
    tx.commit()?;
    Ok(json!({"ok":true,"generation":generation,"changed":changed}))
}

#[test]
fn protect_system_folders() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    let user = User {
        remote: None,
        email: String::new(),
        identity: String::new(),
        password: String::new(),
        protocol: "pop".into(),
        owner: "test".into(),
        expires: Instant::now(),
    };
    for folder in STANDARD {
        for action in ["empty", "rename", "delete", "empty-bypass"] {
            if action == "empty" && matches!(folder, "Junk" | "Trash")
                || action == "empty-bypass" && folder == "Junk"
            {
                continue;
            }
            assert_eq!(
                change(
                    &user,
                    &mut db,
                    &json!({"action":action,"folder":folder,"name":"custom"})
                )
                .unwrap_err()
                .to_string(),
                "system folder"
            );
        }
    }
    use NameAttribute::*;
    for attribute in [
        Trash,
        Sent,
        Junk,
        All,
        Flagged,
        Extension("\\Important".into()),
    ] {
        assert_ne!(folder("Localized", &[attribute])["role"], "folder");
    }
    Ok(())
}

#[test]
fn native_badges_follow_delivery_flags_moves_and_removal() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../engine/schema.sql"))?;
    db.execute_batch(r"
        INSERT INTO domains VALUES('test',1,x'01');
        INSERT INTO accounts VALUES ('a@test','test','x','',0),('b@test','test','x','',0);
        INSERT INTO boxes(email,name) VALUES('a@test','INBOX'),('a@test','&U,BTFw-'),('b@test','INBOX');
        INSERT INTO letters(box,uid,raw,flags) VALUES
          (1,1,x'00','\Flagged \SEEN'), (1,2,x'00','\SeenLater'),(3,1,x'00','');
    ")?;
    let rows = hosted(&db, "a@test")?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["total"], 2);
    assert_eq!(rows[0]["unread"], 1);
    assert_eq!(rows[1]["name"], "台北");
    assert_eq!(rows[1]["total"], 0);
    assert_eq!(rows[1]["unread"], 0);
    db.execute(
        "INSERT INTO letters(box,uid,raw,flags) VALUES(1,3,x'00','')",
        [],
    )?;
    assert_eq!(hosted(&db, "a@test")?[0]["unread"], 2);
    db.execute(
        r"UPDATE letters SET flags='\Seen' WHERE box=1 AND uid=2",
        [],
    )?;
    assert_eq!(hosted(&db, "a@test")?[0]["unread"], 1);
    db.execute("UPDATE letters SET box=2 WHERE box=1 AND uid=3", [])?;
    let rows = hosted(&db, "a@test")?;
    assert_eq!(rows[0]["unread"], 0);
    assert_eq!(rows[1]["unread"], 1);
    db.execute("DELETE FROM letters WHERE box=2", [])?;
    assert_eq!(hosted(&db, "a@test")?[1]["unread"], 0);
    Ok(())
}

#[test]
fn pop_badges_include_empty_folders_and_respect_account_scope() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    let user = User {
        remote: None,
        email: "a@test".into(),
        identity: String::new(),
        password: String::new(),
        protocol: "pop".into(),
        owner: "a".into(),
        expires: Instant::now(),
    };
    db.execute_batch(
        r#"INSERT INTO folders VALUES('a','Work');
        INSERT INTO messages VALUES
          ('a','Work','pop','1','{"seen":true}',NULL),
          ('a','Work','pop','2','{"seen":false}',NULL),
          ('b','Work','pop','2','{"seen":false}',NULL);"#,
    )?;
    let items = super::folders(&user, &db)?;
    assert_eq!(items[0]["total"], 0);
    assert_eq!(items[0]["unread"], 0);
    let work = items.iter().find(|v| v["name"] == "Work").unwrap();
    assert_eq!(work["total"], 2);
    assert_eq!(work["unread"], 1);
    Ok(())
}

#[test]
fn cleanup_and_junk_empty_preserve_unmatched_mail() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    let user = User {
        remote: None,
        email: String::new(),
        identity: String::new(),
        password: String::new(),
        protocol: "pop".into(),
        owner: "a".into(),
        expires: Instant::now(),
    };
    for i in 0..56 {
        let owner = if i == 55 { "b" } else { "a" };
        let result = match i {
            0 => json!({"spam":0.69,"category":"personal"}),
            1 => json!({"spam":0.0,"category":"promotional"}),
            2 => json!({"phishing":0.9}),
            _ => json!({"spam":0.7}),
        };
        db.execute(
            "INSERT INTO messages VALUES(?,'INBOX','pop',?,'{}',NULL)",
            params![owner, i],
        )?;
        db.execute(
            "INSERT INTO message_checks VALUES(?,'INBOX','pop',?,'Jev',?)",
            params![owner, i, result.to_string()],
        )?;
    }
    let count = |db: &Connection, folder: &str| {
        db.query_row(
            "SELECT count(*) FROM messages WHERE account='a' AND folder=?",
            [folder],
            |r| r.get::<_, u32>(0),
        )
    };
    let result = change(
        &user,
        &mut db,
        &json!({"folder":"INBOX","action":"cleanup"}),
    )?;
    assert_eq!(result["moved"], 53);
    assert_eq!(result["receipts"].as_array().unwrap().len(), 2);
    assert_eq!(count(&db, "INBOX")?, 2);
    assert_eq!(count(&db, "Junk")?, 53);
    change(&user, &mut db, &json!({"folder":"Junk","action":"empty"}))?;
    assert_eq!(count(&db, "Trash")?, 53);
    assert_eq!(count(&db, "Junk")?, 0);
    change(
        &user,
        &mut db,
        &json!({"folder":"INBOX","action":"cleanup","tags":["promotional"]}),
    )?;
    assert_eq!(count(&db, "Junk")?, 1);
    change(
        &user,
        &mut db,
        &json!({"folder":"Junk","action":"empty-bypass"}),
    )?;
    assert_eq!(count(&db, "Junk")?, 0);
    assert_eq!(count(&db, "Trash")?, 53);
    for name in ["Trash/A", "Trash/A/B", "Trashcan"] {
        db.execute("INSERT INTO folders VALUES('a',?)", [name])?;
        db.execute(
            "INSERT INTO messages VALUES('a',?,'pop','1','{}',NULL)",
            [name],
        )?;
    }
    db.execute("INSERT INTO folders VALUES('b','Trash/A')", [])?;
    change(&user, &mut db, &json!({"folder":"Trash","action":"empty"}))?;
    assert_eq!(count(&db, "Trash/A/B")?, 0);
    assert_eq!(count(&db, "Trashcan")?, 1);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM folders WHERE folder LIKE 'Trash/%'",
            [],
            |r| r.get::<_, u32>(0)
        )?,
        1
    );
    assert_eq!(count(&db, "Trash")?, 0);
    assert_eq!(count(&db, "INBOX")?, 1);
    assert_eq!(
        db.query_row("SELECT count(*) FROM message_checks", [], |r| r
            .get::<_, u32>(0))?,
        2
    );
    Ok(())
}

const ROLES: [&str; 5] = ["sent", "drafts", "archive", "junk", "trash"];
fn mapping(db: &Connection, owner: &str) -> Result<Value> {
    let saved: Option<String> = db
        .query_row(
            "SELECT mapping FROM folder_mapping WHERE account=?",
            [owner],
            |r| r.get(0),
        )
        .optional()?;
    Ok(serde_json::from_str(saved.as_deref().unwrap_or("{}"))?)
}
fn assign(entries: &mut [Value], map: &Value) {
    let available: HashSet<_> = entries
        .iter()
        .map(|r| field(r, "name").to_owned())
        .collect();
    for row in entries.iter_mut() {
        let role = field(row, "role").to_string();
        let name = field(row, "name").to_string();
        if let Some(key) = ROLES.iter().find(|k| map[**k] == name) {
            row["role"] = json!(key);
        } else if available.contains(field(map, &role)) && ROLES.contains(&role.as_str()) {
            row["role"] = json!("special");
        }
    }
}
pub(super) fn mapped(u: &User, db: &Connection, mut rows: Vec<Value>) -> Result<Vec<Value>> {
    if u.remote.is_some() {
        assign(&mut rows, &mapping(db, &u.owner)?);
    }
    Ok(rows)
}
pub(crate) fn configure(u: &User, d: &Value) -> Result<Response> {
    if u.remote.is_none() || u.protocol != "imap" {
        return Ok(error(400, "Choose a linked IMAP account."));
    }
    let db = storage::account(&u.owner)?;
    let rows = live(&mut protocol::imap(u)?)?;
    if let Some(map) = d.get("mapping") {
        let mut names = HashSet::new();
        if !map.as_object().is_some_and(|obj| {
            obj.iter().all(|(role, name)| {
                ROLES.contains(&role.as_str())
                    && name.is_string()
                    && names.insert(name)
                    && rows
                        .iter()
                        .any(|r| r["name"] == *name && r["role"] != "inbox")
            })
        }) {
            return Ok(error(
                400,
                "Choose a different existing folder for each role.",
            ));
        }
        let tx = db.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO folder_mapping VALUES(?,?)",
            params![u.owner, map.to_string()],
        )?;
        tx.execute("DELETE FROM folder_cache WHERE account=?", [&u.owner])?;
        tx.commit()?;
    }
    Ok(Json(json!({"folders":rows,"mapping":mapping(&db,&u.owner)?})).into_response())
}
#[test]
fn mapped_role_wins() {
    let mut rows = [folder("Sent", &[]), folder("[Gmail]/Sent Mail", &[])];
    assign(&mut rows, &json!({"sent":"[Gmail]/Sent Mail"}));
    assert_eq!(rows[1]["role"], "sent");
    assert_eq!(rows[0]["role"], "special");
}
