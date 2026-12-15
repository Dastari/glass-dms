use super::*;
fn provider(operation: &str, domain: &str) -> Result<Value> {
    let key = crate::config::get("SMTP2GO_API_KEY").context("relay credentials")?;
    ensure!(!key.is_empty(), "relay credentials");
    let data: Value = http()
        .build()?
        .post(format!("https://api.smtp2go.com/v3/domain/{operation}"))
        .header("X-Smtp2go-Api-Key", key)
        .json(&json!({"domain":domain}))
        .send()?
        .error_for_status()?
        .json()?;
    ensure!(data["data"]["error"].is_null() && data["data"]["error_code"].is_null());
    Ok(data["data"].clone())
}
fn records(data: &Value, domain: &str) -> Value {
    let row = data["domains"]
        .as_array()
        .and_then(|items| items.iter().find(|x| x["domain"]["fulldomain"] == domain));
    let Some(row) = row else {
        return json!({"registered":false,"verified":false,"records":[]});
    };
    let d = &row["domain"];
    let mut lines = vec![];
    for (selector, extra, target) in [
        ("dkim_selector", "._domainkey", "dkim_value"),
        ("rpath_selector", "", "rpath_value"),
    ] {
        if let (Some(name), Some(value)) = (d[selector].as_str(), d[target].as_str()) {
            lines.push(format!("{name}{extra}.{domain} CNAME {value}"));
        }
    }
    if let Some(trackers) = row["trackers"].as_array() {
        for t in trackers {
            lines.push(format!(
                "{} CNAME {}",
                field(t, "fulldomain"),
                field(t, "cname_value")
            ));
        }
    }
    json!({"registered":true,"verified":d["dkim_verified"]==true&&d["rpath_verified"]==true,"records":lines})
}
pub(super) fn sender(action: &str, domain: &str) -> Result<Value> {
    match action {
        "smtp-add" => {
            provider("add", domain)?;
        }
        "smtp-verify" => {
            provider("verify", domain)?;
        }
        _ => {}
    }
    Ok(records(&provider("view", domain)?, domain))
}
#[test]
fn verification_is_domain_specific() {
    let d = json!({"domains":[{"domain":{"fulldomain":"a.test","dkim_verified":true,"rpath_verified":true}},{"domain":{"fulldomain":"b.test","dkim_verified":true,"rpath_verified":false}}]});
    assert_eq!(records(&d, "a.test")["verified"], true);
    assert_eq!(records(&d, "b.test")["verified"], false);
    assert_eq!(records(&d, "c.test")["verified"], false);
}
