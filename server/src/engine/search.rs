//! The index only prunes candidates. Pending or oversize messages always go
//! through the MIME-aware IMAP matcher, even during the initial backfill.
use super::*;
use imap_codec::imap_types::search::SearchKey as K;

pub(super) fn initialize(db: &Connection) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    if !tx.table_exists(None, "letter_search")? {
        tx.execute_batch("
        CREATE VIRTUAL TABLE letter_search USING fts5(terms,content='',contentless_delete=1,detail=none,tokenize='trigram case_sensitive 1');
        CREATE TABLE search_pending(id INTEGER PRIMARY KEY);
        INSERT INTO search_pending SELECT id FROM letters;
        CREATE TRIGGER search_new AFTER INSERT ON letters BEGIN
          INSERT INTO search_pending VALUES(new.id);
        END;
        CREATE TRIGGER search_remove AFTER DELETE ON letters BEGIN
          DELETE FROM search_pending WHERE id=old.id;
          DELETE FROM letter_search WHERE rowid=old.id;
        END;
        CREATE TRIGGER search_change AFTER UPDATE OF raw ON letters BEGIN
          DELETE FROM letter_search WHERE rowid=old.id;
          INSERT OR IGNORE INTO search_pending VALUES(new.id);
        END;")?;
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn index_one(db: &Connection) -> Result<bool> {
    let Some((id,raw))=db.query_row("SELECT l.id,l.raw FROM search_pending p JOIN letters l ON l.id=p.id WHERE length(l.raw)<=262144 ORDER BY p.id LIMIT 1",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Vec<u8>>(1)?))).optional()? else{return Ok(false)};
    let mut text = String::from_utf8_lossy(&raw).to_lowercase();
    if let Some(msg) = mail_parser::MessageParser::default().parse(&raw) {
        for bytes in msg
            .text_bodies()
            .chain(msg.html_bodies())
            .map(|b| b.contents())
            .chain(msg.subject().map(str::as_bytes))
        {
            text.push('\n');
            text.push_str(&String::from_utf8_lossy(bytes).to_lowercase());
        }
    }
    // NUL terminates FTS tokenization. Replace it only in the candidate index.
    let text = text.replace('\0', " ");
    let tx = db.unchecked_transaction()?;
    if tx.execute("DELETE FROM search_pending WHERE id=? AND EXISTS(SELECT 1 FROM letters WHERE id=? AND raw=?)",params![id,id,raw])?==1 {
        tx.execute("INSERT INTO letter_search(rowid,terms) VALUES(?,?)",params![id,text])?;
    }
    tx.commit()?;
    Ok(true)
}

pub(super) fn start() {
    thread::spawn(|| {
        loop {
            let result = (|| -> Result<()> {
                let db = store()?;
                while index_one(&db)? {
                    thread::sleep(Duration::from_millis(10));
                }
                Ok(())
            })();
            if result.is_err() {
                eprintln!("Mail search backfill deferred, pending messages remain searchable");
            }
            thread::sleep(Duration::from_secs(4));
        }
    });
}

pub(super) fn candidates(db: &Connection, id: i64, keys: &[K]) -> Result<Option<HashSet<u32>>> {
    let term = keys.iter().find_map(|k| match k {
        K::Text(v) | K::Body(v) | K::Subject(v) => {
            Some(String::from_utf8_lossy(v.as_ref()).to_lowercase())
        }
        _ => None,
    });
    let Some(term) = term else { return Ok(None) };
    if term.contains('\0') || !db.table_exists(None, "letter_search")? {
        return Ok(None);
    }
    // detail=none stores no offsets. Intersect a few required trigrams and
    // check order, field, flags and full substring in fetch::search.
    let chars: Vec<_> = term.chars().take(24).collect();
    let parts: Vec<_> = chars
        .chunks_exact(3)
        .map(|c| format!("\"{}\"", c.iter().collect::<String>().replace('"', "\"\"")))
        .collect();
    if parts.is_empty() {
        return Ok(None);
    }
    let mut q=db.prepare("SELECT uid FROM letters WHERE box=?1 AND id IN (SELECT rowid FROM letter_search WHERE letter_search MATCH ?2 UNION ALL SELECT id FROM search_pending)")?;
    let hits = q
        .query_map(params![id, parts.join(" AND ")], |r| r.get(0))?
        .collect::<rusqlite::Result<HashSet<u32>>>()?;
    Ok(Some(hits))
}

#[test]
fn encrypted_index_preserves_substrings_pending_and_deletion() -> Result<()> {
    let file = env::temp_dir().join(format!("{}.sqlite", Uuid::new_v4()));
    let path = file.to_str().unwrap();
    storage::migrate(path)?;
    let db = storage::open(path)?;
    db.execute_batch(include_str!("schema.sql"))?;
    db.execute_batch(
        "INSERT INTO domains(name,dkim) VALUES('test',X'00');
    INSERT INTO accounts(email,domain,hash) VALUES('me@test','test','x');
    INSERT INTO boxes(email,name) VALUES('me@test','INBOX');
    INSERT INTO letters(box,uid,flags,raw) VALUES(1,1,'',X'414141');",
    )?;
    initialize(&db)?;
    let marker = "persimmon-index-marker";
    db.execute(
        "INSERT INTO letters(box,uid,flags,raw) VALUES(1,2,'',?)",
        [format!(
            "Subject: {marker}\r\nContent-Transfer-Encoding: base64\r\n\r\nSGVsbG8gd29ybGQ=\r\n"
        )
        .as_bytes()],
    )?;
    let hits = |s: &str| candidates(&db, 1, &[K::Text(s.to_owned().try_into().unwrap())]);
    ensure!(hits("simmon")?.unwrap().len() == 2);
    while index_one(&db)? {}
    for s in ["SimMon", "ELLO wor", "-index-"] {
        ensure!(hits(s)? == Some(HashSet::from([2])));
    }
    ensure!(hits("si")?.is_none());
    for suffix in ["", "-wal"] {
        ensure!(
            !std::fs::read(format!("{path}{suffix}"))?
                .windows(marker.len())
                .any(|w| w == marker.as_bytes())
        );
    }
    db.execute("DELETE FROM letters WHERE uid=2", [])?;
    ensure!(hits("simmon")?.unwrap().is_empty());
    ensure!(
        db.query_row("SELECT count(*) FROM letter_search", [], |r| r
            .get::<_, i64>(0))?
            == 1
    );
    drop(db);
    std::fs::remove_file(file)?;
    Ok(())
}
