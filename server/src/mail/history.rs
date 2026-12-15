// An inverse must use the UID assigned by the destination. Never infer it from
// UIDNEXT, timestamps or Message-ID: another delivery may race a move or copy.
use super::*;
use imap_proto::{Response, ResponseCode, Status, UidSetMember};

#[derive(Default, serde::Serialize)]
pub(super) struct Receipt {
    pub changed: Vec<String>,
    pub generation: String,
    pub assigned: Vec<String>,
}

fn expand(set: Vec<UidSetMember>) -> Option<Vec<String>> {
    let mut ids = vec![];
    for member in set {
        let range = match member {
            UidSetMember::Uid(uid) => uid..=uid,
            UidSetMember::UidRange(range) => range,
        };
        if range.is_empty() || *range.start() == 0 {
            return None;
        }
        for uid in range {
            if ids.len() == 50 {
                return None;
            }
            ids.push(uid.to_string());
        }
    }
    (ids.iter().collect::<HashSet<_>>().len() == ids.len()).then_some(ids)
}

pub(super) fn mapping(mut raw: &[u8], ids: &[&str]) -> Option<Receipt> {
    let mut receipt = None;
    while !raw.is_empty() {
        let (rest, response) = imap_proto::parser::parse_response(raw).ok()?;
        raw = rest;
        match response {
            Response::Data {
                status: Status::Ok,
                code: Some(ResponseCode::CopyUid(g, src, dst)),
                ..
            }
            | Response::Done {
                status: Status::Ok,
                code: Some(ResponseCode::CopyUid(g, src, dst)),
                ..
            } => {
                let changed = expand(src)?;
                let assigned = expand(dst)?;
                if receipt.is_some()
                    || g == 0
                    || changed.len() != ids.len()
                    || assigned.len() != ids.len()
                    || !changed.iter().all(|uid| ids.contains(&uid.as_str()))
                {
                    return None;
                }
                receipt = Some(Receipt {
                    changed,
                    assigned,
                    generation: g.to_string(),
                });
            }
            _ => {}
        }
    }
    receipt
}

pub(super) fn before_flags(
    c: &mut protocol::Imap,
    ids: &[&str],
    action: &str,
) -> Result<Vec<String>> {
    let values = c.uid_fetch(uid_set(ids)?, "(UID FLAGS)")?;
    let mut changed = vec![];
    for &id in ids {
        let uid = id.parse::<u32>()?;
        let item = values
            .iter()
            .find(|v| v.uid == Some(uid))
            .context("stale selection")?;
        let wanted = matches!(action, "flag" | "read");
        let flag = if matches!(action, "flag" | "unflag") {
            Flag::Flagged
        } else {
            Flag::Seen
        };
        if item.flags().contains(&flag) != wanted {
            changed.push(id.to_owned());
        }
    }
    Ok(changed)
}

// Keep local classifications on copied messages. The destination may already
// have been synced in another tab, so never replace that tab's cached body.
pub(super) fn propagate(
    tx: &Connection,
    owner: &str,
    folder: &str,
    generation: &str,
    dest: &str,
    receipt: &Receipt,
) -> Result<()> {
    for (src, uid) in receipt.changed.iter().zip(&receipt.assigned) {
        let args = params![
            owner,
            folder,
            generation,
            src,
            dest,
            receipt.generation,
            uid
        ];
        tx.execute(
            "INSERT OR IGNORE INTO messages SELECT account,?5,?6,?7,json_set(summary,'$.id',?7),raw
             FROM messages WHERE account=?1 AND folder=?2 AND generation=?3 AND uid=?4",
            args,
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO message_checks SELECT account,?5,?6,?7,provider,result
             FROM message_checks WHERE account=?1 AND folder=?2 AND generation=?3 AND uid=?4",
            args,
        )?;
    }
    Ok(())
}

#[test]
fn copyuid_validates_exact_mapping_and_size() {
    let ids = ["12", "10", "11"];
    for raw in [
        "* OK [COPYUID 9 10:12 50,53:54] Moved\r\n* 1 EXPUNGE\r\na1 OK Complete\r\n",
        "a2 OK [COPYUID 9 10:12 50,53:54] Copied\r\n",
    ] {
        let out = mapping(raw.as_bytes(), &ids).unwrap();
        assert_eq!(out.generation, "9");
        assert_eq!(out.changed, ["10", "11", "12"]);
        assert_eq!(out.assigned, ["50", "53", "54"]);
    }
    for set in [
        "10:11 22:23",
        "11:13 22:24",
        "10:12 22,22,24",
        "10:12 1:4294967295",
    ] {
        assert!(
            mapping(
                format!("a1 OK [COPYUID 9 {set}] Copied\r\n").as_bytes(),
                &ids
            )
            .is_none()
        );
    }
}

#[test]
fn pop_history_tracks_mixed_flags_and_copy_identity() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    let user = User {
        remote: None,
        email: "pop@test".into(),
        identity: "".into(),
        password: "".into(),
        protocol: "pop".into(),
        owner: "one".into(),
        expires: Instant::now(),
    };
    for id in ["a", "b"] {
        db.execute(
            "INSERT INTO messages VALUES('one','INBOX','pop',?,?,X'01')",
            params![
                id,
                json!({"id":id,"flagged":id=="b","seen":false}).to_string()
            ],
        )?;
    }
    db.execute(
        "INSERT INTO message_checks VALUES('one','INBOX','pop','a','Jev','{}')",
        [],
    )?;
    let run = |action, ids: &[&str], dest| {
        message(&user, &db, "INBOX", "pop", ids, action, dest).map(|m| m.1)
    };
    assert_eq!(run("flag", &["a", "b"], "")?.changed, ["a"]);
    assert!(run("flag", &["a", "b"], "")?.changed.is_empty());
    let copied = run("copy", &["a"], "Trash")?;
    assert_ne!(copied.assigned[0], "a");
    assert_eq!(
        db.query_row("SELECT count(*) FROM message_checks", [], |r| r
            .get::<_, i64>(0))?,
        2
    );
    message(
        &user,
        &db,
        "Trash",
        "pop",
        &[&copied.assigned[0]],
        "delete",
        "",
    )?;
    assert_eq!(run("move", &["a", "b"], "Archive")?.assigned, ["a", "b"]);
    assert!(run("unflag", &["a"], "").is_err());
    Ok(())
}
