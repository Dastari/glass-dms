use super::*;

// A POP3 transaction sees the inbox as it was at login. IMAP MOVE / EXPUNGE
// and webmail deletions can proceed without pinning the SQLite WAL for the
// life of a network connection. Preserve only messages actually removed.
pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS pop_sizes(
            letter INTEGER PRIMARY KEY REFERENCES letters(id) ON DELETE CASCADE,
            octets INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS pop_sessions(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            box INTEGER NOT NULL UNIQUE REFERENCES boxes(id) ON DELETE CASCADE,
            last_id INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS pop_retained(
            id INTEGER PRIMARY KEY,
            box INTEGER NOT NULL REFERENCES pop_sessions(box) ON DELETE CASCADE,
            uid INTEGER NOT NULL, raw BLOB NOT NULL);
         CREATE INDEX IF NOT EXISTS pop_retained_box ON pop_retained(box);
         CREATE TRIGGER IF NOT EXISTS pop_preserve BEFORE DELETE ON letters
         WHEN EXISTS (SELECT 1 FROM pop_sessions WHERE box=old.box AND last_id>=old.id)
         BEGIN
            INSERT INTO pop_retained VALUES(old.id,old.box,old.uid,old.raw);
         END;
         DELETE FROM pop_sessions;",
    )?;
    Ok(())
}

struct Lock<'a> {
    db: &'a Connection,
    session: i64,
}
impl<'a> Lock<'a> {
    fn acquire(db: &'a Connection, id: i64) -> Result<Option<Self>> {
        let session = db.query_row(
            "INSERT INTO pop_sessions(box,last_id) VALUES (?, (SELECT coalesce(max(id),0) FROM letters))
             ON CONFLICT(box) DO NOTHING RETURNING id",
            [id],
            |r| r.get(0),
        ).optional()?;
        Ok(session.map(|session| Self { db, session }))
    }
}
impl Drop for Lock<'_> {
    fn drop(&mut self) {
        // Also release the snapshot on a disconnect or failed UPDATE. The
        // session id prevents removal of a successor's lock after QUIT.
        let _ = self
            .db
            .execute("DELETE FROM pop_sessions WHERE id=?", [self.session]);
    }
}

// This handler is entered only over implicit TLS or after STLS.
const CAPABILITIES: &str =
    "+OK Capabilities\r\nUSER\r\nRESP-CODES\r\nSASL PLAIN\r\nTOP\r\nUIDL\r\n.";

fn auth_plain(io: &mut Wire, arg: &str, ip: IpAddr) -> Result<Option<String>> {
    let (mechanism, initial) = match arg.split_once(' ') {
        Some((m, data)) => (m, Some(data.as_bytes())),
        None => (arg, None),
    };
    if !mechanism.eq_ignore_ascii_case("PLAIN") {
        say(io, "-ERR Unsupported mechanism")?;
        return Ok(None);
    }
    let response;
    let encoded = if let Some(data) = initial {
        data
    } else {
        say(io, "+ ")?;
        response = line(io, 4096)?;
        &response[..response.len() - 2]
    };
    if encoded == b"*" {
        say(io, "-ERR Authentication canceled")?;
        return Ok(None);
    }
    if let Ok(data) = STANDARD.decode(encoded)
        && let Ok(email) = plain(&data, ip, "POP3")
    {
        return Ok(Some(email));
    }
    say(io, "-ERR Authentication failed")?;
    Ok(None)
}

