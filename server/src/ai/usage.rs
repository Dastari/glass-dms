use super::*;

const LIMIT: &str =
    "Monthly AI request limit reached. It resets on the first day of the month (UTC).";
fn month_count(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT coalesce(sum(requests),0) FROM ai_usage WHERE day>=date('now','start of month')",
        [],
        |r| r.get(0),
    )?)
}
impl Access<'_> {
    // Claim capacity in a short write transaction. No database lock spans HTTP.
    fn record(&self, event: &str) -> Result<String> {
        let tx = rusqlite::Transaction::new_unchecked(
            self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let p = &self.policy;
        ensure!(
            policy(&tx)? == *p && p.allowed(&tx, self.owner, self.mailbox)?,
            Block("AI settings changed. Review mailbox consent.")
        );
        let day: String = tx.query_row("SELECT date('now')", [], |r| r.get(0))?;
        let limited = event == "request"
            && p.monthly_limit > 0
            && month_count(&tx)? >= i64::from(p.monthly_limit);
        tx.execute(
            "INSERT INTO ai_usage(day,provider,region,kind,requests,excluded,cached,limited)
            VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(day,provider,region,kind) DO UPDATE SET
            requests=requests+excluded.requests, excluded=ai_usage.excluded+excluded.excluded,
            cached=cached+excluded.cached, limited=limited+excluded.limited",
            params![
                day,
                p.provider,
                p.region(),
                self.kind.label(),
                event == "request" && !limited,
                event == "excluded",
                event == "cached",
                limited
            ],
        )?;
        tx.execute(
            "DELETE FROM ai_usage WHERE day<date('now','start of month','-12 months')",
            [],
        )?;
        tx.commit()?;
        ensure!(!limited, Block(LIMIT));
        Ok(day)
    }
    pub fn note(&self, event: &str) -> Result<()> {
        self.record(event).map(|_| ())
    }
    pub(super) fn meter<T>(
        &self,
        send: impl FnOnce() -> std::result::Result<Value, &'static str>,
        parse: impl FnOnce(Value) -> Result<T>,
    ) -> Result<T> {
        let day = self.record("request")?;
        let p = &self.policy;
        let response = send();
        let mut input = None;
        let mut output = None;
        let mut rate = p.jev_rate;
        if let Ok(v) = &response {
            let usage = &v["usage"];
            let count = |v: &Value| v.as_u64().filter(|n| *n <= 1_000_000_000);
            input = count(&usage["input_tokens"]).or_else(|| count(&v["prompt_eval_count"]));
            output = count(&usage["output_tokens"]).or_else(|| count(&v["eval_count"]));
            // Introductory pricing applies only when the resolved model matches.
            if v["model"] == "jev-1.16.0" && day.as_str() < "2027-01-01" && rate == 0.042 {
                rate = 0.021;
            }
        }
        let result = response.and_then(|v| {
            let parsed = if p.provider == "Ollama" {
                ollama::answers(&v)
            } else {
                Ok(v)
            };
            parsed.and_then(parse).map_err(|_| "Invalid answers")
        });
        let cost = if p.provider == "Jev" {
            input.unwrap_or(0) as f64 * rate * if p.us_only { 1.1 } else { 1.0 } / 1e6
        } else {
            0.
        };
        let failure = result.as_ref().err().copied();
        self.db.execute("UPDATE ai_usage SET completed=completed+?, failed=failed+?, input=input+?, output=output+?, unknown=unknown+?, usd=usd+?,
          last_failure=coalesce(?,last_failure),failed_at=CASE WHEN ? THEN unixepoch() ELSE failed_at END
          WHERE day=? AND provider=? AND region=? AND kind=?",
          params![result.is_ok(),failure.is_some(),input.unwrap_or(0) as i64,output.unwrap_or(0) as i64,input.is_none(),cost,failure,failure.is_some(),day,p.provider,p.region(),self.kind.label()])?;
        result.map_err(|why| {
            Block(match why {
                "Check credits" => "AI credits exhausted. Check provider billing.",
                "Rate or credit limit" => "AI rate or credit limit reached.",
                "Credentials rejected" => "AI provider rejected the configured credentials.",
                _ => "AI processing failed. Check Message analysis in administration.",
            })
            .into()
        })
    }
}

pub(crate) fn report(db: &Connection) -> Result<Value> {
    let p = policy(db)?;
    let rows=db.prepare("SELECT day,provider,region,kind,requests,completed,failed,excluded,cached,limited,input,output,unknown,usd,last_failure,failed_at FROM ai_usage WHERE day>=date('now','start of month','-12 months') ORDER BY day DESC, provider,kind,region")?
        .query_map([],|r|Ok(json!({
            "day":r.get::<_,String>(0)?,"provider":r.get::<_,String>(1)?,"region":r.get::<_,String>(2)?,"kind":r.get::<_,String>(3)?,
            "requests":r.get::<_,i64>(4)?,"completed":r.get::<_,i64>(5)?,"failed":r.get::<_,i64>(6)?,"excluded":r.get::<_,i64>(7)?,
            "cached":r.get::<_,i64>(8)?,"limited":r.get::<_,i64>(9)?,"input":r.get::<_,i64>(10)?,"output":r.get::<_,i64>(11)?,
            "unknown":r.get::<_,i64>(12)?,"usd":r.get::<_,f64>(13)?,"failure":r.get::<_,Option<String>>(14)?,"failedAt":r.get::<_,Option<i64>>(15)?
        })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let today: String = db.query_row("SELECT date('now')", [], |r| r.get(0))?;
    let consent: i64 = db.query_row(
        "SELECT count(*) FROM ai_consent WHERE scope=?",
        [p.scope()],
        |r| r.get(0),
    )?;
    Ok(
        json!({"policy":p,"today":today,"usage":rows,"ready":p.ready(),"model":p.model(),"consent":consent,"localModel":ollama::model()}),
    )
}
