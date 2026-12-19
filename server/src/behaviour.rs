use super::*;

#[derive(Default)]
pub(crate) struct Rules {
    pub custom: Vec<rule_eval::Rule>,
    pub(crate) revision: i64,
    pub move_blocked: bool,
    pub move_spam: bool,
    pub delete_blocked: bool,
    local: HashMap<String, i64>,
    global: HashMap<String, i64>,
    safe: Vec<(String, bool)>,
}

impl Rules {
    pub fn blocked(&self, raw: &[u8]) -> bool {
        self.blocked_since(raw, i64::MAX)
    }
    pub fn blocked_since(&self, raw: &[u8], received: i64) -> bool {
        if self.local.is_empty() && self.global.is_empty() {
            return false;
        }
        let Some(msg) = mail_parser::MessageParser::default().parse_headers(raw) else {
            return false;
        };
        msg.from().is_some_and(|from| {
            from.iter().filter_map(|item| item.address()).any(|s| {
                let addr = engine::canonical(s);
                [&self.local, &self.global]
                    .iter()
                    .any(|list| list.get(&addr).is_some_and(|since| *since <= received))
            })
        })
    }
    pub fn destination<'a>(&self, raw: &[u8], default: &'a str) -> Option<&'a str> {
        if (self.move_blocked || self.delete_blocked) && self.blocked(raw) {
            return (!self.delete_blocked).then_some("Junk");
        }
        Some(default)
    }
    fn data(&self) -> Value {
        let mut blocked = vec![];
        for (global, addresses) in [(false, &self.local), (true, &self.global)] {
            let mut sorted = addresses.keys().collect::<Vec<_>>();
            sorted.sort_unstable();
            blocked.extend(
                sorted
                    .into_iter()
                    .map(|address| json!({"address":address,"global":global})),
            );
        }
        let safe = self
            .safe
            .iter()
            .map(|(address, global)| json!({"address":address,"global":global}))
            .collect::<Vec<_>>();
        json!({"safe":safe,"rules":self.custom,"revision":self.revision,"moveBlocked":self.move_blocked,"moveSpam":self.move_spam,"deleteBlocked":self.delete_blocked,"blocked":blocked})
    }
}

fn safe_value(value: &str) -> Option<String> {
    let value = value.trim();
    if value.len() > 320 || value.chars().any(char::is_control) {
        return None;
    }
    if value.contains('@') {
        let address = engine::canonical(value);
        address.parse::<lettre::Address>().ok()?;
        return Some(address);
    }
    let domain = idna::domain_to_ascii_strict(value)
        .ok()?
        .to_ascii_lowercase();
    (domain.contains('.') && !domain.ends_with('.')).then_some(domain)
}

