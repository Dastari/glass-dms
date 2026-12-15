use super::*;
use crate::engine::ownership;

pub(super) fn redirect(db: &Connection, id: &str, target: &str) -> Result<()> {
    if target.is_empty() {
        db.execute("DELETE FROM local_redirects WHERE source=?", [id])?;
    } else {
        ensure!(
            id != target
                && ownership::allowed(db, id)?
                && ownership::allowed(db, target)?
                && !db
                    .prepare("SELECT 1 FROM local_redirects WHERE source=?1 OR target=?2")?
                    .exists(params![target, id])?,
            "invalid redirect"
        );
        db.execute(
            "INSERT OR REPLACE INTO local_redirects VALUES(?,?)",
            params![id, target],
        )?;
    }
    Ok(())
}

pub(crate) fn mail_routes(primary: &str, email: &str, input: &Value) -> Result<Response> {
    let _guard = CHANGE
        .lock()
        .map_err(|_| anyhow::anyhow!("settings lock"))?;
    let mut db = engine::store()?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let owned = |addr: &str| -> Result<bool> {
        Ok(tx
            .prepare("SELECT 1 FROM enabled_mailboxes WHERE owner=? AND email=?")?
            .exists(params![primary, addr])?)
    };
    if !owned(email)? {
        return Ok(error(
            403,
            "Only the owner of an active hosted mailbox can manage delivery.",
        ));
    }
    let domains = ownership::domains(&tx, primary)?;
    let name = field(input, "address").trim().to_ascii_lowercase();
    let current = || -> Result<Option<String>> {
        Ok(tx
            .query_row(
                "SELECT target FROM local_redirects WHERE source=?",
                [email],
                |r| r.get(0),
            )
            .optional()?)
    };
    let managed=match current()? {Some(target)=> !tx.prepare("SELECT 1 FROM accounts a LEFT JOIN mailbox_owners m USING(email) WHERE a.email=? AND coalesce(m.owner,a.email)=?")?.exists(params![target,primary])?,None=>false};
    let action = field(input, "action");
    match action {
        "alias-add" => {
            let granted: Vec<_> = domains
                .iter()
                .map(|d| json!({"name":d,"enable":true}))
                .collect();
            if address(&name, &granted).is_err() {
                return Ok(error(400, "Enter a valid address on an authorised domain."));
            }
            if tx.execute("INSERT OR IGNORE INTO aliases(address,email) SELECT ?1,?2 WHERE NOT EXISTS(SELECT 1 FROM login_users WHERE email=?1 UNION ALL SELECT 1 FROM accounts WHERE email=?1)",params![name,email])?!=1{return Ok(error(409,"This address is unavailable."));}
        }
        "alias-remove" => {
            if tx.execute(
                "DELETE FROM aliases WHERE email=? AND address=?",
                params![email, name],
            )? != 1
            {
                return Ok(error(404, "Alias not found."));
            }
        }
        "forward" => {
            if managed
                || input["address"].as_str().is_none()
                || (!name.is_empty() && !owned(&name)?)
            {
                return Ok(error(403, "Choose another active mailbox you own."));
            }
            if redirect(&tx, email, &name).is_err() {
                return Ok(error(
                    400,
                    "Forwarding loops and chained destinations are unavailable.",
                ));
            }
        }
        _ => {}
    }
    if action != "routing" {
        engine::log(&tx, email, action, "Mailbox settings", 0);
    }
    let aliases = tx
        .prepare("SELECT address FROM aliases WHERE email=? ORDER BY address")?
        .query_map([email], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let targets=tx.prepare("SELECT email FROM enabled_mailboxes WHERE owner=? AND email<>? AND email NOT IN (SELECT source FROM local_redirects) ORDER BY email")?.query_map(params![primary,email],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let forward = if managed { None } else { current()? };
    tx.commit()?;
    Ok(Json(json!({"domains":domains,"aliases":aliases,"targets":targets,"forward":forward,"managed":managed})).into_response())
}
