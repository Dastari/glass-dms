use super::*;
use access::{matches, quoted};
use chrono::{DateTime, Utc};
use imap_codec::imap_types::{
    fetch::{MacroOrMessageDataItemNames as Items, MessageDataItemName as F, Part, Section},
    search::SearchKey as K,
};
use mail_parser::{Address, Message, MessageParser, MimeHeaders, PartType};
// A legal APPEND literal need not contain parseable RFC 5322 headers.
// mail-parser accessors expect a root part even for a headerless message.
fn parsed(raw: &[u8]) -> Message<'_> {
    MessageParser::default()
        .parse(raw)
        .unwrap_or_else(|| Message {
            raw_message: raw.into(),
            parts: vec![mail_parser::MessagePart {
                offset_end: raw.len() as u32,
                body: PartType::Text(String::from_utf8_lossy(raw)),
                ..Default::default()
            }],
            ..Default::default()
        })
}
fn flag(flags: &str, want: &str) -> bool {
    flags
        .split_ascii_whitespace()
        .any(|v| v.eq_ignore_ascii_case(want))
}
pub(super) struct Position {
    pub seq: u32,
    pub uid: u32,
    pub recent: bool,
}
struct Row {
    seq: u32,
    uid: u32,
    total: u32,
    max: u32,
    flags: String,
    recent: bool,
    date: DateTime<Utc>,
    size: u32,
}
impl Row {
    fn test(&self, k: &K, raw: &[u8]) -> bool {
        let has = |f| flag(&self.flags, f);
        let contains = |data: &[u8], term: &[u8]| {
            String::from_utf8_lossy(data)
                .to_lowercase()
                .contains(&String::from_utf8_lossy(term).to_lowercase())
        };
        let msg = || parsed(raw);
        let sent = || {
            msg()
                .date()
                .and_then(|d| DateTime::from_timestamp(d.to_timestamp(), 0))
                .map(|d| d.date_naive())
        };
        match k {
            K::All => true,
            K::Old => !self.recent,
            K::Recent => self.recent,
            K::New => self.recent && !has("\\Seen"),
            K::Uid(set) => matches(set, self.uid, self.max),
            K::SequenceSet(set) => matches(set, self.seq, self.total),
            K::Or(a, b) => self.test(a, raw) || self.test(b, raw),
            K::Not(a) => !self.test(a, raw),
            K::And(a) => a.as_ref().iter().all(|v| self.test(v, raw)),
            K::Seen => has("\\Seen"),
            K::Unseen => !has("\\Seen"),
            K::Flagged => has("\\Flagged"),
            K::Unflagged => !has("\\Flagged"),
            K::Deleted => has("\\Deleted"),
            K::Undeleted => !has("\\Deleted"),
            K::Draft => has("\\Draft"),
            K::Undraft => !has("\\Draft"),
            K::Answered => has("\\Answered"),
            K::Unanswered => !has("\\Answered"),
            K::Keyword(v) => has(v.as_ref()),
            K::Unkeyword(v) => !has(v.as_ref()),
            K::Larger(n) => self.size > *n,
            K::Smaller(n) => self.size < *n,
            K::Before(d) => self.date.date_naive() < *d.as_ref(),
            K::On(d) => self.date.date_naive() == *d.as_ref(),
            K::Since(d) => self.date.date_naive() >= *d.as_ref(),
            K::SentBefore(d) => sent().is_some_and(|v| v < *d.as_ref()),
            K::SentOn(d) => sent() == Some(*d.as_ref()),
            K::SentSince(d) => sent().is_some_and(|v| v >= *d.as_ref()),
            K::Text(v) | K::Body(v) => {
                let m = msg();
                let text = if matches!(k, K::Text(_)) {
                    raw
                } else {
                    raw.get(m.root_part().offset_body as usize..)
                        .unwrap_or_default()
                };
                contains(text, v.as_ref())
                    || (matches!(k, K::Text(_))
                        && m.subject()
                            .is_some_and(|subject| contains(subject.as_bytes(), v.as_ref())))
                    || m.text_bodies()
                        .chain(m.html_bodies())
                        .any(|b| contains(b.contents(), v.as_ref()))
            }
            K::Subject(v) => contains(msg().subject().unwrap_or_default().as_bytes(), v.as_ref()),
            K::From(v) | K::To(v) | K::Cc(v) | K::Bcc(v) => {
                let key = match k {
                    K::From(_) => "From",
                    K::To(_) => "To",
                    K::Cc(_) => "Cc",
                    _ => "Bcc",
                };
                contains(
                    msg().header_raw(key).unwrap_or_default().as_bytes(),
                    v.as_ref(),
                )
            }
            K::Header(n, v) => msg()
                .header_raw(String::from_utf8_lossy(n.as_ref()).into_owned())
                .is_some_and(|s| contains(s.as_bytes(), v.as_ref())),
        }
    }
}
pub(super) fn uses_sequences(key: &K) -> bool {
    match key {
        K::SequenceSet(_) => true,
        K::Or(a, b) => uses_sequences(a) || uses_sequences(b),
        K::Not(a) => uses_sequences(a),
        K::And(keys) => keys.as_ref().iter().any(uses_sequences),
        _ => false,
    }
}

