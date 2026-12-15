use super::*;

const API: &str = "https://api.cloudflare.com/client/v4";

fn call(req: reqwest::blocking::RequestBuilder) -> Result<Value> {
    let data: Value = req.send()?.error_for_status()?.json()?;
    ensure!(data["success"] == true);
    Ok(data)
}

fn plan_row(record: Value, existing: &[Value]) -> Value {
    let kind = field(&record, "type");
    let relevant: Vec<_> = existing
        .iter()
        .filter(|r| {
            let ty = field(r, "type");
            if ty == "CNAME" || kind == "CNAME" {
                return true;
            }
            if ty != kind {
                return false;
            }
            kind != "TXT"
                || !field(&record, "content").contains("v=spf1")
                || field(r, "content")
                    .trim_start_matches('"')
                    .to_ascii_lowercase()
                    .starts_with("v=spf1")
        })
        .collect();
    let same = |r: &&Value| {
        if r["type"] != record["type"] || r["proxied"] == true {
            return false;
        }
        let content = |v: &Value| {
            field(v, "content")
                .replace("\" \"", "")
                .trim_matches('"')
                .trim_end_matches('.')
                .to_string()
        };
        match kind {
            "SRV" => ["priority", "weight", "port", "target"]
                .iter()
                .all(|k| r["data"][k] == record["data"][k]),
            "MX" => r["priority"] == record["priority"] && content(r) == content(&record),
            _ => content(r) == content(&record),
        }
    };
    let status = if relevant.is_empty() {
        "missing"
    } else if relevant.len() == 1 && relevant.iter().any(same) {
        "present"
    } else {
        "conflict"
    };
    json!({"record":record,"status":status})
}

fn verification(domain: &str, sender: &Value) -> Result<Vec<Value>> {
    let mut rows = vec![];
    for line in sender["records"].as_array().context("records")? {
        let parts: Vec<_> = line
            .as_str()
            .context("record")?
            .split_whitespace()
            .collect();
        let [name, "CNAME", target] = parts[..] else {
            bail!("invalid CNAME")
        };
        let target = target.trim_end_matches('.');
        ensure!(name.ends_with(&format!(".{domain}")) && valid_domain(target));
        rows.push(json!({"type":"CNAME","name":name,"content":target,"proxied":false}));
    }
    ensure!(!rows.is_empty(), "sender missing");
    Ok(rows)
}

pub(super) fn configure(d: &Value, domain: &str, hosting: Vec<Value>) -> Result<Value> {
    let token = config::get("CLOUDFLARE_API_TOKEN")?;
    ensure!(!token.is_empty(), "cloudflare");
    let client = http().timeout(Duration::from_secs(10)).build()?;
    let zones = call(
        client
            .get(format!("{API}/zones"))
            .bearer_auth(&token)
            .query(&[("name", domain), ("status", "active")]),
    )?;
    let zone = zones["result"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["name"] == domain))
        .context("cloudflare")?;
    let id = field(zone, "id");
    ensure!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    let url = format!("{API}/zones/{id}/dns_records");
    let records = match field(d, "scope") {
        "smtp2go" => verification(domain, &delivery::sender("smtp-view", domain)?)?,
        "hosting" => hosting,
        _ => bail!("scope"),
    };
    let mut plan = vec![];
    let mut names = std::collections::HashMap::new();
    for record in records {
        let name = field(&record, "name").to_owned();
        if !names.contains_key(&name) {
            let res = call(
                client
                    .get(&url)
                    .bearer_auth(&token)
                    .query(&[("name", name.as_str()), ("per_page", "100")]),
            )?;
            let rows = res["result"].as_array().context("records")?;
            ensure!(res["result_info"]["total_count"].as_u64() == Some(rows.len() as u64));
            ensure!(rows.iter().all(|row| row["name"] == name));
            names.insert(name.clone(), rows.clone());
        }
        plan.push(plan_row(record, &names[&name]));
    }
    let preview = json!({"zone":id,"rows":plan});
    if field(d, "action") == "dns-apply" {
        ensure!(
            d["preview"] == preview && plan.iter().all(|row| row["status"] != "conflict"),
            "dns changed"
        );
        for row in plan.iter().filter(|row| row["status"] == "missing") {
            call(client.post(&url).bearer_auth(&token).json(&row["record"]))?;
        }
        return Ok(json!({"ok":true}));
    }
    Ok(preview)
}

#[test]
fn preserves_existing_mail_and_verification_records() {
    let mx = json!({"type":"MX","priority":10,"content":"mx.example.org"});
    assert_eq!(
        plan_row(mx.clone(), std::slice::from_ref(&mx))["status"],
        "present"
    );
    assert_eq!(
        plan_row(mx, &[json!({"type":"MX","content":"old.test"})])["status"],
        "conflict"
    );
    let spf = json!({"type":"TXT","content":"\"v=spf1 mx -all\""});
    assert_eq!(
        plan_row(
            spf.clone(),
            &[json!({"type":"TXT","content":"verification"})]
        )["status"],
        "missing"
    );
    assert_eq!(
        plan_row(spf, &[json!({"type":"TXT","content":"v=spf1 -all"})])["status"],
        "conflict"
    );
    assert!(
        verification(
            "a.test",
            &json!({"records":["elsewhere.test CNAME mx.test"]})
        )
        .is_err()
    );
}
