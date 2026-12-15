//! Virtual folders keep their original folder, UIDVALIDITY and UID. No
//! synthetic mailbox or synthetic UID ever reaches a protocol command.
use super::*;
use lettre::message::Mailboxes;

pub(super) fn vips(db: &Connection, account: &str) -> Result<Vec<String>> {
    Ok(db
        .prepare("SELECT address FROM vip_senders WHERE account=? ORDER BY address")?
        .query_map([account], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
pub(super) fn set_vip(db: &Connection, account: &str, d: &Value) -> Result<bool> {
    let address = engine::canonical(field(d, "address").trim());
    let Some(enabled) = d["enabled"].as_bool() else {
        return Ok(false);
    };
    if address.len() > 320
        || address.chars().any(char::is_control)
        || address.parse::<lettre::Address>().is_err()
    {
        return Ok(false);
    }
    let query = if enabled {
        "INSERT OR IGNORE INTO vip_senders VALUES(?,?)"
    } else {
        "DELETE FROM vip_senders WHERE account=? AND address=?"
    };
    db.execute(query, params![account, address])?;
    Ok(true)
}

#[derive(Default)]
struct Results {
    rows: Vec<Value>,
    cached: bool,
}
struct Filter {
    // None means Flagged. Some(empty) means no VIPs yet.
    vips: Option<HashSet<String>>,
    query: String,
}
impl Filter {
    fn matches(&self, item: &Value) -> bool {
        let Some(people) = &self.vips else {
            return item["flagged"] == true;
        };
        // IMAP FROM matches arbitrary substrings, including the display name.
        // Verify the actual address before accepting a candidate.
        field(item, "sender")
            .parse::<Mailboxes>()
            .is_ok_and(|senders| {
                senders
                    .iter()
                    .any(|m| people.contains(&engine::canonical(m.email.as_ref())))
            })
    }
    fn queries(&self) -> Vec<String> {
        fn quoted(s: &str) -> String {
            format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
        }
        let mut queries = match &self.vips {
            None => vec!["FLAGGED".to_owned()],
            Some(vips) => vips
                .iter()
                .collect::<Vec<_>>()
                .chunks(6)
                .map(|group| {
                    let from = group
                        .iter()
                        .map(|a| format!("FROM {}", quoted(a)))
                        .collect::<Vec<_>>()
                        .join(" ");
                    format!("{}{}", "OR ".repeat(group.len() - 1), from)
                })
                .collect(),
        };
        for query in &mut queries {
            if !self.query.is_empty() {
                query.push_str(&format!(" TEXT {}", quoted(&self.query)));
            }
            if !query.is_ascii() {
                query.insert_str(0, "CHARSET UTF-8 ");
            }
        }
        queries
    }
}

// Match the smart views without paging or applying the current search.
// Flagged counts all matching messages. VIP counts only unread senders.
fn live_counts(user: &User, vip: &Filter) -> Result<Value> {
    let queries = vip.queries();
    let mut c = protocol::imap(user)?;
    let (mut flagged, mut unread) = (0, 0);
    for folder in folders::live(&mut c)? {
        if folder["role"] == "special" {
            continue;
        }
        let name = field(&folder, "name");
        ensure!(!name.is_empty() && !name.chars().any(char::is_control));
        if c.examine(encode(name))?.exists == 0 {
            continue;
        }
        flagged += c.uid_search("FLAGGED")?.len();
        let mut candidates = HashSet::new();
        for query in &queries {
            candidates.extend(c.uid_search(format!("{query} UNSEEN"))?);
        }
        // FROM can also match display names. Check the actual address without
        // downloading bodies or changing read state.
        let ids = candidates.iter().map(u32::to_string).collect::<Vec<_>>();
        for chunk in ids.chunks(50) {
            for m in c
                .uid_fetch(chunk.join(","), "(UID FLAGS BODY.PEEK[HEADER])")?
                .iter()
            {
                if m.uid.is_some_and(|id| candidates.remove(&id))
                    && !m.flags().contains(&Flag::Seen)
                    && let Some(header) = m.header()
                    && vip.matches(&mime::summary(header, "", false, false))
                {
                    unread += 1;
                }
            }
        }
    }
    Ok(json!({"flagged":flagged,"vip":unread}))
}

pub(super) fn counts(user: &User, db: &Connection) -> Result<Value> {
    let people = vips(db, &user.owner)?.into_iter().collect::<HashSet<_>>();
    let empty = people.is_empty();
    let vip = Filter {
        vips: Some(people),
        query: String::new(),
    };
    if user.protocol == "imap" {
        match live_counts(user, &vip) {
            Err(e) if offline(&e) => (),
            result => return result,
        }
    }
    let mut counts = db.prepare("SELECT summary FROM messages WHERE account=? AND (generation='pop')=? AND (json_extract(summary,'$.flagged') OR (? AND NOT json_extract(summary,'$.seen')))")?;
    let mut rows = counts.query(params![user.owner, user.protocol == "pop", !empty])?;
    let (mut flagged, mut unread) = (0, 0);
    while let Some(row) = rows.next()? {
        let item: Value = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
        flagged += usize::from(item["flagged"] == true);
        unread += usize::from(!empty && item["seen"] == false && vip.matches(&item));
    }
    Ok(json!({"flagged":flagged,"vip":unread}))
}

impl Results {
    fn add(&mut self, filter: &Filter, folder: &str, g: &str, uid: &str, mut item: Value) {
        if filter.matches(&item) {
            item["id"] = json!(json!([folder, g, uid]).to_string());
            self.rows.push(item);
        }
    }

    fn imap(user: &User, db: &mut Connection, filter: &Filter) -> Result<Self> {
        let queries = filter.queries();
        let mut c = protocol::imap(user)?;
        let mut results = Self::default();
        for folder in folders::live(&mut c)? {
            if folder["role"] == "special" {
                continue;
            }
            let name = field(&folder, "name");
            ensure!(!name.is_empty() && !name.chars().any(char::is_control));
            let selected = c.examine(encode(name))?;
            let g = selected.uid_validity.context("UIDVALIDITY")?.to_string();
            db.execute(
                "DELETE FROM messages WHERE account=? AND folder=? AND generation<>?",
                params![user.owner, name, g],
            )?;
            if selected.exists == 0 {
                continue;
            }
            let mut matches = HashSet::new();
            for query in &queries {
                matches.extend(c.uid_search(query)?);
            }
            let uids = matches
                .into_iter()
                .map(|id| id.to_string())
                .collect::<Vec<_>>();
            for chunk in uids.chunks(50) {
                let present = refresh_batch(user, db, &mut c, name, &g, chunk)?;
                let mut summary=db.prepare_cached("SELECT summary FROM messages WHERE account=? AND folder=? AND generation=? AND uid=?")?;
                for uid in present {
                    let row: Option<String> = summary
                        .query_row(params![user.owner, name, g, uid], |r| r.get(0))
                        .optional()?;
                    if let Some(row) = row {
                        results.add(filter, name, &g, &uid, serde_json::from_str(&row)?);
                    }
                }
            }
        }
        Ok(results)
    }

    fn local(user: &User, db: &Connection, filter: &Filter, cached: bool) -> Result<Self> {
        let mut results = Self {
            cached,
            ..Self::default()
        };
        let mut stmt=db.prepare("SELECT folder,generation,uid,summary,CASE WHEN ?3 THEN raw END FROM messages WHERE account=?1 AND (generation='pop')=?2 AND (?4 OR json_extract(summary,'$.flagged'))")?;
        let mut rows = stmt.query(params![
            user.owner,
            user.protocol == "pop",
            !filter.query.is_empty(),
            filter.vips.is_some()
        ])?;
        let term = filter.query.to_lowercase();
        while let Some(row) = rows.next()? {
            let item: Value = serde_json::from_str(row.get_ref(3)?.as_str()?)?;
            if !term.is_empty()
                && !["sender", "to", "subject", "preview"]
                    .iter()
                    .any(|k| field(&item, k).to_lowercase().contains(&term))
            {
                let Some(raw) = row.get_ref(4)?.as_blob_or_null()? else {
                    continue;
                };
                let Some(message) = mail_parser::MessageParser::default().parse(raw) else {
                    continue;
                };
                if !message.text_bodies().chain(message.html_bodies()).any(|p| {
                    String::from_utf8_lossy(p.contents())
                        .to_lowercase()
                        .contains(&term)
                }) {
                    continue;
                }
            }
            results.add(
                filter,
                row.get_ref(0)?.as_str()?,
                row.get_ref(1)?.as_str()?,
                row.get_ref(2)?.as_str()?,
                item,
            );
        }
        Ok(results)
    }

    fn page(mut self, db: &Connection, owner: &str, page: usize, sort: &str) -> Result<Value> {
        let column = match sort {
            "subject" => Some("subject"),
            "recipient" => Some("to"),
            "sender" => Some("sender"),
            _ => None,
        };
        self.rows.sort_by_cached_key(|item| {
            let date = i128::from(item["date"].as_i64().unwrap_or_default());
            let key = column.map(|col| field(item, col).trim_start_matches('"').to_lowercase());
            (
                key,
                if sort == "oldest" { date } else { -date },
                field(item, "id").to_owned(),
            )
        });
        let total = self.rows.len();
        let mut items = vec![];
        for mut item in self.rows.into_iter().skip(page * 50).take(50) {
            let [f, g, id]: [String; 3] = serde_json::from_str(field(&item, "id"))?;
            item["decisions"] = json!(checks(db, params![owner, f, g, id])?);
            items.push(item);
        }
        Ok(json!({"generation":"smart","total":total,"cached":self.cached,"items":items}))
    }
}

pub(super) fn listing(user: &User, db: &mut Connection, d: &Value) -> Result<Response> {
    let q = field(d, "q");
    let sort = field(d, "sort");
    let page = field(d, "page").parse::<usize>().unwrap_or(0);
    if page > 10000000
        || q.len() > 1200
        || q.chars().any(char::is_control)
        || !matches!(
            sort,
            "" | "newest" | "oldest" | "sender" | "recipient" | "subject"
        )
    {
        return Ok(error(400, "Invalid smart folder search."));
    }
    let vips = match field(d, "view") {
        "flagged" => None,
        "vip" => Some(vips(db, &user.owner)?.into_iter().collect::<HashSet<_>>()),
        _ => return Ok(error(400, "Choose VIP or Flagged.")),
    };
    let filter = Filter {
        vips,
        query: q.into(),
    };
    let results = if filter.vips.as_ref().is_some_and(HashSet::is_empty) {
        Results::default()
    } else if user.protocol == "imap" {
        match Results::imap(user, db, &filter) {
            Ok(rows) => rows,
            Err(e) if offline(&e) => Results::local(user, db, &filter, true)?,
            Err(e) => return Err(e),
        }
    } else {
        let cached = match protocol::retrieve(user, db) {
            Ok(()) => false,
            Err(e) if offline(&e) => true,
            Err(e) => return Err(e),
        };
        Results::local(user, db, &filter, cached)?
    };
    let mut result = results.page(db, &user.owner, page, sort)?;
    brand::decorate(
        user,
        None,
        result["items"].as_array_mut().context("missing messages")?,
    )?;
    Ok(Json(result).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_vip_addresses_and_exact_sender_matches() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("../schema.sql"))?;
        let change = |address: &str, enabled: bool| {
            set_vip(&db, "one", &json!({"address":address,"enabled":enabled}))
        };
        assert!(change("Sender@Example.org", true)?);
        assert!(change("sender@example.org", true)?);
        assert!(!change(
            "sender@example.org\r\nBCC: other@example.org",
            true
        )?);
        assert!(!change("example.org", true)?);
        assert!(vips(&db, "two")?.is_empty());
        assert_eq!(vips(&db, "one")?, ["sender@example.org"]);
        let filter = Filter {
            vips: Some(vips(&db, "one")?.into_iter().collect()),
            query: r#"sale "now""#.into(),
        };
        assert_eq!(
            filter.queries(),
            [r#"FROM "sender@example.org" TEXT "sale \"now\"""#]
        );
        assert!(filter.matches(&json!({"sender":r#""Smith, One" <Sender@Example.org>"#})));
        assert!(!filter.matches(&json!({"sender":"other-sender@example.org"})));
        assert!(!filter.matches(&json!({"sender":r#""sender@example.org" <other@example.org>"#})));
        assert!(change("sender@example.org", false)?);
        assert!(vips(&db, "one")?.is_empty());
        Ok(())
    }

    #[test]
    fn pop_smart_results_are_sorted_before_paging_and_keep_source_identity() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("../schema.sql"))?;
        let user = User {
            email: "mail@example.org".into(),
            protocol: "pop".into(),
            owner: "one".into(),
            identity: String::new(),
            expires: Instant::now(),
            password: String::new(),
            remote: None,
        };
        for i in 0..54 {
            let owner = if i == 53 { "two" } else { "one" };
            let folder = if i == 0 { "Résumé/💌" } else { "Archive" };
            let uid = if i == 0 {
                "1".to_owned()
            } else {
                i.to_string()
            };
            let raw = if i == 0 {
                "Subject: First\r\n\r\nbody-token\r\n"
            } else {
                "Subject: Sample\r\n\r\nordinary"
            };
            let summary = json!({"id":uid,"sender":"someone@example.org","subject":format!("Item {i:02}"),"date":i,"flagged":i!=52,"seen":false});
            db.execute(
                "INSERT INTO messages VALUES(?,?,'pop',?,?,?)",
                params![owner, folder, uid, summary.to_string(), raw.as_bytes()],
            )?;
        }
        db.execute(
            "INSERT INTO message_checks VALUES('one','Archive','pop','1','Jev',?)",
            [json!({"category":"work"}).to_string()],
        )?;
        let mut filter = Filter {
            vips: None,
            query: String::new(),
        };
        let page = |filter: &Filter, n, sort: &str| {
            Results::local(&user, &db, filter, false)?.page(&db, "one", n, sort)
        };
        let first = page(&filter, 0, "oldest")?;
        assert_eq!(first["total"], 52);
        assert_eq!(first["items"].as_array().unwrap().len(), 50);
        assert_eq!(
            first["items"][0]["id"],
            json!(["Résumé/💌", "pop", "1"]).to_string()
        );
        assert_eq!(first["items"][0]["decisions"], json!([]));
        assert_eq!(first["items"][1]["decisions"][0]["category"], "work");
        assert_eq!(
            page(&filter, 1, "subject")?["items"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            page(&filter, 0, "newest")?["items"][0]["subject"],
            "Item 51"
        );
        filter.vips = Some(HashSet::from(["someone@example.org".to_owned()]));
        assert_eq!(page(&filter, 0, "newest")?["total"], 53);
        filter.query = "BODY-TOKEN".into();
        assert_eq!(page(&filter, 0, "newest")?["total"], 1);
        assert_eq!(counts(&user, &db)?, json!({"flagged":52,"vip":0}));
        set_vip(
            &db,
            "one",
            &json!({"address":"someone@example.org","enabled":true}),
        )?;
        assert_eq!(counts(&user, &db)?, json!({"flagged":52,"vip":53}));
        db.execute("UPDATE messages SET summary=json_set(summary,'$.seen',json('true')) WHERE folder='Archive' AND uid='1'",[])?;
        assert_eq!(counts(&user, &db)?, json!({"flagged":52,"vip":52}));
        Ok(())
    }
}
