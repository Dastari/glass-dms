use super::*;
use crate::{config, engine::ownership};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::HashSet;

fn seed(db: &Connection, initial: &str) -> Result<()> {
    if db
        .prepare("SELECT 1 FROM settings WHERE key='admin_seeded'")?
        .exists([])?
    {
        return Ok(());
    }
    // SMTP can resolve Postmaster while a delivery transaction is in progress.
    if !db.is_autocommit() {
        return seed_roles(db, initial);
    }
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    seed_roles(&tx, initial)?;
    tx.commit()?;
    Ok(())
}
fn seed_roles(tx: &Connection, initial: &str) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS admin_roles(email TEXT PRIMARY KEY REFERENCES accounts(email) ON DELETE CASCADE)")?;
    if !tx
        .prepare("SELECT 1 FROM settings WHERE key='admin_seeded'")?
        .exists([])?
    {
        for email in initial
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
        {
            tx.execute(
                "INSERT OR IGNORE INTO admin_roles SELECT email FROM login_identities WHERE email=? AND independent=0",
                [email],
            )?;
        }
        if tx.prepare("SELECT 1 FROM admin_roles")?.exists([])? {
            tx.execute("INSERT INTO settings VALUES ('admin_seeded','1')", [])?;
        }
    }
    Ok(())
}
pub(super) fn initialize(db: &Connection) -> Result<()> {
    let initial = env::var("GLASS_ADMINS")
        .ok()
        .filter(|admins| !admins.trim().is_empty())
        .unwrap_or_else(|| env::var("GLASS_BOOTSTRAP_EMAIL").unwrap_or_default());
    seed(db, &initial)
}
pub(super) fn admins(db: &Connection) -> Result<HashSet<String>> {
    initialize(db)?;
    Ok(db
        .prepare("SELECT email FROM admin_roles")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn change_role(db: &Connection, email: &str, grant: bool) -> Result<()> {
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    if grant {
        ensure!(tx.execute("INSERT OR IGNORE INTO admin_roles SELECT email FROM enabled_mailboxes WHERE email=? AND owner=email",[email])?==1,"invalid admin");
    } else {
        ensure!(
            tx.execute("DELETE FROM admin_roles WHERE email=?", [email])? == 1,
            "invalid admin"
        );
        ensure!(
            tx.prepare("SELECT 1 FROM admin_roles JOIN enabled_mailboxes USING(email)")?
                .exists([])?,
            "last admin"
        );
    }
    tx.commit()?;
    Ok(())
}
fn suspended(db: &Connection, email: &str) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM suspended_accounts WHERE email=?")?
        .exists([email])?)
}
fn lifecycle(app: &App, db: &Connection, actor: &str, op: &str, id: &str, d: &Value) -> Result<()> {
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    ensure!(
        actor != id
            && !tx
                .prepare("SELECT 1 FROM admin_roles WHERE email=?")?
                .exists([id])?,
        "protected account"
    );
    ensure!(tx.prepare("SELECT 1 FROM accounts WHERE email=?1 UNION ALL SELECT 1 FROM login_users WHERE email=?1")?.exists([id])?,"invalid login");
    let children = tx
        .prepare("SELECT email FROM mailbox_owners WHERE owner=?")?
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    match op {
        "account-enable" => {
            tx.execute("DELETE FROM suspended_accounts WHERE email=?", [id])?;
        }
        "account-disable" => {
            tx.execute("INSERT OR IGNORE INTO suspended_accounts VALUES(?)", [id])?;
        }
        "account-delete" => {
            ensure!(field(d, "confirm") == id, "confirm address");
            ensure!(children.is_empty(), "owned mailboxes");
            for sql in [
                "DELETE FROM ai_consent WHERE owner=?1 OR mailbox=?1 OR mailbox='pop:'||?1",
                "DELETE FROM mailbox_behaviour WHERE owner=?1 OR mailbox=?1 OR mailbox='pop:'||?1",
                "DELETE FROM arrival_rules WHERE owner=?1 OR mailbox=?1 OR mailbox='pop:'||?1",
                "DELETE FROM blocked_senders WHERE owner=?1 OR mailbox=?1 OR mailbox='pop:'||?1",
                "DELETE FROM safe_senders WHERE owner=?1 OR mailbox=?1 OR mailbox='pop:'||?1",
                "DELETE FROM local_redirects WHERE source=?1 OR target=?1",
                "DELETE FROM aliases WHERE email=?",
                "DELETE FROM sources WHERE email=?",
                "DELETE FROM boxes WHERE email=?",
                "DELETE FROM spool WHERE lower(sender)=?",
                "DELETE FROM domain_grants WHERE owner=?",
                "DELETE FROM suspended_accounts WHERE email=?",
                "DELETE FROM accounts WHERE email=?",
                "DELETE FROM login_users WHERE email=?",
            ] {
                tx.execute(sql, [id])?;
            }
        }
        _ => bail!("invalid operation"),
    }
    if op != "account-enable" {
        app.sessions.revoke(id)?;
        for child in children {
            app.sessions.revoke(&child)?;
        }
    }
    if op == "account-delete" {
        storage::forget_account(id)?;
    }
    tx.commit()?;
    Ok(())
}
fn users(db: &Connection, roles: &HashSet<String>) -> Result<Vec<Value>> {
    // Include disabled domains so editing other grants never silently drops them.
    let mut grants =
        db.prepare("SELECT domain FROM domain_grants WHERE owner=? ORDER BY domain")?;
    let mut list = db.prepare(
        "SELECT email,description,0 FROM login_users
        UNION ALL SELECT email,description,1 FROM accounts a
        WHERE NOT EXISTS (SELECT 1 FROM mailbox_owners m WHERE m.email=a.email)
        ORDER BY email",
    )?;
    let mut users = vec![];
    for row in list.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, bool>(2)?,
        ))
    })? {
        let (email, description, hosted) = row?;
        let domains = grants
            .query_map([&email], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        users.push(
            json!({"id":email,"address":email,"description":description,"hosted":hosted,"disabled":suspended(db,&email)?,
            "role":if roles.contains(&email){"Admin"}else{"User"},"domains":domains}),
        );
    }
    Ok(users)
}
fn requested_domains(d: &Value) -> Result<Vec<String>> {
    serde_json::from_value(d["domains"].clone()).context("invalid grants")
}
fn add_login(db: &Connection, email: &str, d: &Value) -> Result<()> {
    ensure!(email.parse::<lettre::Address>().is_ok(), "invalid login");
    let tx = db.unchecked_transaction()?;
    ownership::login_add(&tx, email, password(d)?, field(d, "description"))?;
    if d.get("domains").is_some() {
        ownership::set_domains(&tx, email, &requested_domains(d)?)?;
    }
    tx.commit()?;
    Ok(())
}
fn records(domain: &str, key: &[u8], relay: bool) -> Result<(String, Vec<Value>)> {
    let hostname = host();
    let public =
        STANDARD.encode(openssl::rsa::Rsa::private_key_from_der(key)?.public_key_to_der()?);
    let chunks = public
        .as_bytes()
        .chunks(200)
        .map(|s| format!("\"{}\"", String::from_utf8_lossy(s)))
        .collect::<Vec<_>>()
        .join(" ");
    let spf = if relay {
        " include:spf.smtp2go.com"
    } else {
        ""
    };
    let mut rows = vec![
        json!({"type":"MX","name":domain,"priority":10,"content":hostname}),
        json!({"type":"TXT","name":domain,"content":format!("\"v=spf1 mx{spf} -all\"")}),
        json!({"type":"TXT","name":format!("glass._domainkey.{domain}"),"content":format!("\"v=DKIM1; k=rsa; p=\" {chunks}")}),
        json!({"type":"TXT","name":format!("_dmarc.{domain}"),"content":"\"v=DMARC1; p=none\""}),
    ];
    let dav_host = std::env::var("GLASS_DAV_HOST")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .unwrap_or_else(|| hostname.clone());
    let dav_host = idna::domain_to_ascii_strict(dav_host.trim().trim_end_matches('.'))
        .map_err(|_| anyhow::anyhow!("Invalid DAV hostname"))?;
    let mut services = vec![
        ("imaps", 993),
        ("submissions", 465),
        ("submission", 587),
        ("caldavs", 443),
        ("carddavs", 443),
    ];
    if engine::discovery::pop3() {
        services.push(("pop3s", 995));
    }
    for (service, port) in services {
        let target = if matches!(service, "caldavs" | "carddavs") {
            &dav_host
        } else {
            &hostname
        };
        rows.push(json!({"type":"SRV","name":format!("_{service}._tcp.{domain}"),"data":{"priority":0,"weight":1,"port":port,"target":target}}));
    }
    for alias in ["autodiscover", "autoconfig"] {
        rows.push(json!({"type":"CNAME","name":format!("{alias}.{domain}"),"content":hostname,"proxied":false}));
    }
    let zone = rows
        .iter()
        .map(|r| {
            let data = &r["data"];
            let kind = field(r, "type");
            let value = match kind {
                "SRV" => format!(
                    "{} {} {} {}.",
                    data["priority"],
                    data["weight"],
                    data["port"],
                    field(data, "target")
                ),
                "MX" => format!("{} {hostname}.", r["priority"]),
                "CNAME" => format!("{hostname}."),
                "TXT" if field(r, "name").starts_with("glass._domainkey.") => {
                    format!("({})", field(r, "content"))
                }
                _ => field(r, "content").to_owned(),
            };
            format!("{}. IN {kind} {value}", field(r, "name"))
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok((zone, rows))
}
pub fn apply(app: &App, u: &User, d: &Value, files: Vec<Upload>) -> Result<Value> {
    let db = engine::store()?;
    let roles = admins(&db)?;
    ensure!(
        u.remote.is_none() && roles.contains(&u.email.to_ascii_lowercase()),
        "protected account"
    );
    let op = field(d, "action");
    let name = field(d, "domain").trim().to_ascii_lowercase();
    match op {
        "dns-detect" => {
            ensure!(
                db.prepare("SELECT 1 FROM domains WHERE name=?")?
                    .exists([&name])?,
                "unknown domain"
            );
            return domains::detect(&name);
        }
        "setup-complete" => {
            db.execute(
                "INSERT OR REPLACE INTO settings VALUES('setup-complete','1')",
                [],
            )?;
            return Ok(json!({"ok":true}));
        }
        "dns-preview" | "dns-apply" => {
            ensure!(op != "dns-apply" || !config::sandbox(), "dns sandbox");
            ensure!(valid_domain(&name), "invalid domain");
            let key: Vec<u8> = db
                .query_row(
                    "SELECT dkim FROM domains WHERE name=? AND enabled",
                    [&name],
                    |r| r.get(0),
                )
                .optional()?
                .context("unknown domain")?;
            let (_, hosting) = records(
                &name,
                &config::open(format!("dkim/{name}").as_bytes(), &key)?,
                engine::outbound::uses_relay(&db, &name)?,
            )?;
            return dns::configure(d, &name, hosting).map_err(|e| match e.to_string().as_str() {
                "dns changed" | "sender missing" => e,
                _ if field(d, "provider") == "godaddy" => anyhow::anyhow!("godaddy"),
                _ => anyhow::anyhow!("cloudflare"),
            });
        }
        "ai-report" => return ai::report(&db),
        "ai-save" => return ai::save(&db, &d["policy"]),
        "activity" => return crate::activity::dashboard(&db, d),
        _ => {}
    }
    let email = field(d, "address").trim().to_ascii_lowercase();
    let id = field(d, "id");
    let description = field(d, "description");

    let mut domains = vec![];
    let mut keys = vec![];
    for row in db
        .prepare("SELECT name,enabled,dkim FROM domains ORDER BY name")?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, bool>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?
    {
        let (domain, enabled, key) = row?;
        let mode = engine::outbound::mode(&db, &domain)?;
        let fallback = engine::outbound::fallback(&db, &domain, &mode)?;
        let zone = if op == "summary" {
            records(
                &domain,
                &config::open(format!("dkim/{domain}").as_bytes(), &key)?,
                mode == "smtp2go" || fallback.is_some(),
            )?
            .0
        } else {
            String::new()
        };
        domains.push(json!({"id":domain,"name":domain,"enable":enabled,"enabled":enabled,"dkim":"RSA 2048","delivery":mode,"fallback":fallback,"zone":zone}));
        keys.push(json!({"domainId":domain,"selector":"glass","stage":"active"}));
    }
    let verify = |domain: &str| -> Result<()> {
        ensure!(
            delivery::sender("smtp-view", domain)?["verified"] == true,
            "relay unverified"
        );
        Ok(())
    };
    let protect = || -> Result<()> {
        ensure!(
            !roles.contains(id)
                && db
                    .prepare("SELECT 1 FROM accounts WHERE email=?")?
                    .exists([id])?,
            "protected account"
        );
        Ok(())
    };
    match op {
        "summary" | "import" => {
            let mut accounts = vec![];
            let mut aliases = db.prepare(
                "SELECT address,EXISTS(
                SELECT 1 FROM enabled_mailboxes m JOIN domain_grants g USING(owner)
                JOIN domains ON name=g.domain AND enabled
                WHERE m.email=aliases.email AND g.domain=substr(address,instr(address,'@')+1))
                FROM aliases WHERE email=?",
            )?;
            let sql="SELECT email,description,quota,
    (SELECT coalesce(sum(length(raw)),0) FROM letters JOIN boxes ON boxes.id=box WHERE boxes.email=a.email),
     (SELECT owner FROM mailbox_owners m WHERE m.email=a.email)
     FROM accounts a ORDER BY email";
            let mut list = db.prepare(sql)?;
            for row in list.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })? {
                let (addr, desc, limit, used, owner) = row?;
                let names = aliases
                    .query_map([&addr], |r| {
                        let a: String = r.get(0)?;
                        Ok(json!({"id":a,"address":a,"enabled":r.get::<_,bool>(1)?}))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                accounts.push(json!({
                   "id":addr,"emailAddress":addr,"@type":"User","address":addr,
                   "disabled":suspended(&db,&addr)?,"owner":owner.as_ref().unwrap_or(&addr),"login":owner.is_none(),"active":ownership::allowed(&db,&addr)?,
                   "description":desc,"role":if roles.contains(&addr){"Admin"}else{"User"},
                   "redirect":db.query_row("SELECT target FROM local_redirects WHERE source=?",[&addr],|r|r.get::<_,String>(0)).optional()?,
                   "aliases":names,"quota":(limit>0).then_some(limit),"used":used
                }));
            }
            if op == "import" {
                return import::run(u, &accounts, d, files);
            }
            let rule = json!({"match":{},"else":"Incoming SMTP"});
            return Ok(json!({
               "acme":domains::status(),
               "setupComplete":db.prepare("SELECT 1 FROM settings WHERE key='setup-complete'")?.exists([])?,"outbound":engine::outbound::enabled(),"host":host(),
               "domains":domains,"users":users(&db,&roles)?,"accounts":accounts,"keys":keys,
               "auth":{"spfFromVerify":rule,"dkimVerify":rule,"dmarcVerify":rule},
               "signing":{"match":{},"else":"Authenticated submission · RSA-SHA256"},
               "providers":decisions::providers(),"sources":import::sources(),
               "sandbox":config::sandbox(),
               "overrides":config::overrides(&db)?,
               "importHosts":config::get("IMPORT_HOSTS")?.split(',').map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>(),
               "oauthRedirect":config::get("OAUTH_REDIRECT_URI")?,
               "credentials":{
                   "GODADDY_PAT":configured("GODADDY_PAT"),
                   "CLOUDFLARE_API_TOKEN":configured("CLOUDFLARE_API_TOKEN"),
                   "GOOGLE_CLIENT_ID":configured("GOOGLE_CLIENT_ID"),
                   "GOOGLE_CLIENT_SECRET":configured("GOOGLE_CLIENT_SECRET"),
                   "MICROSOFT_CLIENT_ID":configured("MICROSOFT_CLIENT_ID"),
                   "MICROSOFT_CLIENT_SECRET":configured("MICROSOFT_CLIENT_SECRET"),
                   "SMTP2GO_API_KEY":configured("SMTP2GO_API_KEY"),
                   "SMTP2GO_USERNAME":configured("SMTP2GO_USERNAME"),
                   "SMTP2GO_PASSWORD":configured("SMTP2GO_PASSWORD"),
                   "TYPESAFE_API_KEY":configured("TYPESAFE_API_KEY"),
                   "OPENAI_API_KEY":configured("OPENAI_API_KEY")
               },
               "smtpApi":configured("SMTP2GO_API_KEY"),
               "smtpUser":configured("SMTP2GO_USERNAME")&&configured("SMTP2GO_PASSWORD")
            }));
        }
        "settings-save" => config::save(&db, &d["values"])?,
        "account-enable" | "account-disable" | "account-delete" => {
            lifecycle(app, &db, &u.email, op, id, d)?
        }
        "account-role" => change_role(&db, id, d["admin"].as_bool().context("invalid admin")?)?,
        "domain-add" => {
            ensure!(valid_domain(&name), "invalid domain");
            ensure!(
                !domains.iter().any(|v| v["name"] == name),
                "duplicate domain"
            );
            if engine::outbound::uses_relay(&db, &name)? {
                verify(&name)?
            }
            engine::domain(&db, &name)?;
        }
        "domain-state" => {
            let enable = d["enabled"].as_bool().context("state")?;
            ensure!(
                enable || !u.email.to_lowercase().ends_with(&format!("@{name}")),
                "own domain"
            );
            if enable && engine::outbound::uses_relay(&db, &name)? {
                verify(&name)?
            }
            ensure!(
                db.execute(
                    "UPDATE domains SET enabled=? WHERE name=?",
                    params![enable, name]
                )? == 1
            );
            if !enable {
                app.sessions.revoke_domain(&name)?;
            }
        }
        "login-add" => add_login(&db, &email, d)?,
        "user-domains" => {
            let grants = requested_domains(d)?;
            if roles.contains(id) {
                ensure!(
                    grants
                        .iter()
                        .any(|domain| id.ends_with(&format!("@{domain}"))),
                    "admin domain"
                );
            }
            ownership::set_domains(&db, id, &grants)?;
        }
        "account-add" => {
            address(&email, &domains)?;
            engine::account(
                &db,
                &email,
                password(d)?,
                description,
                quota(d)?.as_i64().unwrap_or_default(),
            )?;
        }
        "account-edit" => {
            protect()?;
            db.execute(
                "UPDATE accounts SET quota=?,description=? WHERE email=?",
                params![quota(d)?.as_i64().unwrap_or_default(), description, id],
            )?;
        }
        "redirect" => {
            protect()?;
            let target = d
                .get("address")
                .and_then(Value::as_str)
                .context("invalid address")?;
            routes::redirect(&db, id, target)?;
        }
        "alias-add" => {
            if id != u.email {
                protect()?;
            }
            address(&email, &domains)?;
            ensure!(
                !db.prepare("SELECT 1 FROM accounts WHERE email=?1 UNION ALL SELECT 1 FROM login_users WHERE email=?1")?
                    .exists([&email])?, "duplicate address"
            );
            let domain = email.rsplit_once('@').context("invalid address")?.1;
            ensure!(
                db.execute(
                    "INSERT INTO aliases(address,email)
                SELECT ?,m.email FROM enabled_mailboxes m JOIN domain_grants g USING(owner)
                WHERE m.email=? AND g.domain=?",
                    params![email, id, domain]
                )? == 1,
                "alias grant"
            );
        }
        "alias-remove" => {
            if id != u.email {
                protect()?;
            }
            ensure!(
                db.execute(
                    "DELETE FROM aliases WHERE email=? AND address=?",
                    params![id, field(d, "alias")]
                )? == 1
            );
        }
        "password" => {
            // The HTTP handler reauthenticates the acting administrator.
            ensure!(id != u.email, "protected account");
            let hash = engine::hash(password(d)?)?;
            if db.execute(
                "UPDATE login_users SET hash=? WHERE email=?",
                params![hash, id],
            )? == 0
            {
                ensure!(
                    db.execute(
                        "UPDATE accounts SET hash=? WHERE email=?",
                        params![hash, id]
                    )? == 1,
                    "invalid login"
                );
            }
            app.sessions.revoke(id)?;
        }
        "route" => {
            ensure!(domains.iter().any(|v| v["name"] == name), "unknown domain");
            let next = field(d, "mode");
            ensure!(matches!(next, "smtp2go" | "direct"));
            let backup = d
                .get("fallback")
                .map_or(Some(false), Value::as_bool)
                .context("invalid fallback")?;
            if next == "smtp2go" || backup {
                ensure!(
                    configured("SMTP2GO_API_KEY")
                        && configured("SMTP2GO_USERNAME")
                        && configured("SMTP2GO_PASSWORD"),
                    "relay credentials"
                );
                verify(&name)?;
            }
            engine::outbound::set_mode(&db, &name, next, backup)?;
        }
        "smtp-add" | "smtp-view" | "smtp-verify" => {
            ensure!(valid_domain(&name), "invalid domain");
            return delivery::sender(op, &name);
        }
        "queue" => {
            let sql = "SELECT id,sender,length(raw),strftime('%Y-%m-%dT%H:%M:%SZ',created,'unixepoch'),strftime('%Y-%m-%dT%H:%M:%SZ',retry,'unixepoch'),attempts,rcpt FROM spool ORDER BY created,id";
            let rows = db
                .prepare(sql)?
                .query_map([], |r| {
                    let retry = (r.get::<_, u32>(5)? < 12)
                        .then(|| r.get::<_, String>(4))
                        .transpose()?;
                    Ok(json!({
                      "id":r.get::<_,i64>(0)?.to_string(),
                      "returnPath":r.get::<_,String>(1)?,
                      "size":r.get::<_,i64>(2)?,
                      "createdAt":r.get::<_,String>(3)?,
                      "recipient":r.get::<_,String>(6)?,
                      "attempts":r.get::<_,u32>(5)?,
                      "nextRetry":retry
                    }))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            return Ok(Value::Array(rows));
        }
        "queue-retry" => {
            if let Some(id) = d.get("id") {
                let id = id.as_str().context("queue id")?.parse::<i64>()?;
                ensure!(
                    db.execute(
                        "UPDATE spool SET attempts=0,retry=unixepoch() WHERE id=? AND attempts>=12",
                        [id]
                    )? == 1,
                    "message is not held"
                );
            } else {
                db.execute(
                    "UPDATE spool SET attempts=0,retry=unixepoch() WHERE attempts>=12",
                    [],
                )?;
            }
        }
        _ => bail!("unknown operation"),
    }
    Ok(json!({"ok":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grants_persist_and_the_last_enabled_administrator_is_protected() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("../engine/schema.sql"))?;
        db.execute_batch("INSERT INTO domains VALUES('a.test',1,x'00'),('b.test',1,x'00');
          INSERT INTO accounts(email,domain,hash) VALUES('admin@a.test','a.test','x'),('user@b.test','b.test','x');")?;
        seed(&db, "Admin@a.test,unknown@a.test")?;
        assert!(change_role(&db, "admin@a.test", false).is_err());
        change_role(&db, "user@b.test", true)?;
        assert_eq!(postmaster(&db)?.as_deref(), Some("admin@a.test"));
        change_role(&db, "admin@a.test", false)?;
        seed(&db, "admin@a.test")?;
        let tx = db.unchecked_transaction()?;
        assert_eq!(postmaster(&tx)?.as_deref(), Some("user@b.test"));
        tx.commit()?;
        assert_eq!(admins(&db)?, HashSet::from(["user@b.test".to_string()]));
        change_role(&db, "admin@a.test", true)?;
        db.execute("UPDATE domains SET enabled=0 WHERE name='a.test'", [])?;
        assert!(change_role(&db, "user@b.test", false).is_err());
        Ok(())
    }
    #[test]
    fn independent_login_and_domain_grants_are_atomic() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("../engine/schema.sql"))?;
        db.execute_batch("INSERT INTO domains VALUES('a.test',1,x'00'),('b.test',1,x'00');")?;
        let owner = "one@other.test";
        let mut d = json!({"password":"a test password","description":"One","domains":["a.test","missing.test"]});
        assert!(add_login(&db, owner, &d).is_err());
        assert!(users(&db, &HashSet::new())?.is_empty());
        d["domains"] = json!(["a.test"]);
        add_login(&db, owner, &d)?;
        db.execute_batch(
            "INSERT INTO accounts(email,domain,hash) VALUES('child@a.test','a.test','x');
            INSERT INTO mailbox_owners VALUES('child@a.test','one@other.test');",
        )?;
        let entries = users(&db, &HashSet::new())?;
        assert_eq!(
            entries,
            vec![
                json!({"id":owner,"address":owner,"hosted":false,"disabled":false,"domains":["a.test"],"description":"One","role":"User"})
            ]
        );
        seed(&db, "child@a.test")?;
        assert!(admins(&db)?.is_empty());
        assert!(change_role(&db, "child@a.test", true).is_err());
        assert!(ownership::allowed(&db, "child@a.test")?);
        ownership::set_domains(&db, owner, &[])?;
        assert!(!ownership::allowed(&db, "child@a.test")?);
        assert!(requested_domains(&json!({})).is_err());
        Ok(())
    }
    #[test]
    fn native_unicode_local_parts_are_byte_bounded() {
        assert!(valid_local("用户", true));
        assert!("用户@example.org".parse::<lettre::Address>().is_ok());
        assert!(!valid_local("用户", false));
        assert!(!valid_local(&"日".repeat(22), true));
        assert!(!valid_local("a..b", true));
        assert!(!valid_local("a\nb", true));
    }
}
