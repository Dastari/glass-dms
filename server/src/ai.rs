//! One policy for every AI path, including legacy checks and unattended arrival rules.
use super::*;
use serde::{Deserialize, Serialize};
mod ollama;
mod privacy;
mod usage;
pub(crate) use usage::report;

pub fn store() -> Result<Connection> {
    if engine::enabled() {
        engine::store()
    } else {
        db()
    }
}
pub fn initialize() -> Result<()> {
    store()?.execute_batch(include_str!("ai/schema.sql"))?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    pub provider: String,
    us_only: bool,
    automatic: bool,
    bulk: bool,
    exclude_sensitive: bool,
    redact_codes: bool,
    redact_links: bool,
    redact_finance: bool,
    body_limit: usize,
    monthly_limit: u32,
    jev_rate: f64,
    zdr: bool,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            provider: "Off".into(),
            us_only: false,
            automatic: false,
            bulk: false,
            exclude_sensitive: true,
            redact_codes: true,
            redact_links: true,
            redact_finance: true,
            body_limit: 4000,
            monthly_limit: 0,
            jev_rate: 0.042,
            zdr: false,
        }
    }
}

pub fn policy(db: &Connection) -> Result<Policy> {
    if !engine::enabled() && !cfg!(test) {
        let mut p = Policy::default();
        if let Ok(name) = env::var("GLASS_AI_PROVIDER")
            && !name.is_empty()
        {
            p.provider = name;
        }
        return Ok(p);
    }
    let raw: Option<String> = db
        .query_row("SELECT policy FROM ai_policy WHERE id=1", [], |r| r.get(0))
        .optional()?;
    Ok(match raw {
        Some(s) => serde_json::from_str(&s)?,
        None => Policy::default(),
    })
}

pub fn save(db: &Connection, value: &Value) -> Result<Value> {
    let p: Policy =
        serde_json::from_value(value.clone()).map_err(|_| anyhow::anyhow!("invalid AI policy"))?;
    ensure!(
        matches!(
            p.provider.as_str(),
            "Off" | "Jev" | "Ollama" | "OpenAI Decisions"
        ) && p.body_limit <= 12000
            && p.monthly_limit <= 100_000_000
            && (0.0..=1000.0).contains(&p.jev_rate),
        "invalid AI policy"
    );
    let tx = db.unchecked_transaction()?;
    if policy(&tx)?.scope() != p.scope() {
        tx.execute("DELETE FROM ai_consent", [])?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO ai_policy VALUES(1,?)",
        [serde_json::to_string(&p)?],
    )?;
    tx.commit()?;
    Ok(json!({"ok":true}))
}

impl Policy {
    fn region(&self) -> &'static str {
        match self.provider.as_str() {
            "Jev" if self.us_only => "US",
            "Jev" => "Automatic",
            "Ollama" => "Local",
            _ => "Provider default",
        }
    }
    pub fn model(&self) -> String {
        match self.provider.as_str() {
            "Ollama" => ollama::model().unwrap_or_default(),
            "Jev" => "jev-latest".into(),
            "OpenAI Decisions" => "gpt-6-luna".into(),
            _ => String::new(),
        }
    }
    pub fn ready(&self) -> bool {
        match self.provider.as_str() {
            "Jev" => config::get("TYPESAFE_API_KEY").is_ok_and(|s| !s.is_empty()),
            "OpenAI Decisions" => config::get("OPENAI_API_KEY").is_ok_and(|s| !s.is_empty()),
            "Ollama" => ollama::model().is_some(),
            _ => false,
        }
    }
    fn scope(&self) -> String {
        json!([
            self.provider,
            self.region(),
            self.model(),
            self.automatic,
            self.bulk,
            self.exclude_sensitive,
            self.redact_codes,
            self.redact_links,
            self.redact_finance,
            self.body_limit
        ])
        .to_string()
    }
    fn allowed(&self, db: &Connection, owner: &str, mailbox: &str) -> Result<bool> {
        Ok(db
            .prepare("SELECT 1 FROM ai_consent WHERE owner=? AND mailbox=? AND scope=?")?
            .exists(params![owner, mailbox, self.scope()])?)
    }
    fn metadata(&self) -> Value {
        json!({"provider":self.provider,"region":self.region(),"model":self.model(),"scope":self.scope(),"ready":self.ready(),"bodyLimit":self.body_limit,"automatic":self.automatic && self.provider!="OpenAI Decisions","bulk":self.bulk,"excludeSensitive":self.exclude_sensitive,"redactCodes":self.redact_codes,"redactLinks":self.redact_links,"redactFinance":self.redact_finance})
    }
}
fn scope(db: &Connection, u: &User) -> Result<(String, String)> {
    if engine::enabled() {
        behaviour::scope(db, u)
    } else {
        Ok((u.email.clone(), u.owner.clone()))
    }
}

