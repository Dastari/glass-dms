//! The authenticated User supplies both the profile key and the mailbox owner.
//! Client-supplied mailbox names mean folder names within that mailbox only.
use super::*;
use sha2::{Digest, Sha256};

fn defaults() -> Value {
    json!({"displayName":"","replyTo":"","signature":""})
}

fn aad(owner: &str) -> Vec<u8> {
    format!("mailbox-profile/v1/{owner}").into_bytes()
}

pub fn preferences(db: &Connection, owner: &str) -> Result<Value> {
    let sealed: Option<Vec<u8>> = db
        .query_row(
            "SELECT sealed FROM mailbox_preferences WHERE account=?",
            [owner],
            |r| r.get(0),
        )
        .optional()?;
    match sealed {
        None => Ok(defaults()),
        Some(bytes) => Ok(serde_json::from_slice(&config::open(&aad(owner), &bytes)?)?),
    }
}

pub fn settings(user: &User) -> Result<Value> {
    if !engine::enabled() {
        return Ok(defaults());
    }
    preferences(&storage::account(&user.owner)?, &user.owner)
}

pub(super) fn save(db: &Connection, owner: &str, input: &Value) -> Result<Value> {
    let name = input["displayName"].as_str().context("profile")?;
    let reply = input["replyTo"].as_str().context("profile")?;
    let signature = input["signature"].as_str().context("profile")?;
    ensure!(
        name.chars().count() <= 128 && !name.chars().any(char::is_control),
        "profile"
    );
    ensure!(
        !reply.chars().any(char::is_control)
            && (reply.trim().is_empty()
                || (reply.len() <= 254 && reply.trim().parse::<lettre::Address>().is_ok())),
        "profile"
    );
    ensure!(
        signature.chars().count() <= 4096 && !signature.contains('\0'),
        "profile"
    );
    let mut value = json!({"displayName":name.trim(), "replyTo":reply.trim(), "signature":signature.replace("\r\n","\n").replace('\r',"\n")});
    let previous = preferences(db, owner)?;
    if let Some(card) = previous.get("myCard") {
        value["myCard"] = card.clone();
    }
    store_profile(db, owner, value)
}

fn save_card(db: &Connection, owner: &str, input: &Value) -> Result<Value> {
    let mut value = preferences(db, owner)?;
    let source = &input["card"];
    let name = field(source, "name").trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= 128 && !name.chars().any(char::is_control),
        "profile"
    );
    ensure!(
        organizer::valid_fields(&source["fields"]) && source["fields"].to_string().len() < 32768,
        "profile"
    );
    let mut card = json!({"fields":source["fields"]});
    for key in ["company", "notes"] {
        let text = field(source, key);
        ensure!(text.len() <= 8192, "profile");
        card[key] = json!(text);
    }
    if !field(source, "photo").is_empty() {
        let (photo, face) = face::photo(field(source, "photo")).context("invalid photo")?;
        card["photo"] = json!(photo);
        if source["sharePhoto"] == true {
            card["sharePhoto"] = json!(true);
            card["face"] = json!(face);
        }
    }
    value["displayName"] = json!(name);
    value["myCard"] = card;
    store_profile(db, owner, value)
}

fn store_profile(db: &Connection, owner: &str, value: Value) -> Result<Value> {
    if value == defaults() {
        db.execute("DELETE FROM mailbox_preferences WHERE account=?", [owner])?;
    } else {
        let sealed = config::seal(&aad(owner), &serde_json::to_vec(&value)?)?;
        db.execute(
            "INSERT INTO mailbox_preferences(account,sealed) VALUES (?,?)
          ON CONFLICT(account) DO UPDATE SET sealed=excluded.sealed",
            params![owner, sealed],
        )?;
    }
    Ok(value)
}

fn from_line(line: &[u8]) -> bool {
    line.iter()
        .position(|&b| b != b'>')
        .is_some_and(|i| line[i..].starts_with(b"From "))
}

fn parse_files(files: Vec<Upload>) -> Result<Vec<Vec<u8>>> {
    ensure!(!files.is_empty() && files.len() <= 100, "files");
    let mut messages = Vec::new();
    for file in files {
        let name = file.name.to_ascii_lowercase();
        if name.ends_with(".eml") {
            messages.push(file.bytes);
        } else {
            ensure!(
                name.ends_with(".mbox") && file.bytes.starts_with(b"From "),
                "files"
            );
            let mut raw = vec![];
            for line in file.bytes.split_inclusive(|b| *b == b'\n').skip(1) {
                if line.starts_with(b"From ") {
                    ensure!(!raw.is_empty(), "files");
                    messages.push(unframe(std::mem::take(&mut raw)));
                    ensure!(messages.len() < 1000, "files");
                } else if line.starts_with(b">") && from_line(line) {
                    raw.extend_from_slice(&line[1..]);
                } else {
                    raw.extend_from_slice(line);
                }
            }
            messages.push(unframe(raw));
        }
    }
    ensure!(messages.len() <= 1000, "files");
    let parser = mail_parser::MessageParser::default();
    for raw in &messages {
        ensure!(
            raw.len() <= engine::LIMIT
                && !raw.contains(&0)
                && parser.parse(raw).is_some_and(|m| !m.headers().is_empty()),
            "files"
        );
    }
    Ok(messages)
}

