pub(crate) mod transfer;
use super::*;
pub(crate) mod folders;
mod history;
pub(crate) mod incoming;
pub(crate) mod process;
pub(super) mod recipients;
mod smart;
mod sort;
use imap::types::Flag;
use imap_proto::NameAttribute;
use mailbox_name::{decode, encode};
use std::collections::HashSet;
// BODYSTRUCTURE describes parts beyond the 2 KiB snippet without marking mail read.
fn has_attachments(part: &imap_proto::BodyStructure<'_>) -> bool {
    use imap_proto::BodyStructure::*;
    let common = match part {
        Multipart { common, bodies, .. } => {
            if bodies.iter().any(has_attachments) {
                return true;
            }
            common
        }
        Message { .. } => return true,
        Basic { common, .. } | Text { common, .. } => common,
    };
    if let Some(disposition) = &common.disposition {
        if disposition.ty.eq_ignore_ascii_case("attachment")
            || disposition
                .params
                .iter()
                .flatten()
                .any(|(k, _)| k.eq_ignore_ascii_case("filename"))
        {
            return true;
        }
        if disposition.ty.eq_ignore_ascii_case("inline") {
            return false;
        }
    }
    common
        .ty
        .params
        .iter()
        .flatten()
        .any(|(k, _)| k.eq_ignore_ascii_case("name"))
        || matches!(part, Basic { .. })
}
const STANDARD: [&str; 6] = ["INBOX", "Sent", "Drafts", "Archive", "Trash", "Junk"];
fn folder(name: &str, attrs: &[NameAttribute<'_>]) -> Value {
    use NameAttribute::*;
    let role = attrs
        .iter()
        .find_map(|a| match a {
            Archive => Some("Archive"),
            Drafts => Some("Drafts"),
            Sent => Some("Sent"),
            Trash => Some("Trash"),
            Junk => Some("Junk"),
            All | Flagged => Some("special"),
            Extension(s)
                if ["Important", "Spam", "Starred"]
                    .iter()
                    .any(|r| s.trim_start_matches('\\').eq_ignore_ascii_case(r)) =>
            {
                Some("special")
            }
            _ => None,
        })
        .or_else(|| {
            STANDARD
                .iter()
                .copied()
                .find(|n| name.eq_ignore_ascii_case(n))
        })
        .unwrap_or("folder");
    json!({"name":name,"role":role.to_lowercase(),"delimiter":"/","canNest":true})
}
pub fn folders(u: &User, db: &Connection) -> Result<Vec<Value>> {
    if u.protocol == "pop" {
        let mut out: Vec<_> = STANDARD.iter().map(|n| folder(n, &[])).collect();
        for n in db
            .prepare("SELECT folder FROM folders WHERE account=?")?
            .query_map([&u.owner], |r| r.get::<_, String>(0))?
        {
            let n = n?;
            if !STANDARD.contains(&n.as_str()) {
                out.push(folder(&n, &[]))
            }
        }
        folders::pop_counts(db, &u.owner, &mut out)?;
        return Ok(out);
    }
    let out = if engine::enabled() && u.remote.is_none() {
        folders::hosted(&engine::store()?, &u.email)?
    } else {
        match folders::remote(u) {
            Ok(rows) => folders::mapped(u, db, rows)?,
            Err(e) if offline(&e) => {
                let stored: String = db.query_row(
                    "SELECT listing FROM folder_cache WHERE account=?",
                    [&u.owner],
                    |r| r.get(0),
                )?;
                return Ok(serde_json::from_str(&stored)?);
            }
            Err(e) => return Err(e),
        }
    };
    if u.remote.is_some()
        && let Some(n) = out
            .iter()
            .find(|r| r["role"] == "inbox")
            .and_then(|r| r["unread"].as_i64())
    {
        db.execute(
            "INSERT OR REPLACE INTO inbox_badge VALUES(?,?)",
            params![u.owner, n],
        )?;
    }
    db.execute(
        "INSERT OR REPLACE INTO folder_cache VALUES(?,?)",
        params![u.owner, serde_json::to_string(&out)?],
    )?;
    Ok(out)
}
fn offline(e: &anyhow::Error) -> bool {
    e.to_string() == "unreachable"
        || e.is::<std::io::Error>()
        || matches!(
            e.downcast_ref::<imap::error::Error>(),
            Some(imap::error::Error::ConnectionLost | imap::error::Error::Io(_))
        )
}
fn select(c: &mut protocol::Imap, f: &str, g: &str) -> Result<()> {
    ensure!(
        c.select(encode(f))?
            .uid_validity
            .context("UIDVALIDITY")?
            .to_string()
            == g,
        "Mailbox changed"
    );
    Ok(())
}
// IMAP message sequence numbers follow ascending UIDs even after expunges.
// The newest page is counted backwards from EXAMINE's EXISTS.
fn sequence_window(total: usize, page: usize, newest: bool) -> Option<(usize, usize)> {
    let offset = page.checked_mul(50)?;
    if offset >= total {
        return None;
    }
    let end = (offset + 50).min(total);
    Some(if newest {
        (total - end + 1, total - offset)
    } else {
        (offset + 1, end)
    })
}

#[test]
fn sequence_pages_cover_large_and_partial_mailboxes() {
    assert_eq!(sequence_window(20000, 399, true), Some((1, 50)));
    assert_eq!(sequence_window(20000, 400, true), None);
    assert_eq!(sequence_window(53, 1, true), Some((1, 3)));
    assert_eq!(sequence_window(53, 1, false), Some((51, 53)));
    assert_eq!(sequence_window(0, 0, false), None);
}

fn sync(
    u: &User,
    db: &mut Connection,
    f: &str,
    q: &str,
    view: &str,
    page: usize,
    order: &str,
) -> Result<(String, Vec<String>, usize)> {
    let mut c = protocol::imap(u)?;
    if f == "INBOX"
        && page == 0
        && u.remote.is_some()
        && let Ok(status) = c.status("INBOX", "(UNSEEN)")
        && let Some(n) = status.unseen
    {
        db.execute(
            "INSERT OR REPLACE INTO inbox_badge VALUES(?,?)",
            params![u.owner, n],
        )?;
    }
    let selected = c.examine(encode(f))?;
    let g = selected.uid_validity.context("UIDVALIDITY")?.to_string();
    // The initial page still reconciles the cache and processes incoming
    // rules. Scrolling ordinary date-ordered folders only needs 50 UIDs.
    if page > 0 && view == "all" && q.is_empty() && matches!(order, "" | "newest" | "oldest") {
        let total = selected.exists as usize;
        let newest = order != "oldest";
        let Some((low, high)) = sequence_window(total, page, newest) else {
            return Ok((g, vec![], total));
        };
        let mut ids = c
            .fetch(format!("{low}:{high}"), "(UID)")?
            .iter()
            .filter(|m| (low..=high).contains(&(m.message as usize)))
            .filter_map(|m| m.uid)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        if newest {
            ids.reverse();
        }
        let mut subset = ids.into_iter().map(|id| id.to_string()).collect::<Vec<_>>();
        let refreshed = refresh_batch(u, db, &mut c, f, &g, &subset)?;
        subset.retain(|id| refreshed.contains(id));
        return Ok((g, subset, total));
    }
    if f.eq_ignore_ascii_case("INBOX")
        && engine::enabled()
        && u.remote.is_some()
        && incoming::apply(u, db, &mut c, &selected).is_err()
    {
        // Provider limitations must not prevent reading the Inbox.
        eprintln!("Could not apply incoming mailbox rules");
        ensure!(
            c.examine(encode(f))?.uid_validity == selected.uid_validity,
            "Mailbox changed"
        );
    }
    let mut query = match view {
        "unread" => "UNSEEN",
        "flagged" => "FLAGGED",
        _ => "ALL",
    }
    .to_string();
    if !q.is_empty() {
        ensure!(!q.contains(['\r', '\n', '\0']) && q.len() <= 1200);
        query = format!(
            "CHARSET UTF-8 {query} TEXT \"{}\"",
            q.replace('\\', "\\\\").replace('"', "\\\"")
        );
    }
    let mut ids = c.uid_search(&query)?.into_iter().collect::<Vec<_>>();
    let tx = db.transaction()?;
    tx.execute(
        "DELETE FROM messages WHERE account=? AND folder=? AND generation<>?",
        params![u.owner, f, g],
    )?;
    tx.execute(
        "DELETE FROM message_sort_keys WHERE account=? AND folder=? AND generation<>?",
        params![u.owner, f, g],
    )?;
    if query == "ALL" {
        let present: HashSet<_> = ids.iter().copied().collect();
        for uid in tx
            .prepare("SELECT uid FROM message_sort_keys WHERE account=? AND folder=?")?
            .query_map(params![u.owner, f], |r| r.get::<_, u32>(0))?
        {
            let uid = uid?;
            if !present.contains(&uid) {
                tx.execute(
                    "DELETE FROM message_sort_keys WHERE account=? AND folder=? AND uid=?",
                    params![u.owner, f, uid],
                )?;
            }
        }
        for uid in tx
            .prepare("SELECT uid FROM messages WHERE account=? AND folder=?")?
            .query_map(params![u.owner, f], |r| r.get::<_, String>(0))?
        {
            let uid = uid?;
            if !present.contains(&uid.parse::<u32>()?) {
                tx.execute(
                    "DELETE FROM messages WHERE account=? AND folder=? AND uid=?",
                    params![u.owner, f, uid],
                )?;
            }
        }
    }
    tx.commit()?;
    if let Some(category) = view.strip_prefix("category/") {
        let matched=db.prepare("SELECT uid FROM message_checks WHERE account=? AND folder=? AND generation=? AND (json_extract(result,'$.category')=?4 OR (?4 IN ('urgent','spam','phishing') AND json_extract(result,'$.'||?4)>=0.7))")?.query_map(params![u.owner,f,g,category],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<HashSet<_>>>()?;
        ids.retain(|id| matched.contains(&id.to_string()));
    }
    sort::imap(db, &mut c, &u.owner, f, &g, &mut ids, order)?;
    let total = ids.len();
    let subset = ids
        .into_iter()
        .skip(page * 50)
        .take(50)
        .map(|v| v.to_string())
        .collect::<Vec<_>>();
    refresh_batch(u, db, &mut c, f, &g, &subset)?;
    Ok((g, subset, total))
}

// Only UIDs returned by this fetch are eligible for a live smart-folder
// result. A message can be expunged between UID SEARCH and UID FETCH.
fn refresh_batch(
    u: &User,
    db: &mut Connection,
    c: &mut protocol::Imap,
    f: &str,
    g: &str,
    subset: &[String],
) -> Result<HashSet<String>> {
    let mut refreshed = HashSet::new();
    let mut missing = vec![];
    let mut known = vec![];
    for id in subset {
        if db
            .prepare(
                "SELECT 1 FROM messages WHERE account=? AND folder=? AND generation=? AND uid=? AND json_type(summary,'$.hasAttachments') IS NOT NULL",
            )?
            .exists(params![u.owner, f, g, id])?
        {
            known.push(id.clone())
        } else {
            missing.push(id.clone())
        }
    }
    for (set, fetch) in [
        (
            missing,
            "(UID FLAGS BODYSTRUCTURE BODY.PEEK[HEADER] BODY.PEEK[TEXT]<0.2048>)",
        ),
        (known, "(UID FLAGS)"),
    ] {
        if set.is_empty() {
            continue;
        }
        let response = c.uid_fetch(set.join(","), fetch)?;
        let tx = db.transaction()?;
        for m in response.iter() {
            let Some(id) = m.uid else {
                continue;
            };
            let uid = id.to_string();
            if !set.contains(&uid) {
                continue;
            }
            refreshed.insert(uid.clone());
            let seen = m.flags().contains(&Flag::Seen);
            let flagged = m.flags().contains(&Flag::Flagged);
            if let Some(h) = m.header() {
                let preview = [h, m.text().unwrap_or_default()].concat();
                let mut data = mime::summary(&preview, &uid, seen, flagged);
                if let Some(parts) = m.bodystructure() {
                    data["hasAttachments"] = json!(has_attachments(parts));
                }
                tx.execute("INSERT INTO messages VALUES(?,?,?,?,?,NULL) ON CONFLICT DO UPDATE SET summary=excluded.summary",params![u.owner,f,g,uid,data.to_string()])?;
            } else {
                tx.execute("UPDATE messages SET summary=json_set(summary,'$.seen',json(?),'$.flagged',json(?)) WHERE account=? AND folder=? AND generation=? AND uid=?",params![seen.to_string(),flagged.to_string(),u.owner,f,g,uid])?;
            }
        }
        tx.commit()?;
    }
    Ok(refreshed)
}
pub fn listing(
    u: &User,
    db: &mut Connection,
    f: &str,
    q: &str,
    view: &str,
    page: usize,
    order: &str,
) -> Result<Value> {
    ensure!(page <= 10000000);
    ensure!(
        matches!(
            order,
            "" | "newest" | "oldest" | "sender" | "recipient" | "subject"
        ),
        "invalid order"
    );
    let mut cached = false;
    let (g, ids, total) = if u.protocol == "imap" {
        match sync(u, db, f, q, view, page, order) {
            Ok(v) => v,
            Err(e) if offline(&e) => {
                cached = true;
                local(u, db, f, q, view, page, order)?
            }
            Err(e) => return Err(e),
        }
    } else {
        if f == "INBOX"
            && let Err(e) = protocol::retrieve(u, db)
        {
            if !offline(&e) {
                return Err(e);
            }
            cached = true
        }
        local(u, db, f, q, view, page, order)?
    };
    let mut items = vec![];
    for uid in ids {
        let key = params![u.owner, f, g, uid];
        let Some(s)=db.query_row("SELECT summary FROM messages WHERE account=? AND folder=? AND generation=? AND uid=?",key,|r|r.get::<_,String>(0)).optional()? else{continue};
        let mut item: Value = serde_json::from_str(&s)?;
        if g == "pop" && item.get("hasAttachments").is_none() {
            let raw: Option<Vec<u8>> = db.query_row(
                "SELECT raw FROM messages WHERE account=? AND folder=? AND generation=? AND uid=?",
                key,
                |r| r.get(0),
            )?;
            let attached = raw
                .as_deref()
                .and_then(|bytes| mail_parser::MessageParser::default().parse(bytes))
                .is_some_and(|m| m.attachments().next().is_some());
            item["hasAttachments"] = json!(attached);
            db.execute("UPDATE messages SET summary=json_set(summary,'$.hasAttachments',json(?)) WHERE account=? AND folder=? AND generation=? AND uid=?",params![attached.to_string(),u.owner,f,g,uid])?;
        }
        items.push(item);
    }
    brand::decorate(u, Some((f, &g)), &mut items)?;
    Ok(json!({"items":items,"total":total,"generation":g,"cached":cached}))
}
fn checks(db: &Connection, key: &[&dyn rusqlite::ToSql]) -> Result<Vec<Value>> {
    let results=db.prepare("SELECT result FROM message_checks WHERE account=? AND folder=? AND generation=? AND uid=?")?.query_map(key,|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(results
        .iter()
        .map(|s| serde_json::from_str(s))
        .collect::<serde_json::Result<_>>()?)
}
fn local(
    u: &User,
    db: &Connection,
    f: &str,
    q: &str,
    view: &str,
    page: usize,
    order: &str,
) -> Result<(String, Vec<String>, usize)> {
    let order_by = match order {
        "sender" => "ltrim(json_extract(summary,'$.sender'),char(34)) COLLATE NOCASE",
        "recipient" => "ltrim(json_extract(summary,'$.to'),char(34)) COLLATE NOCASE",
        "subject" => "json_extract(summary,'$.subject') COLLATE NOCASE",
        "oldest" if u.protocol == "imap" => "CAST(uid AS INTEGER)",
        "oldest" => "json_extract(summary,'$.date') ASC,uid ASC",
        _ if u.protocol == "imap" => "CAST(uid AS INTEGER) DESC",
        _ => "json_extract(summary,'$.date') DESC",
    };
    let filter = "WHERE account=? AND folder=? AND (?3='' OR instr(lower(summary),lower(?3))>0) AND CASE ? WHEN 'unread' THEN NOT json_extract(summary,'$.seen') WHEN 'flagged' THEN json_extract(summary,'$.flagged') ELSE 1 END AND (?='' OR EXISTS(SELECT 1 FROM message_checks c WHERE (c.account,c.folder,c.generation,c.uid)=(m.account,m.folder,m.generation,m.uid) AND (json_extract(c.result,'$.category')=?6 OR (?6 IN ('urgent','spam','phishing') AND json_extract(c.result,'$.'||?6)>=0.7))))";
    let cat = view.strip_prefix("category/").unwrap_or("");
    let (total, g): (i64, String) = db.query_row(
        &format!("SELECT count(*),coalesce(min(generation),'') FROM messages m {filter}"),
        params![u.owner, f, q, view, cat, cat],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut stmt=db.prepare(&format!("SELECT uid FROM messages m {filter} ORDER BY {order_by},CAST(uid AS INTEGER) DESC,uid DESC LIMIT 50 OFFSET ?7"))?;
    let ids = stmt
        .query_map(
            params![u.owner, f, q, view, cat, cat, page as i64 * 50],
            |r| r.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok((g, ids, total as usize))
}
// imap 2.4 quotes UID MOVE mailbox names but inserts UID COPY targets verbatim.
fn copy_target(dest: &str) -> String {
    format!(
        "\"{}\"",
        encode(dest).replace('\\', "\\\\").replace('"', "\\\"")
    )
}
fn uid_set(ids: &[&str]) -> Result<String> {
    for id in ids {
        let uid = id.parse::<u32>()?;
        ensure!(uid > 0 && uid.to_string() == *id, "invalid UID");
    }
    Ok(ids.join(","))
}

fn imap_transfer(
    c: &mut protocol::Imap,
    id: &str,
    ids: &[&str],
    action: &str,
    dest: &str,
) -> Result<history::Receipt> {
    let mut receipt = history::Receipt::default();
    let moving = action == "move" && c.capabilities()?.has_str("MOVE");
    let remove = action == "delete" || (action == "move" && !moving);
    if remove {
        ensure!(c.capabilities()?.has_str("UIDPLUS"));
    }
    if action != "delete" {
        let command = if moving { "MOVE" } else { "COPY" };
        let (reply, _) = c.run(format!("UID {command} {id} {}", copy_target(dest)))?;
        receipt = history::mapping(&reply, ids).unwrap_or_default();
    }
    if remove {
        c.uid_store(id, "+FLAGS.SILENT (\\Deleted)")?;
        c.uid_expunge(id)?;
    }
    Ok(receipt)
}

fn flag_change(action: &str) -> Option<&'static str> {
    match action {
        "read" | "open" => Some("+FLAGS.SILENT (\\Seen)"),
        "unread" => Some("-FLAGS.SILENT (\\Seen)"),
        "flag" => Some("+FLAGS.SILENT (\\Flagged)"),
        "unflag" => Some("-FLAGS.SILENT (\\Flagged)"),
        _ => None,
    }
}

pub(crate) fn message(
    u: &User,
    db: &Connection,
    f: &str,
    g: &str,
    ids: &[&str],
    action: &str,
    dest: &str,
) -> Result<(Vec<u8>, history::Receipt)> {
    let mut receipt = history::Receipt::default();
    ensure!(
        (1..=50).contains(&ids.len())
            && ids.iter().all(|s| !s.is_empty())
            && ids.iter().collect::<HashSet<_>>().len() == ids.len(),
        "invalid selection"
    );
    let id = ids[0];
    let key = params![u.owner, f, g, id];
    let read = matches!(action, "open" | "peek");
    ensure!(!read || ids.len() == 1);
    let mut raw = if read {
        db.query_row(
            "SELECT raw FROM messages WHERE account=? AND folder=? AND generation=? AND uid=?",
            key,
            |r| r.get::<_, Option<Vec<u8>>>(0),
        )?
    } else {
        None
    };
    let flag = match action {
        "move" | "copy" | "delete" | "peek" => "",
        _ => flag_change(action).context("invalid action")?,
    };
    if matches!(action, "move" | "copy") {
        ensure!(!dest.is_empty() && dest != f && !dest.chars().any(char::is_control));
        if u.protocol == "pop" {
            ensure!(folders(u, db)?.iter().any(|x| x["name"] == dest));
        }
    }
    if u.protocol == "imap" {
        let set = uid_set(ids)?;
        let id = set.as_str();
        let mut c = match protocol::imap(u) {
            Ok(c) => c,
            Err(e) if offline(&e) && read => return Ok((raw.context("Not cached")?, receipt)),
            Err(e) => return Err(e),
        };
        select(&mut c, f, g)?;
        if !read && !flag.is_empty() {
            receipt.changed = history::before_flags(&mut c, ids, action)?;
        } else if ids.len() > 1 || matches!(action, "copy" | "move" | "delete") {
            ensure!(
                c.uid_search(format!("UID {set}"))?.len() == ids.len(),
                "stale selection"
            );
        }
        if read && raw.is_none() {
            let response = c.uid_fetch(id, "(UID BODY.PEEK[])")?;
            let data = response
                .iter()
                .next()
                .and_then(|m| m.body())
                .context("missing message")?
                .to_vec();
            db.execute("UPDATE messages SET raw=?5 WHERE account=?1 AND folder=?2 AND generation=?3 AND uid=?4",params![u.owner,f,g,id,data])?;
            raw = Some(data)
        }
        if action == "peek" {
            return Ok((raw.context("Not cached")?, receipt));
        }
        if !flag.is_empty() {
            c.uid_store(id, flag)?;
        } else {
            receipt = imap_transfer(&mut c, id, ids, action, dest)?;
        }
    }
    if action == "peek" {
        return Ok((raw.context("Not cached")?, receipt));
    }
    let tx = db.unchecked_transaction()?;
    if u.protocol == "imap" {
        history::propagate(&tx, &u.owner, f, g, dest, &receipt)?;
    }
    for &id in ids {
        let key = params![u.owner, f, g, id];
        if u.protocol == "pop" {
            ensure!(
                tx.prepare_cached(
                    "SELECT 1 FROM messages WHERE account=? AND folder=? AND generation=? AND uid=?"
                )?
                .exists(key)?,
                "stale selection"
            );
        }
        if action == "copy" {
            if u.protocol == "pop" {
                let copy = Uuid::new_v4().to_string();
                receipt.changed.push(id.into());
                receipt.generation = g.into();
                receipt.assigned.push(copy);
            }
        } else if action == "move" && u.protocol == "pop" {
            receipt.changed.push(id.into());
            receipt.generation = g.into();
            receipt.assigned.push(id.into());
            tx.execute(
            "UPDATE messages SET folder=? WHERE account=? AND folder=? AND generation=? AND uid=?",
            params![dest, u.owner, f, g, id],
        )?;
        } else if flag.is_empty() {
            tx.execute(
                "DELETE FROM messages WHERE account=? AND folder=? AND generation=? AND uid=?",
                key,
            )?;
        } else {
            let name = if matches!(action, "flag" | "unflag") {
                "$.flagged"
            } else {
                "$.seen"
            };
            if u.protocol == "pop" && !read {
                let previous:bool=tx.query_row("SELECT json_extract(summary,?) FROM messages WHERE account=? AND folder=? AND generation=? AND uid=?", params![name,u.owner,f,g,id], |r|r.get(0))?;
                if previous != flag.starts_with('+') {
                    receipt.changed.push(id.into());
                }
            }
            tx.execute("UPDATE messages SET summary=json_set(summary,?,json(?)) WHERE account=? AND folder=? AND generation=? AND uid=?",params![name,flag.starts_with('+').to_string(),u.owner,f,g,id])?;
        }
    }
    if action == "copy" && u.protocol == "pop" {
        history::propagate(&tx, &u.owner, f, g, dest, &receipt)?;
    }
    tx.commit()?;
    Ok((raw.unwrap_or_default(), receipt))
}
fn append(u: &User, db: &Connection, raw: &[u8], draft: bool) -> Result<()> {
    if u.protocol == "pop" {
        ensure!(!draft);
        let id = Uuid::new_v4().to_string();
        db.execute(
            "INSERT INTO messages VALUES(?,'Sent','pop',?,?,?)",
            params![
                u.owner,
                id,
                mime::summary(raw, &id, true, false).to_string(),
                raw
            ],
        )?;
        return Ok(());
    }
    let target = if draft { "Drafts" } else { "Sent" };
    let folders = folders(u, db)?;
    let mut c = protocol::imap(u)?;
    let name = folders
        .iter()
        .find(|x| x["role"] == target.to_lowercase())
        .map(|x| field(x, "name"))
        .unwrap_or(target);
    if !folders.iter().any(|x| x["name"] == name) {
        c.create(encode(name))?;
    }
    let mut flags = vec![Flag::Seen];
    if draft {
        flags.push(Flag::Draft);
    }
    c.append(&encode(name), raw).flags(flags).finish()?;
    Ok(())
}
pub(super) fn send(
    u: &User,
    sender: &User,
    db: &Connection,
    d: &Value,
    files: Vec<Upload>,
    draft: bool,
) -> Result<Response> {
    let id = field(d, "id");
    ensure!(!id.is_empty());
    let alias = field(d, "sendAs");
    if !alias.is_empty()
        && (sender.remote.is_some()
            || !engine::enabled()
            || !engine::ownership::sending_aliases(&engine::store()?, &sender.email)?
                .iter()
                .any(|a| a == alias))
    {
        return Ok(error(
            403,
            "This alias is no longer available. Choose another From address.",
        ));
    }
    let envelope = if alias.is_empty() {
        &sender.email
    } else {
        alias
    };
    // A linked From mailbox owns its profile, Sent copies and recipient
    // history. The composing mailbox owns attachments and idempotency state.
    let linked = (u.owner != sender.owner)
        .then(|| storage::account(&sender.owner))
        .transpose()?;
    let sender_db = linked.as_ref().unwrap_or(db);
    let Ok((raw, copy, recipients)) =
        mime::compose(sender, &u.owner, db, sender_db, d, files, draft)
    else {
        return Ok(error(
            400,
            "Check the recipient addresses and message fields.",
        ));
    };
    if draft {
        append(sender, sender_db, &copy, true)?;
        return Ok(Json(json!({})).into_response());
    }
    let key = params![u.owner, id];
    let pending = || {
        error(
            409,
            "Delivery is pending or uncertain. Check Sent before creating another copy.",
        )
    };
    if db.execute("INSERT OR IGNORE INTO submissions VALUES(?,?,NULL)", key)? == 0 {
        let warning: Option<String> = db.query_row(
            "SELECT warning FROM submissions WHERE account=? AND draft=?",
            key,
            |r| r.get(0),
        )?;
        return Ok(match warning {
            None => pending(),
            Some(s) => {
                Json(json!({"warning":if s.is_empty(){"This draft was already sent."}else{&s}}))
                    .into_response()
            }
        });
    }
    let mut uncertain = false;
    let refused = match protocol::submit(sender, envelope, &recipients, &raw, &mut uncertain) {
        Ok(w) => w,
        Err(_) if uncertain => return Ok(pending()),
        Err(e) => {
            db.execute("DELETE FROM submissions WHERE account=? AND draft=?", key)?;
            return Err(e);
        }
    };
    let mut warning = if refused.is_empty() {
        String::new()
    } else {
        format!("Some recipients were refused: {}", refused.join(", "))
    };
    // A history write failure cannot undo SMTP acceptance or justify a retry.
    if recipients::remember(sender_db, &sender.owner, &copy, &refused).is_err() {
        eprintln!("Could not save recipient suggestions");
    }
    if !oauth::saves_sent(sender) && append(sender, sender_db, &copy, false).is_err() {
        warning.push_str(" Message accepted but the Sent copy failed.")
    }
    db.execute(
        "UPDATE submissions SET warning=? WHERE account=? AND draft=?",
        params![warning, u.owner, id],
    )?;
    Ok(Json(json!({"warning":warning})).into_response())
}
pub fn handle(
    u: &User,
    op: &str,
    method: &str,
    d: Value,
    args: Map,
    files: Vec<Upload>,
) -> Result<Response> {
    let mut db = storage::account(&u.owner)?;
    let (f, g, id) = (
        field(&d, "folder"),
        field(&d, "generation"),
        field(&d, "id"),
    );
    let result = match (op, method) {
        ("react" | "reaction-preview", "POST") => {
            if !links::can_send(u)? {
                return Ok(error(403, "Sending is disabled for this mailbox."));
            }
            let (raw, _) = message(u, &db, f, g, &[id], "peek", "")?;
            let Ok(reply) = mime::reaction_reply(&raw, field(&d, "emoji"), field(&d, "request"))
            else {
                return Ok(error(
                    400,
                    "A reaction needs a single sender and a valid original Message-ID. Try Reply instead.",
                ));
            };
            if op == "reaction-preview" {
                return Ok(
                    Json(json!({"author":reply["To"],"subject":reply["Subject"]})).into_response(),
                );
            }
            let expected = field(&d, "confirmedAuthor");
            if !expected.is_empty() && expected != field(&reply, "To") {
                return Ok(error(409, "The author changed. Open the message again."));
            }
            return send(u, u, &db, &reply, vec![], false);
        }
        ("vip", "GET") => json!(smart::vips(&db, &u.owner)?),
        ("vip", "POST") => {
            if !smart::set_vip(&db, &u.owner, &d)? {
                return Ok(error(400, "Choose a valid sender address."));
            }
            json!(smart::vips(&db, &u.owner)?)
        }
        ("smart", "GET") if field(&d, "view") == "counts" => smart::counts(u, &db)?,
        ("smart", "GET") => return smart::listing(u, &mut db, &d),
        ("folders", "GET") => json!(folders(u, &db)?),
        ("folders", "POST") => match folders::change(u, &mut db, &d) {
            Ok(result) => result,
            Err(e) => {
                return Ok(match e.to_string().as_str() {
                    "system folder" => {
                        error(403, "This action is unavailable for this system folder.")
                    }
                    "invalid tags" => error(400, "Choose at least one cleanup category."),
                    "invalid name" => error(400, "Choose a valid folder name."),
                    "unknown folder" => {
                        error(404, "This folder no longer exists. Refresh your folders.")
                    }
                    "duplicate folder" => error(409, "A folder with this name already exists."),
                    "has children" => error(409, "Move or delete subfolders first."),
                    "no uidplus" => {
                        error(409, "This server cannot safely expunge specific messages.")
                    }
                    _ => error(
                        502,
                        "Folder operation failed. Refresh to check the server state.",
                    ),
                });
            }
        },
        ("messages", "GET") => listing(
            u,
            &mut db,
            f,
            field(&d, "q"),
            field(&d, "view"),
            field(&d, "page").parse().unwrap_or(0),
            field(&d, "sort"),
        )?,
        ("message" | "download" | "attachments" | "headers", "GET") | ("check", "POST") => {
            let (raw, _) = message(
                u,
                &db,
                f,
                g,
                &[id],
                if op == "message" { "open" } else { "peek" },
                "",
            )?;
            if op == "headers" {
                let mut end = 0;
                for line in raw.split_inclusive(|b| *b == b'\n') {
                    if line == b"\r\n" || line == b"\n" {
                        break;
                    }
                    end += line.len();
                    if end > 512 * 1024 {
                        return Ok(error(
                            413,
                            "Headers too large for mail flow. View source instead.",
                        ));
                    }
                }
                return Ok(Json(String::from_utf8_lossy(&raw[..end])).into_response());
            }
            if op == "attachments" {
                return Ok(Json(mime::detail(&raw, id)?["attachments"].take()).into_response());
            }
            if op == "download" {
                return mime::download(raw, args.get("part").map(|s| s.parse()).transpose()?);
            }
            if op == "check" {
                let decision = match decisions::check(
                    &db,
                    u,
                    &raw,
                    field(&d, "provider"),
                    ai::Kind::Manual,
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        if let Some(response) = ai::refusal(&e) {
                            return Ok(response);
                        }
                        return Ok(error(
                            502,
                            "Analysis unavailable. Check the provider configuration or try again later.",
                        ));
                    }
                };
                db.execute(
                    "INSERT OR REPLACE INTO message_checks VALUES(?,?,?,?,?,?)",
                    params![
                        u.owner,
                        f,
                        g,
                        id,
                        field(&decision, "provider"),
                        decision.to_string()
                    ],
                )?;
                process::apply_spam(u, &db, f, g, id, decision)?
            } else {
                let mut item = mime::detail(&raw, id)?;
                item["decisions"] = json!(checks(&db, params![u.owner, f, g, id])?);
                brand::decorate(u, Some((f, g)), std::slice::from_mut(&mut item))?;
                item
            }
        }
        ("action", "POST") => {
            let ids = match d.get("ids") {
                None => vec![id],
                Some(Value::Array(values)) if (1..=50).contains(&values.len()) => values
                    .iter()
                    .map(|v| v.as_str().context("invalid selection"))
                    .collect::<Result<Vec<_>>>()?,
                _ => return Ok(error(400, "Select between 1 and 50 messages.")),
            };
            let dest = field(&d, "dest");
            if let Some(expected) = d["expectedGeneration"].as_str()
                && u.protocol == "imap"
                && field(&d, "action") == "move"
            {
                let mut c = protocol::imap(u)?;
                if select(&mut c, dest, expected).is_err() {
                    return Ok(error(
                        409,
                        "The original folder changed. Cannot undo this move.",
                    ));
                }
            }
            match message(u, &db, f, g, &ids, field(&d, "action"), dest) {
                Ok((_, receipt)) => json!(receipt),
                Err(e) => {
                    if matches!(
                        e.to_string().as_str(),
                        "stale selection" | "Mailbox changed"
                    ) {
                        return Ok(error(
                            409,
                            "The mailbox changed. Refresh and select the messages again.",
                        ));
                    }
                    return Err(e);
                }
            }
        }

        ("drafts", "POST" | "DELETE") => {
            ensure!(!id.is_empty());
            let tx = db.transaction()?;
            if method == "DELETE" {
                tx.execute(
                    "DELETE FROM draft_files WHERE account=? AND draft=?",
                    params![u.owner, id],
                )?;
                tx.execute(
                    "DELETE FROM drafts WHERE account=? AND id=?",
                    params![u.owner, id],
                )?;
            } else {
                let mut safe = json!({});
                for key in [
                    "id",
                    "To",
                    "Cc",
                    "Bcc",
                    "Subject",
                    "From",
                    "fromProtocol",
                    "sendAs",
                    "insertedSignature",
                    "originalFolder",
                    "originalGeneration",
                    "originalId",
                    "originalHtml",
                    "html",
                    "originalText",
                    "markdown",
                    "body",
                    "References",
                    "In-Reply-To",
                ] {
                    safe[key] = json!(field(&d, key));
                }
                if let Some(ids) = d["inlineIds"].as_array() {
                    safe["inlineIds"] =
                        json!(ids.iter().filter_map(Value::as_str).collect::<Vec<_>>());
                }
                safe["updatedAt"] = json!(time::OffsetDateTime::now_utc().unix_timestamp());
                tx.execute(
                    "INSERT OR REPLACE INTO drafts VALUES(?,?,?)",
                    params![u.owner, id, safe.to_string()],
                )?;
            }
            tx.commit()?;
            json!({})
        }
        ("draft-download", "GET") => {
            if args.get("identity") != Some(&u.identity) {
                return Ok(error(403, "Missing mailbox identity."));
            }
            let (Some(draft), Some(file)) = (args.get("draft"), args.get("id")) else {
                return Ok(error(400, "Choose an attachment."));
            };
            let found = db
                .query_row(
                    "SELECT filename,body FROM draft_files WHERE account=? AND draft=? AND id=?",
                    params![u.owner, draft, file],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)),
                )
                .optional()?;
            return Ok(match found {
                Some((name, data)) => mime::download_bytes(&name, data),
                None => error(404, "Attachment not found."),
            });
        }
        ("draft-files", "GET" | "POST" | "DELETE") => {
            let draft = args.get("draft").context("missing draft")?;
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if method == "POST" {
                let mut size:i64=tx.query_row("SELECT coalesce(sum(length(body)),0) FROM draft_files WHERE account=? AND draft=?",params![u.owner,draft],|r|r.get(0))?;
                for file in files {
                    size += file.bytes.len() as i64;
                    if size > 24 * 1024 * 1024 {
                        return Ok(error(413, "Draft attachments exceed 24 MiB."));
                    }
                    tx.execute(
                        "INSERT INTO draft_files VALUES(?,?,?,?,?)",
                        params![
                            u.owner,
                            draft,
                            Uuid::new_v4().to_string(),
                            file.name,
                            file.bytes
                        ],
                    )?;
                }
            } else if method == "DELETE" {
                tx.execute(
                    "DELETE FROM draft_files WHERE account=? AND draft=? AND id=?",
                    params![u.owner, draft, args.get("id")],
                )?;
            }
            let out=tx.prepare("SELECT id,filename,length(body) FROM draft_files WHERE account=? AND draft=? ORDER BY rowid")?.query_map(params![u.owner,draft],|r|Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"size":r.get::<_,i64>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
            tx.commit()?;
            json!(out)
        }
        _ => return Ok(error(404, "Unknown operation")),
    };
    Ok(Json(result).into_response())
}

#[test]
fn exact_uid_sets() {
    assert_eq!(uid_set(&["5", "23", "100"]).unwrap(), "5,23,100");
    for bad in ["*", "1:4", "0", "2,3", "-1", "+2", "02", ""] {
        assert!(uid_set(&["1", bad]).is_err());
    }
}
