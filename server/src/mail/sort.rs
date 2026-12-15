use super::*;
use std::collections::HashMap;

fn key(value: &str) -> String {
    value.trim().trim_start_matches('"').to_lowercase()
}

// The UID search is unordered. Apply the chosen order before slicing a page.
// For a textual sort, fetch only missing headers without setting the Seen flag.
// Keep these keys separate from full summaries so offline listings never show
// placeholder messages with incorrect flags or previews.
pub(super) fn imap(
    db: &mut Connection,
    c: &mut protocol::Imap,
    account: &str,
    folder: &str,
    generation: &str,
    ids: &mut [u32],
    sort: &str,
) -> Result<()> {
    ids.sort_unstable();
    if sort == "oldest" {
        return Ok(());
    }
    ids.reverse();
    if sort == "newest" || sort.is_empty() {
        return Ok(());
    }
    let mut keys = HashMap::new();
    {
        let mut stmt = db.prepare(
            "SELECT uid, sender, recipient, subject FROM message_sort_keys
            WHERE account=?1 AND folder=?2 AND generation=?3
            UNION ALL SELECT CAST(uid AS INTEGER), json_extract(summary,'$.sender'),
            json_extract(summary,'$.to'),json_extract(summary,'$.subject') FROM messages
            WHERE account=?1 AND folder=?2 AND generation=?3",
        )?;
        let column = match sort {
            "sender" => 1,
            "recipient" => 2,
            _ => 3,
        };
        let mut rows = stmt.query(params![account, folder, generation])?;
        while let Some(row) = rows.next()? {
            keys.insert(
                row.get::<_, u32>(0)?,
                key(&row.get::<_, Option<String>>(column)?.unwrap_or_default()),
            );
        }
    }
    let missing = ids
        .iter()
        .filter(|id| !keys.contains_key(*id))
        .copied()
        .collect::<Vec<_>>();
    for chunk in missing.chunks(100) {
        let set = chunk
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let response = c.uid_fetch(set, "(UID BODY.PEEK[HEADER]<0.32768>)")?;
        let tx = db.transaction()?;
        for m in response.iter() {
            let (Some(uid), Some(header)) = (m.uid, m.header()) else {
                continue;
            };
            if !chunk.contains(&uid) {
                continue;
            }
            let data = mime::summary(header, "", false, false);
            let sender = field(&data, "sender");
            let recipient = field(&data, "to");
            let subject = field(&data, "subject");
            tx.execute(
                "INSERT OR REPLACE INTO message_sort_keys VALUES(?,?,?,?,?,?,?)",
                params![account, folder, generation, uid, sender, recipient, subject],
            )?;
            keys.insert(
                uid,
                key(match sort {
                    "sender" => sender,
                    "recipient" => recipient,
                    _ => subject,
                }),
            );
        }
        tx.commit()?;
    }
    ids.sort_by(|a, b| keys.get(a).cmp(&keys.get(b)));
    Ok(())
}

#[test]
fn local_order_precedes_pagination_and_filtering_is_preserved() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    let user = User {
        remote: None,
        email: "one@example.test".into(),
        owner: "one".into(),
        protocol: "pop".into(),
        identity: String::new(),
        password: String::new(),
        expires: Instant::now() + Duration::from_secs(300),
    };
    for i in 1..=51 {
        let item = json!({"sender":if i==50{"Alpha"}else{"beta"},"to":if i==2{"a"}else{"z"},
            "subject":format!("subject {i:02}"),"date":i,"seen":i>5});
        db.execute(
            "INSERT INTO messages VALUES('one','Archive','pop',?,?,NULL)",
            params![i.to_string(), item.to_string()],
        )?;
    }
    let page =
        |sort: &str, view: &str, p| local(&user, &db, "Archive", "", view, p, sort).map(|v| v.1);
    assert_eq!(page("subject", "all", 1)?, ["51"]);
    assert_eq!(page("newest", "all", 1)?, ["1"]);
    assert_eq!(page("oldest", "all", 0)?[0], "1");
    assert_eq!(page("sender", "all", 0)?[0], "50");
    assert_eq!(page("recipient", "unread", 0)?, ["2", "5", "4", "3", "1"]);
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<20000)
        INSERT INTO messages SELECT 'one','Large','pop',CAST(i AS TEXT),json_object('date',i),NULL FROM n;"
    )?;
    let (generation, ids, total) = local(&user, &db, "Large", "", "all", 399, "newest")?;
    assert_eq!(generation, "pop");
    assert_eq!(total, 20000);
    assert_eq!(
        ids,
        (1..=50).rev().map(|i| i.to_string()).collect::<Vec<_>>()
    );
    Ok(())
}
