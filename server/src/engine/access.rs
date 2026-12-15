use super::*;
use imap_codec::{
    CommandCodec,
    decode::{CommandDecodeError, Decoder},
    imap_types::{
        auth::AuthMechanism,
        command::CommandBody as C,
        core::Tag,
        extensions::binary::LiteralOrLiteral8,
        flag::{Flag, StoreResponse, StoreType},
        mailbox::{ListMailbox, Mailbox},
        sequence::{Sequence, SequenceSet},
    },
};
use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
};
const CAPS: &str = "IMAP4rev1 UIDPLUS MOVE UNSELECT IDLE AUTH=PLAIN SASL-IR";
const FLAGS: &str = "\\Seen \\Answered \\Flagged \\Deleted \\Draft";
pub(super) fn quoted(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace(['\r', '\n', '\0'], " ")
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    )
}
fn name(m: &Mailbox) -> Result<String> {
    let s = match m {
        Mailbox::Inbox => "INBOX",
        Mailbox::Other(v) => std::str::from_utf8(v.as_ref())?,
    };
    ensure!(s.len() < 1024 && s.is_ascii() && !s.chars().any(char::is_control));
    Ok(s.to_owned())
}
// A trailing delimiter declares that the client plans to create inferiors.
// Our hierarchy never requires a prior declaration (RFC 3501 §6.3.3).
fn new_name(mailbox: &Mailbox) -> Result<String> {
    let mut n = name(mailbox)?;
    while n.ends_with('/') {
        n.pop();
    }
    ensure!(!n.is_empty() && !n.eq_ignore_ascii_case("INBOX"));
    Ok(n)
}

// INBOX keeps its identity and high-water mark. Copy and delete within one
// transaction so that the POP retention trigger preserves active snapshots.
// Reusing UIDs in the new box is safe because it has a new UIDVALIDITY.
fn rename_inbox(db: &rusqlite::Transaction<'_>, email: &str, target: &str) -> Result<i64> {
    let inbox = boxid(db, email, "INBOX")?;
    let dest: i64 = db.query_row(
        "INSERT INTO boxes(email,name,next)
         SELECT email,?,next FROM boxes WHERE id=? RETURNING id",
        params![target, inbox],
        |r| r.get(0),
    )?;
    db.execute(
        "INSERT INTO letters(box,uid,flags,received,raw)
         SELECT ?,uid,flags,received,raw FROM letters WHERE box=?",
        params![dest, inbox],
    )?;
    db.execute(
        "INSERT INTO authenticated_senders(letter,domain)
     SELECT dst.id,a.domain FROM letters src JOIN authenticated_senders a ON a.letter=src.id
     JOIN letters dst ON dst.uid=src.uid WHERE src.box=? AND dst.box=?",
        params![inbox, dest],
    )?;
    db.execute("DELETE FROM letters WHERE box=?", [inbox])?;
    Ok(inbox)
}

fn flag_list(flags: &[Flag]) -> String {
    flags
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}
pub(super) fn matches(set: &SequenceSet, n: u32, max: u32) -> bool {
    let Some(last) = NonZeroU32::new(max) else {
        return false;
    };
    set.0.as_ref().iter().any(|s| match s {
        Sequence::Single(a) => a.expand(last).get() == n,
        Sequence::Range(a, b) => {
            let a = a.expand(last).get();
            let b = b.expand(last).get();
            (a.min(b)..=a.max(b)).contains(&n)
        }
    })
}
#[derive(Default)]
struct Session {
    email: String,
    id: i64,
    readonly: bool,
    uids: Vec<u32>,
    recent: HashSet<u32>,
    flag_version: i64,
    // Versions already returned by FETCH or applied by STORE (including .SILENT).
    // Keep a per-message watermark so we never skip other sessions' changes.
    reported: HashMap<u32, i64>,
}
struct Snapshot {
    uids: Vec<u32>,
    next: u32,
    unseen: Option<u32>,
    changes: Vec<(u32, String)>,
}

fn write_tx(db: &Connection) -> Result<rusqlite::Transaction<'_>> {
    Ok(rusqlite::Transaction::new_unchecked(
        db,
        rusqlite::TransactionBehavior::Immediate,
    )?)
}

fn validate_sequences(set: &SequenceSet, total: u32) -> Result<()> {
    let valid = NonZeroU32::new(total).is_some_and(|last| {
        set.0.as_ref().iter().all(|range| match range {
            Sequence::Single(n) => n.expand(last) <= last,
            Sequence::Range(a, b) => a.expand(last) <= last && b.expand(last) <= last,
        })
    });
    if !valid {
        return Err(Rejection("BAD Invalid message sequence number").into());
    }
    Ok(())
}

#[derive(Debug)]
struct Rejection(&'static str);
impl std::fmt::Display for Rejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Rejection {}

fn destination(db: &Connection, email: &str, mailbox: &Mailbox) -> Result<i64> {
    boxid(db, email, &name(mailbox)?).map_err(|err| {
        if matches!(
            err.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::QueryReturnedNoRows)
        ) {
            Rejection("NO [TRYCREATE] Destination mailbox does not exist").into()
        } else {
            err
        }
    })
}

pub(super) fn display_flags(mut flags: String, recent: bool) -> String {
    if recent {
        if !flags.is_empty() {
            flags.push(' ')
        }
        flags.push_str("\\Recent");
    }
    flags
}