fn unframe(mut message: Vec<u8>) -> Vec<u8> {
    // mboxrd has one extra empty line after each message.
    if message.ends_with(b"\n\r\n") {
        message.truncate(message.len() - 2);
    } else if message.ends_with(b"\n\n") {
        message.pop();
    }
    message
}

fn import(db: &mut Connection, email: &str, folder: &str, files: Vec<Upload>) -> Result<Value> {
    let messages = parse_files(files)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let id = engine::boxid(&tx, email, folder).context("folder")?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS mailbox_imports(
        letter INTEGER PRIMARY KEY REFERENCES letters(id) ON DELETE CASCADE, digest BLOB NOT NULL
    ); CREATE INDEX IF NOT EXISTS imported_digest ON mailbox_imports(digest);",
    )?;
    let mut copied = 0;
    let mut occurrences = HashMap::new();
    for raw in &messages {
        let digest: [u8; 32] = Sha256::digest(raw).into();
        let count = occurrences.entry(digest).or_insert(0i64);
        *count += 1;
        // Preserve multiplicity within a batch and allow a retry after a lost
        // response without modifying the raw message or its DKIM signature.
        let existing: i64 = tx.query_row(
            "SELECT count(*) FROM mailbox_imports i JOIN letters l ON l.id=i.letter WHERE l.box=? AND i.digest=?",
            params![id, digest.as_slice()], |r|r.get(0))?;
        if existing >= *count {
            continue;
        }
        let received = mail_parser::MessageParser::default()
            .parse(raw)
            .and_then(|m| m.date().map(|date| date.to_timestamp()));
        engine::insert(&tx, id, raw, "", received)?;
        tx.execute(
            "INSERT INTO mailbox_imports(letter,digest) VALUES(?,?)",
            params![tx.last_insert_rowid(), digest.as_slice()],
        )?;
        copied += 1;
    }
    tx.commit()?;
    Ok(json!({"copied":copied,"skipped":messages.len()-copied}))
}

pub fn handle(user: &User, primary: &str, input: &Value, files: Vec<Upload>) -> Result<Response> {
    if !engine::enabled() {
        return Ok(error(403, "Hosted mailbox required."));
    }
    if user.remote.is_some() && !matches!(field(input, "action"), "save" | "my-card") {
        return Ok(error(403, "Hosted mailbox required."));
    }
    if user.remote.is_none() && engine::verify_account(&user.email, &user.password).is_err() {
        return Ok(error(401, "Reconnect this mailbox."));
    }
    if matches!(
        field(input, "action"),
        "routing" | "alias-add" | "alias-remove" | "forward"
    ) && files.is_empty()
    {
        return admin::mail_routes(primary, &user.email, input);
    }
    let result = match field(input, "action") {
        "brand-list" | "brand-get" | "brand-set" | "brand-remove" if user.protocol == "imap" => {
            brand::settings(&user.email, input, &files)
        }
        "folders" if files.is_empty() => {
            let db = engine::store()?;
            let names = db
                .prepare("SELECT name FROM boxes WHERE email=? ORDER BY name")?
                .query_map([&user.email], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Value::Array(names.into_iter().map(|name|json!({
                "label":crate::mailbox_name::decode(&name).unwrap_or_else(||name.clone()),
                "value":name
            })).collect()))
        }
        "save" | "my-card" if files.is_empty() => {
            let mut db = storage::account(&user.owner)?;
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let result = if field(input, "action") == "save" {
                save(&tx, &user.owner, input)
            } else {
                save_card(&tx, &user.owner, input)
            };
            if result.is_ok() {
                tx.commit()?;
            }
            result
        }
        "import" => import(
            &mut engine::store()?,
            &user.email,
            field(input, "folder"),
            files,
        ),
        _ => return Ok(error(400, "Invalid mailbox operation.")),
    };
    Ok(match result {
        Ok(value) => Json(value).into_response(),
        Err(e) => match e.to_string().as_str() {
            "invalid photo" => error(400, "Use a cropped 96 pixel PNG for your photo."),
            "invalid logo" => error(
                400,
                "Choose a square, static PNG, 16–128 pixels and up to 64 KiB.",
            ),
            "invalid domain" => error(400, "Enter a valid sender domain."),
            "files" => error(
                400,
                "Choose valid EML or mbox files with up to 1,000 messages in total.",
            ),
            "profile" => error(400, "Check the display name, reply address and signature."),
            "settings key" => error(503, "The server needs its mailbox encryption key."),
            "folder" => error(404, "Choose an existing folder."),
            "quota" => error(
                409,
                "This import exceeds the mailbox quota. No messages were imported.",
            ),
            _ => return Err(e),
        },
    })
}

