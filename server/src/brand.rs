//! Local sender logos. Trust only authenticated delivery metadata stored outside
//! the message. Never request assets or use a URL from mail or DNS.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

pub(crate) fn raster(raw: &[u8]) -> Result<Vec<u8>> {
    ensure!(raw.len() <= 65536);
    let mut decoder = png::Decoder::new(std::io::Cursor::new(raw));
    decoder.set_limits(png::Limits { bytes: 1024 * 1024 });
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let meta = reader.info();
    ensure!(
        meta.width == meta.height
            && (16..=128).contains(&meta.width)
            && meta.animation_control.is_none()
    );
    let mut buf = vec![0; reader.output_buffer_size().context("invalid logo")?];
    let info = reader.next_frame(&mut buf)?;
    let mut bytes = vec![];
    {
        let mut encoder = png::Encoder::new(&mut bytes, info.width, info.height);
        encoder.set_color(info.color_type);
        encoder.set_depth(info.bit_depth);
        encoder
            .write_header()?
            .write_image_data(&buf[..info.buffer_size()])?;
    }
    ensure!(bytes.len() <= 65536);
    Ok(bytes)
}

// Copy previous server-wide approvals once, inside the startup transaction.
pub fn migrate(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    if tx.table_exists(None, "sender_logos")? {
        tx.execute_batch(
            "INSERT OR IGNORE INTO mailbox_sender_logos(email,domain,png)
            SELECT a.email,s.domain,s.png FROM accounts a CROSS JOIN sender_logos s;
            DROP TABLE sender_logos;",
        )?;
    }
    Ok(())
}

pub fn settings(email: &str, input: &Value, uploads: &[Upload]) -> Result<Value> {
    let db = engine::store()?;
    let action = field(input, "action");
    if action == "brand-list" {
        return list(&db, email);
    }
    let domain = field(input, "domain").trim().to_ascii_lowercase();
    ensure!(admin::valid_domain(&domain), "invalid domain");
    match action {
        "brand-get" => return get(&db, email, &domain),
        "brand-set" => pin(&db, email, &domain, uploads)?,
        "brand-remove" => {
            db.execute(
                "DELETE FROM mailbox_sender_logos WHERE email=? AND domain=?",
                params![email, domain],
            )?;
        }
        _ => bail!("invalid logo"),
    }
    Ok(json!({"ok":true}))
}

fn pin(db: &Connection, email: &str, domain: &str, uploads: &[Upload]) -> Result<()> {
    let [upload] = uploads else {
        bail!("invalid logo")
    };
    let png = raster(&upload.bytes).map_err(|_| anyhow::anyhow!("invalid logo"))?;
    db.execute(
        "INSERT OR REPLACE INTO mailbox_sender_logos(email,domain,png) VALUES(?,?,?)",
        params![email, domain, png],
    )?;
    Ok(())
}