// Consult the account's existing VIP list before constructing any AI request.
fn trusted_sender(
    db: &Connection,
    owner: &str,
    mailbox: &str,
    cache: &Connection,
    account: &str,
    raw: &[u8],
) -> Result<bool> {
    let m = mail_parser::MessageParser::default()
        .parse_headers(raw)
        .context("headers")?;
    for from in m
        .from()
        .into_iter()
        .flat_map(|f| f.iter())
        .filter_map(|a| a.address())
    {
        let addr = engine::canonical(from);
        let domain = addr.rsplit_once('@').map_or("", |(_, d)| d);
        let vip = cache
            .prepare_cached("SELECT 1 FROM vip_senders WHERE account=? AND address=?")?
            .exists(params![account, addr])?;
        let safe = db
            .prepare_cached("SELECT 1 FROM safe_senders WHERE owner=? AND mailbox IN ('',?) AND address IN (?,?)")?
            .exists(params![owner, mailbox, addr, domain])?;
        if vip || safe {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn automatic(
    rules: &[rule_eval::Rule],
    db: &Connection,
    owner: &str,
    mailbox: &str,
    cache: &Connection,
    account: &str,
    raw: &[u8],
) -> Result<Vec<rule_eval::Action>> {
    if !trusted_sender(db, owner, mailbox, cache, account, raw)? {
        // An unavailable provider must never hold up delivery or suppress unrelated rules.
        if let Ok(actions) = ai::Access::authorize(db, owner, mailbox, ai::Kind::AutomaticRules)
            .and_then(|a| rule_eval::authorized(rules, raw, &a))
        {
            return Ok(actions);
        }
    }
    local_only(rules, raw)
}

fn local_only(rules: &[rule_eval::Rule], raw: &[u8]) -> Result<Vec<rule_eval::Action>> {
    let local = rules
        .iter()
        .filter(|r| !r.uses_ai())
        .cloned()
        .collect::<Vec<_>>();
    rule_eval::evaluate(&local, raw)
}
pub fn manual(
    u: &User,
    rules: &Rules,
    cache: &Connection,
    raw: &[u8],
    kind: ai::Kind,
) -> Result<Vec<rule_eval::Action>> {
    if !rules.custom.iter().any(|r| r.enabled && r.uses_ai()) {
        return rule_eval::evaluate(&rules.custom, raw);
    }
    let db = engine::store()?;
    let (owner, mailbox) = scope(&db, u)?;
    if trusted_sender(&db, &owner, &mailbox, cache, &u.owner, raw)? {
        return local_only(&rules.custom, raw);
    }
    ai::for_user(u, kind, |access| {
        rule_eval::authorized(&rules.custom, raw, access)
    })
}

pub(crate) fn incoming(
    u: &User,
    rules: &Rules,
    cache: &Connection,
    raw: &[u8],
) -> Result<Vec<rule_eval::Action>> {
    if !rules.custom.iter().any(|r| r.enabled && r.uses_ai()) {
        return rule_eval::evaluate(&rules.custom, raw);
    }
    let db = engine::store()?;
    let (owner, mailbox) = scope(&db, u)?;
    automatic(&rules.custom, &db, &owner, &mailbox, cache, &u.owner, raw)
}

fn hosted_owner(db: &Connection, email: &str) -> Result<String> {
    Ok(db
        .query_row(
            "SELECT owner FROM mailbox_owners WHERE email=?",
            [email],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_else(|| email.into()))
}

pub(crate) fn scope(db: &Connection, u: &User) -> Result<(String, String)> {
    if u.remote.is_some() {
        // User::scope binds the provider identity to the primary login.
        let identity: Value = serde_json::from_str(&u.owner)?;
        let primary: Value = serde_json::from_str(identity[1].as_str().context("login")?)?;
        return Ok((
            primary[2].as_str().context("owner")?.into(),
            u.owner.clone(),
        ));
    }
    Ok((
        hosted_owner(db, &u.email)?,
        if u.protocol == "pop" {
            format!("pop:{}", u.email)
        } else {
            u.email.clone()
        },
    ))
}

fn read(db: &Connection, owner: &str, mailbox: &str) -> Result<Rules> {
    let mut rules = db.query_row("SELECT move_blocked,move_spam,delete_blocked FROM mailbox_behaviour WHERE owner=? AND mailbox=?",params![owner,mailbox],|r| Ok(Rules{move_blocked:r.get(0)?,move_spam:r.get(1)?,delete_blocked:r.get(2)?,..Default::default()})).optional()?.unwrap_or_default();
    if let Some((revision, config)) = db
        .query_row(
            "SELECT revision,config FROM arrival_rules WHERE owner=? AND mailbox=?",
            params![owner, mailbox],
            |row| Ok((row.get(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?
    {
        rules.custom = serde_json::from_str(&config)?;
        rules.revision = revision;
    }
    rules.safe=db.prepare("SELECT address, mailbox='' FROM safe_senders WHERE owner=? AND mailbox IN ('',?) ORDER BY address")?.query_map(params![owner,mailbox],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut stmt = db.prepare_cached(
        "SELECT mailbox,address,created FROM blocked_senders WHERE owner=? AND mailbox IN ('',?)",
    )?;
    let mut rows = stmt.query(params![owner, mailbox])?;
    while let Some(r) = rows.next()? {
        let set = if r.get_ref(0)?.as_str()?.is_empty() {
            &mut rules.global
        } else {
            &mut rules.local
        };
        set.insert(r.get(1)?, r.get(2)?);
    }
    Ok(rules)
}

pub(crate) fn rules(u: &User) -> Result<Rules> {
    if !engine::enabled() {
        return Ok(Rules::default());
    }
    let db = engine::store()?;
    let (owner, mailbox) = scope(&db, u)?;
    read(&db, &owner, &mailbox)
}

pub(crate) fn delivery<'a>(
    db: &Connection,
    email: &str,
    raw: &[u8],
    default: &'a str,
) -> Result<Option<&'a str>> {
    let owner = hosted_owner(db, email)?;
    Ok(read(db, &owner, email)?.destination(raw, default))
}

fn usage(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"messages":r.get::<_,i64>(0)?,"bytes":r.get::<_,i64>(1)?,"quota":r.get::<_,i64>(2)?,"unread":r.get::<_,i64>(3)?}),
    )
}

pub(crate) fn handle(session: &links::Session, input: &Value) -> Result<Response> {
    let Ok(u) = links::settings_target(session, input) else {
        return Ok(error(403, "Reconnect the selected mailbox."));
    };
    if input["action"] == "usage" {
        let hosted = u.remote.is_none() && u.protocol == "imap";
        let data = if hosted {
            engine::store()?.query_row(r"SELECT count(l.id),coalesce(sum(length(l.raw)),0),a.quota,count(l.id) FILTER(WHERE instr(' '||lower(l.flags)||' ',' \seen ')=0) FROM accounts a LEFT JOIN boxes b ON a.email=b.email LEFT JOIN letters l ON b.id=l.box WHERE a.email=? GROUP BY a.email",[&u.email],usage)?
        } else {
            storage::account(&u.owner)?.query_row("SELECT count(*),coalesce(sum(length(raw)),0),0,count(*) FILTER(WHERE NOT json_extract(summary,'$.seen')) FROM messages WHERE account=?",[&u.owner],usage)?
        };
        return Ok(Json(data).into_response());
    }
    if input["action"] == "rule-folders" {
        let folders = mail::folders(&u, &storage::account(&u.owner)?)?;
        let names = folders
            .iter()
            .filter(|f| f["role"] != "special")
            .map(|f| field(f, "name"))
            .collect::<Vec<_>>();
        return Ok(Json(json!(names)).into_response());
    }
    let db = engine::store()?;
    let (owner, mailbox) = scope(&db, &u)?;
    if owner != session.primary.email {
        return Ok(error(
            403,
            "Only the mailbox owner can manage delivery rules.",
        ));
    }
    let action = field(input, "action");
    match action {
        "get" => (),
        "rules" => {
            let Ok(custom) = serde_json::from_value::<Vec<rule_eval::Rule>>(input["rules"].clone())
            else {
                return Ok(error(400, "Invalid mailbox rules."));
            };
            if let Err(e) = rule_eval::validate(&custom) {
                return Ok(error(400, &e.to_string()));
            }
            let current = read(&db, &owner, &mailbox)?;
            if Some(current.revision) != input["revision"].as_i64() {
                return Ok(error(409, "Rules changed. Reload the mailbox settings."));
            }
            let active = custom.iter().any(|r| r.enabled);
            if custom.iter().any(|r| r.enabled && r.uses_ai())
                && !decisions::providers()
                    .iter()
                    .any(|name| matches!(name.as_str(), "Jev" | "Ollama"))
            {
                return Ok(error(
                    400,
                    "Ask your administrator to enable GlassAI before using this rule.",
                ));
            }
            let targets = custom
                .iter()
                .filter(|r| r.enabled)
                .flat_map(|r| r.targets())
                .collect::<Vec<_>>();
            let Ok(grants) = rule_grants::prepare(session, &owner, &mailbox, &targets) else {
                return Ok(error(
                    403,
                    "Choose a different, connected destination mailbox with access to that folder.",
                ));
            };
            if active && mail::incoming::baseline(&u).is_err() {
                return Ok(error(
                    409,
                    "Cannot check the Inbox. Reconnect before enabling rules.",
                ));
            }
            let tx = db.unchecked_transaction()?;
            if tx.execute("INSERT INTO arrival_rules VALUES(?1,?2,?3+1,?4,?5) ON CONFLICT(owner,mailbox) DO UPDATE SET revision=excluded.revision,config=excluded.config,active=excluded.active WHERE revision=?3",params![owner,mailbox,current.revision,serde_json::to_string(&custom)?,active])?!=1 {
                return Ok(error(409,"Rules changed. Reload the mailbox settings."));
            }
            rule_grants::save(&tx, &owner, &mailbox, &grants)?;
            tx.commit()?;
        }
        "save" => {
            let (Some(m), Some(s), Some(d)) = (
                input["moveBlocked"].as_bool(),
                input["moveSpam"].as_bool(),
                input["deleteBlocked"].as_bool(),
            ) else {
                return Ok(error(400, "Choose valid mailbox rules."));
            };
            if m && d {
                return Ok(error(400, "Choose one action for blocked mail."));
            }
            let old = read(&db, &owner, &mailbox)?;
            if (m || d)
                && (m, d) != (old.move_blocked, old.delete_blocked)
                && mail::incoming::baseline(&u).is_err()
            {
                return Ok(error(
                    409,
                    "Could not identify new mail safely. Reconnect this mailbox and check IMAP UID support.",
                ));
            }
            db.execute(
                "INSERT OR REPLACE INTO mailbox_behaviour VALUES(?,?,?,?,?)",
                params![owner, mailbox, m, s, d],
            )?;
        }
        "trust" | "untrust" => {
            let Some(global) = input["global"].as_bool() else {
                return Ok(error(400, "Choose a sender scope."));
            };
            let Some(value) = safe_value(field(input, "address")) else {
                return Ok(error(
                    400,
                    "Enter an email address or a domain such as example.org.",
                ));
            };
            let sql = if action == "trust" {
                "INSERT OR IGNORE INTO safe_senders VALUES(?,?,?)"
            } else {
                "DELETE FROM safe_senders WHERE owner=? AND mailbox=? AND address=?"
            };
            db.execute(
                sql,
                params![owner, if global { "" } else { &mailbox }, value],
            )?;
        }
        "block" | "unblock" => {
            let address = engine::canonical(field(input, "address").trim());
            let Some(global) = input["global"].as_bool() else {
                return Ok(error(400, "Choose a block scope."));
            };
            if address.len() > 320
                || address.chars().any(char::is_control)
                || address.parse::<lettre::Address>().is_err()
            {
                return Ok(error(400, "Enter a valid email address."));
            }
            let sql = if action == "block" {
                "INSERT OR IGNORE INTO blocked_senders(owner,mailbox,address) VALUES(?,?,?)"
            } else {
                "DELETE FROM blocked_senders WHERE owner=? AND mailbox=? AND address=?"
            };
            db.execute(
                sql,
                params![owner, if global { "" } else { &mailbox }, address],
            )?;
        }
        _ => return Ok(error(400, "Invalid behaviour action.")),
    }
    if matches!(action, "save" | "trust" | "untrust" | "block" | "unblock") {
        engine::log(&db, &u.email, "Mailbox settings changed", action, 0);
    }
    let mut data = read(&db, &owner, &mailbox)?.data();
    if u.protocol == "pop" || u.remote.is_none() {
        let folders = if u.protocol == "pop" {
            mail::folders(&u, &storage::account(&u.owner)?)?
        } else {
            mail::folders::hosted(&db, &u.email)?
        };
        data["ruleFolders"] = json!(
            folders
                .iter()
                .map(|f| field(f, "name"))
                .filter(|n| !n.eq_ignore_ascii_case("INBOX"))
                .collect::<Vec<_>>()
        );
    }
    Ok(Json(data).into_response())
}

#[test]
fn block_scope_address_and_delivery() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("engine/schema.sql"))?;
    db.execute_batch(
        "INSERT INTO domains(name,dkim) VALUES('test',X'00');
      INSERT INTO accounts(email,domain,hash) VALUES('child@test','test','x');
      INSERT INTO mailbox_owners VALUES('child@test','owner@test');
      INSERT INTO mailbox_behaviour VALUES('owner@test','child@test',1,0,0);
      INSERT INTO mailbox_behaviour VALUES('owner@test','owner@test',0,1,1);
      INSERT INTO blocked_senders VALUES('owner@test','child@test','bad@example.org',10);",
    )?;
    let raw = b"From: Person <Bad@EXAMPLE.org>\r\nSubject: Sample\r\n\r\nBody";
    let local = read(&db, "owner@test", "child@test")?;
    assert!(!local.blocked_since(raw, 9));
    assert!(local.blocked_since(raw, 11));
    assert_eq!(delivery(&db, "child@test", raw, "INBOX")?, Some("Junk"));
    assert_eq!(delivery(&db, "owner@test", raw, "INBOX")?, Some("INBOX"));
    assert_eq!(
        delivery(
            &db,
            "child@test",
            b"From: \"bad@example.org\" <good@example.org>\r\n\r\n",
            "INBOX"
        )?,
        Some("INBOX")
    );
    db.execute(
        "INSERT INTO blocked_senders VALUES('owner@test','','bad@example.org',11)",
        [],
    )?;
    assert_eq!(delivery(&db, "owner@test", raw, "INBOX")?, None);
    assert_eq!(delivery(&db, "child@test", raw, "INBOX")?, Some("Junk"));
    assert_eq!(delivery(&db, "other@test", raw, "INBOX")?, Some("INBOX"));
    assert_eq!(
        read(&db, "owner@test", "child@test")?.data()["blocked"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    Ok(())
}

#[cfg(test)]
mod trust_tests {
    use super::*;
    #[test]
    fn trust_is_scoped_and_keeps_local_rules() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("engine/schema.sql"))?;
        let cache = Connection::open_in_memory()?;
        cache.execute_batch(include_str!("schema.sql"))?;
        let raw = b"From: Person <Alice@EXAMPLE.org>\r\nSubject: Hello\r\n\r\nbody";
        let trusted =
            |owner: &str, mailbox: &str| trusted_sender(&db, owner, mailbox, &cache, owner, raw);
        db.execute(
            "INSERT INTO safe_senders VALUES ('user','one','example.org')",
            [],
        )?;
        assert!(trusted("user", "one")?);
        assert!(!trusted("user", "two")?);
        assert!(!trusted("another", "one")?);
        assert!(!trusted_sender(
            &db,
            "user",
            "one",
            &cache,
            "user",
            b"From: alice@sub.example.org\r\n\r\n"
        )?);
        db.execute(
            "INSERT INTO safe_senders VALUES ('user','','alice@example.org')",
            [],
        )?;
        assert!(trusted("user", "two")?);
        cache.execute(
            "INSERT INTO vip_senders VALUES ('another','alice@example.org')",
            [],
        )?;
        assert!(trusted("another", "two")?);
        assert!(!trusted("third", "two")?);
        let rules: Vec<rule_eval::Rule> = serde_json::from_value(json!([
            {"name":"Ask","enabled":true,"match":"all","conditions":[],"question":"Games?","branches":[
                {"answer":"Yes","threshold":80,"actions":[{"kind":"delete","folder":""}]},
                {"answer":"No","threshold":0,"actions":[]}]},
            {"name":"Local","enabled":true,"match":"all","conditions":[],"question":"","branches":[
                {"answer":"","threshold":0,"actions":[{"kind":"flag","folder":""}]}]}
        ]))?;
        db.execute_batch(include_str!("ai/schema.sql"))?;
        // Untrusted mail still gets local processing with AI off.
        let ordinary = automatic(&rules, &db, "third", "two", &cache, "third", raw)?;
        assert_eq!(ordinary.len(), 1);
        assert_eq!(ordinary[0].kind, "flag");
        assert_eq!(ai::report(&db)?["usage"], json!([]));
        let actions = automatic(&rules, &db, "another", "two", &cache, "another", raw)?;
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].kind, "flag");
        assert_eq!(safe_value(" Example.ORG ").as_deref(), Some("example.org"));
        assert!(safe_value("*.example.org").is_none());
        assert!(safe_value("not an email@").is_none());
        Ok(())
    }
}