impl Session {
    // Read the UID list and advance the cursor together. No lock is held during network writes.
    fn snapshot(&mut self, db: &Connection, id: i64, readonly: bool) -> Result<Snapshot> {
        let cursor = |tx: &Connection| {
            tx.query_row(
            "SELECT next,coalesce(first_uid,1) FROM boxes LEFT JOIN recent_cursor ON box=boxes.id WHERE boxes.id=?",
            [id], |r| Ok((r.get::<_,u32>(0)?,r.get::<_,u32>(1)?)))
        };
        let mut tx = db.unchecked_transaction()?;
        let (mut next, mut first) = cursor(&tx)?;
        // An idle mailbox only needs a read snapshot. If we must claim arrivals,
        // recheck after acquiring the write lock in case another session won.
        if !readonly && first < next {
            tx.rollback()?;
            tx = write_tx(db)?;
            (next, first) = cursor(&tx)?;
        }
        let current = tx
            .prepare("SELECT uid FROM letters WHERE box=? ORDER BY uid")?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<u32>>>()?;
        if !readonly && first < next {
            tx.execute("INSERT INTO recent_cursor(box,first_uid) VALUES(?,?) ON CONFLICT(box) DO UPDATE SET first_uid=excluded.first_uid",params![id,next])?;
        }
        let selecting = self.id == 0;
        let unseen = if selecting {
            tx.query_row("SELECT min(uid) FROM letters WHERE box=? AND instr(' '||lower(flags)||' ',' \\seen ')=0",
                [id],|r|r.get(0))?
        } else {
            None
        };
        let version: i64 = tx.query_row(
            "SELECT coalesce(max(version),0) FROM flag_changes",
            [],
            |r| r.get(0),
        )?;
        let mut changes = Vec::new();
        if !selecting && version > self.flag_version {
            let mut changed=tx.prepare("SELECT version,uid,flags FROM flag_changes JOIN letters ON letter=letters.id WHERE box=? AND version>? ORDER BY version")?;
            let mut rows = changed.query(params![id, self.flag_version])?;
            while let Some(row) = rows.next()? {
                let uid = row.get(1)?;
                if self.reported.get(&uid).copied().unwrap_or_default() < row.get::<_, i64>(0)? {
                    changes.push((uid, row.get(2)?));
                }
            }
        }
        tx.commit()?;
        self.flag_version = version;
        self.reported.clear();
        self.recent.retain(|uid| current.binary_search(uid).is_ok());
        self.recent
            .extend(&current[current.partition_point(|&uid| uid < first)..]);
        Ok(Snapshot {
            uids: current,
            next,
            unseen,
            changes,
        })
    }
    fn acknowledge(&mut self, uid: u32, version: i64) {
        if version > self.flag_version {
            self.reported.insert(uid, version);
        }
    }
    fn update(&mut self, db: &Connection, io: &mut Wire) -> Result<()> {
        if self.id == 0 {
            return Ok(());
        }
        let previous = self.recent.len();
        let Snapshot {
            uids: current,
            changes,
            ..
        } = self.snapshot(db, self.id, self.readonly)?;
        let mut gone = 0;
        for (index, u) in self.uids.iter().enumerate() {
            if current.binary_search(u).is_err() {
                say(io, format!("* {} EXPUNGE", index + 1 - gone))?;
                gone += 1
            }
        }
        if self.uids.len() - gone != current.len() {
            say(io, format!("* {} EXISTS", current.len()))?
        }
        if previous != self.recent.len() {
            say(io, format!("* {} RECENT", self.recent.len()))?;
        }
        for (uid, flags) in changes {
            if let Ok(index) = current.binary_search(&uid) {
                let flags = display_flags(flags, self.recent.contains(&uid));
                say(
                    io,
                    format!("* {} FETCH (UID {uid} FLAGS ({flags}))", index + 1),
                )?;
            }
        }
        self.uids = current;
        Ok(())
    }
    fn command(&mut self, db: &Connection, io: &mut Wire, cmd: C, ip: IpAddr) -> Result<String> {
        // Only UID operations can reconcile expunges before resolving targets.
        // UID SEARCH can contain sequence numbers, so defer those updates too.
        if matches!(
            cmd,
            C::Fetch { uid: true, .. }
                | C::Store { uid: true, .. }
                | C::Copy { uid: true, .. }
                | C::Move { uid: true, .. }
                | C::ExpungeUid { .. }
                | C::Expunge
        ) || matches!(&cmd,C::Search{uid:true,criteria,..} if !criteria.as_ref().iter().any(fetch::uses_sequences))
        {
            self.update(db, io)?;
        }
        let email = &self.email;
        let id = self.id;
        let mut result = String::new();
        let read_only = matches!(cmd, C::Examine { .. });
        let unsub = matches!(cmd, C::Unsubscribe { .. });
        let lsub = matches!(cmd, C::Lsub { .. });
        let moving = matches!(cmd, C::Move { .. });
        let closing = matches!(cmd, C::Close);
        let max = self.uids.last().copied().unwrap_or(0);
        let total = self.uids.len() as u32;
        if id != 0 {
            match &cmd {
                C::Fetch {
                    uid: false,
                    sequence_set,
                    ..
                }
                | C::Store {
                    uid: false,
                    sequence_set,
                    ..
                }
                | C::Copy {
                    uid: false,
                    sequence_set,
                    ..
                }
                | C::Move {
                    uid: false,
                    sequence_set,
                    ..
                } => validate_sequences(sequence_set, total)?,
                _ => {}
            }
        }
        let selected = |set: &SequenceSet, uid: bool| {
            self.uids
                .iter()
                .copied()
                .enumerate()
                .filter_map(|(i, u)| {
                    let seq = (i + 1) as u32;
                    (if uid {
                        matches(set, u, max)
                    } else {
                        matches(set, seq, total)
                    })
                    .then_some((seq, u))
                })
                .collect::<Vec<_>>()
        };
        if let C::Append { flags, .. } | C::Store { flags, .. } = &cmd {
            ensure!(
                !flags
                    .iter()
                    .any(|f| f.to_string().eq_ignore_ascii_case("\\Recent"))
            );
        }
        match cmd {
            C::Capability => say(io, format!("* CAPABILITY {CAPS}"))?,
            C::Noop => self.update(db, io)?,
            C::Login { username, password } if email.is_empty() => {
                self.email = authenticate(
                    std::str::from_utf8(username.as_ref())?,
                    std::str::from_utf8(password.declassify().as_ref())?,
                    ip,
                    "IMAP",
                )?
            }
            C::Authenticate {
                mechanism: AuthMechanism::Plain,
                initial_response,
            } if email.is_empty() => {
                self.email = if let Some(v) = initial_response {
                    plain(v.declassify(), ip, "IMAP")?
                } else {
                    say(io, "+ ")?;
                    let l = line(io, 4096)?;
                    if l == b"*\r\n" {
                        return Err(Rejection("BAD Authentication cancelled").into());
                    }
                    let credentials = STANDARD
                        .decode(&l[..l.len() - 2])
                        .map_err(|_| Rejection("BAD Invalid base64 response"))?;
                    plain(&credentials, ip, "IMAP")?
                };
            }
            _ if email.is_empty() => bail!("login"),
            C::List {
                reference,
                mailbox_wildcard,
            }
            | C::Lsub {
                reference,
                mailbox_wildcard,
            } => {
                let wild = std::str::from_utf8(match &mailbox_wildcard {
                    ListMailbox::Token(t) => t.as_ref(),
                    ListMailbox::String(s) => s.as_ref(),
                })?;
                let verb = if lsub { "LSUB" } else { "LIST" };
                if wild.is_empty() {
                    say(io, format!("* {verb} (\\Noselect) \"/\" \"\""))?
                } else {
                    let pattern = name(&reference)? + wild;
                    ensure!(pattern.len() <= 1024);
                    let mut stmt=db.prepare("SELECT name,0 AS missing,id FROM boxes WHERE email=?1 AND (subscribed OR NOT ?2)
                    UNION ALL SELECT name,1,NULL FROM missing_subscriptions WHERE email=?1 AND ?2 ORDER BY missing,id")?;
                    let mut levels = std::collections::BTreeMap::new();
                    for row in stmt.query_map(params![email, lsub], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
                    })? {
                        let (n, missing) = row?;
                        let matches = wildcard_prefixes(pattern.as_bytes(), n.as_bytes());
                        // A trailing % also exposes missing or unsubscribed parent levels.
                        // Match all prefixes in one pass, even for deeply nested folders.
                        if pattern.ends_with('%') {
                            for (end, _) in n.match_indices('/') {
                                if end != 0 && matches[end] {
                                    levels.entry(n[..end].to_owned()).or_insert(false);
                                }
                            }
                        }
                        if matches[n.len()] {
                            if pattern.ends_with('%') {
                                levels.insert(n.clone(), true);
                            }
                            let role = match n.as_str() {
                                _ if missing => "\\Noselect".into(),
                                "Sent" | "Drafts" | "Trash" | "Archive" | "Junk" => {
                                    format!("\\{n}")
                                }
                                _ => String::new(),
                            };
                            say(io, format!("* {verb} ({role}) \"/\" {}", quoted(&n)))?
                        }
                    }
                    for (n, selectable) in levels {
                        if !selectable {
                            say(io, format!("* {verb} (\\Noselect) \"/\" {}", quoted(&n)))?;
                        }
                    }
                }
            }
            C::Create { mailbox } => {
                let n = new_name(&mailbox)?;
                db.execute(
                    "INSERT INTO boxes(email,name) VALUES(?,?)",
                    params![email, n],
                )?;
            }
            C::Delete { mailbox } => {
                let n = name(&mailbox)?;
                ensure!(n != "INBOX" && n != "Drafts");
                let tx = write_tx(db)?;
                tx.execute("INSERT OR IGNORE INTO missing_subscriptions SELECT email,name FROM boxes WHERE email=? AND name=? AND subscribed",params![email,n])?;
                ensure!(
                    tx.execute(
                        "DELETE FROM boxes WHERE email=? AND name=?",
                        params![email, n]
                    )? == 1
                );
                tx.commit()?;
            }
            C::Rename { from, to } => {
                let a = name(&from)?;
                ensure!(a != "Drafts");
                let b = new_name(&to)?;
                let tx = write_tx(db)?;
                if a == "INBOX" {
                    let inbox = rename_inbox(&tx, email, &b)?;
                    tx.commit()?;
                    if self.id == inbox {
                        self.update(db, io)?;
                    }
                } else {
                    ensure!(a != b && !b.starts_with(&(a.clone() + "/")));
                    boxid(&tx, email, &a)?;
                    // Prevent an otherwise valid rename making a child inaccessible.
                    let longest: i64 = tx.query_row(
                        "SELECT max(length(name)) FROM boxes WHERE email=?1
                         AND (name=?2 OR substr(name,1,length(?2)+1)=?2||'/')",
                        params![email, a],
                        |r| r.get(0),
                    )?;
                    ensure!(longest - a.len() as i64 + (b.len() as i64) < 1024);
                    tx.execute("UPDATE boxes SET name=?1||substr(name,length(?2)+1) WHERE email=?3 AND (name=?2 OR substr(name,1,length(?2)+1)=?2||'/')",params![b,a,email])?;
                    tx.commit()?;
                }
            }
            C::Subscribe { mailbox } | C::Unsubscribe { mailbox } => {
                let n = name(&mailbox)?;
                let tx = write_tx(db)?;
                let changed = tx.execute(
                    "UPDATE boxes SET subscribed=? WHERE email=? AND name=?",
                    params![!unsub, email, n],
                )?;
                ensure!(
                    changed == 1
                        || (unsub
                            && tx.execute(
                                "DELETE FROM missing_subscriptions WHERE email=? AND name=?",
                                params![email, n]
                            )? == 1)
                );
                tx.commit()?;
            }
            C::Select { mailbox, .. } | C::Examine { mailbox, .. } => {
                self.id = 0;
                let id = boxid(db, email, &name(&mailbox)?)?;
                self.recent.clear();
                let Snapshot {
                    uids, next, unseen, ..
                } = self.snapshot(db, id, read_only)?;
                self.uids = uids;
                self.id = id;
                self.readonly = read_only;
                let perm = if read_only {
                    String::new()
                } else {
                    format!("{FLAGS} \\*")
                };
                say(
                    io,
                    format!(
                        "* FLAGS ({FLAGS})\r\n* {} EXISTS\r\n* {} RECENT\r\n* OK [UIDVALIDITY {id}] Stable UIDs\r\n* OK [UIDNEXT {next}] Next UID\r\n* OK [PERMANENTFLAGS ({perm})] Flags",
                        self.uids.len(),
                        self.recent.len()
                    ),
                )?;
                if let Some(index) = unseen.and_then(|uid| self.uids.binary_search(&uid).ok()) {
                    say(
                        io,
                        format!("* OK [UNSEEN {}] First unseen message", index + 1),
                    )?;
                }
                result = if read_only {
                    "[READ-ONLY] "
                } else {
                    "[READ-WRITE] "
                }
                .into();
            }
            C::Status {
                mailbox,
                item_names,
            } => {
                let n = name(&mailbox)?;
                let id = boxid(db, email, &n)?;
                let (next,count,unseen,recent):(i64,i64,i64,i64)=db.query_row(
                    "SELECT next,count(uid),count(CASE WHEN instr(' '||lower(flags)||' ',' \\seen ')=0 THEN 1 END),
                     count(CASE WHEN uid>=coalesce(first_uid,1) THEN 1 END)
                     FROM boxes LEFT JOIN letters ON letters.box=boxes.id
                     LEFT JOIN recent_cursor ON recent_cursor.box=boxes.id WHERE boxes.id=? GROUP BY boxes.id",
                    [id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
                let parts = item_names
                    .iter()
                    .map(|s| {
                        let key = format!("{s:?}").to_uppercase();
                        let v = match key.as_str() {
                            "UIDVALIDITY" => id,
                            "UIDNEXT" => next,
                            "MESSAGES" => count,
                            "UNSEEN" => unseen,
                            "RECENT" => recent,
                            _ => 0,
                        };
                        format!("{key} {v}")
                    })
                    .collect::<Vec<_>>();
                say(io, format!("* STATUS {} ({})", quoted(&n), parts.join(" ")))?;
            }
            C::Append {
                mailbox,
                flags,
                date,
                message,
            } => {
                let target = destination(db, email, &mailbox)?;
                let LiteralOrLiteral8::Literal(data) = message else {
                    bail!("literal")
                };
                let tx = write_tx(db)?;
                let u = insert(
                    &tx,
                    target,
                    data.as_ref(),
                    &flag_list(&flags),
                    date.map(|d| d.as_ref().timestamp()),
                )?;
                tx.commit()?;
                result = format!("[APPENDUID {target} {u}] ");
                self.update(db, io)?;
            }
            C::Idle => {
                say(io, "+ Waiting")?;
                loop {
                    check_login(db)?;
                    self.update(db, io)?;
                    match line(io, 64) {
                        Ok(v) => {
                            ensure!(v.eq_ignore_ascii_case(b"DONE\r\n"));
                            break;
                        }
                        Err(e)
                            if e.downcast_ref::<std::io::Error>().is_some_and(|v| {
                                matches!(
                                    v.kind(),
                                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                                )
                            }) =>
                        {
                            continue;
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            _ if id == 0 => bail!("select"),
            C::Check => self.update(db, io)?,
            C::Unselect => self.id = 0,
            C::Search {
                uid,
                criteria,
                charset,
            } => {
                if let Some(cs) = charset
                    && !["US-ASCII", "UTF-8"]
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(cs.as_ref()))
                {
                    return Err(
                        Rejection("NO [BADCHARSET (US-ASCII UTF-8)] Unsupported charset").into(),
                    );
                }
                let mut result = String::from("* SEARCH");
                let tx = db.unchecked_transaction()?;
                let candidates = search::candidates(&tx, id, criteria.as_ref())?;
                for (i, u) in self.uids.iter().enumerate() {
                    if candidates.as_ref().is_some_and(|hits| !hits.contains(u)) {
                        continue;
                    }
                    let seq = i as u32 + 1;
                    if fetch::search(
                        &tx,
                        id,
                        fetch::Position {
                            uid: *u,
                            seq,
                            recent: self.recent.contains(u),
                        },
                        max,
                        total,
                        criteria.as_ref(),
                    )? {
                        result.push_str(&format!(" {}", if uid { *u } else { seq }))
                    }
                }
                tx.commit()?;
                say(io, result)?;
            }
            C::Fetch {
                uid,
                sequence_set,
                macro_or_item_names,
                ..
            } => {
                for (seq, u) in selected(&sequence_set, uid) {
                    match fetch::send(
                        db,
                        io,
                        id,
                        fetch::Position {
                            seq,
                            uid: u,
                            recent: self.recent.contains(&u),
                        },
                        &macro_or_item_names,
                        self.readonly,
                    )? {
                        fetch::Outcome::Flags(version) => self.acknowledge(u, version),
                        fetch::Outcome::Missing if !uid => {
                            return Err(Rejection("NO Message expunged, issue NOOP").into());
                        }
                        _ => {}
                    }
                }
            }
            C::Store {
                uid,
                sequence_set,
                kind,
                response,
                flags,
                ..
            } => {
                ensure!(!self.readonly);
                let tx = write_tx(db)?;
                let changes = flags.iter().map(ToString::to_string).collect::<Vec<_>>();
                let mut replies = vec![];
                let mut versions = vec![];
                for (seq, u) in selected(&sequence_set, uid) {
                    let Some((old,previous))=tx.query_row(
                        "SELECT flags,coalesce(version,0) FROM letters LEFT JOIN flag_changes ON letter=letters.id WHERE box=? AND uid=?",
                        params![id,u],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)),
                    ).optional()? else {
                        if uid { continue }
                        return Err(Rejection("NO Message expunged, issue NOOP").into())
                    };
                    let mut values = old
                        .split_ascii_whitespace()
                        .map(str::to_owned)
                        .collect::<Vec<_>>();
                    if kind == StoreType::Replace {
                        values.clear()
                    }
                    for flag in &changes {
                        values.retain(|v| !v.eq_ignore_ascii_case(flag));
                        if kind != StoreType::Remove {
                            values.push(flag.clone())
                        }
                    }
                    let flags = values.join(" ");
                    tx.execute(
                        "UPDATE letters SET flags=? WHERE box=? AND uid=?",
                        params![flags, id, u],
                    )?;
                    let version = if flags == old {
                        previous
                    } else {
                        fetch::flag_version(&tx, id, u)?
                    };
                    versions.push((u, version));
                    let unseen_change =
                        previous > *self.reported.get(&u).unwrap_or(&self.flag_version);
                    if response == StoreResponse::Answer || unseen_change {
                        let flags = display_flags(flags, self.recent.contains(&u));
                        replies.push(format!("* {seq} FETCH (UID {u} FLAGS ({flags}))"))
                    }
                }
                tx.commit()?;
                for (u, version) in versions {
                    self.acknowledge(u, version)
                }
                for reply in replies {
                    say(io, reply)?
                }
            }
            C::Copy {
                sequence_set,
                mailbox,
                uid,
            }
            | C::Move {
                sequence_set,
                mailbox,
                uid,
            } => {
                ensure!(!moving || !self.readonly);
                let dest = destination(db, email, &mailbox)?;
                let tx = write_tx(db)?;
                let mut src = vec![];
                let mut dst = vec![];
                for (_, u) in selected(&sequence_set, uid) {
                    let Some((raw, flags, date,domain)) = tx
                        .query_row(
                            "SELECT raw,flags,received,(SELECT domain FROM authenticated_senders WHERE letter=letters.id) FROM letters WHERE box=? AND uid=?",
                            params![id, u],
                            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?, r.get(2)?,r.get::<_,Option<String>>(3)?)),
                        )
                        .optional()?
                    else {
                        if uid {
                            continue;
                        }
                        tx.rollback()?;
                        self.update(db, io)?;
                        return Err(Rejection("NO Source message expunged").into());
                    };
                    if moving {
                        tx.execute("DELETE FROM letters WHERE box=? AND uid=?", params![id, u])?;
                    }
                    let next = insert(&tx, dest, &raw, &flags, Some(date))?;
                    if let Some(domain) = domain {
                        brand::record(&tx, dest, next, &domain)?;
                    }
                    dst.push(next.to_string());
                    src.push(u.to_string());
                }
                tx.commit()?;
                if !src.is_empty() {
                    let code = format!("[COPYUID {dest} {} {}]", src.join(","), dst.join(","));
                    if moving {
                        say(io, format!("* OK {code} Moved"))?;
                    } else {
                        result = format!("{code} ");
                    }
                }
                self.update(db, io)?;
            }
            C::Close | C::Expunge | C::ExpungeUid { .. } => {
                ensure!(closing || !self.readonly);
                if !self.readonly {
                    let tx = write_tx(db)?;
                    if let C::ExpungeUid { ref sequence_set } = cmd {
                        let mut delete=tx.prepare(
                            "DELETE FROM letters WHERE box=? AND uid=? AND instr(' '||lower(flags)||' ',' \\deleted ')>0")?;
                        for &u in &self.uids {
                            if matches(sequence_set, u, max) {
                                delete.execute(params![id, u])?;
                            }
                        }
                    } else {
                        tx.execute("DELETE FROM letters WHERE box=? AND instr(' '||lower(flags)||' ',' \\deleted ')>0",[id])?;
                    }
                    tx.commit()?;
                }
                if closing {
                    self.id = 0
                } else {
                    self.update(db, io)?
                }
            }
            _ => bail!("unsupported"),
        }
        Ok(result)
    }
}
fn wildcard_prefixes(pattern: &[u8], name: &[u8]) -> Vec<bool> {
    let mut row = vec![false; name.len() + 1];
    row[0] = true;
    for &c in pattern {
        if matches!(c, b'*' | b'%') {
            for (i, &b) in name.iter().enumerate() {
                row[i + 1] |= row[i] && (c == b'*' || b != b'/')
            }
        } else {
            for i in (0..name.len()).rev() {
                row[i + 1] = row[i] && name[i] == c
            }
            row[0] = false
        }
    }
    row
}
// Even an unfamiliar command must retain its valid client tag in BAD.
fn error_tag(command: &[u8]) -> &str {
    let bytes = command.strip_suffix(b"\r\n").unwrap_or(command);
    let tag = bytes.split(|b| *b == b' ').next().unwrap_or_default();
    if Tag::validate(tag).is_ok() {
        std::str::from_utf8(tag).unwrap_or("*")
    } else {
        "*"
    }
}
pub fn run(io: &mut Wire, ip: IpAddr, control: &TcpStream, greeting: bool) -> Result<()> {
    let db = store()?;
    let mut state = Session::default();
    if greeting {
        say(io, format!("* OK [CAPABILITY {CAPS}] Glass Mail ready"))?;
    }
    let codec = CommandCodec::new();
    loop {
        let mut data = line(io, 16384)?;
        check_login(&db)?;
        for _ in 0..16 {
            match codec.decode(&data) {
                Ok(([], cmd)) => {
                    let tag = cmd.tag.as_ref();
                    if matches!(cmd.body, C::Logout) {
                        return say(io, format!("* BYE Closing\r\n{tag} OK Logout"));
                    }
                    let idle = matches!(cmd.body, C::Idle);
                    if idle {
                        control.set_read_timeout(Some(Duration::from_secs(2)))?
                    }
                    let reply = state.command(&db, io, cmd.body, ip);
                    if idle {
                        control.set_read_timeout(Some(Duration::from_secs(1800)))?
                    }
                    match reply {
                        Ok(extra) => say(io, format!("{tag} OK {extra}Completed"))?,
                        Err(error) => {
                            let message = error
                                .downcast_ref::<Rejection>()
                                .map_or("NO Command failed", |e| e.0);
                            say(io, format!("{tag} {message}"))?;
                        }
                    }
                    break;
                }
                Err(CommandDecodeError::LiteralFound { length, mode, .. }) => {
                    let size = length as usize;
                    ensure!(
                        data.len() + size
                            <= if state.email.is_empty() {
                                4096
                            } else {
                                LIMIT + 16384
                            }
                    );
                    if mode == imap_codec::imap_types::core::LiteralMode::Sync {
                        say(io, "+ Send literal")?
                    }
                    let start = data.len();
                    data.resize(start + size, 0);
                    io.read_exact(&mut data[start..])?;
                    data.extend_from_slice(&line(io, 16384)?);
                }
                _ => {
                    let tag = error_tag(&data);
                    say(io, format!("{tag} BAD Invalid command"))?;
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_delimiter() {
        let wildcard = |p: &[u8], n: &[u8]| wildcard_prefixes(p, n)[n.len()];
        assert!(wildcard(b"Projects/%", b"Projects/Test"));
        assert!(!wildcard(b"Projects/%", b"Projects/Test/Done"));
        assert!(wildcard(b"Projects/*", b"Projects/Test/Done"));
    }
    #[test]
    fn uid_ranges() {
        let set = SequenceSet::try_from("2:4,7,10:*").unwrap();
        assert!(matches(&set, 4, 20));
        assert!(!matches(&set, 5, 20));
        assert!(matches(&set, 7, 20));
        assert!(matches(&set, 20, 20));
        assert!(!matches(&set, 1, 0));
    }

    #[derive(Clone, Default)]
    struct Capture(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);
    impl Read for Capture {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Ok(0)
        }
    }
    impl Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    fn run_cmd(db: &Connection, session: &mut Session, input: &str) -> Result<String> {
        let data = format!("a {input}\r\n");
        let (_, cmd) = CommandCodec::new().decode(data.as_bytes()).unwrap();
        let bytes = Capture::default();
        let mut io: Wire = BufReader::new(Box::new(bytes.clone()));
        let code = session.command(db, &mut io, cmd.body, "127.0.0.1".parse()?)?;
        let output = String::from_utf8(bytes.0.take())?;
        Ok(output + &code)
    }
    fn fixture() -> Result<Connection> {
        fixture_at(":memory:")
    }
    fn fixture_at(path: &str) -> Result<Connection> {
        let db = Connection::open(path)?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(include_str!("recent.sql"))?;
        db.execute_batch(
            "INSERT INTO domains VALUES('test',1,x'01');
            INSERT INTO accounts VALUES('t@test','test','hash','',0);
            INSERT INTO boxes(email,name) VALUES('t@test','INBOX'),('t@test','Archive');",
        )?;
        let tx = write_tx(&db)?;
        insert(&tx, 1, b"Subject: first\r\n\r\nHello\r\n", "\\Seen", None)?;
        insert(&tx, 1, b"Subject: second\r\n\r\nHi\r\n", "", None)?;
        tx.commit()?;
        Ok(db)
    }
    fn user() -> Session {
        Session {
            email: "t@test".into(),
            ..Session::default()
        }
    }

    #[test]
    fn invalid_commands_and_cancelled_authentication() -> Result<()> {
        assert_eq!(error_tag(b"client.02-9 UNSUPPORTED\r\n"), "client.02-9");
        assert_eq!(error_tag(b"abc_def\r\n"), "abc_def");
        assert_eq!(error_tag(b"a+b NOOP\r\n"), "*");
        assert_eq!(error_tag(b"abc\r\nq NOOP\r\n"), "*");
        let db = fixture()?;
        for (response, expected) in [
            ("*\r\n", "BAD Authentication cancelled"),
            ("%%%\r\n", "BAD Invalid base64 response"),
        ] {
            let mut session = Session::default();
            let (_, cmd) = CommandCodec::new()
                .decode(b"b AUTHENTICATE PLAIN\r\n")
                .unwrap();
            let mut io: Wire =
                BufReader::new(Box::new(std::io::Cursor::new(response.as_bytes().to_vec())));
            // Pre-buffer the client response independently of the server prompt.
            io.fill_buf()?;
            let error = session
                .command(&db, &mut io, cmd.body, "127.0.0.1".parse()?)
                .unwrap_err();
            assert_eq!(error.to_string(), expected);
            assert!(session.email.is_empty());
        }
        Ok(())
    }

    #[test]
    fn inbox_rename_keeps_identity_and_live_pop_snapshot() -> Result<()> {
        let db = fixture()?;
        db.execute_batch("PRAGMA foreign_keys=ON")?;
        pop::initialize(&db)?;
        let mut client = user();
        let mut peer = user();
        run_cmd(&db, &mut client, "SELECT INBOX")?;
        run_cmd(&db, &mut peer, "EXAMINE INBOX")?;
        run_cmd(&db, &mut client, "CREATE INBOX/Child")?;
        let child = boxid(&db, "t@test", "INBOX/Child")?;
        db.execute_batch(
            "INSERT INTO pop_sessions(box,last_id) SELECT 1,max(id) FROM letters;
             UPDATE accounts SET quota=(SELECT sum(length(raw)) FROM letters);",
        )?;
        assert!(run_cmd(&db, &mut client, "RENAME INBOX Archive").is_err());
        assert!(run_cmd(&db, &mut client, "NOOP")?.is_empty());
        // The operation succeeds at quota without charging a second copy.
        let events = run_cmd(&db, &mut client, "RENAME inbox Previous")?;
        assert_eq!(events.matches("* 1 EXPUNGE").count(), 2);
        assert_eq!(
            run_cmd(&db, &mut peer, "NOOP")?
                .matches("* 1 EXPUNGE")
                .count(),
            2
        );
        assert_eq!(boxid(&db, "t@test", "INBOX")?, 1);
        assert_eq!(boxid(&db, "t@test", "INBOX/Child")?, child);
        assert!(
            run_cmd(&db, &mut client, "STATUS INBOX (MESSAGES UIDNEXT)")?
                .contains("MESSAGES 0 UIDNEXT 3")
        );
        let dest = boxid(&db, "t@test", "Previous")?;
        assert_ne!(dest, 1);
        let retained: i64 = db.query_row(
            "SELECT count(*) FROM pop_retained p JOIN letters l USING(uid,raw)
             WHERE p.box=1 AND l.box=?",
            [dest],
            |r| r.get(0),
        )?;
        assert_eq!(retained, 2);
        let status = run_cmd(&db, &mut client, "SELECT Previous")?;
        assert!(status.contains("* 2 EXISTS"));
        assert!(status.contains("[UNSEEN 2]"));
        assert!(status.contains("[UIDNEXT 3]"));
        Ok(())
    }

    #[test]
    fn drafts_cannot_be_removed() -> Result<()> {
        let db = fixture()?;
        let mut client = user();
        run_cmd(&db, &mut client, "CREATE Drafts")?;
        for command in ["DELETE Drafts", "RENAME Drafts Removed"] {
            assert!(run_cmd(&db, &mut client, command).is_err());
        }
        assert!(boxid(&db, "t@test", "Drafts").is_ok());
        Ok(())
    }
    #[test]
    fn indexed_search_matches_decoded_subject_and_body() -> Result<()> {
        let db = fixture()?;
        search::initialize(&db)?;
        let mut client = user();
        let tx = write_tx(&db)?;
        insert(&tx,1,b"Subject: =?utf-8?B?UGVyc2ltbW9u?=\r\nContent-Transfer-Encoding: base64\r\n\r\nSGVsbG8gd29ybGQ=\r\n","",None)?;
        tx.commit()?;
        run_cmd(&db, &mut client, "SELECT INBOX")?;
        for _ in 0..2 {
            for query in [
                "TEXT simmon",
                "SUBJECT SIMMON",
                "BODY world",
                "TEXT lo",
                "OR BODY world TEXT missing",
            ] {
                let expected = if query == "TEXT lo" {
                    "* SEARCH 1 3\r\n"
                } else {
                    "* SEARCH 3\r\n"
                };
                assert_eq!(
                    run_cmd(&db, &mut client, &format!("UID SEARCH {query}"))?,
                    expected,
                    "{query}"
                );
            }
            assert_eq!(
                run_cmd(&db, &mut client, "UID SEARCH BODY simmon")?,
                "* SEARCH\r\n"
            );
            while search::index_one(&db)? {}
        }
        Ok(())
    }
    #[test]
    fn lsub_retains_deleted_subscription_until_explicit_removal() -> Result<()> {
        let db = fixture()?;
        let mut client = user();
        for command in ["CREATE Old", "SUBSCRIBE Old", "DELETE Old"] {
            run_cmd(&db, &mut client, command)?;
        }
        assert_eq!(run_cmd(&db, &mut client, r#"LIST "" Old"#)?, "");
        assert_eq!(
            run_cmd(&db, &mut client, r#"LSUB "" Old"#)?,
            "* LSUB (\\Noselect) \"/\" \"Old\"\r\n"
        );
        run_cmd(&db, &mut client, "UNSUBSCRIBE Old")?;
        assert_eq!(run_cmd(&db, &mut client, r#"LSUB "" Old"#)?, "");
        Ok(())
    }
    #[test]
    fn list_and_lsub_expose_hierarchy_without_duplicate_parents() -> Result<()> {
        let db = fixture()?;
        let mut client = user();
        for cmd in [
            "CREATE Projects/",
            "CREATE Projects/Current/A",
            "CREATE Projects/Current/B",
            "UNSUBSCRIBE Projects",
        ] {
            run_cmd(&db, &mut client, cmd)?;
        }
        assert!(run_cmd(&db, &mut client, "CREATE Projects").is_err());
        assert!(run_cmd(&db, &mut client, "CREATE inbox/").is_err());
        let top = run_cmd(&db, &mut client, r#"LIST "" %"#)?;
        assert_eq!(top.matches("Projects").count(), 1);
        assert!(top.contains(r#"* LIST () "/" "Projects""#));
        let subs = run_cmd(&db, &mut client, r#"LSUB "" %"#)?;
        assert_eq!(subs.matches("Projects").count(), 1);
        assert!(subs.contains(r#"* LSUB (\Noselect) "/" "Projects""#));
        let children = run_cmd(&db, &mut client, r#"LIST "Projects/" %"#)?;
        assert_eq!(
            children,
            "* LIST (\\Noselect) \"/\" \"Projects/Current\"\r\n"
        );
        run_cmd(&db, &mut client, "CREATE Projects/Current")?;
        let children = run_cmd(&db, &mut client, r#"LSUB "" Projects/%"#)?;
        assert_eq!(children, "* LSUB () \"/\" \"Projects/Current\"\r\n");
        run_cmd(&db, &mut client, "DELETE Projects/Current")?;
        let children = run_cmd(&db, &mut client, r#"LSUB "" Projects/%"#)?;
        assert_eq!(
            children,
            "* LSUB (\\Noselect) \"/\" \"Projects/Current\"\r\n"
        );
        assert!(boxid(&db, "t@test", "Projects/Current/A").is_ok());
        Ok(())
    }

    #[test]
    fn examine_does_not_consume_recent_or_mark_seen() -> Result<()> {
        let db = fixture()?;
        let mut reader = user();
        let response = run_cmd(&db, &mut reader, "EXAMINE INBOX")?;
        assert!(response.contains("* 2 RECENT"));
        assert!(response.contains("[UNSEEN 2]"));
        assert!(run_cmd(&db, &mut reader, "FETCH 2 (FLAGS BODY[])")?.contains("FLAGS (\\Recent)"));
        for cmd in ["STORE 2 +FLAGS (\\Deleted)", "MOVE 1 Archive", "EXPUNGE"] {
            assert!(run_cmd(&db, &mut reader, cmd).is_err());
        }
        let mut writer = user();
        assert!(
            run_cmd(&db, &mut writer, "STATUS INBOX (RECENT UNSEEN)")?
                .contains("RECENT 2 UNSEEN 1")
        );
        assert!(run_cmd(&db, &mut writer, "SELECT INBOX")?.contains("* 2 RECENT"));
        assert_eq!(run_cmd(&db, &mut writer, "SEARCH NEW")?, "* SEARCH 2\r\n");
        assert_eq!(run_cmd(&db, &mut writer, "SEARCH OLD")?, "* SEARCH\r\n");
        assert!(run_cmd(&db, &mut writer, "FETCH 2 BODY[]")?.contains("FLAGS (\\Seen \\Recent)"));
        assert_eq!(run_cmd(&db, &mut writer, "SEARCH NEW")?, "* SEARCH\r\n");
        assert_eq!(
            run_cmd(&db, &mut reader, "SEARCH RECENT")?,
            "* SEARCH 1 2\r\n"
        );
        assert!(run_cmd(&db, &mut reader, "SELECT INBOX")?.contains("* 0 RECENT"));
        assert_eq!(run_cmd(&db, &mut reader, "SEARCH OLD")?, "* SEARCH 1 2\r\n");
        let tx = write_tx(&db)?;
        insert(&tx, 1, b"Subject: third\r\n\r\nHi\r\n", "", None)?;
        tx.commit()?;
        assert!(run_cmd(&db, &mut reader, "NOOP")?.contains("* 3 EXISTS\r\n* 1 RECENT"));
        assert_eq!(
            run_cmd(&db, &mut reader, "SEARCH RECENT")?,
            "* SEARCH 3\r\n"
        );
        Ok(())
    }
    #[test]
    fn uid_move_reports_mapping_before_expunge() -> Result<()> {
        let db = fixture()?;
        let mut session = user();
        run_cmd(&db, &mut session, "SELECT INBOX")?;
        assert!(run_cmd(&db, &mut session, "STORE 2 +FLAGS (\\Recent)").is_err());
        let failure = run_cmd(&db, &mut session, "UID MOVE 2 Missing").unwrap_err();
        assert!(failure.to_string().starts_with("NO [TRYCREATE]"));
        let response = run_cmd(&db, &mut session, "UID MOVE 2 Archive")?;
        assert!(response.starts_with("* OK [COPYUID 2 2 1] Moved\r\n* 2 EXPUNGE\r\n* 1 RECENT"));
        assert_eq!(
            run_cmd(&db, &mut session, "UID SEARCH ALL")?,
            "* SEARCH 1\r\n"
        );
        assert!(run_cmd(&db, &mut session, "SELECT Archive")?.contains("* 1 RECENT"));
        Ok(())
    }
    #[test]
    fn charset_rejection() -> Result<()> {
        let db = fixture()?;
        let mut session = user();
        run_cmd(&db, &mut session, "SELECT INBOX")?;
        let err = run_cmd(&db, &mut session, "SEARCH CHARSET koi8-r ALL").unwrap_err();
        assert!(err.to_string().starts_with("NO [BADCHARSET"));
        assert_eq!(
            run_cmd(&db, &mut session, "SEARCH CHARSET \"utf-8\" SUBJECT second")?,
            "* SEARCH 2\r\n"
        );
        Ok(())
    }
    #[test]
    fn fetch_nested_message_and_missing_parts() -> Result<()> {
        let db = fixture()?;
        let tx = write_tx(&db)?;
        insert(&tx,1,b"Subject: outer\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: message/rfc822\r\nContent-Disposition: attachment; filename=inner.eml\r\n\r\nSubject: inner\r\n\r\nHello\r\n--b--\r\n","",None)?;
        insert(&tx, 1, b"\r\nheaderless", "", None)?;
        tx.commit()?;
        let mut session = user();
        run_cmd(&db, &mut session, "SELECT INBOX")?;
        let output = run_cmd(
            &db,
            &mut session,
            "FETCH 3 (BODY.PEEK[1.HEADER] BODY.PEEK[1.1]<1.3> BODY.PEEK[1.MIME] BODY.PEEK[2])",
        )?;
        assert!(output.contains("Subject: inner\r\n\r\n"), "{output}");
        assert!(output.contains("BODY[1.1]<1> {3}\r\nell"), "{output}");
        assert!(
            output.contains("Content-Type: message/rfc822\r\n"),
            "{output}"
        );
        let codec = imap_codec::ResponseCodec::new();
        assert!(codec.decode(output.as_bytes()).unwrap().0.is_empty());
        let structure = run_cmd(&db, &mut session, "FETCH 3 (BODYSTRUCTURE BODY)")?;
        assert!(structure.contains("inner.eml"), "{structure}");
        assert!(codec.decode(structure.as_bytes()).unwrap().0.is_empty());
        assert!(output.contains("BODY[2] NIL"), "{output}");
        assert!(
            run_cmd(&db, &mut session, "FETCH 4 (BODY.PEEK[TEXT] ENVELOPE)")?
                .contains("headerless")
        );
        assert_eq!(
            run_cmd(&db, &mut session, "SEARCH BODY headerless")?,
            "* SEARCH 4\r\n"
        );
        Ok(())
    }
    #[test]
    fn silent_store_and_fetch_do_not_echo_or_hide_other_writers() -> Result<()> {
        let path = format!("file:{}?mode=memory&cache=shared", uuid::Uuid::new_v4());
        let db = fixture_at(&path)?;
        let peer = Connection::open(&path)?;
        let (mut a, mut b) = (user(), user());
        run_cmd(&db, &mut a, "SELECT INBOX")?;
        run_cmd(&peer, &mut b, "SELECT INBOX")?;
        assert_eq!(
            run_cmd(&peer, &mut b, "STORE 1 +FLAGS.SILENT (\\Flagged)")?,
            ""
        );
        assert_eq!(
            run_cmd(&db, &mut a, "STORE 2 +FLAGS.SILENT (\\Answered)")?,
            ""
        );
        let notices = run_cmd(&db, &mut a, "NOOP")?;
        assert_eq!(
            notices,
            "* 1 FETCH (UID 1 FLAGS (\\Seen \\Flagged \\Recent))\r\n"
        );
        assert_eq!(
            run_cmd(&peer, &mut b, "NOOP")?,
            "* 2 FETCH (UID 2 FLAGS (\\Answered))\r\n"
        );
        assert!(run_cmd(&peer, &mut b, "FETCH 2 BODY[]")?.contains("FLAGS (\\Answered \\Seen)"));
        assert_eq!(run_cmd(&peer, &mut b, "NOOP")?, "");
        assert!(run_cmd(&db, &mut a, "NOOP")?.contains("\\Answered \\Seen \\Recent"));
        assert_eq!(run_cmd(&db, &mut a, "NOOP")?, "");
        run_cmd(&db, &mut a, "STORE 1 +FLAGS.SILENT (project)")?;
        let merged = run_cmd(&peer, &mut b, "STORE 1 -FLAGS.SILENT (\\Flagged)")?;
        assert_eq!(merged, "* 1 FETCH (UID 1 FLAGS (\\Seen project))\r\n");
        assert_eq!(run_cmd(&peer, &mut b, "NOOP")?, "");
        Ok(())
    }

    #[test]
    fn expunge_defers_sequence_renumbering_until_safe() -> Result<()> {
        let path = format!("file:{}?mode=memory&cache=shared", uuid::Uuid::new_v4());
        let db = fixture_at(&path)?;
        let peer = Connection::open(&path)?;
        let (mut a, mut b) = (user(), user());
        run_cmd(&db, &mut a, "SELECT INBOX")?;
        run_cmd(&peer, &mut b, "SELECT INBOX")?;
        run_cmd(&db, &mut a, "UID MOVE 1 Archive")?;
        assert_eq!(
            run_cmd(&peer, &mut b, "FETCH 2 FLAGS")?,
            "* 2 FETCH (UID 2 FLAGS ())\r\n"
        );
        assert_eq!(run_cmd(&peer, &mut b, "SEARCH ALL")?, "* SEARCH 2\r\n");
        assert_eq!(
            run_cmd(&peer, &mut b, "UID SEARCH OR 2 1")?,
            "* SEARCH 2\r\n"
        );
        assert!(run_cmd(&peer, &mut b, "STORE 1 +FLAGS (\\Deleted)").is_err());
        assert_eq!(
            run_cmd(&peer, &mut b, "STORE 2 +FLAGS (\\Flagged)")?,
            "* 2 FETCH (UID 2 FLAGS (\\Flagged))\r\n"
        );
        assert_eq!(
            run_cmd(&peer, &mut b, "UID FETCH 1:2 FLAGS")?,
            "* 1 EXPUNGE\r\n* 1 FETCH (UID 2 FLAGS (\\Flagged))\r\n"
        );
        assert!(
            run_cmd(&peer, &mut b, "FETCH 2 FLAGS")
                .unwrap_err()
                .to_string()
                .starts_with("BAD")
        );
        assert_eq!(
            run_cmd(&peer, &mut b, "UID STORE 1 +FLAGS (\\Deleted)")?,
            ""
        );
        assert_eq!(
            run_cmd(&peer, &mut b, "UID SEARCH DELETED")?,
            "* SEARCH\r\n"
        );
        Ok(())
    }

    #[test]
    fn uid_wildcard_observes_arrivals_and_uid_expunge_limits_deletion() -> Result<()> {
        let db = fixture()?;
        let mut a = user();
        run_cmd(&db, &mut a, "SELECT INBOX")?;
        let tx = write_tx(&db)?;
        insert(&tx, 1, b"Subject: third\r\n\r\nHello\r\n", "", None)?;
        tx.commit()?;
        assert_eq!(
            run_cmd(&db, &mut a, "UID FETCH * UID")?,
            "* 3 EXISTS\r\n* 3 RECENT\r\n* 3 FETCH (UID 3)\r\n"
        );
        run_cmd(&db, &mut a, "UID STORE 1:3 +FLAGS.SILENT (\\Deleted)")?;
        let pending = run_cmd(&db, &mut a, "UID EXPUNGE 1:2")?;
        assert_eq!(pending, "* 1 EXPUNGE\r\n* 1 EXPUNGE\r\n* 1 RECENT\r\n");
        assert_eq!(
            run_cmd(&db, &mut a, "UID SEARCH DELETED")?,
            "* SEARCH 3\r\n"
        );
        assert_eq!(run_cmd(&db, &mut a, "CLOSE")?, "");
        assert!(run_cmd(&db, &mut a, "SELECT INBOX")?.contains("* 0 EXISTS"));
        assert_eq!(run_cmd(&db, &mut a, "UID FETCH 1:* FLAGS")?, "");
        Ok(())
    }
}