fn mboxrd(raw: &[u8], received: i64) -> Vec<u8> {
    let date = chrono::DateTime::from_timestamp(received, 0).unwrap_or_default();
    let mut bytes = format!("From MAILER-DAEMON {}\n", date.format("%a %b %e %T %Y")).into_bytes();
    for line in raw.split_inclusive(|b| *b == b'\n') {
        if from_line(line) {
            bytes.push(b'>');
        }
        bytes.extend_from_slice(line);
    }
    if !raw.ends_with(b"\n") {
        bytes.push(b'\n');
    }
    bytes.push(b'\n');
    bytes
}

fn archive(db: Connection, email: &str, folder: &str) -> Result<Response> {
    // Hold a consistent SQLite snapshot until the response completes or is
    // cancelled. Polling the stream reads only one message per demand.
    db.execute_batch("BEGIN")?;
    let id = engine::boxid(&db, email, folder).context("folder")?;
    let stream = async_graphql::futures_util::stream::try_unfold(
        (db, 0i64),
        move |(db, uid)| async move {
            tokio::task::spawn_blocking(move || {
            let row = db.query_row("SELECT uid,received,raw FROM letters WHERE box=? AND uid>? ORDER BY uid LIMIT 1",
                params![id,uid],|r| Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,Vec<u8>>(2)?))).optional()?;
            Ok::<_,anyhow::Error>(row.map(|(uid,received,raw)|(mboxrd(&raw,received),(db,uid))))
        }).await?
        },
    );
    let filename = crate::mailbox_name::decode(folder)
        .unwrap_or_else(|| folder.to_string())
        .replace(['/', '\\'], "_")
        .as_bytes()
        .iter()
        .map(|b| format!("%{b:02X}"))
        .collect::<String>();
    Ok((
        [
            (header::CONTENT_TYPE, "application/mbox".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename*=UTF-8''{filename}.mbox"),
            ),
        ],
        axum::body::Body::from_stream(stream),
    )
        .into_response())
}