// A replacement API key may represent a different provider account.
pub fn credentials_changed(db: &Connection, provider: &str) -> Result<()> {
    if !db
        .prepare("SELECT 1 FROM sqlite_schema WHERE name='ai_policy'")?
        .exists([])?
    {
        return Ok(());
    }
    if provider == "Jev" {
        db.execute(
            "UPDATE ai_policy SET policy=json_set(policy,'$.zdr',json('false'))",
            [],
        )?;
    }
    db.execute(
        "DELETE FROM ai_consent WHERE json_extract(scope,'$[0]')=?",
        [provider],
    )?;
    Ok(())
}

pub fn forget_link(db: &Connection, owner: &str, email: &str, protocol: &str) -> Result<()> {
    // Remote mailbox identity includes the upstream host and username. Remove
    // any previous grants for this address even if the link no longer loads.
    db.execute(
        "DELETE FROM ai_consent WHERE owner=? AND CASE WHEN json_valid(mailbox) THEN
        json_extract(mailbox,'$[0]')='provider' AND json_extract(mailbox,'$[2]')=?
        AND json_extract(mailbox,'$[3]')=? ELSE 0 END",
        params![owner, protocol, email],
    )?;
    Ok(())
}

pub fn mailbox(session: &links::Session, d: &Value) -> Result<Response> {
    let Ok(u) = links::settings_target(session, d) else {
        return Ok(error(403, "Reconnect the selected mailbox."));
    };
    let db = store()?;
    let (owner, mailbox) = scope(&db, &u)?;
    if owner != session.primary.email {
        return Ok(error(403, "Only the mailbox owner can enable analysis."));
    }
    let p = policy(&db)?;
    if let Some(enabled) = d["enabled"].as_bool() {
        if enabled {
            if !p.ready() || d["scope"] != p.scope() {
                return Ok(error(
                    409,
                    "AI settings changed. Review them before enabling analysis.",
                ));
            }
            db.execute(
                "INSERT OR REPLACE INTO ai_consent VALUES(?,?,?)",
                params![owner, mailbox, p.scope()],
            )?;
        } else {
            db.execute(
                "DELETE FROM ai_consent WHERE owner=? AND mailbox=?",
                params![owner, mailbox],
            )?;
        }
    }
    let mut result = p.metadata();
    result["enabled"] = json!(p.allowed(&db, &owner, &mailbox)?);
    Ok(Json(result).into_response())
}

#[derive(Debug)]
pub struct Block(pub &'static str);
impl std::fmt::Display for Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Block {}
pub const SENSITIVE: &str = "Skipped by the sensitive message filter.";
pub fn refusal(err: &anyhow::Error) -> Option<Response> {
    err.downcast_ref::<Block>().map(|e| error(409, e.0))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Manual,
    Bulk,
    AutomaticRules,
    ManualRules,
    BulkRules,
}
impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::Bulk => "Bulk",
            Self::AutomaticRules => "Automatic rules",
            Self::ManualRules => "Manual rules",
            Self::BulkRules => "Bulk rules",
        }
    }
    fn check(self, p: &Policy) -> Result<()> {
        if self == Self::AutomaticRules {
            ensure!(p.automatic, Block("Automatic AI rules are disabled."));
        }
        if matches!(self, Self::Bulk | Self::BulkRules) {
            ensure!(
                p.bulk,
                Block("Bulk AI processing is disabled by the administrator.")
            );
        }
        if matches!(
            self,
            Self::AutomaticRules | Self::ManualRules | Self::BulkRules
        ) {
            ensure!(
                matches!(p.provider.as_str(), "Jev" | "Ollama"),
                Block("This provider does not support AI rules.")
            );
        }
        Ok(())
    }
}

