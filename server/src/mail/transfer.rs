// Keep a hosted move in one transaction. Across independent servers copy
// every selected message first. Never expunge a source on a failed APPEND.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

struct Selection<'a> {
    folder: &'a str,
    generation: &'a str,
    ids: Vec<&'a str>,
    dest: &'a str,
    copy: bool,
}

impl<'a> Selection<'a> {
    fn parse(d: &'a Value) -> Result<Self> {
        let folder = field(d, "folder");
        let dest = field(d, "dest");
        let generation = field(d, "generation");
        for name in [folder, dest] {
            ensure!(!name.is_empty() && name.len() <= 1024 && !name.chars().any(char::is_control));
        }
        let values = d["ids"].as_array().context("missing selection")?;
        ensure!((1..=50).contains(&values.len()));
        let ids = values
            .iter()
            .map(|v| v.as_str().filter(|s| !s.is_empty()).context("invalid ID"))
            .collect::<Result<Vec<_>>>()?;
        ensure!(ids.iter().collect::<HashSet<_>>().len() == ids.len());
        Ok(Self {
            folder,
            generation,
            ids,
            dest,
            copy: d["copy"].as_bool().context("copy or move")?,
        })
    }

    fn hosted(&self, db: &Connection, source: &str, target: &str) -> Result<history::Receipt> {
        uid_set(&self.ids)?;
        let tx =
            rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
        ensure!(
            engine::ownership::allowed(&tx, target)?,
            "destination disabled"
        );
        let src = engine::boxid(&tx, source, &encode(self.folder))?;
        ensure!(src.to_string() == self.generation, "Mailbox changed");
        let dst = engine::boxid(&tx, target, &encode(self.dest))?;
        ensure!(src != dst);
        let mut receipt = history::Receipt {
            generation: dst.to_string(),
            ..Default::default()
        };
        for uid in &self.ids {
            let (raw, flags, date): (Vec<u8>, String, i64) = tx.query_row(
                "SELECT raw,flags,received FROM letters WHERE box=? AND uid=?",
                params![src, uid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let next = engine::insert(&tx, dst, &raw, &flags, Some(date))?;
            brand::copy(&tx, src, uid, dst, next)?;
            receipt.changed.push(uid.to_string());
            receipt.assigned.push(next.to_string());
            if !self.copy {
                ensure!(
                    tx.execute(
                        "DELETE FROM letters WHERE box=? AND uid=?",
                        params![src, uid]
                    )? == 1
                );
            }
        }
        tx.commit()?;
        Ok(receipt)
    }

    fn between(&self, source: &User, target: &User) -> Result<()> {
        let src = storage::account(&source.owner)?;
        let dst = storage::account(&target.owner)?;
        let mut reader = if source.protocol == "imap" {
            let set = uid_set(&self.ids)?;
            let mut c = protocol::imap(source)?;
            select(&mut c, self.folder, self.generation)?;
            ensure!(
                self.copy || c.capabilities()?.has_str("UIDPLUS"),
                "no uidplus"
            );
            ensure!(
                c.uid_search(format!("UID {set}"))?.len() == self.ids.len(),
                "stale selection"
            );
            Some(c)
        } else {
            ensure!(source.protocol == "pop" && self.generation == "pop");
            None
        };
        let mut writer = if target.protocol == "imap" {
            Some(protocol::imap(target)?)
        } else {
            ensure!(
                target.protocol == "pop"
                    && folders(target, &dst)?
                        .iter()
                        .any(|row| row["name"] == self.dest)
            );
            None
        };
        let encoded = encode(self.dest).replace('\\', "\\\\").replace('"', "\\\"");
        for id in &self.ids {
            let item = match reader.as_mut() {
                Some(c) => Item::fetch(c, id)?,
                None => Item::cached(&src, &source.owner, self.folder, id)?,
            };
            ensure!(item.raw.len() <= engine::LIMIT);
            match writer.as_mut() {
                Some(c) => {
                    if target.remote.is_none() && engine::enabled() {
                        ensure!(
                            engine::ownership::allowed(&engine::store()?, &target.email)?,
                            "destination disabled"
                        );
                    }
                    let mut cmd = c.append(&encoded, &item.raw);
                    cmd.flags(item.flags);
                    if let Some(date) = item.date {
                        cmd.internal_date(date);
                    }
                    cmd.finish()?;
                }
                None => item.cache(&dst, &target.owner, self.dest)?,
            }
        }
        if !self.copy {
            message(
                source,
                &src,
                self.folder,
                self.generation,
                &self.ids,
                "delete",
                "",
            )?;
        }
        Ok(())
    }
}

struct Item {
    raw: Vec<u8>,
    flags: Vec<Flag<'static>>,
    date: Option<chrono::DateTime<chrono::FixedOffset>>,
}

impl Item {
    fn fetch(c: &mut protocol::Imap, id: &str) -> Result<Self> {
        let response = c.uid_fetch(id, "(UID FLAGS INTERNALDATE BODY.PEEK[])")?;
        let uid = id.parse::<u32>()?;
        let data = response
            .iter()
            .find(|m| m.uid == Some(uid) && m.body().is_some())
            .context("stale selection")?;
        // Never forward provider-specific flag strings to a different server.
        let flags = [Flag::Seen, Flag::Flagged, Flag::Answered, Flag::Draft]
            .into_iter()
            .filter(|f| data.flags().contains(f))
            .collect();
        Ok(Self {
            raw: data.body().context("missing body")?.to_vec(),
            flags,
            date: data.internal_date(),
        })
    }
    fn cached(db: &Connection, owner: &str, folder: &str, id: &str) -> Result<Self> {
        let (raw,summary):(Vec<u8>,String)=db.query_row("SELECT raw,summary FROM messages WHERE account=? AND folder=? AND generation='pop' AND uid=?", params![owner,folder,id],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let summary: Value = serde_json::from_str(&summary)?;
        let mut flags = Vec::new();
        if summary["seen"] == true {
            flags.push(Flag::Seen);
        }
        if summary["flagged"] == true {
            flags.push(Flag::Flagged);
        }
        let date = summary["date"]
            .as_i64()
            .filter(|&ts| ts > 0)
            .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
            .map(|dt| dt.fixed_offset());
        Ok(Self { raw, flags, date })
    }
    fn cache(&self, db: &Connection, owner: &str, folder: &str) -> Result<()> {
        let id = Uuid::new_v4().to_string();
        let summary = mime::summary(
            &self.raw,
            &id,
            self.flags.contains(&Flag::Seen),
            self.flags.contains(&Flag::Flagged),
        );
        db.execute(
            "INSERT INTO messages VALUES(?,?,'pop',?,?,?)",
            params![owner, folder, id, summary.to_string(), self.raw],
        )?;
        Ok(())
    }
}

// Bind the reverse operation to this exact mailbox pair and this active
// session. No untrusted UID set ever authorises deleting a linked copy.
fn binding(source: &User, target: &User) -> Vec<u8> {
    json!(["transfer-undo", source.identity, source.owner, target.owner])
        .to_string()
        .into_bytes()
}

fn restore(db: &Connection, source: &User, target: &User, token: &str) -> Result<history::Receipt> {
    let bytes = URL_SAFE_NO_PAD.decode(token)?;
    let raw = config::open(&binding(source, target), &bytes)?;
    let (src, dst, copy, ids): (i64, i64, bool, Vec<String>) = serde_json::from_slice(&raw)?;
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    for (id, email) in [(src, &source.email), (dst, &target.email)] {
        ensure!(
            tx.prepare_cached("SELECT 1 FROM boxes WHERE id=? AND email=?")?
                .exists(params![id, email])?
        );
    }
    ensure!(copy || engine::ownership::allowed(&tx, &source.email)?);
    let mut receipt = history::Receipt {
        generation: src.to_string(),
        ..Default::default()
    };
    for uid in ids {
        if !copy {
            let (raw, flags, date): (Vec<u8>, String, i64) = tx.query_row(
                "SELECT raw,flags,received FROM letters WHERE box=? AND uid=?",
                params![dst, uid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let next = engine::insert(&tx, src, &raw, &flags, Some(date))?;
            brand::copy(&tx, dst, &uid, src, next)?;
            receipt.changed.push(uid.clone());
            receipt.assigned.push(next.to_string());
        }
        ensure!(
            tx.execute(
                "DELETE FROM letters WHERE box=? AND uid=?",
                params![dst, uid]
            )? == 1
        );
    }
    tx.commit()?;
    Ok(receipt)
}

pub(crate) fn transfer(source: &User, target: &User, d: &Value) -> Result<Response> {
    ensure!(source.owner != target.owner, "same mailbox");
    let hosted = engine::enabled()
        && source.remote.is_none()
        && target.remote.is_none()
        && source.protocol == "imap"
        && target.protocol == "imap";
    if let Some(token) = d["undo"].as_str() {
        ensure!(hosted);
        return Ok(match restore(&engine::store()?, source, target, token) {
            Ok(receipt) => Json(json!(receipt)).into_response(),
            Err(_) => error(
                409,
                "The transfer can no longer be undone. Check both mailboxes.",
            ),
        });
    }
    let Ok(selection) = Selection::parse(d) else {
        return Ok(error(
            400,
            "Select between 1 and 50 messages and a destination folder.",
        ));
    };
    if hosted {
        let Ok(receipt) = selection.hosted(&engine::store()?, &source.email, &target.email) else {
            return Ok(error(
                409,
                "No messages transferred. Check the folders and storage quota, then refresh.",
            ));
        };
        let data = serde_json::to_vec(&(
            selection.generation.parse::<i64>()?,
            receipt.generation.parse::<i64>()?,
            selection.copy,
            &receipt.assigned,
        ))?;
        let mut result = json!(receipt);
        if let Ok(blob) = config::seal(&binding(source, target), &data) {
            result["undo"] = json!(URL_SAFE_NO_PAD.encode(blob));
        }
        return Ok(Json(result).into_response());
    } else if let Err(e) = selection.between(source, target) {
        return Ok(match e.to_string().as_str() {
            "no uidplus" => error(
                409,
                "This server cannot safely remove individual messages. Use Copy instead.",
            ),
            _ => error(
                502,
                "Transfer interrupted. Check both folders for copies before retrying.",
            ),
        });
    }
    Ok(Json(json!({})).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hosted_move_is_atomic_and_respects_grants_and_uidvalidity() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("../engine/schema.sql"))?;
        db.execute_batch("INSERT INTO domains(name,dkim) VALUES('test',X'FF');
             INSERT INTO accounts(email,domain,hash) VALUES ('src@test','test','x'),('dst@test','test','x');
             INSERT INTO boxes(email,name) VALUES ('src@test','INBOX'),('dst@test','Archive');
             UPDATE accounts SET quota=1 WHERE email='dst@test';
             INSERT INTO letters(box,uid,flags,received,raw) VALUES(1,1,'\\Seen',101,X'FF'),(1,2,'\\Flagged',102,X'AA');")?;
        let folder = "École";
        let dest = "Résumé & Work";
        db.execute("UPDATE boxes SET name=? WHERE id=1", [encode(folder)])?;
        db.execute("UPDATE boxes SET name=? WHERE id=2", [encode(dest)])?;
        let d = json!({"folder":folder,"generation":"1","dest":dest,"copy":false,"ids":["1","2"]});
        let mut selection = Selection::parse(&d)?;
        let execute = |s: &Selection<'_>| s.hosted(&db, "src@test", "dst@test");
        let count = |id| {
            db.query_row("SELECT count(*) FROM letters WHERE box=?", [id], |r| {
                r.get::<_, i64>(0)
            })
        };
        assert!(execute(&selection).is_err());
        assert_eq!((count(1)?, count(2)?), (2, 0));
        db.execute("UPDATE accounts SET quota=0", [])?;
        engine::ownership::set_domains(&db, "dst@test", &[])?;
        assert!(execute(&selection).is_err());
        engine::ownership::set_domains(&db, "dst@test", &["test".into()])?;
        selection.generation = "99";
        assert!(execute(&selection).is_err());
        selection.generation = "1";
        selection.copy = true;
        execute(&selection)?;
        assert_eq!((count(1)?, count(2)?), (2, 2));
        selection.copy = false;
        execute(&selection)?;
        assert_eq!((count(1)?, count(2)?), (0, 4));
        assert!(db.prepare("SELECT 1 FROM letters WHERE box=2 AND uid=4 AND received=102 AND flags='\\Flagged' AND raw=X'AA'")?.exists([])?);
        let make_user = |mail: &str| User {
            email: mail.into(),
            owner: mail.into(),
            identity: Uuid::new_v4().to_string(),
            password: String::new(),
            remote: None,
            protocol: "imap".into(),
            expires: Instant::now(),
        };
        let source = make_user("src@test");
        let target = make_user("dst@test");
        let token = |copy, ids: [&str; 2]| -> Result<String> {
            let bytes = serde_json::to_vec(&(1, 2, copy, ids))?;
            Ok(URL_SAFE_NO_PAD.encode(config::seal(&binding(&source, &target), &bytes)?))
        };
        let undo = token(false, ["3", "4"])?;
        assert!(restore(&db, &make_user("src@test"), &target, &undo).is_err());
        let restored = restore(&db, &source, &target, &undo)?;
        assert_eq!(restored.changed, ["3", "4"]);
        assert!(restore(&db, &source, &target, &undo).is_err());
        assert_eq!((count(1)?, count(2)?), (2, 2));
        restore(&db, &source, &target, &token(true, ["1", "2"])?)?;
        assert_eq!((count(1)?, count(2)?), (2, 0));
        Ok(())
    }

    #[test]
    fn pop_copies_keep_flags_and_have_fresh_ids() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("../schema.sql"))?;
        let item = Item {
            raw: b"Subject: Hello\r\n\r\nBody".to_vec(),
            flags: vec![Flag::Seen, Flag::Flagged],
            date: None,
        };
        item.cache(&db, "owner", "INBOX")?;
        item.cache(&db, "owner", "INBOX")?;
        let ids = db
            .prepare("SELECT uid FROM messages")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_ne!(ids[0], ids[1]);
        let copy = Item::cached(&db, "owner", "INBOX", &ids[0])?;
        assert_eq!((copy.raw, copy.flags), (item.raw, item.flags));
        assert!(Item::cached(&db, "other", "INBOX", &ids[0]).is_err());
        Ok(())
    }
}