fn get(db: &Connection, email: &str, domain: &str) -> Result<Value> {
    let png = db
        .query_row(
            "SELECT png FROM mailbox_sender_logos WHERE email=? AND domain=?",
            params![email, domain],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .optional()?;
    Ok(json!(png.map(|bytes| STANDARD.encode(bytes))))
}

fn list(db: &Connection, email: &str) -> Result<Value> {
    let mut stmt =
        db.prepare("SELECT domain FROM mailbox_sender_logos WHERE email=? ORDER BY domain")?;
    Ok(json!(
        stmt.query_map([email], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    ))
}

pub fn record(db: &Connection, folder: i64, uid: i64, domain: &str) -> Result<()> {
    db.execute("INSERT INTO authenticated_senders(letter,domain) SELECT id,? FROM letters WHERE box=? AND uid=?",params![domain,folder,uid])?;
    Ok(())
}

pub fn copy(
    db: &Connection,
    src: i64,
    uid: &dyn rusqlite::ToSql,
    dest: i64,
    next: i64,
) -> Result<()> {
    db.execute(
        "INSERT INTO authenticated_senders(letter,domain)
     SELECT dst.id,a.domain FROM letters src JOIN authenticated_senders a ON a.letter=src.id
     JOIN letters dst ON dst.box=? AND dst.uid=? WHERE src.box=? AND src.uid=?",
        params![dest, next, src, uid],
    )?;
    Ok(())
}

pub fn decorate(u: &User, folder: Option<(&str, &str)>, items: &mut [Value]) -> Result<()> {
    if !engine::enabled() || u.remote.is_some() || u.protocol != "imap" || items.is_empty() {
        return Ok(());
    }
    let db = engine::store()?;
    populate(&db, &u.email, folder, items)
}

fn populate(
    db: &Connection,
    email: &str,
    folder: Option<(&str, &str)>,
    items: &mut [Value],
) -> Result<()> {
    let mut lookup=db.prepare("SELECT p.png FROM boxes b JOIN letters l ON l.box=b.id JOIN authenticated_senders a ON a.letter=l.id JOIN mailbox_sender_logos p ON p.email=b.email AND p.domain=a.domain WHERE b.email=? AND b.name=? AND b.id=? AND l.uid=?")?;
    for item in items {
        let id = field(item, "id");
        let coordinates: [String; 3];
        let (name, g, uid) = if let Some((name, g)) = folder {
            (name, g, id)
        } else {
            coordinates = serde_json::from_str(id)?;
            (
                coordinates[0].as_str(),
                coordinates[1].as_str(),
                coordinates[2].as_str(),
            )
        };
        let logo = lookup
            .query_row(params![email, mailbox_name::encode(name), g, uid], |row| {
                row.get::<_, Vec<u8>>(0)
            })
            .optional()?;
        if let Some(bytes) = logo {
            item["brand"] = json!(STANDARD.encode(bytes));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: u32, height: u32) -> Vec<u8> {
        let mut raw = vec![];
        {
            let encoder = png::Encoder::new(&mut raw, width, height);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&vec![42; (width * height) as usize])
                .unwrap();
        }
        raw
    }

    #[test]
    fn only_small_square_png_pixels_survive() -> Result<()> {
        assert!(raster(b"<svg><script/></svg>").is_err());
        assert!(raster(&image(16, 32)).is_err());
        assert!(raster(&image(129, 129)).is_err());
        assert!(raster(&[0; 65537]).is_err());
        let mut raw = image(32, 32);
        let expected = raster(&raw)?;
        raw.extend_from_slice(b"<script/>");
        assert_eq!(raster(&raw)?, expected);
        Ok(())
    }

    #[test]
    fn old_pins_migrate_once_and_can_be_removed_independently() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("engine/schema.sql"))?;
        db.execute_batch("PRAGMA foreign_keys=ON;
            INSERT INTO domains VALUES('test.example',1,x'00');
            INSERT INTO accounts(email,domain,hash) VALUES('a@test.example','test.example',''),('b@test.example','test.example','');
            CREATE TABLE sender_logos(domain TEXT PRIMARY KEY,png BLOB NOT NULL);
            INSERT INTO sender_logos VALUES('sender.example',x'01');")?;
        let tx = db.transaction()?;
        migrate(&tx)?;
        tx.commit()?;
        db.execute(
            "DELETE FROM mailbox_sender_logos WHERE email='a@test.example'",
            [],
        )?;
        let tx = db.transaction()?;
        migrate(&tx)?;
        tx.commit()?;
        assert_eq!(list(&db, "a@test.example")?, json!([]));
        assert_eq!(list(&db, "b@test.example")?, json!(["sender.example"]));
        assert_eq!(get(&db, "a@test.example", "sender.example")?, Value::Null);
        db.execute("DELETE FROM accounts WHERE email='b@test.example'", [])?;
        assert_eq!(list(&db, "b@test.example")?, json!([]));
        Ok(())
    }

    #[test]
    fn metadata_is_bound_to_the_delivered_letter_and_the_current_pin() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("engine/schema.sql"))?;
        db.execute_batch("INSERT INTO domains VALUES('test.example',1,x'00');
            INSERT INTO accounts(email,domain,hash) VALUES('a@test.example','test.example','');
            INSERT INTO boxes(id,email,name) VALUES(1,'a@test.example','INBOX'),(2,'a@test.example','Archive');
            INSERT INTO letters(box,uid,flags,raw) VALUES(1,10,'',x'00'),(1,11,'',x'00'),(2,12,'',x'00');")?;
        let email = "a@test.example";
        let domain = "sender.example";
        record(&db, 1, 10, domain)?;
        let inbox = Some(("INBOX", "1"));
        let mut unpinned = [json!({"id":"10"})];
        populate(&db, email, inbox, &mut unpinned)?;
        assert!(unpinned[0]["brand"].is_null());
        pin(
            &db,
            email,
            domain,
            &[Upload {
                name: "logo.png".into(),
                bytes: image(32, 32),
            }],
        )?;
        assert_eq!(list(&db, email)?, json!([domain]));
        let logo = get(&db, email, domain)?;
        assert!(logo.as_str().unwrap().starts_with("iVBORw0KGgo"));
        let mut other = unpinned.clone();
        populate(&db, "other@test.example", inbox, &mut other)?;
        populate(&db, email, Some(("INBOX", "2")), &mut other)?;
        assert!(other[0]["brand"].is_null());
        let mut items = [
            json!({"id":"10"}),
            json!({"id":"11","sender":"a@sender.example"}),
        ];
        populate(&db, email, inbox, &mut items)?;
        assert_eq!(items[0]["brand"], logo);
        assert!(items[1]["brand"].is_null());
        copy(&db, 1, &10, 2, 12)?;
        db.execute("DELETE FROM letters WHERE box=1", [])?;
        let mut smart = [json!({"id":json!(["Archive","2","12"]).to_string()})];
        let mut revoked = smart.clone();
        populate(&db, email, None, &mut smart)?;
        assert_eq!(smart[0]["brand"], logo);
        db.execute("DELETE FROM mailbox_sender_logos", [])?;
        populate(&db, email, None, &mut revoked)?;
        assert!(revoked[0]["brand"].is_null());
        Ok(())
    }
}
