//! Suggestions belong to the authenticated sender, never a global directory.
use super::*;
use mail_parser::MessageParser;
use serde::{Deserialize, Serialize};

const HISTORY: usize = 250;
const MAX_PER_MESSAGE: usize = 100;
const LIMIT: usize = 200;

#[derive(Serialize, Deserialize)]
struct Contact {
    value: String,
    label: String,
}

fn contacts(m: &mail_parser::Message<'_>, refused: &[String]) -> Vec<Contact> {
    let mut seen = HashSet::new();
    [m.to(), m.cc(), m.bcc()]
        .into_iter()
        .flatten()
        .flat_map(|list| list.iter())
        .take(MAX_PER_MESSAGE)
        .filter_map(|a| {
            let value = a.address()?;
            if value.len() > 254
                || value.parse::<lettre::Address>().is_err()
                || refused.iter().any(|r| r.eq_ignore_ascii_case(value))
                || !seen.insert(value.to_ascii_lowercase())
            {
                return None;
            }
            let label = match a.name().map(str::trim) {
                Some(name)
                    if !name.is_empty()
                        && name.len() <= 128
                        && !name.chars().any(char::is_control) =>
                {
                    format!("{name} <{value}>")
                }
                _ => value.to_owned(),
            };
            Some(Contact {
                value: value.to_owned(),
                label,
            })
        })
        .collect()
}

// Retain at most HISTORY successful send events. This works even if the IMAP
// APPEND failed. A saved copy includes Bcc even though the SMTP wire copy does not.
pub(super) fn remember(
    db: &Connection,
    owner: &str,
    copy: &[u8],
    refused: &[String],
) -> Result<()> {
    let m = MessageParser::default()
        .parse_headers(copy)
        .context("outgoing headers")?;
    let id = m.message_id().context("outgoing message id")?;
    let people = serde_json::to_string(&contacts(&m, refused))?;
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "INSERT OR REPLACE INTO sent_recipients VALUES(?,?,?)",
        params![owner, id, people],
    )?;
    tx.execute("DELETE FROM sent_recipients WHERE rowid IN (SELECT rowid FROM sent_recipients WHERE account=? ORDER BY rowid DESC LIMIT -1 OFFSET ?)",params![owner,HISTORY as i64])?;
    tx.commit()?;
    Ok(())
}

#[derive(Default)]
struct Ranking {
    messages: HashSet<String>,
    entries: HashMap<String, (usize, usize, Contact)>,
    sequence: usize,
}
impl Ranking {
    fn add(&mut self, id: Option<&str>, values: Vec<Contact>) {
        if let Some(id) = id
            && !self.messages.insert(id.to_owned())
        {
            return;
        }
        for item in values {
            let (count, _, best) = self
                .entries
                .entry(item.value.to_ascii_lowercase())
                .or_insert_with(|| {
                    (
                        0,
                        self.sequence,
                        Contact {
                            value: item.value.clone(),
                            label: item.value.clone(),
                        },
                    )
                });
            *count += 1;
            if best.label == best.value && item.label != item.value {
                *best = item;
            }
            self.sequence += 1;
        }
    }
    fn sent(&mut self, email: &str, raw: &[u8]) {
        let Some(m) = MessageParser::default().parse_headers(raw) else {
            return;
        };
        // Moving a received message into Sent must not seed the address list.
        if m.from()
            .and_then(|a| a.first())
            .and_then(|a| a.address())
            .is_some_and(|from| from.eq_ignore_ascii_case(email))
        {
            self.add(m.message_id(), contacts(&m, &[]));
        }
    }
    fn finish(self) -> Vec<Contact> {
        let mut entries = self.entries.into_values().collect::<Vec<_>>();
        entries.sort_unstable_by_key(|(count, seq, _)| (std::cmp::Reverse(*count), *seq));
        entries.into_iter().take(LIMIT).map(|(_, _, c)| c).collect()
    }
}

