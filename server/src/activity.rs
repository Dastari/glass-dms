//! Read-only administrator snapshot. Activity filters apply only to the event
//! list; delivery totals and mailbox usage cover the entire native server.
use super::*;

pub(crate) fn dashboard(db: &Connection, input: &Value) -> Result<Value> {
    let q = field(input, "q").trim();
    let offset = input["offset"].as_i64().unwrap_or_default().max(0);
    let snapshot = db
        .is_autocommit()
        .then(|| db.unchecked_transaction())
        .transpose()?;
    let mailboxes = db
        .prepare(
            r"SELECT a.email,coalesce(sum(length(l.raw)),0),a.quota,count(l.id),
            count(l.id) FILTER(WHERE instr(' ' || lower(l.flags) || ' ', ' \seen ') = 0)
          FROM accounts a LEFT JOIN boxes b ON b.email=a.email
          LEFT JOIN letters l ON l.box=b.id GROUP BY a.email ORDER BY a.email",
        )?
        .query_map([], |row| {
            Ok(json!({
                "email":row.get::<_,String>(0)?,"bytes":row.get::<_,i64>(1)?,
                "quota":row.get::<_,i64>(2)?,"messages":row.get::<_,i64>(3)?,
                "unread":row.get::<_,i64>(4)?
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // User input is a literal substring, including % and _ in addresses.
    const FILTER: &str = "FROM activity WHERE ?1='' OR instr(lower(event),lower(?1))>0
        OR instr(lower(mailbox),lower(?1))>0 OR instr(lower(detail),lower(?1))>0";
    // Fold routine successes before pagination. Never merge failed attempts,
    // interactive web sessions, deliveries or changes to settings.
    let source = if input["raw"] == true {
        format!("SELECT id,at,mailbox,event,detail,bytes,1 AS repeats,at AS first_at {FILTER}")
    } else {
        format!("SELECT max(id) AS id,max(at) AS at,mailbox,event,detail,sum(bytes),count(*),min(at)
          {FILTER} GROUP BY mailbox,event,detail,CASE WHEN
          (event='Sign-in' AND detail IN ('IMAP','SMTP','POP3')) OR event='Local connection'
          OR (event='Administration' AND detail='dns-detect') THEN -1-activity.at/300 ELSE activity.id END")
    };
    let total: i64 = db.query_row(&format!("SELECT count(*) FROM ({source})"), [q], |row| {
        row.get(0)
    })?;
    let listing = format!(
        "SELECT * FROM ({source})
          ORDER BY at DESC,id DESC LIMIT 50 OFFSET ?2"
    );
    let events = db
        .prepare(&listing)?
        .query_map(params![q, offset], |row| {
            Ok(json!({
                "id": row.get::<_,i64>(0)?,
                "at": row.get::<_,i64>(1)?,
                "mailbox": row.get::<_,String>(2)?,
                "event": row.get::<_,String>(3)?,
                "detail": row.get::<_,String>(4)?,
                "bytes": row.get::<_,i64>(5)?, "repeats":row.get::<_,i64>(6)?, "firstAt":row.get::<_,i64>(7)?
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let counts = db
        .prepare(
            "SELECT event,count(*),sum(bytes) FROM activity
            WHERE at BETWEEN unixepoch()-86400 AND unixepoch()
            GROUP BY event ORDER BY count(*) DESC,event",
        )?
        .query_map([], |row| {
            Ok(json!({
                "event":row.get::<_,String>(0)?, "count":row.get::<_,i64>(1)?,
                "bytes":row.get::<_,i64>(2)?
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let queued: i64 = db.query_row("SELECT count(*) FROM spool", [], |r| r.get(0))?;
    if let Some(tx) = snapshot {
        tx.commit()?
    }
    Ok(json!({"mailboxes":mailboxes,"events":events,"total":total,"counts":counts,"queued":queued}))
}

#[test]
fn usage_and_rolling_counts_are_independent_of_event_search_and_paging() -> Result<()> {
    let db = open_db(":memory:")?;
    db.execute_batch(include_str!("engine/schema.sql"))?;
    db.execute_batch(r"INSERT INTO domains(name,dkim) VALUES('test',X'00');
        INSERT INTO accounts(email,domain,hash,quota) VALUES('a@test','test','one',1024),('b@test','test','two',0);
        INSERT INTO boxes(email,name) VALUES('a@test','INBOX'),('a@test','Archive');
        INSERT INTO letters(box,uid,flags,raw) VALUES(1,1,'\Flagged \Seen',X'0102'),(2,1,'',X'000102');
        INSERT INTO spool(sender,rcpt,raw) VALUES('a@test','other@test',X'01');
        DELETE FROM activity;
        INSERT INTO activity(at,mailbox,event,detail,bytes) VALUES(unixepoch()-90000,'b@test','old','100%',50);
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<53)
        INSERT INTO activity(at,mailbox,event,detail,bytes) SELECT unixepoch(),'a@test','Delivery','accepted',10 FROM n;")?;
    let all = dashboard(&db, &json!({}))?;
    assert_eq!(all["queued"], 1);
    assert_eq!(
        all["mailboxes"],
        json!([
            {"email":"a@test","messages":2,"unread":1,"bytes":5,"quota":1024},
            {"email":"b@test","messages":0,"unread":0,"bytes":0,"quota":0}
        ])
    );
    assert_eq!(
        all["counts"],
        json!([{"event":"Delivery","count":53,"bytes":530}])
    );
    assert_eq!(all["total"], 54);
    assert_eq!(all["events"].as_array().unwrap().len(), 50);
    let rest = dashboard(&db, &json!({"q":"DELIVERY","offset":50}))?;
    assert_eq!(rest["total"], 53);
    assert_eq!(rest["events"].as_array().unwrap().len(), 3);
    assert_eq!(
        all["events"][49]["id"].as_i64().unwrap(),
        rest["events"][0]["id"].as_i64().unwrap() + 1
    );
    for q in ["B@test", "%"] {
        let filtered = dashboard(&db, &json!({"q":q}))?;
        assert_eq!(filtered["total"], 1);
        assert_eq!(filtered["events"][0]["event"], "old");
        assert_eq!(filtered["counts"], all["counts"]);
    }
    Ok(())
}

#[test]
fn group_connections_before_paging() -> Result<()> {
    let db = open_db(":memory:")?;
    db.execute_batch(include_str!("engine/schema.sql"))?;
    db.execute_batch("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<1000)
 INSERT INTO activity(mailbox,event,detail,bytes) SELECT 'a@test','Sign-in','IMAP',0 FROM n;
 INSERT INTO activity(mailbox,event,detail,bytes) VALUES('b@test','Sign-in','IMAP',0),('a@test','Sign-in failed','IMAP',0),('a@test','Sign-in failed','IMAP',0);")?;
    let result = dashboard(&db, &json!({}))?;
    assert_eq!(result["total"], 4);
    assert_eq!(result["events"][3]["repeats"], 1000);
    assert_eq!(dashboard(&db, &json!({"raw":true}))?["total"], 1003);
    Ok(())
}