pub struct Access<'a> {
    db: &'a Connection,
    owner: &'a str,
    mailbox: &'a str,
    pub policy: Policy,
    kind: Kind,
}
impl<'a> Access<'a> {
    pub fn authorize(
        db: &'a Connection,
        owner: &'a str,
        mailbox: &'a str,
        kind: Kind,
    ) -> Result<Self> {
        let p = policy(db)?;
        ensure!(
            p.ready(),
            Block("AI processing is off or the provider is unavailable.")
        );
        ensure!(
            p.allowed(db, owner, mailbox)?,
            Block("Enable AI processing in Mailbox settings first.")
        );
        kind.check(&p)?;
        Ok(Self {
            db,
            owner,
            mailbox,
            policy: p,
            kind,
        })
    }
    pub fn screen(&self, raw: &[u8]) -> Result<()> {
        if self.policy.exclude_sensitive && privacy::sensitive(raw)? {
            self.note("excluded")?;
            bail!(Block(SENSITIVE));
        }
        Ok(())
    }
    pub fn sample(&self, value: Value) -> Result<Value> {
        privacy::sample(&self.policy, value)
    }
    pub fn send<T>(
        &self,
        request: Value,
        timeout: Duration,
        parse: impl FnOnce(Value) -> Result<T>,
    ) -> Result<T> {
        let p = &self.policy;
        let (url, token, body) = match p.provider.as_str() {
            "Jev" => (
                if p.us_only {
                    "https://api.us.typesafe.ai/v1/systemone"
                } else {
                    "https://api.typesafe.ai/v1/systemone"
                },
                Some(config::get("TYPESAFE_API_KEY")?),
                request,
            ),
            "OpenAI Decisions" => (
                "https://api.openai.com/v1/decisions",
                Some(config::get("OPENAI_API_KEY")?),
                request,
            ),
            "Ollama" => (
                "http://ollama:11434/api/chat",
                None,
                ollama::request(&p.model(), request)?,
            ),
            _ => bail!(Block("AI is disabled.")),
        };
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(timeout)
            .build()?;
        let mut post = client.post(url).json(&body);
        if let Some(key) = token {
            ensure!(!key.is_empty(), Block("Missing AI credentials."));
            post = post.bearer_auth(key);
        }
        self.meter(
            || {
                use std::io::Read;
                let response = post.send().map_err(|_| "Connection or timeout")?;
                if !response.status().is_success() {
                    return Err(match response.status().as_u16() {
                        401 | 403 => "Credentials rejected",
                        402 => "Check credits",
                        429 => "Rate or credit limit",
                        _ => "Provider error",
                    });
                }
                serde_json::from_reader(response.take(1024 * 1024)).map_err(|_| "Invalid response")
            },
            parse,
        )
    }
}
pub fn for_user<T>(u: &User, kind: Kind, f: impl FnOnce(&Access) -> Result<T>) -> Result<T> {
    let db = store()?;
    let (owner, mailbox) = scope(&db, u)?;
    f(&Access::authorize(&db, &owner, &mailbox, kind)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn database() -> Result<Connection> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("ai/schema.sql"))?;
        Ok(db)
    }
    fn grant<'a>(db: &'a Connection, p: Policy) -> Result<Access<'a>> {
        save(db, &json!(p))?;
        db.execute(
            "INSERT INTO ai_consent VALUES('owner','inbox',?)",
            [p.scope()],
        )?;
        Ok(Access {
            db,
            owner: "owner",
            mailbox: "inbox",
            policy: p,
            kind: Kind::Manual,
        })
    }
    #[test]
    fn mode_permissions_are_independent() -> Result<()> {
        let mut p = Policy {
            provider: "Jev".into(),
            ..Default::default()
        };
        Kind::ManualRules.check(&p)?;
        assert!(Kind::Bulk.check(&p).is_err());
        assert!(Kind::BulkRules.check(&p).is_err());
        assert!(Kind::AutomaticRules.check(&p).is_err());
        p.bulk = true;
        Kind::BulkRules.check(&p)?;
        assert!(Kind::AutomaticRules.check(&p).is_err());
        p.automatic = true;
        Kind::AutomaticRules.check(&p)?;
        p.provider = "OpenAI Decisions".into();
        Kind::Manual.check(&p)?;
        assert!(Kind::ManualRules.check(&p).is_err());
        assert!(Kind::AutomaticRules.check(&p).is_err());
        Ok(())
    }
    #[test]
    fn consent_and_metering() -> Result<()> {
        let db = database()?;
        let mut p = policy(&db)?;
        assert_eq!(p.provider, "Off");
        assert!(!p.automatic && !p.bulk);
        assert!(Access::authorize(&db, "owner", "inbox", Kind::Manual).is_err());
        p.provider = "Jev".into();
        p.us_only = true;
        p.monthly_limit = 2;
        let a = grant(&db, p.clone())?;
        assert!(!p.allowed(&db, "other", "inbox")?);
        assert!(!p.allowed(&db, "owner", "other")?);
        a.meter(||Ok(json!({"usage":{"input_tokens":1000,"output_tokens":20},"private":"never retain"})),|_|Ok(()))?;
        a.note("cached")?;
        assert!(a.meter(|| Err("Check credits"), Ok).is_err());
        assert!(a.meter(|| panic!("over budget"), Ok).is_err());
        let report = report(&db)?;
        assert!(!report.to_string().contains("never retain"));
        let row = &report["usage"][0];
        assert_eq!(row["requests"], 2);
        assert_eq!(row["cached"], 1);
        assert_eq!(row["limited"], 1);
        assert_eq!(row["failed"], 1);
        assert_eq!(row["completed"], 1);
        assert_eq!(row["unknown"], 1);
        assert_eq!(row["output"], 20);
        assert!((row["usd"].as_f64().unwrap() - 0.0000462).abs() < 1e-12);
        db.execute("UPDATE ai_usage SET day='2020-01-01'", [])?;
        assert!(
            a.meter::<()>(|| Ok(json!({})), |_| bail!("bad response"))
                .is_err()
        );
        assert_eq!(report_for_test(&db)?["failed"], 1);
        p.us_only = false;
        save(&db, &json!(p))?;
        assert!(!p.allowed(&db, "owner", "inbox")?);
        assert!(a.meter(|| panic!("stale permission"), Ok).is_err());
        Ok(())
    }
    fn report_for_test(db: &Connection) -> Result<Value> {
        Ok(report(db)?["usage"][0].take())
    }
    #[test]
    fn revokes_grants_on_account_changes() -> Result<()> {
        let db = database()?;
        let p = Policy {
            provider: "Jev".into(),
            zdr: true,
            ..Default::default()
        };
        grant(&db, p.clone())?;
        let remote = json!([
            "provider",
            "owner",
            "imap",
            "test@example.org",
            "host",
            "user"
        ])
        .to_string();
        db.execute(
            "INSERT INTO ai_consent VALUES('owner',?,?)",
            params![remote, p.scope()],
        )?;
        forget_link(&db, "owner", "test@example.org", "pop")?;
        assert!(p.allowed(&db, "owner", &remote)?);
        forget_link(&db, "owner", "test@example.org", "imap")?;
        assert!(!p.allowed(&db, "owner", &remote)?);
        credentials_changed(&db, "OpenAI Decisions")?;
        assert!(p.allowed(&db, "owner", "inbox")? && policy(&db)?.zdr);
        credentials_changed(&db, "Jev")?;
        assert!(!p.allowed(&db, "owner", "inbox")? && !policy(&db)?.zdr);
        Ok(())
    }
    #[test]
    fn filters_before_sending() -> Result<()> {
        let db = database()?;
        let a = grant(
            &db,
            Policy {
                provider: "Jev".into(),
                ..Default::default()
            },
        )?;
        a.screen(b"Subject: Dinner\r\n\r\nHello!")?;
        for msg in [
            "Your login code",
            "Please reset your password",
            "Confidential",
            "Your one-time PIN",
        ] {
            assert!(
                a.screen(format!("Subject: {msg}\r\n\r\n150497").as_bytes())
                    .is_err()
            );
        }
        let sample=a.sample(json!({"body":"😀".repeat(12000),"subject":"OTP: aBc459 https://example.org/secret","attachment":"4111 1111 1111 1111","cc":"123456"}))?;
        assert_eq!(sample["body"].as_str().unwrap().chars().count(), 4000);
        assert_eq!(sample["subject"], "[code] [link]");
        assert_eq!(sample["attachment"], "[financial ID]");
        assert_eq!(sample["cc"], "[code]");
        let report = report(&db)?;
        assert_eq!(report["usage"][0]["excluded"], 4);
        assert_eq!(report["usage"][0]["requests"], 0);
        Ok(())
    }
    #[test]
    fn body_opt_out_and_invalid_settings() -> Result<()> {
        let db = database()?;
        let mut p = Policy {
            provider: "Jev".into(),
            body_limit: 0,
            ..Default::default()
        };
        let a = grant(&db, p.clone())?;
        assert_eq!(
            a.sample(json!({"body":"private text","subject":"Meeting"}))?,
            json!({"body":"","subject":"Meeting"})
        );
        p.body_limit = 12001;
        assert!(save(&db, &json!(p)).is_err());
        p.body_limit = 0;
        p.provider = "unknown".into();
        assert!(save(&db, &json!(p)).is_err());
        assert!(a.policy.allowed(&db, "owner", "inbox")?);
        Ok(())
    }
    #[test]
    fn local_format_and_usage() -> Result<()> {
        let body = ollama::request(
            "test",
            json!({"questions":{"category":{"type":"choice","criteria":{"work":"Work"}},"spam":{"type":"noul"}}}),
        )?;
        assert_eq!(
            body["format"]["properties"]["category"]["properties"]["choice"]["enum"],
            json!(["work"])
        );
        assert_eq!(body["stream"], false);
        let db = database()?;
        let a = grant(
            &db,
            Policy {
                provider: "Ollama".into(),
                ..Default::default()
            },
        )?;
        let v=a.meter(||Ok(json!({"message":{"content":"{\"spam\":{\"noul\":0.4}}"},"prompt_eval_count":100,"eval_count":5})),Ok)?;
        assert_eq!(v["answers"]["spam"]["noul"], 0.4);
        assert_eq!(report_for_test(&db)?["input"], 100);
        assert_eq!(report_for_test(&db)?["usd"], 0.0);
        Ok(())
    }
}