pub fn run(io: &mut Wire, ip: IpAddr, greeting: bool) -> Result<()> {
    if greeting {
        say(io, "+OK Glass Mail ready")?;
    }
    let mut username = None;
    let email = loop {
        let raw = line(io, 4096)?;
        let user = username.take();
        let Ok(s) = std::str::from_utf8(&raw[..raw.len() - 2]) else {
            say(io, "-ERR Invalid command")?;
            continue;
        };
        // Preserve spaces in passwords. PASS is valid only immediately after USER.
        let (cmd, arg) = s
            .split_once(' ')
            .map_or((s, None), |(cmd, arg)| (cmd, Some(arg)));
        match (cmd.to_ascii_uppercase().as_str(), arg, user) {
            ("QUIT", None, _) => return say(io, "+OK Goodbye"),
            ("CAPA", None, _) => say(io, CAPABILITIES)?,
            ("AUTH", Some(args), _) => {
                if let Some(email) = auth_plain(io, args, ip)? {
                    break email;
                }
            }
            ("USER", Some(name), _)
                if !name.is_empty() && !name.contains([' ', '\t', '\r', '\0']) =>
            {
                username = Some(name.to_owned());
                say(io, "+OK Send password")?
            }
            ("PASS", Some(pass), Some(name))
                if !pass.is_empty() && !pass.contains(['\r', '\0']) =>
            {
                match authenticate(&name, pass, ip, "POP3") {
                    Ok(name) => break name,
                    Err(_) => say(io, "-ERR Authentication failed")?,
                }
            }
            _ => say(io, "-ERR Expected USER and PASS or AUTH")?,
        }
    };
    let Ok(db) = store() else {
        return say(io, "-ERR [SYS/TEMP] Maildrop unavailable");
    };
    let Ok(id) = boxid(&db, &email, "INBOX") else {
        return say(io, "-ERR [SYS/TEMP] Maildrop unavailable");
    };
    transaction(io, &db, id)
}

// Count and transmit exactly the same logical lines. The dot added for
// transparency and the final terminator do not contribute to LIST or STAT.
fn rows(raw: &[u8]) -> impl Iterator<Item = &[u8]> {
    raw.split_inclusive(|b| *b == b'\n').map(|row| {
        row.strip_suffix(b"\r\n")
            .or_else(|| row.strip_suffix(b"\n"))
            .unwrap_or(row)
    })
}

