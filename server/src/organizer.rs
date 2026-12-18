use super::*;
use dav::resource::{index, raw, tag};
fn current(db: &Connection, owner: &str, kind: &str, id: &str) -> Result<Option<Value>> {
    let row = db
        .query_row(
            "SELECT data FROM organizer WHERE account=? AND kind=? AND id=?",
            params![owner, kind, id],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok(row.map(|s| serde_json::from_str(&s)).transpose()?)
}
fn conflict() -> Response {
    error(
        409,
        "This entry was changed on another device. Cancel and refresh before editing again.",
    )
}
fn stale(prev: Option<&Value>, kind: &str, expected: &str) -> Result<bool> {
    if expected.is_empty() {
        return Ok(prev.is_some_and(|p| p["davRaw"].is_string()));
    }
    Ok(match prev {
        Some(p) => tag(&raw(kind, p)?) != expected,
        None => true,
    })
}

fn valid_recurrence(item: &Value) -> bool {
    let date = |s: &str| s.len() == 10 && chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok();
    let day = |s: &str| matches!(s, "MO" | "TU" | "WE" | "TH" | "FR" | "SA" | "SU");
    let interval = field(item, "interval");
    let days = field(item, "byDay");
    let month = field(item, "monthDay");
    let until = field(item, "until");
    let exceptions = field(item, "exceptions");
    (interval.is_empty()
        || interval
            .parse::<u16>()
            .is_ok_and(|v| (1..=999).contains(&v)))
        && (until.is_empty()
            || date(until)
                && field(item, "start")
                    .get(..10)
                    .is_some_and(|start| until >= start))
        && (exceptions.is_empty() || exceptions.split(',').all(date))
        && match field(item, "repeat") {
            "Weekly" => {
                month.is_empty()
                    && (days.is_empty() || days.split(',').count() <= 7 && days.split(',').all(day))
            }
            "Monthly" => {
                if days.is_empty() {
                    matches!(month, "" | "-1")
                } else {
                    month.is_empty()
                        && days.is_ascii()
                        && (3..=4).contains(&days.len())
                        && matches!(&days[..days.len() - 2], "1" | "2" | "3" | "4" | "5" | "-1")
                        && day(&days[days.len() - 2..])
                }
            }
            "" | "Daily" | "Yearly" => days.is_empty() && month.is_empty(),
            _ => false,
        }
}
pub(crate) fn valid_fields(value: &Value) -> bool {
    value.as_array().is_some_and(|rows| {
        rows.len() <= 100
            && rows.iter().all(|r| {
                let v = field(r, "value");
                !v.trim().is_empty()
                    && matches!(
                        field(r, "label"),
                        "home" | "work" | "cell" | "other" | "fax" | "main"
                    )
                    && match field(r, "kind") {
                        "email" => v.parse::<lettre::Address>().is_ok(),
                        "phone" | "address" => true,
                        _ => false,
                    }
            })
    })
}

pub fn handle(user: &User, d: &Value) -> Result<Response> {
    let mut db = storage::account(&user.owner)?;
    let kind = field(d, "kind");
    let id = field(d, "id");
    ensure!(matches!(kind, "contact" | "event"));
    match field(d, "action") {
        "categories" | "category-add" if kind == "event" => {
            if field(d, "action") == "category-add" {
                let name = field(d, "name").trim();
                let color = field(d, "color");
                if name.is_empty()
                    || name.chars().count() > 80
                    || name.chars().any(char::is_control)
                    || !matches!(
                        color,
                        "Blue" | "Green" | "Rose" | "Purple" | "Orange" | "Teal"
                    )
                {
                    return Ok(error(400, "Choose a category name and colour."));
                }
                if db.execute("INSERT OR IGNORE INTO calendar_categories SELECT ?,?,? WHERE (SELECT count(*) FROM calendar_categories WHERE account=?)<200",params![user.owner,name,color,user.owner])?==0{
                    return Ok(error(409,"Category already exists or the 200 category limit was reached."));
                }
            }
            let rows = db
                .prepare(
                    "SELECT name,color FROM calendar_categories WHERE account=? ORDER BY name",
                )?
                .query_map([&user.owner], |r| {
                    Ok(json!({"name":r.get::<_,String>(0)?,"color":r.get::<_,String>(1)?}))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            return Ok(Json(rows).into_response());
        }
        "save" => {
            let rows = d["items"].as_array().context("items")?;
            ensure!((1..=2000).contains(&rows.len()));
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let split = d["split"] == true;
            if split {
                ensure!(kind == "event" && rows.len() <= 2 && !field(d, "tag").is_empty());
            }
            for (n, item) in rows.iter().enumerate() {
                let id = field(item, "id");
                let valid_time = |key| {
                    chrono::NaiveDateTime::parse_from_str(field(item, key), "%Y-%m-%dT%H:%M")
                        .is_ok()
                };
                let invalid_event = kind == "event"
                    && (!valid_time("start")
                        || !valid_time("end")
                        || field(item, "end") < field(item, "start")
                        || !valid_recurrence(item));
                let email = field(item, "email");
                let invalid_contact = kind == "contact"
                    && !email.is_empty()
                    && email.parse::<lettre::Address>().is_err();
                if invalid_event
                    || invalid_contact
                    || !item.as_object().is_some_and(|o| {
                        o.iter().all(|(key, v)| {
                            if key == "fields" {
                                kind == "contact" && valid_fields(v)
                            } else {
                                v.is_null() || v.is_string() || key == "allDay" && v.is_boolean()
                            }
                        })
                    })
                    || id.is_empty()
                    || id.len() > 512
                    || field(item, "name").trim().is_empty()
                    || item.to_string().len() > 65536
                {
                    return Ok(error(
                        400,
                        "Check the names, dates and sizes of your entries.",
                    ));
                }
                let prev = current(&tx, &user.owner, kind, id)?;
                let changed = if split && n > 0 {
                    prev.is_some()
                } else {
                    stale(prev.as_ref(), kind, field(d, "tag"))?
                };
                if changed {
                    return Ok(conflict());
                }
                let mut saved = item.clone();
                if let Some(o) = saved.as_object_mut() {
                    for k in ["davPath", "davRaw", "davTag"] {
                        o.remove(k);
                    }
                }
                if kind == "event" {
                    saved["davStamp"] =
                        json!(chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string());
                }
                if let Some(p) = prev
                    && p["davRaw"].is_string()
                {
                    let wire = field(d, "raw");
                    let Ok(parsed) = index(kind, wire) else {
                        return Ok(error(400, "Could not preserve the DAV entry."));
                    };
                    ensure!(field(&parsed, "id") == id && (rows.len() == 1 || split && n == 0));
                    saved["davRaw"] = json!(wire);
                    saved["davPath"] = p["davPath"].clone();
                }
                tx.execute(
                    "INSERT OR REPLACE INTO organizer VALUES(?,?,?,?)",
                    params![user.owner, kind, id, saved.to_string()],
                )?;
            }
            tx.commit()?;
        }
        "delete" => {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if stale(
                current(&tx, &user.owner, kind, id)?.as_ref(),
                kind,
                field(d, "tag"),
            )? {
                return Ok(conflict());
            }
            tx.execute(
                "DELETE FROM organizer WHERE account=? AND kind=? AND id=?",
                params![user.owner, kind, id],
            )?;
            tx.commit()?;
        }
        "list" => {}
        _ => return Ok(error(400, "Unknown action.")),
    }
    let mut list=db.prepare("SELECT data FROM organizer WHERE account=? AND kind=? ORDER BY json_extract(data,'$.name') COLLATE NOCASE")?.query_map(params![user.owner,kind],|r|r.get::<_,String>(0))?.map(|r|Ok(serde_json::from_str::<Value>(&r?)?)).collect::<Result<Vec<_>>>()?;
    for i in &mut list {
        i["davTag"] = json!(tag(&raw(kind, i)?));
    }
    Ok(Json(list).into_response())
}