pub fn export(user: &User, args: &Map, active_identity: &str) -> Result<Response> {
    if !engine::enabled()
        || user.remote.is_some()
        || args.get("identity").map(String::as_str) != Some(active_identity)
    {
        return Ok(error(403, "Select the active mailbox."));
    }
    if engine::verify_account(&user.email, &user.password).is_err() {
        return Ok(error(401, "Reconnect this mailbox."));
    }
    match archive(
        engine::store()?,
        &user.email,
        args.get("folder").map_or("", String::as_str),
    ) {
        Err(err) if err.to_string() == "folder" => Ok(error(404, "Choose an existing folder.")),
        response => response,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "a@glass.test";
    const B: &str = "b@glass.test";
    const EMAIL:&[u8]=b"From: a@glass.test\r\nSubject: Invoice\r\n\r\nFrom message\r\n>From quoted\r\n>>From twice\r\n";
    fn mail_store() -> Result<Connection> {
        let db = open_db(":memory:")?;
        db.execute_batch(include_str!("engine/schema.sql"))?;
        db.execute_batch("INSERT INTO domains(name,dkim) VALUES ('glass.test',X'FF');
            INSERT INTO accounts(email,domain,hash) VALUES ('a@glass.test','glass.test','x'),('b@glass.test','glass.test','x');
            INSERT INTO boxes(email,name) VALUES ('a@glass.test','INBOX'),('b@glass.test','INBOX'),('b@glass.test','Private');")?;
        Ok(db)
    }
    fn eml() -> Upload {
        Upload {
            name: "invoice.eml".into(),
            bytes: EMAIL.to_vec(),
        }
    }
    #[test]
    fn my_card_only_shares_an_opted_in_face() -> Result<()> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let db = open_db(":memory:")?;
        db.execute_batch(include_str!("schema.sql"))?;
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 96, 96);
            encoder.set_color(png::ColorType::Rgb);
            encoder
                .write_header()?
                .write_image_data(&vec![120; 96 * 96 * 3])?;
        }
        let sender = User {
            owner: A.into(),
            email: A.into(),
            identity: String::new(),
            password: String::new(),
            protocol: "imap".into(),
            remote: None,
            expires: std::time::Instant::now(),
        };
        let mut input = json!({"card":{"name":"Alice","notes":"Private note","fields":[],"photo":STANDARD.encode(png)}});
        let wire = |draft| -> Result<String> {
            let (raw, _, _) = mime::compose(
                &sender,
                A,
                &db,
                &db,
                &json!({"To":B,"body":"Hello","sendAs":"alias@glass.test"}),
                vec![],
                draft,
            )?;
            Ok(String::from_utf8(raw)?)
        };
        save_card(&db, A, &input)?;
        assert!(!wire(false)?.contains("Face:"));
        input["card"]["sharePhoto"] = json!(true);
        let profile = save_card(&db, A, &input)?;
        assert!(preferences(&db, B)?["myCard"].is_null());
        let sent = wire(false)?;
        assert!(!sent.contains("Private note"));
        let parsed = mail_parser::MessageParser::default()
            .parse(sent.as_bytes())
            .unwrap();
        let value = parsed
            .header("Face")
            .unwrap()
            .as_text()
            .unwrap()
            .split_whitespace()
            .collect::<String>();
        assert_eq!(value, field(&profile["myCard"], "face"));
        assert!(!wire(true)?.contains("Face:"));
        input["card"]["photo"] = json!("");
        save_card(&db, A, &input)?;
        assert!(!wire(false)?.contains("Face:"));
        Ok(())
    }
    #[test]
    fn profiles_are_sealed_and_bound_to_the_mailbox() -> Result<()> {
        let db = open_db(":memory:")?;
        db.execute_batch(include_str!("schema.sql"))?;
        let value = json!({"displayName":"Alice","replyTo":"support@glass.test","signature":"Signature\nSecond line"});
        assert_eq!(preferences(&db, A)?, defaults());
        save(&db, A, &value)?;
        assert_eq!(preferences(&db, A)?, value);
        assert_eq!(preferences(&db, B)?, defaults());
        for bad in ["invalid mail", "a@glass.test\r\nBcc: x@evil.test"] {
            let mut invalid = value.clone();
            invalid["replyTo"] = json!(bad);
            assert!(save(&db, A, &invalid).is_err());
        }
        let mut injection = value.clone();
        injection["displayName"] = json!("Bob\r\nBcc: x@evil.test");
        assert!(save(&db, A, &injection).is_err());
        db.execute("INSERT INTO mailbox_preferences SELECT ?,sealed FROM mailbox_preferences WHERE account=?",params![B,A])?;
        assert!(preferences(&db, B).is_err());
        save(&db, A, &defaults())?;
        assert_eq!(preferences(&db, A)?, defaults());
        Ok(())
    }
    #[test]
    fn import_is_atomic_idempotent_and_scoped() -> Result<()> {
        let mut db = mail_store()?;
        assert!(
            parse_files(vec![Upload {
                name: "empty.mbox".into(),
                bytes: b"From empty\nFrom next\nSubject: body\n\nmessage\n".to_vec()
            }])
            .is_err()
        );
        assert!(import(&mut db, A, "Private", vec![eml()]).is_err());
        assert!(
            import(
                &mut db,
                A,
                "INBOX",
                vec![
                    eml(),
                    Upload {
                        name: "bad.eml".into(),
                        bytes: vec![]
                    }
                ]
            )
            .is_err()
        );
        db.execute(
            "UPDATE accounts SET quota=? WHERE email=?",
            params![EMAIL.len() as i64, A],
        )?;
        assert!(import(&mut db, A, "INBOX", vec![eml(), eml()]).is_err());
        assert_eq!(
            db.query_row("SELECT count(*) FROM letters", [], |r| r.get::<_, i64>(0))?,
            0
        );
        db.execute("UPDATE accounts SET quota=0", [])?;
        assert_eq!(
            import(&mut db, A, "INBOX", vec![eml(), eml()])?,
            json!({"copied":2,"skipped":0})
        );
        assert_eq!(
            import(&mut db, A, "INBOX", vec![eml(), eml()])?,
            json!({"copied":0,"skipped":2})
        );
        assert_eq!(import(&mut db, B, "INBOX", vec![eml()])?["copied"], 1);
        Ok(())
    }
    #[tokio::test]
    async fn exported_mbox_round_trips_only_active_folder() -> Result<()> {
        let mut db = mail_store()?;
        import(&mut db, A, "INBOX", vec![eml(), eml()])?;
        import(
            &mut db,
            B,
            "INBOX",
            vec![Upload {
                name: "secret.eml".into(),
                bytes: b"Subject: secret\r\n\r\ndata\r\n".to_vec(),
            }],
        )?;
        let response = archive(db, A, "INBOX")?;
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/mbox");
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await?
            .to_vec();
        let messages = parse_files(vec![Upload {
            name: "roundtrip.mbox".into(),
            bytes,
        }])?;
        assert_eq!(messages, vec![EMAIL.to_vec(), EMAIL.to_vec()]);
        Ok(())
    }
}