fn history(
    db: &Connection,
    owner: &str,
    email: &str,
    hosted: Option<&Connection>,
) -> Result<Vec<Contact>> {
    let mut ranking = Ranking::default();
    let mut recent=db.prepare("SELECT message_id,contacts FROM sent_recipients WHERE account=? ORDER BY rowid DESC LIMIT ?")?;
    let mut rows = recent.query(params![owner, HISTORY as i64])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        ranking.add(Some(&id), serde_json::from_str(row.get_ref(1)?.as_str()?)?);
    }
    if let Some(mail) = hosted {
        // Read bounded header prefixes, never download message bodies over IMAP.
        let mut sent=mail.prepare("SELECT substr(raw,1,16384) FROM letters WHERE box=(SELECT id FROM boxes WHERE email=? AND name='Sent') ORDER BY uid DESC LIMIT ?")?;
        let mut rows = sent.query(params![email, HISTORY as i64])?;
        while let Some(row) = rows.next()? {
            ranking.sent(email, row.get_ref(0)?.as_blob()?);
        }
    } else {
        let mut sent=db.prepare("SELECT substr(raw,1,16384),json_extract(summary,'$.sender'),json_extract(summary,'$.to') FROM messages
        WHERE account=?1 AND folder=coalesce((SELECT json_extract(f.value,'$.name') FROM folder_cache c,json_each(c.listing) f WHERE c.account=?1 AND json_extract(f.value,'$.role')='sent' LIMIT 1),'Sent')
        ORDER BY rowid DESC LIMIT ?2")?;
        let mut rows = sent.query(params![owner, HISTORY as i64])?;
        while let Some(row) = rows.next()? {
            if let Some(bytes) = row.get::<_, Option<Vec<u8>>>(0)? {
                ranking.sent(email, &bytes);
            } else if let (Some(sender), Some(to)) = (
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
            ) && !sender.contains(['\r', '\n'])
                && !to.contains(['\r', '\n'])
                && sender.len() + to.len() <= 16384
            {
                ranking.sent(
                    email,
                    format!("From: {sender}\r\nTo: {to}\r\n\r\n").as_bytes(),
                );
            }
        }
    }
    Ok(ranking.finish())
}