fn maildrop(db: &Connection, id: i64) -> Result<Vec<(i64, i64)>> {
    // Message bodies are immutable. Cache the wire size by letter id so a
    // polling client doesn't read every message body on each connection.
    let mut missing = vec![];
    let mut entries = db
        .prepare(
            "SELECT l.id, p.octets, CASE WHEN p.octets IS NULL THEN l.raw END, l.uid
             FROM letters l LEFT JOIN pop_sizes p ON p.letter=l.id
             WHERE l.box=?1 AND l.id<=coalesce((SELECT last_id FROM pop_sessions WHERE box=?1),l.id)
             UNION ALL SELECT id,NULL,raw,uid FROM pop_retained WHERE box=?1",
        )?
        .query_map([id], |r| {
            let key = r.get::<_, i64>(0)?;
            let size = match r.get::<_, Option<i64>>(1)? {
                Some(size) => size,
                None => {
                    let size = rows(r.get_ref(2)?.as_blob()?)
                        .map(|row| row.len() as i64 + 2)
                        .sum();
                    missing.push((key, size));
                    size
                }
            };
            Ok((r.get::<_, i64>(3)?, key, size))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !missing.is_empty() {
        let tx = db.unchecked_transaction()?;
        for (key, size) in missing {
            tx.prepare_cached(
                "INSERT OR IGNORE INTO pop_sizes SELECT id, ? FROM letters WHERE id=?",
            )?
            .execute(params![size, key])?;
        }
        tx.commit()?;
    }
    entries.sort_unstable_by_key(|entry| entry.0);
    Ok(entries
        .into_iter()
        .map(|(_, key, size)| (key, size))
        .collect())
}

fn number(s: &str) -> Option<usize> {
    if s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

fn transaction(io: &mut Wire, db: &Connection, id: i64) -> Result<()> {
    let lock = match Lock::acquire(db, id) {
        Ok(Some(lock)) => lock,
        Ok(None) => return say(io, "-ERR [IN-USE] Maildrop locked"),
        Err(_) => return say(io, "-ERR [SYS/TEMP] Maildrop unavailable"),
    };
    let Ok(entries) = maildrop(db, id) else {
        return say(io, "-ERR [SYS/TEMP] Maildrop unavailable");
    };
    let mut deleted = HashSet::<usize>::new();
    say(io, "+OK Maildrop ready")?;
    loop {
        let raw = line(io, 512)?;
        check_login(db)?;
        let command = std::str::from_utf8(&raw[..raw.len() - 2]).unwrap_or("");
        let mut tokens = command.split(' ');
        let verb = tokens.next().unwrap_or("").to_ascii_uppercase();
        let cmd = verb.as_str();
        let arg = tokens.next();
        let count = tokens.next();
        if tokens.next().is_some() || (cmd != "TOP" && count.is_some()) {
            say(io, "-ERR Unexpected arguments")?;
            continue;
        }
        let selected = arg
            .and_then(number)
            .and_then(|n| n.checked_sub(1))
            .filter(|i| *i < entries.len() && !deleted.contains(i));
        let active = entries
            .iter()
            .enumerate()
            .filter(|(i, _)| !deleted.contains(i));
        match (cmd, arg, selected) {
            ("QUIT", None, _) => {
                let update = || -> Result<()> {
                    let tx = db.unchecked_transaction()?;
                    check_login(&tx)?;
                    tx.execute("DELETE FROM pop_sessions WHERE id=?", [lock.session])?;
                    for i in deleted {
                        tx.execute(
                            "DELETE FROM letters WHERE box=? AND id=?",
                            params![id, entries[i].0],
                        )?;
                    }
                    tx.commit()?;
                    Ok(())
                };
                return say(
                    io,
                    if update().is_ok() {
                        "+OK Goodbye"
                    } else {
                        "-ERR [SYS/TEMP] Maildrop update failed"
                    },
                );
            }
            ("NOOP", None, _) => say(io, "+OK")?,
            ("CAPA", None, _) => say(io, CAPABILITIES)?,
            ("RSET", None, _) => {
                deleted.clear();
                say(io, "+OK Reset")?
            }
            ("STAT", None, _) => say(
                io,
                format!(
                    "+OK {} {}",
                    entries.len() - deleted.len(),
                    active.map(|(_, (_, size))| size).sum::<i64>()
                ),
            )?,
            ("LIST" | "UIDL", _, _) if arg.is_none() || selected.is_some() => {
                let listing = |i: usize| {
                    let (key, size) = entries[i];
                    let value = if cmd == "UIDL" {
                        format!("G{key}")
                    } else {
                        size.to_string()
                    };
                    format!("{} {value}", i + 1)
                };
                if let Some(i) = selected {
                    say(io, format!("+OK {}", listing(i)))?;
                } else {
                    say(io, "+OK Listing follows")?;
                    for (i, _) in active {
                        say(io, listing(i))?;
                    }
                    say(io, ".")?
                }
            }
            ("DELE", _, Some(i)) => {
                deleted.insert(i);
                say(io, "+OK Marked")?
            }
            ("RETR" | "TOP", _, Some(i)) => {
                let mut remaining = if cmd == "TOP" {
                    let Some(n) = count.and_then(number) else {
                        say(io, "-ERR Invalid line count")?;
                        continue;
                    };
                    n
                } else {
                    usize::MAX
                };
                let key = entries[i].0;
                let Some(data) = db
                    .query_row(
                        "SELECT raw FROM letters WHERE box=?1 AND id=?2
                         UNION ALL SELECT raw FROM pop_retained WHERE box=?1 AND id=?2",
                        params![id, key],
                        |r| r.get::<_, Vec<u8>>(0),
                    )
                    .optional()?
                else {
                    say(io, "-ERR Mail removed")?;
                    continue;
                };
                say(io, "+OK Message follows")?;
                let mut body = false;
                let mut out = std::io::BufWriter::new(io.get_mut());
                for row in rows(&data) {
                    if body {
                        if remaining == 0 {
                            break;
                        }
                        remaining -= 1;
                    } else if row.is_empty() {
                        body = true;
                    }
                    if row.starts_with(b".") {
                        out.write_all(b".")?
                    }
                    out.write_all(row)?;
                    out.write_all(b"\r\n")?;
                }
                out.write_all(b".\r\n")?;
                out.flush()?;
            }
            _ => say(io, "-ERR Invalid command or message number")?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, io::Cursor, rc::Rc};

    struct Transcript(
        Cursor<Vec<u8>>,
        Rc<RefCell<Vec<u8>>>,
        Option<Box<dyn FnOnce()>>,
    );
    impl Read for Transcript {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if let Some(before_read) = self.2.take() {
                before_read();
            }
            self.0.read(buf)
        }
    }
    impl Write for Transcript {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.1.borrow_mut().write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    fn exchange(commands: &str, f: impl FnOnce(&mut Wire) -> Result<()>) -> (Result<()>, String) {
        exchange_after(commands, None, f)
    }
    fn exchange_after(
        commands: &str,
        before_read: Option<Box<dyn FnOnce()>>,
        f: impl FnOnce(&mut Wire) -> Result<()>,
    ) -> (Result<()>, String) {
        let out = Rc::new(RefCell::new(Vec::new()));
        let stream = Transcript(
            Cursor::new(commands.replace('\n', "\r\n").into_bytes()),
            out.clone(),
            before_read,
        );
        let result = f(&mut BufReader::new(Box::new(stream)));
        (result, String::from_utf8(out.take()).unwrap())
    }
    fn mailbox() -> Connection {
        seeded(Connection::open_in_memory().unwrap())
    }
    fn seeded(db: Connection) -> Connection {
        db.execute_batch("PRAGMA foreign_keys=ON; CREATE TABLE boxes(id INTEGER PRIMARY KEY); INSERT INTO boxes VALUES(1),(2); CREATE TABLE letters(id INTEGER PRIMARY KEY, box INTEGER, uid INTEGER, raw BLOB);").unwrap();
        initialize(&db).unwrap();
        db.execute(
            "INSERT INTO letters VALUES(1,1,1,?),(2,1,2,?)",
            params![b"A: b\n\n.\r\nend", b"x\r\n"],
        )
        .unwrap();
        db
    }
    #[test]
    fn framing_and_octets() {
        let db = mailbox();
        let (result, output) = exchange("stat\nLIST 1\nTOP 1 0\nTOP 1 1\nRETR 1\nQUIT\n", |io| {
            transaction(io, &db, 1)
        });
        result.unwrap();
        assert_eq!(
            output,
            concat!(
                "+OK Maildrop ready\r\n+OK 2 19\r\n+OK 1 16\r\n",
                "+OK Message follows\r\nA: b\r\n\r\n.\r\n",
                "+OK Message follows\r\nA: b\r\n\r\n..\r\n.\r\n",
                "+OK Message follows\r\nA: b\r\n\r\n..\r\nend\r\n.\r\n+OK Goodbye\r\n"
            )
        );
    }
    #[test]
    fn delete_only_on_valid_quit() {
        let db = mailbox();
        let (result, output) = exchange(
            "DELE 1 extra\nDELE +2\nTOP 1\nTOP 1 -1\nDELE 1\nRSET extra\nQUIT extra\nSTAT\nUIDL\n",
            |io| transaction(io, &db, 1),
        );
        assert!(result.is_err());
        assert_eq!(output.matches("-ERR").count(), 6);
        assert!(output.ends_with("+OK 1 3\r\n+OK Listing follows\r\n2 G2\r\n.\r\n"));
        assert_eq!(maildrop(&db, 1).unwrap(), [(1, 16), (2, 3)]);
        exchange("DELE 2\nRSET\nDELE 1\nQUIT\n", |io| transaction(io, &db, 1))
            .0
            .unwrap();
        assert_eq!(maildrop(&db, 1).unwrap(), [(2, 3)]);
        assert_eq!(
            db.query_row("SELECT count(*) FROM pop_sizes", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    #[test]
    fn failed_update_is_atomic() {
        let db = mailbox();
        db.execute_batch("CREATE TRIGGER reject_update BEFORE DELETE ON letters WHEN (SELECT count(*) FROM letters)=1 BEGIN SELECT RAISE(ABORT,'failed'); END;").unwrap();
        let (result, output) = exchange("DELE 1\nDELE 2\nQUIT\n", |io| transaction(io, &db, 1));
        result.unwrap();
        assert!(output.ends_with("-ERR [SYS/TEMP] Maildrop update failed\r\n"));
        assert_eq!(maildrop(&db, 1).unwrap().len(), 2);
    }
    #[test]
    fn auth_state_and_cancellation() {
        let (result, output) = exchange(
            "USER someone\nCAPA\nPASS ignored\nAUTH PLAIN\n*\nAUTH PLAIN !!!\nQUIT\n",
            |io| run(io, "127.0.0.1".parse().unwrap(), true),
        );
        result.unwrap();
        assert!(output.contains("SASL PLAIN\r\n"));
        assert!(output.contains("+ \r\n-ERR Authentication canceled\r\n"));
        assert_eq!(output.matches("-ERR").count(), 3);
    }
    #[test]
    fn pop_snapshot_survives_imap_move_expunge_and_new_arrivals() {
        let path = format!("file:{}?mode=memory&cache=shared", Uuid::new_v4());
        let db = seeded(Connection::open(&path).unwrap());
        let imap = Connection::open(&path).unwrap();
        let during_session = move || {
            let (_, locked) = exchange("", |io| transaction(io, &imap, 1));
            assert!(locked.starts_with("-ERR [IN-USE]"));
            imap.execute_batch(
                "PRAGMA foreign_keys=ON;
                BEGIN;
                INSERT INTO letters SELECT 3,2,1,raw FROM letters WHERE id=1;
                DELETE FROM letters WHERE id IN (1,2);
                INSERT INTO letters VALUES(4,1,3,x'79');
                COMMIT;",
            )
            .unwrap();
            assert_eq!(maildrop(&imap, 1).unwrap(), [(1, 16), (2, 3)]);
        };
        let (result, output) = exchange_after(
            "UIDL\nRETR 1\nRETR 2\nDELE 1\nQUIT\n",
            Some(Box::new(during_session)),
            |io| transaction(io, &db, 1),
        );
        result.unwrap();
        assert!(output.contains("1 G1\r\n2 G2\r\n.\r\n"));
        assert!(output.contains("A: b\r\n\r\n..\r\nend\r\n.\r\n"));
        assert!(output.contains("x\r\n.\r\n"));
        assert!(output.ends_with("+OK Goodbye\r\n"));
        assert_eq!(maildrop(&db, 1).unwrap(), [(4, 3)]);
        assert_eq!(maildrop(&db, 2).unwrap(), [(3, 16)]);
    }
    #[test]
    fn restart_drops_abandoned_snapshots() {
        let db = mailbox();
        let old = Lock::acquire(&db, 1).unwrap().unwrap();
        db.execute("DELETE FROM letters WHERE id=1", []).unwrap();
        assert_eq!(maildrop(&db, 1).unwrap().len(), 2);
        initialize(&db).unwrap();
        assert_eq!(maildrop(&db, 1).unwrap(), [(2, 3)]);
        let _new = Lock::acquire(&db, 1).unwrap().unwrap();
        drop(old);
        assert!(Lock::acquire(&db, 1).unwrap().is_none());
    }
    #[test]
    fn capabilities_and_authentication_are_state_dependent() {
        let (result, output) = exchange("CAPA\nUSER example\nSTLS extra\nSTLS\n", |io| {
            assert!(upgrade::negotiate(io, false)?);
            Ok(())
        });
        result.unwrap();
        assert!(output.contains("STLS\r\n"));
        assert!(!output.contains("SASL") && !output.contains("USER"));
        assert_eq!(output.matches("-ERR").count(), 2);
        assert!(output.ends_with("+OK Begin TLS\r\n"));
        let db = mailbox();
        let (result, output) = exchange("CAPA\nSTLS\nUSER example\nAUTH PLAIN\nQUIT\n", |io| {
            transaction(io, &db, 1)
        });
        result.unwrap();
        assert!(output.contains(CAPABILITIES));
        assert!(!output.contains("STLS"));
        assert_eq!(output.matches("-ERR").count(), 3);
    }
    #[test]
    fn cleartext_pipelines_cannot_cross_tls_boundary() {
        for (imap, commands) in [(true, "A STARTTLS\nB NOOP\n"), (false, "STLS\nQUIT\n")] {
            let (result, output) = exchange(commands, |io| {
                assert!(!upgrade::negotiate(io, imap)?);
                Ok(())
            });
            result.unwrap();
            assert!(output.contains("Cannot pipeline"));
            assert!(!output.contains("Begin TLS"));
        }
    }
}
