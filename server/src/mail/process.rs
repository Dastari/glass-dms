// Snapshot UIDs before processing. A changing folder must never shift the
// selection or silently substitute a new message for an old UID.
use super::*;

fn plan(u: &User, db: &mut Connection, d: &Value, provider: &str) -> Result<Value> {
    let requested = field(d, "folder");
    let names = if requested.is_empty() {
        folders(u, db)?
            .iter()
            .filter(|f| f["role"] != "special")
            .map(|f| field(f, "name").to_owned())
            .collect()
    } else {
        vec![requested.to_owned()]
    };
    let mut client = (u.protocol == "imap")
        .then(|| protocol::imap(u))
        .transpose()?;
    let mut groups = vec![];
    let mut skipped = 0;
    for name in names {
        ensure!(!name.is_empty() && !name.chars().any(char::is_control));
        let (generation, mut ids) = if let Some(c) = client.as_mut() {
            let g = c
                .examine(encode(&name))?
                .uid_validity
                .context("missing validity")?
                .to_string();
            let mut ids = c.uid_search("ALL")?.into_iter().collect::<Vec<_>>();
            ids.sort_unstable_by(|a, b| b.cmp(a));
            (
                g,
                ids.into_iter().map(|id| id.to_string()).collect::<Vec<_>>(),
            )
        } else {
            if name == "INBOX" && !provider.is_empty() {
                protocol::retrieve(u, db)?;
            }
            let ids=db.prepare("SELECT uid FROM messages WHERE account=? AND folder=? AND generation='pop' ORDER BY rowid DESC")?
                .query_map(params![u.owner,name],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?;
            ("pop".to_owned(), ids)
        };
        if !provider.is_empty() {
            let done=db.prepare("SELECT uid FROM message_checks WHERE account=? AND folder=? AND generation=? AND provider=? AND json_type(result,'$.urgent') IS NOT NULL")?
            .query_map(params![u.owner,name,generation,provider],|r|r.get(0))?.collect::<rusqlite::Result<HashSet<String>>>()?;
            let total = ids.len();
            ids.retain(|id| !done.contains(id));
            skipped += total - ids.len();
        }
        if !ids.is_empty() {
            groups.push(json!({"folder":name,"generation":generation,"ids":ids}));
        }
    }
    Ok(json!({"groups":groups,"skipped":skipped}))
}

fn process(u: &User, db: &Connection, d: &Value, provider: &str) -> Result<Value> {
    let (f, g, id) = (field(d, "folder"), field(d, "generation"), field(d, "id"));
    ensure!(!f.is_empty() && !f.chars().any(char::is_control) && !id.is_empty());
    let key = params![u.owner, f, g, id];
    let raw = if u.protocol == "imap" {
        let uid = id.parse::<u32>()?;
        ensure!(uid > 0 && uid.to_string() == id);
        let mut c = protocol::imap(u)?;
        ensure!(
            c.examine(encode(f))?
                .uid_validity
                .context("missing validity")?
                .to_string()
                == g,
            "Folder changed"
        );
        let fetched = c.uid_fetch(id, "(UID FLAGS BODY.PEEK[])")?;
        let msg = fetched
            .iter()
            .find(|m| m.uid == Some(uid) && m.body().is_some())
            .context("Message moved")?;
        let body = msg.body().context("No body")?;
        let summary = mime::summary(
            body,
            id,
            msg.flags().contains(&Flag::Seen),
            msg.flags().contains(&Flag::Flagged),
        );
        db.execute(
            "INSERT INTO messages VALUES(?,?,?,?,?,NULL) ON CONFLICT DO NOTHING",
            params![u.owner, f, g, id, summary.to_string()],
        )?;
        body.to_vec()
    } else {
        ensure!(g == "pop");
        db.query_row(
            "SELECT raw FROM messages WHERE account=? AND folder=? AND generation=? AND uid=?",
            key,
            |r| r.get(0),
        )?
    };
    let decision = decisions::check(
        db,
        u,
        &raw,
        provider,
        if d["bulk"] == true {
            ai::Kind::Bulk
        } else {
            ai::Kind::Manual
        },
    )?;
    db.execute(
        "INSERT OR REPLACE INTO message_checks VALUES(?,?,?,?,?,?)",
        params![u.owner, f, g, id, provider, decision.to_string()],
    )?;
    apply_spam(u, db, f, g, id, decision)
}

pub(super) fn apply_spam(
    u: &User,
    db: &Connection,
    folder: &str,
    generation: &str,
    id: &str,
    mut decision: Value,
) -> Result<Value> {
    if !folder.eq_ignore_ascii_case("INBOX")
        || decision["spam"].as_f64().unwrap_or_default() < 0.7
        || !behaviour::rules(u)?.move_spam
    {
        return Ok(decision);
    }
    let moved = (|| -> Result<Value> {
        let folders = folders(u, db)?;
        let junk = folders
            .iter()
            .find(|e| e["role"] == "junk")
            .map(|f| field(f, "name"));
        if junk.is_none() && u.protocol == "imap" {
            protocol::imap(u)?.create("Junk")?;
        }
        let dest = junk.unwrap_or("Junk");
        let (_, receipt) = message(u, db, folder, generation, &[id], "move", dest)?;
        Ok(json!({"dest":dest,"receipt":receipt}))
    })();
    match moved {
        Ok(info) => decision["moved"] = info,
        Err(_) => decision["moveFailed"] = json!(true),
    }
    Ok(decision)
}

fn blocked(result: &Result<Value>) -> Option<Response> {
    let block = result.as_ref().err()?.downcast_ref::<ai::Block>()?;
    Some(if block.0 == ai::SENSITIVE {
        Json(json!({"skipped":true})).into_response()
    } else {
        error(409, block.0)
    })
}

pub(crate) fn handle(session: &links::Session, d: &Value, planning: bool) -> Result<Response> {
    let provider = field(d, "provider");
    let manual = field(d, "mode") == "rules";
    if !manual && !decisions::providers().iter().any(|name| name == provider) {
        return Ok(error(
            400,
            "GlassAI is not configured. Contact your administrator.",
        ));
    }
    let Ok(u) = links::sender(session, d) else {
        return Ok(error(403, "Reconnect this mailbox."));
    };
    if u.owner != session.active.owner
        && u.remote.is_none()
        && engine::enabled()
        && engine::verify_account(&u.email, &u.password).is_err()
    {
        return Ok(error(403, "Reconnect this mailbox."));
    }
    if !manual {
        let kind = if planning || d["bulk"] == true {
            ai::Kind::Bulk
        } else {
            ai::Kind::Manual
        };
        if let Err(e) = ai::for_user(&u, kind, |_| Ok(())) {
            return Ok(ai::refusal(&e).unwrap_or_else(|| error(503, "AI unavailable.")));
        }
    }
    let mut db = storage::account(&u.owner)?;
    if manual {
        let rules = behaviour::rules(&u)?;
        let count = rules.custom.iter().filter(|r| r.enabled).count();
        if count == 0 {
            return Ok(error(400, "No enabled rules for this mailbox."));
        }
        if rules.custom.iter().any(|r| r.enabled && r.uses_ai()) {
            let kind = if d["bulk"] == true || (planning && d["selection"] != true) {
                ai::Kind::BulkRules
            } else {
                ai::Kind::ManualRules
            };
            if let Err(e) = ai::for_user(&u, kind, |_| Ok(())) {
                return Ok(ai::refusal(&e).unwrap_or_else(|| error(503, "AI unavailable.")));
            }
        }
        if planning {
            let mut snapshot = if d["selection"] == true {
                json!({})
            } else {
                if field(d, "folder").is_empty() {
                    return Ok(error(400, "Choose a folder."));
                }
                plan(&u, &mut db, d, "")?
            };
            snapshot["revision"] = json!(rules.revision.to_string());
            snapshot["count"] = json!(count);
            snapshot["ai"] = json!(rules.custom.iter().any(|r| r.enabled && r.uses_ai()));
            return Ok(Json(snapshot).into_response());
        }
        if field(d, "revision") != rules.revision.to_string() {
            return Ok(error(409, "Rules changed. Run again to use the new rules."));
        }
        let result = incoming::manual(&u, &mut db, d);
        if let Some(response) = blocked(&result) {
            return Ok(response);
        }
        engine::record(
            &u.email,
            if result.is_ok() {
                "Rules checked"
            } else {
                "Rule failed"
            },
            "Manual",
        );
        return Ok(match result {
            Ok(v) => Json(v).into_response(),
            Err(_) => error(
                409,
                "Rules stopped. Check the message and destinations before retrying. Some actions may already have completed.",
            ),
        });
    }
    let result = if planning {
        plan(&u, &mut db, d, provider)
    } else {
        process(&u, &db, d, provider)
    };
    if !planning {
        if let Some(response) = blocked(&result) {
            return Ok(response);
        }
        engine::record(
            &u.email,
            if result.is_ok() {
                "GlassAI processed"
            } else {
                "GlassAI failed"
            },
            "Manual",
        );
    }
    Ok(match result {
        Ok(v) => Json(v).into_response(),
        Err(_) if planning => error(
            502,
            "Could not list messages. Check the mailbox connection.",
        ),
        Err(_) => error(
            502,
            "Could not process this message. Check the mailbox and GlassAI connection.",
        ),
    })
}

#[test]
fn plan_skips_only_current_results_for_the_requested_provider() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    let u = User {
        email: "mail@example.org".into(),
        protocol: "pop".into(),
        owner: "one".into(),
        identity: String::new(),
        expires: std::time::Instant::now(),
        password: String::new(),
        remote: None,
    };
    for id in ["1", "2", "3"] {
        db.execute(
            "INSERT INTO messages VALUES('one','Archive','pop',?,'{}',NULL)",
            [id],
        )?;
    }
    db.execute_batch(r#"
      INSERT INTO message_checks VALUES('one','Archive','pop','1','Jev','{"urgent":0}');
      INSERT INTO message_checks VALUES('one','Archive','pop','2','Jev','{"category":"work"}');
      INSERT INTO message_checks VALUES('one','Archive','pop','3','OpenAI Decisions','{"urgent":1}');
    "#)?;
    let snapshot = plan(&u, &mut db, &json!({"folder":"Archive"}), "Jev")?;
    assert_eq!(
        snapshot,
        json!({"groups":[{"folder":"Archive","generation":"pop","ids":["3","2"]}],"skipped":1})
    );
    Ok(())
}