pub(super) fn search(
    db: &Connection,
    id: i64,
    Position { uid, seq, recent }: Position,
    max: u32,
    total: u32,
    keys: &[K],
) -> Result<bool> {
    let Some((flags, time, size)) = db
        .query_row(
            "SELECT flags,received,length(raw) FROM letters WHERE box=? AND uid=?",
            params![id, uid],
            |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
    else {
        return Ok(false);
    };
    let row = Row {
        seq,
        uid,
        total,
        max,
        flags,
        recent,
        date: DateTime::from_timestamp(time, 0).context("date")?,
        size,
    };
    let raw = if keys.iter().all(|k| {
        matches!(
            k,
            K::All
                | K::Old
                | K::Recent
                | K::New
                | K::Uid(_)
                | K::Seen
                | K::Unseen
                | K::Flagged
                | K::Unflagged
                | K::Deleted
                | K::Undeleted
        )
    }) {
        Vec::new()
    } else {
        db.query_row(
            "SELECT raw FROM letters WHERE box=? AND uid=?",
            params![id, uid],
            |r| r.get(0),
        )?
    };
    Ok(keys.iter().all(|k| row.test(k, &raw)))
}
fn nstr(value: Option<&str>) -> String {
    value.map(quoted).unwrap_or_else(|| "NIL".into())
}
fn addresses(a: Option<&Address>) -> String {
    let mut list = String::new();
    for addr in a.into_iter().flat_map(|a| a.iter()) {
        if let Some((local, domain)) = addr.address().and_then(|v| v.rsplit_once('@')) {
            list.push_str(&format!(
                "({} NIL {} {})",
                nstr(addr.name()),
                quoted(local),
                quoted(domain)
            ))
        }
    }
    if list.is_empty() {
        "NIL".into()
    } else {
        format!("({list})")
    }
}
fn envelope(m: &Message) -> String {
    format!(
        "({} {} {} {} {} {} {} {} {} {})",
        nstr(m.header_raw("Date").map(str::trim)),
        nstr(m.subject()),
        addresses(m.from()),
        addresses(m.sender().or(m.from())),
        addresses(m.reply_to().or(m.from())),
        addresses(m.to()),
        addresses(m.cc()),
        addresses(m.bcc()),
        nstr(m.header_raw("In-Reply-To").map(str::trim)),
        nstr(m.header_raw("Message-ID").map(str::trim))
    )
}
fn attributes(ct: Option<&mail_parser::ContentType<'_>>) -> String {
    ct.and_then(|v| v.attributes())
        .filter(|a| !a.is_empty())
        .map(|a| {
            format!(
                "({})",
                a.iter()
                    .map(|v| format!("{} {}", quoted(&v.name), quoted(&v.value)))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        })
        .unwrap_or("NIL".into())
}
fn structure(m: &Message, index: u32, depth: u8, extended: bool) -> Result<String> {
    ensure!(depth < 50);
    let part = m.part(index).context("part")?;
    let ct = part.content_type();
    let mime = ct.map(|v| v.ctype()).unwrap_or("text");
    let sub = ct.and_then(|v| v.subtype()).unwrap_or("plain");
    let params = attributes(ct);
    let disposition = || {
        part.content_disposition().map_or_else(
            || "NIL".to_string(),
            |d| format!("({} {})", quoted(d.ctype()), attributes(Some(d))),
        )
    };
    if let PartType::Multipart(parts) = &part.body {
        let mut body = String::from("(");
        for &p in parts {
            body.push_str(&structure(m, p, depth + 1, extended)?);
        }
        body += &format!(" {}", quoted(sub));
        if extended {
            body += &format!(" {params} {}", disposition());
        }
        return Ok(body + ")");
    }
    let body = m
        .raw_message
        .get(part.offset_body as usize..part.offset_end as usize)
        .unwrap_or_default();
    let mut result = format!(
        "({} {} {} {} {} {} {}",
        quoted(mime),
        quoted(sub),
        params,
        nstr(part.content_id()),
        nstr(part.content_description()),
        quoted(part.content_transfer_encoding().unwrap_or("7BIT")),
        body.len()
    );
    if let PartType::Message(child) = &part.body {
        result += &format!(
            " {} {}",
            envelope(child),
            structure(child, 0, depth + 1, extended)?
        );
    }
    if mime.eq_ignore_ascii_case("text") || matches!(part.body, PartType::Message(_)) {
        result += &format!(" {}", body.iter().filter(|b| **b == 10).count())
    }
    if extended {
        result += &format!(" NIL {}", disposition());
    }
    Ok(result + ")")
}
fn resolve_part<'a, 'b>(
    mut message: &'a Message<'b>,
    part: Option<&Part>,
    embedded: bool,
) -> Option<(&'a [u8], &'a mail_parser::MessagePart<'b>)> {
    let mut current = message.part(0)?;
    if let Some(path) = part {
        for (index, n) in path.0.as_ref().iter().enumerate() {
            let mut root = index == 0;
            if !root && let PartType::Message(child) = &current.body {
                message = child;
                current = message.part(0)?;
                root = true;
            }
            if let PartType::Multipart(parts) = &current.body {
                current = message.part(*parts.get((n.get() - 1) as usize)?)?;
            } else if !root || n.get() != 1 {
                return None;
            }
        }
        if embedded {
            let PartType::Message(child) = &current.body else {
                return None;
            };
            message = child;
            current = message.part(0)?;
        }
    }
    Some((&message.raw_message, current))
}

fn section(m: &Message, raw: &[u8], s: Option<&Section>) -> Result<(String, Option<Vec<u8>>)> {
    let Some(s) = s else {
        return Ok((String::new(), Some(raw.to_vec())));
    };
    let (part, kind): (Option<&Part>, &str) = match s {
        Section::Part(p) => (Some(p), ""),
        Section::Mime(p) => (Some(p), "MIME"),
        Section::Header(p) => (p.as_ref(), "HEADER"),
        Section::Text(p) => (p.as_ref(), "TEXT"),
        Section::HeaderFields(p, _) => (p.as_ref(), "HEADER.FIELDS"),
        Section::HeaderFieldsNot(p, _) => (p.as_ref(), "HEADER.FIELDS.NOT"),
    };
    let mut prefix = String::new();
    if let Some(p) = part {
        prefix =
            p.0.as_ref()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(".");
    }
    if !prefix.is_empty() && !kind.is_empty() {
        prefix.push('.')
    }
    prefix += kind;
    let names = if let Section::HeaderFields(_, keys) | Section::HeaderFieldsNot(_, keys) = s {
        let names = keys
            .as_ref()
            .iter()
            .map(|v| std::str::from_utf8(v.as_ref()))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        ensure!(
            names
                .iter()
                .all(|n| n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        );
        prefix += &format!(" ({})", names.join(" "));
        names
    } else {
        Vec::new()
    };
    let Some((raw, current)) =
        resolve_part(m, part, !matches!(s, Section::Part(_) | Section::Mime(_)))
    else {
        return Ok((prefix, None));
    };
    let header = raw
        .get(current.offset_header as usize..current.offset_body as usize)
        .unwrap_or_default();
    let data = match s {
        Section::Part(_) | Section::Text(_) => raw
            .get(current.offset_body as usize..current.offset_end as usize)
            .unwrap_or_default()
            .to_vec(),
        Section::HeaderFields(_, _) | Section::HeaderFieldsNot(_, _) => {
            let mut out = Vec::new();
            let mut keep = false;
            for line in header.split_inclusive(|b| *b == 10) {
                if line == b"\r\n" {
                    break;
                }
                if !matches!(line.first(), Some(b' ' | b'\t')) {
                    let name = line.split(|b| *b == 58).next().unwrap_or_default();
                    keep = names
                        .iter()
                        .any(|n| n.as_bytes().eq_ignore_ascii_case(name))
                        != matches!(s, Section::HeaderFieldsNot(..))
                }
                if keep {
                    out.extend_from_slice(line)
                }
            }
            out.extend_from_slice(b"\r\n");
            out
        }
        _ => header.to_vec(),
    };
    Ok((prefix, Some(data)))
}
pub(super) enum Outcome {
    Missing,
    Sent,
    Flags(i64),
}

pub(super) fn flag_version(db: &Connection, id: i64, uid: u32) -> Result<i64> {
    Ok(db.query_row(
        "SELECT coalesce(version,0) FROM letters LEFT JOIN flag_changes ON letter=letters.id WHERE box=? AND uid=?",
        params![id,uid],|r|r.get(0))?)
}

// MIME parsing can take time. Merge \Seen into the live flags after rendering,
// never back into an earlier copy that would overwrite another session's STORE.
fn mark_seen(db: &Connection, id: i64, uid: u32) -> Result<Option<(String, i64)>> {
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    let Some(flags) = tx
        .query_row(
            "UPDATE letters SET flags=CASE WHEN instr(' '||lower(flags)||' ',' \\seen ')=0
         THEN trim(flags||' \\Seen') ELSE flags END WHERE box=? AND uid=? RETURNING flags",
            params![id, uid],
            |r| r.get(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let version = flag_version(&tx, id, uid)?;
    tx.commit()?;
    Ok(Some((flags, version)))
}

pub(super) fn send(
    db: &Connection,
    io: &mut Wire,
    id: i64,
    Position { uid, seq, recent }: Position,
    items: &Items,
    readonly: bool,
) -> Result<Outcome> {
    let expanded;
    let keys = match items {
        Items::Macro(v) => {
            expanded = v.expand();
            &expanded
        }
        Items::MessageDataItemNames(v) => v,
    };
    let need_raw = keys
        .iter()
        .any(|k| !matches!(k, F::Uid | F::Flags | F::InternalDate | F::Rfc822Size));
    let Some((mut flags,received,size,mut version,raw))=db.query_row(
        "SELECT flags,received,length(raw),coalesce(version,0),CASE WHEN ? THEN raw ELSE x'' END
         FROM letters LEFT JOIN flag_changes ON letter=letters.id WHERE box=? AND uid=?",
        params![need_raw,id,uid],|r|Ok((r.get::<_,String>(0)?,r.get(1)?,r.get::<_,u32>(2)?,r.get::<_,i64>(3)?,r.get::<_,Vec<u8>>(4)?))
    ).optional()? else {return Ok(Outcome::Missing)};
    let m = parsed(&raw);
    let changed = !readonly
        && !flag(&flags, "\\Seen")
        && keys.iter().any(|k| {
            matches!(
                k,
                F::Rfc822 | F::Rfc822Text | F::BodyExt { peek: false, .. }
            )
        });
    let mut out = format!("* {seq} FETCH (UID {uid}").into_bytes();
    for k in keys {
        match k {
            F::Uid | F::Flags => continue,
            F::Rfc822Size => write!(out, " RFC822.SIZE {size}")?,
            F::InternalDate => write!(
                out,
                " INTERNALDATE \"{}\"",
                DateTime::from_timestamp(received, 0)
                    .context("date")?
                    .format("%d-%b-%Y %H:%M:%S +0000")
            )?,
            F::Envelope => write!(out, " ENVELOPE {}", envelope(&m))?,
            F::Body | F::BodyStructure => write!(
                out,
                " {} {}",
                if matches!(k, F::Body) {
                    "BODY"
                } else {
                    "BODYSTRUCTURE"
                },
                structure(&m, 0, 0, matches!(k, F::BodyStructure))?
            )?,
            F::Rfc822Header | F::Rfc822Text | F::Rfc822 | F::BodyExt { .. } => {
                let (label, bytes) = match k {
                    F::Rfc822Header => (
                        "RFC822.HEADER".to_string(),
                        section(&m, &raw, Some(&Section::Header(None)))?
                            .1
                            .unwrap_or_default(),
                    ),
                    F::Rfc822Text => (
                        "RFC822.TEXT".to_string(),
                        section(&m, &raw, Some(&Section::Text(None)))?
                            .1
                            .unwrap_or_default(),
                    ),
                    F::BodyExt {
                        section: s,
                        partial,
                        ..
                    } => {
                        let (label, bytes) = section(&m, &raw, s.as_ref())?;
                        let Some(bytes) = bytes else {
                            write!(out, " BODY[{label}] NIL")?;
                            continue;
                        };
                        if let Some((start, count)) = partial {
                            let offset = *start as usize;
                            let end = offset.saturating_add(count.get() as usize).min(bytes.len());
                            (
                                format!("BODY[{label}]<{start}>"),
                                bytes.get(offset..end).unwrap_or_default().to_vec(),
                            )
                        } else {
                            (format!("BODY[{label}]"), bytes)
                        }
                    }
                    _ => ("RFC822".into(), raw.clone()),
                };
                ensure!(out.len() + bytes.len() < LIMIT * 3);
                write!(out, " {label} {{{}}}\r\n", bytes.len())?;
                out.extend(bytes);
            }
            _ => bail!("unknown fetch"),
        }
    }
    if changed {
        let Some(live) = mark_seen(db, id, uid)? else {
            return Ok(Outcome::Missing);
        };
        (flags, version) = live;
    }
    let report_flags = changed || keys.contains(&F::Flags);
    if report_flags {
        let flags = access::display_flags(flags, recent);
        write!(out, " FLAGS ({flags})")?
    }
    out.extend_from_slice(b")\r\n");
    io.get_mut().write_all(&out)?;
    Ok(if report_flags {
        Outcome::Flags(version)
    } else {
        Outcome::Sent
    })
}
