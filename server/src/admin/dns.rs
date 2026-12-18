use super::*;
mod godaddy;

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
            "SRV" => {
                ["priority", "weight", "port"]
                    .iter()
                    .all(|k| r["data"][k] == record["data"][k])
                    && field(&r["data"], "target")
                        .trim_end_matches('.')
                        .eq_ignore_ascii_case(
                            field(&record["data"], "target").trim_end_matches('.'),
                        )
            }
            "MX" => {
                r["priority"] == record["priority"]
                    && content(r).eq_ignore_ascii_case(&content(&record))
            }
            "CNAME" => content(r).eq_ignore_ascii_case(&content(&record)),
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

fn records_for_scope(d: &Value, domain: &str, mut hosting: Vec<Value>) -> Result<Vec<Value>> {
    match field(d, "scope") {
        "smtp2go" => return verification(domain, &delivery::sender("smtp-view", domain)?),
        "services" => hosting.retain(|r| r["type"] == "SRV"),
        "hosting" => (),
        _ => bail!("scope"),
    }
    if d["autodiscoverSrv"] == true {
        hosting.push(
            json!({"type":"SRV","name":format!("_autodiscover._tcp.{domain}"),
            "data":{"priority":0,"weight":1,"port":443,"target":host()}}),
        );
    }
    Ok(hosting)
}

pub(super) fn configure(d: &Value, domain: &str, hosting: Vec<Value>) -> Result<Value> {
    let records = records_for_scope(d, domain, hosting)?;
    let client = http().timeout(Duration::from_secs(10)).build()?;
    match field(d, "provider") {
        "godaddy" => godaddy::configure(&client, d, domain, records),
        "cloudflare" | "" => cloudflare(&client, d, domain, records),
        _ => bail!("provider"),
    }
}

// Recompute the plan from provider data before applying. Never accept a
// browser-provided record, zone or target as the source of a DNS write.
fn finish(
    d: &Value,
    provider: &str,
    zone: &str,
    plan: Vec<Value>,
    mut create: impl FnMut(&Value) -> Result<()>,
) -> Result<Value> {
    let preview = json!({"provider":provider,"zone":zone,"rows":plan});
    if field(d, "action") == "dns-apply" {
        ensure!(
            d["preview"] == preview && plan.iter().all(|row| row["status"] != "conflict"),
            "dns changed"
        );
        for row in plan.iter().filter(|row| row["status"] == "missing") {
            create(&row["record"])?;
        }
        return Ok(json!({"ok":true}));
    }
    Ok(preview)
}

fn cloudflare(client: &Client, d: &Value, domain: &str, records: Vec<Value>) -> Result<Value> {
    let token = config::get("CLOUDFLARE_API_TOKEN")?;
    ensure!(!token.is_empty(), "cloudflare");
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
    finish(d, "cloudflare", id, plan, |record| {
        call(client.post(&url).bearer_auth(&token).json(record))?;
        Ok(())
    })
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

#[test]
fn services_do_not_modify_mail_routing() -> Result<()> {
    let rows = vec![
        json!({"type":"MX"}),
        json!({"type":"CNAME"}),
        json!({"type":"TXT"}),
        json!({"type":"SRV","name":"_imaps._tcp.example.org"}),
    ];
    let mut d = json!({"scope":"services"});
    assert_eq!(
        records_for_scope(&d, "example.org", rows.clone())?,
        rows[3..]
    );
    d["autodiscoverSrv"] = json!(true);
    let result = records_for_scope(&d, "example.org", rows)?;
    assert_eq!(result.len(), 2);
    assert_eq!(result[1]["name"], "_autodiscover._tcp.example.org");
    assert_eq!(result[1]["data"]["port"], 443);
    Ok(())
}

#[test]
fn only_matching_fresh_plans_can_publish_missing_records() -> Result<()> {
    let plan = vec![
        json!({"status":"present","record":{"type":"MX"}}),
        json!({"status":"missing","record":{"type":"SRV"}}),
    ];
    for provider in ["godaddy", "cloudflare"] {
        let preview = finish(
            &json!({"action":"dns-preview"}),
            provider,
            "zone",
            plan.clone(),
            |_| panic!(),
        )?;
        let apply = json!({"action":"dns-apply","preview":preview});
        let mut writes = vec![];
        finish(&apply, provider, "zone", plan.clone(), |row| {
            writes.push(row.clone());
            Ok(())
        })?;
        assert_eq!(writes, vec![json!({"type":"SRV"})]);
        assert!(finish(&apply, "other", "zone", plan.clone(), |_| panic!()).is_err());
        assert!(finish(&apply, provider, "zone", plan[1..].to_vec(), |_| panic!()).is_err());
        let mut conflict = apply;
        conflict["preview"]["rows"][0]["status"] = json!("conflict");
        assert!(
            finish(
                &conflict,
                provider,
                "zone",
                conflict["preview"]["rows"].as_array().unwrap().clone(),
                |_| panic!()
            )
            .is_err()
        );
    }
    Ok(())
}