pub(crate) fn suggestions(session: &links::Session, body: &Value) -> Result<Response> {
    let Ok(sender) = links::sender(session, body) else {
        return Ok(error(403, "Reconnect the selected sender mailbox."));
    };
    if sender.owner != session.active.owner && sender.owner != session.primary.owner {
        // An old linked password might no longer authorize mailbox access.
        let verified = if engine::enabled() && sender.remote.is_none() {
            engine::verify_account(&sender.email, &sender.password).is_ok()
        } else if sender.protocol == "imap" {
            protocol::imap(&sender).is_ok()
        } else {
            protocol::pop(&sender).is_ok()
        };
        if !verified {
            return Ok(error(403, "Reconnect the selected sender mailbox."));
        }
    }
    let db = storage::account(&sender.owner)?;
    let hosted = (engine::enabled() && sender.remote.is_none() && sender.protocol == "imap")
        .then(engine::store)
        .transpose()?;
    let book = storage::account(&session.primary.owner)?;
    let mut people = book
        .prepare(
            "SELECT json_extract(data,'$.email'),json_extract(data,'$.name') FROM organizer
         WHERE account=?1 AND kind='contact' AND json_extract(data,'$.email')<>''
         UNION SELECT json_extract(f.value,'$.value'),json_extract(o.data,'$.name')
         FROM organizer o, json_each(o.data,'$.fields') f
         WHERE o.account=?1 AND o.kind='contact' AND json_extract(f.value,'$.kind')='email'
         ORDER BY 2 COLLATE NOCASE",
        )?
        .query_map([&session.primary.owner], |r| {
            let value: String = r.get(0)?;
            let name: String = r.get(1)?;
            Ok(Contact {
                label: format!("{name} <{value}>"),
                value,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    people.extend(history(&db, &sender.owner, &sender.email, hosted.as_ref())?);
    let mut seen = HashSet::new();
    people.retain(|p| seen.insert(p.value.to_lowercase()));
    Ok(Json(people).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    const OWNER: &str = "alice";
    const ADDRESS: &str = "alice@example.test";
    fn cache() -> Result<Connection> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("../schema.sql"))?;
        Ok(db)
    }
    #[test]
    fn successful_recipients_ranked_scoped_and_deduplicated() -> Result<()> {
        let db = cache()?;
        let mail = Connection::open_in_memory()?;
        mail.execute_batch(include_str!("../engine/schema.sql"))?;
        mail.execute_batch("INSERT INTO domains(name,dkim) VALUES('example.test',X'00');
        INSERT INTO accounts(email,domain,hash) VALUES('alice@example.test','example.test','x'),('bob@example.test','example.test','x');
        INSERT INTO boxes(email,name) VALUES('alice@example.test','Sent'),('bob@example.test','Sent');")?;
        let sent=b"From: Alice <alice@example.test>\r\nMessage-ID: <a@test>\r\nTo: One <one@example.test>, refused@example.test\r\nCc: two@example.test\r\nBcc: hidden@example.test\r\n\r\n";
        let old=b"From: alice@example.test\r\nMessage-ID: <b@test>\r\nTo: TWO@example.test\r\nCc: three@example.test\r\n\r\n";
        let foreign = b"From: alice@example.test\r\nTo: foreign@example.test\r\n\r\n";
        let incoming = b"From: someone@example.test\r\nTo: unwanted@example.test\r\n\r\n";
        remember(&db, OWNER, sent, &["refused@example.test".to_owned()])?;
        remember(
            &db,
            "bob",
            b"Message-ID: <c@test>\r\nTo: bobonly@example.test\r\n\r\n",
            &[],
        )?;
        for (uid, folder, bytes) in [
            (1, 1, old.as_slice()),
            (2, 1, sent.as_slice()),
            (3, 2, foreign.as_slice()),
            (4, 1, incoming.as_slice()),
        ] {
            mail.execute(
                "INSERT INTO letters(box,uid,flags,raw) VALUES(?,?,'',?)",
                params![folder, uid, bytes],
            )?;
        }
        let hits = history(&db, OWNER, ADDRESS, Some(&mail))?;
        assert_eq!(
            hits.iter().map(|c| c.value.as_str()).collect::<Vec<_>>(),
            [
                "two@example.test",
                "one@example.test",
                "hidden@example.test",
                "three@example.test"
            ]
        );
        assert_eq!(hits[1].label, "One <one@example.test>");
        Ok(())
    }
    #[test]
    fn linked_sender_uses_own_profile_and_history_but_composer_files() -> Result<()> {
        let composer = cache()?;
        let linked = cache()?;
        let sender = User {
            remote: None,
            email: ADDRESS.into(),
            owner: OWNER.into(),
            protocol: "pop".into(),
            identity: String::new(),
            password: String::new(),
            expires: Instant::now(),
        };
        mailbox_settings::save(
            &linked,
            OWNER,
            &json!({"displayName":"Sender profile","replyTo":"","signature":""}),
        )?;
        composer.execute(
            "INSERT INTO draft_files VALUES('origin','draft','file','notes.txt',X'4142')",
            [],
        )?;
        let (wire, copy, _) = mime::compose(
            &sender,
            "origin",
            &composer,
            &linked,
            &json!({"id":"draft","To":"one@example.test","Bcc":"hidden@example.test","body":"Hello"}),
            vec![],
            false,
        )?;
        let m = MessageParser::default().parse(&wire).unwrap();
        assert_eq!(
            m.from().unwrap().first().unwrap().name(),
            Some("Sender profile")
        );
        assert_eq!(m.attachments().next().unwrap().contents(), b"AB");
        assert!(m.bcc().is_none());
        remember(&linked, OWNER, &copy, &[])?;
        append(&sender, &linked, &copy, false)?;
        assert_eq!(history(&linked, OWNER, ADDRESS, None)?.len(), 2);
        assert!(history(&composer, OWNER, ADDRESS, None)?.is_empty());
        Ok(())
    }

    #[test]
    fn cached_special_use_folder_and_header_only_history() -> Result<()> {
        let db = cache()?;
        db.execute(
            "INSERT INTO folder_cache VALUES(?,?)",
            params![OWNER, r#"[{"role":"sent","name":"Gesendet"}]"#],
        )?;
        let summary = json!({"sender":ADDRESS,"to":"Test User <user@example.test>"});
        db.execute(
            "INSERT INTO messages VALUES(?,'Gesendet','1','42',?,NULL)",
            params![OWNER, summary.to_string()],
        )?;
        let hits = history(&db, OWNER, ADDRESS, None)?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].value, "user@example.test");
        assert!(history(&db, "bob", ADDRESS, None)?.is_empty());
        Ok(())
    }
}
