//! GoDaddy Domains v3 uses zone-relative names and separate SRV fields.
use super::*;

fn encode(domain: &str, record: &Value) -> Result<Value> {
    let owner = field(record, "name");
    let label = if owner == domain {
        "@"
    } else {
        owner
            .strip_suffix(&format!(".{domain}"))
            .context("outside zone")?
    };
    let kind = field(record, "type");
    let mut row = json!({"type":kind,"name":label,"ttl":600,"data":record["content"]});
    match kind {
        "SRV" => {
            let service = label.strip_suffix("._tcp").context("service")?;
            ensure!(service.starts_with('_') && !service.contains('.'));
            row["name"] = json!("@");
            row["service"] = json!(service);
            row["protocol"] = json!("_tcp");
            row["data"] = record["data"]["target"].clone();
            for k in ["port", "priority", "weight"] {
                row[k] = record["data"][k].clone();
            }
        }
        "MX" => row["priority"] = record["priority"].clone(),
        "TXT" => {
            row["data"] = json!(
                field(record, "content")
                    .replace("\" \"", "")
                    .trim_matches('"')
            )
        }
        "CNAME" => (),
        _ => bail!("unsupported DNS type"),
    }
    Ok(row)
}

fn decode(domain: &str, row: &Value) -> Result<Value> {
    let kind = row["type"].as_str().context("type")?;
    let name = row["name"].as_str().context("name")?;
    let mut owner = if name == "@" {
        domain.to_owned()
    } else {
        format!("{name}.{domain}")
    };
    let mut result = json!({"type":kind,"content":row["data"],"priority":row["priority"]});
    if kind == "SRV" {
        let service = field(row, "service");
        let protocol = field(row, "protocol");
        if !service.is_empty() && !protocol.is_empty() {
            let prefix = format!("{service}.{protocol}.");
            if !owner
                .to_ascii_lowercase()
                .starts_with(&prefix.to_ascii_lowercase())
            {
                owner = format!("{prefix}{owner}");
            }
        } else {
            ensure!(
                name.starts_with('_') && name.contains("._"),
                "missing SRV owner"
            );
        }
        result["data"] = json!({"port":row["port"],"weight":row["weight"],"priority":row["priority"],"target":row["data"]});
    }
    result["name"] = json!(owner.to_ascii_lowercase());
    Ok(result)
}

fn list(domain: &str, mut fetch: impl FnMut(usize) -> Result<Value>) -> Result<Vec<Value>> {
    let mut records = vec![];
    let mut page = 1;
    let mut expected = None;
    loop {
        let data = fetch(page)?;
        let total = data["totalItems"].as_u64().context("total")? as usize;
        ensure!(*expected.get_or_insert(total) == total, "dns changed");
        let items = data["items"].as_array().context("items")?;
        for row in items {
            records.push(decode(domain, row)?);
        }
        if records.len() == total {
            return Ok(records);
        }
        ensure!(
            !items.is_empty() && records.len() < total && page < 1000,
            "incomplete DNS list"
        );
        page += 1;
    }
}

pub(super) fn configure(
    client: &Client,
    d: &Value,
    domain: &str,
    records: Vec<Value>,
) -> Result<Value> {
    let token = config::get("GODADDY_PAT")?;
    ensure!(!token.is_empty(), "godaddy");
    let url = format!("https://api.godaddy.com/v3/domains/zones/{domain}/dns-records");
    let rows = list(domain, |page| {
        Ok(client
            .get(&url)
            .bearer_auth(&token)
            .query(&[
                ("page", page.to_string()),
                ("pageSize", "100".into()),
                ("totalRequired", "true".into()),
            ])
            .send()?
            .error_for_status()?
            .json()?)
    })?;
    let mut plan = vec![];
    for record in records {
        let matches: Vec<_> = rows
            .iter()
            .filter(|r| r["name"] == record["name"])
            .cloned()
            .collect();
        plan.push(plan_row(record, &matches));
    }
    finish(d, "godaddy", domain, plan, |record| {
        let response = client
            .post(&url)
            .bearer_auth(&token)
            .json(&encode(domain, record)?)
            .send()?;
        ensure!(response.status().is_success(), "godaddy");
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const DOMAIN: &str = "example.org";
    #[test]
    fn service_owner_and_target_round_trip() -> Result<()> {
        for (service, port) in [
            ("imaps", 993),
            ("submission", 587),
            ("submissions", 465),
            ("pop3s", 995),
            ("autodiscover", 443),
            ("caldavs", 443),
            ("carddavs", 443),
        ] {
            let r = json!({"name":format!("_{service}._tcp.example.org"),"type":"SRV",
                "data":{"target":"mail.example.org","priority":0,"weight":1,"port":port}});
            let mut data = encode(DOMAIN, &r)?;
            assert_eq!(
                data,
                json!({"name":"@","type":"SRV","service":format!("_{service}"),"protocol":"_tcp",
                "data":"mail.example.org","priority":0,"weight":1,"port":port,"ttl":600})
            );
            data["data"] = json!("MAIL.Example.org.");
            let existing = decode(DOMAIN, &data)?;
            assert_eq!(existing["name"], r["name"]);
            assert_eq!(plan_row(r.clone(), &[existing])["status"], "present");
            data["port"] = json!(1);
            assert_eq!(plan_row(r, &[decode(DOMAIN, &data)?])["status"], "conflict");
        }
        Ok(())
    }

    #[test]
    fn zones_and_pagination() -> Result<()> {
        let rows = list(DOMAIN, |page| {
            Ok(match page {
                1 => {
                    json!({"totalItems":2,"items":[{"name":"@","type":"MX","data":"mail.example.org","priority":10}]})
                }
                2 => {
                    json!({"totalItems":2,"items":[{"name":"autoconfig","type":"CNAME","data":"mail.example.org."}]})
                }
                _ => panic!("extra request"),
            })
        })?;
        assert_eq!(rows[0]["name"], DOMAIN);
        assert_eq!(encode(DOMAIN, &rows[0])?["priority"], 10);
        assert_eq!(rows[1]["name"], "autoconfig.example.org");
        assert!(list(DOMAIN, |_| Ok(json!({"totalItems":2,"items":[]}))).is_err());
        assert!(encode(DOMAIN, &json!({"name":"other.org","type":"CNAME"})).is_err());
        let txt = json!({"type":"TXT","name":"glass._domainkey.example.org","content":"\"v=DKIM1; p=\" \"abc\""});
        let data = encode(DOMAIN, &txt)?;
        assert_eq!(data["data"], "v=DKIM1; p=abc");
        assert_eq!(
            plan_row(txt, &[decode(DOMAIN, &data)?])["status"],
            "present"
        );
        Ok(())
    }
}
