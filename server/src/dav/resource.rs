// The original device payload stays intact. Only the identity and fields used
// for mail suggestions need indexing here. The editor uses ical.js.
use super::*;
pub fn digest(s: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
pub fn tag(raw: &str) -> String {
    format!("\"{}\"", digest(raw))
}
pub fn filename(item: &Value, kind: &str) -> String {
    if !field(item, "davPath").is_empty() {
        return field(item, "davPath").into();
    }
    format!(
        "{}.{}",
        digest(field(item, "id")),
        if kind == "event" { "ics" } else { "vcf" }
    )
}
pub fn index(kind: &str, raw: &str) -> Result<Value> {
    ensure!(raw.len() <= 1024 * 1024 && !raw.contains('\0'));
    let text = raw
        .replace("\r\n", "\n")
        .replace("\n ", "")
        .replace("\n\t", "");
    let mut stack = Vec::new();
    let event = kind == "event";
    let root = if event { "VCALENDAR" } else { "VCARD" };
    let mut data = json!({"davRaw":raw});
    let mut count = 0;
    let mut seen = false;
    for line in text.lines().filter(|s| !s.is_empty()) {
        let (params, value) = line.split_once(':').context("property")?;
        let key = params
            .split(';')
            .next()
            .unwrap()
            .rsplit('.')
            .next()
            .unwrap()
            .to_ascii_uppercase();
        if key == "BEGIN" {
            let component = value.to_ascii_uppercase();
            if stack.is_empty() {
                ensure!(!seen && component == root);
                seen = true;
            } else if stack.len() == 1 {
                ensure!(event && matches!(component.as_str(), "VEVENT" | "VTIMEZONE"));
            }
            if component == "VEVENT" || component == "VCARD" {
                count += 1;
            }
            ensure!(stack.len() < 16);
            stack.push(component);
            continue;
        }
        if key == "END" {
            ensure!(stack.pop().is_some_and(|s| value.eq_ignore_ascii_case(&s)));
            continue;
        }
        ensure!(!stack.is_empty());
        if !matches!(stack.last().unwrap().as_str(), "VEVENT" | "VCARD") {
            continue;
        }
        match key.as_str() {
            "UID" => {
                ensure!(data["id"].is_null() && !value.trim().is_empty() && value.len() <= 512);
                data["id"] = json!(
                    value
                        .replace("\\,", ",")
                        .replace("\\;", ";")
                        .replace("\\\\", "\\")
                );
            }
            "SUMMARY" | "FN" => data["name"] = json!(value.replace("\\,", ",").replace("\\;", ";")),
            "EMAIL" if !event && value.parse::<lettre::Address>().is_ok() => {
                if data["email"].is_null() {
                    data["email"] = json!(value);
                }
                if data["fields"].is_null() {
                    data["fields"] = json!([]);
                }
                data["fields"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"kind":"email","value":value,"label":"other"}));
            }
            "DTSTART" if event => {
                ensure!(value.len() >= 8 && value.as_bytes()[..8].iter().all(u8::is_ascii_digit));
                data["davStart"] = json!(value);
            }
            _ => {}
        }
    }
    ensure!(
        stack.is_empty()
            && count == 1
            && !data["id"].is_null()
            && (!event || !data["davStart"].is_null())
    );
    if data["name"].is_null() {
        data["name"] = json!(if event {
            "Untitled event"
        } else {
            "Unnamed contact"
        })
    }
    Ok(data)
}
fn esc(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace('\r', "")
        .replace('\n', "\\n")
}
// Existing web records predate DAV. Give them stable wire representations,
// including floating local event times and exclusive all-day end dates.
pub fn raw(kind: &str, item: &Value) -> Result<String> {
    if let Some(raw) = item["davRaw"].as_str() {
        return Ok(raw.into());
    }
    let event = kind == "event";
    let mut lines = if event {
        vec![
            "BEGIN:VCALENDAR".into(),
            "VERSION:2.0".into(),
            "PRODID:-//Glass Mail//EN".into(),
            "BEGIN:VEVENT".into(),
            format!(
                "DTSTAMP:{}",
                item["davStamp"].as_str().unwrap_or("19700101T000000Z")
            ),
        ]
    } else {
        vec!["BEGIN:VCARD".into(), "VERSION:3.0".into(), "N:;;;;".into()]
    };
    for (key, label) in [
        ("id", "UID"),
        ("name", if event { "SUMMARY" } else { "FN" }),
        ("notes", if event { "DESCRIPTION" } else { "NOTE" }),
    ] {
        let v = field(item, key);
        if !v.is_empty() {
            lines.push(format!("{label}:{}", esc(v)))
        }
    }
    if event {
        if !field(item, "group").is_empty() {
            lines.push(format!("CATEGORIES:{}", esc(field(item, "group"))));
        }
        let all = item["allDay"] == true;
        for (k, label) in [("start", "DTSTART"), ("end", "DTEND")] {
            let mut dt = chrono::NaiveDateTime::parse_from_str(field(item, k), "%Y-%m-%dT%H:%M")?;
            if all && k == "end" {
                dt += chrono::Duration::days(1)
            }
            lines.push(format!(
                "{label}{}",
                dt.format(if all {
                    ";VALUE=DATE:%Y%m%d"
                } else {
                    ":%Y%m%dT%H%M00"
                })
            ));
        }
        lines.push(format!("LOCATION:{}", esc(field(item, "location"))));
        if let freq = field(item, "repeat")
            && !freq.is_empty()
        {
            let mut rule = format!("RRULE:FREQ={}", esc(freq).to_ascii_uppercase());
            for (key, part) in [
                ("interval", "INTERVAL"),
                ("byDay", "BYDAY"),
                ("monthDay", "BYMONTHDAY"),
            ] {
                let value = field(item, key);
                if !value.is_empty() && !(key == "interval" && value == "1") {
                    rule += &format!(";{part}={value}");
                }
            }
            if let until = field(item, "until")
                && !until.is_empty()
            {
                rule += &format!(
                    ";UNTIL={}{}",
                    esc(until).replace('-', ""),
                    if all { "" } else { "T235959" }
                );
            }
            lines.push(rule);
            for day in field(item, "exceptions")
                .split(',')
                .filter(|s| !s.is_empty())
            {
                let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")?;
                let time =
                    chrono::NaiveDateTime::parse_from_str(field(item, "start"), "%Y-%m-%dT%H:%M")?
                        .time();
                lines.push(format!(
                    "EXDATE{}",
                    date.and_time(time).format(if all {
                        ";VALUE=DATE:%Y%m%d"
                    } else {
                        ":%Y%m%dT%H%M00"
                    })
                ));
            }
        }
        lines.extend(["END:VEVENT".into(), "END:VCALENDAR".into()]);
    } else {
        if let Some(fields) = item["fields"].as_array() {
            for row in fields {
                let key = match field(row, "kind") {
                    "email" => "EMAIL",
                    "phone" => "TEL",
                    "address" => "ADR",
                    _ => continue,
                };
                let label = match field(row, "label") {
                    "work" => ";TYPE=WORK",
                    "home" => ";TYPE=HOME",
                    "fax" => ";TYPE=FAX",
                    "cell" => ";TYPE=CELL",
                    "main" => ";TYPE=PREF",
                    _ => "",
                };
                let value = esc(field(row, "value"));
                lines.push(if key == "ADR" {
                    format!("ADR{label}:;;{value};;;;")
                } else {
                    format!("{key}{label}:{value}")
                });
            }
        }
        for (k, label) in [
            ("email", "EMAIL:"),
            ("phone", "TEL:"),
            ("group", "CATEGORIES:"),
            ("company", "ORG:"),
            ("address", "ADR:;;"),
        ] {
            if item["fields"].is_array() && matches!(k, "email" | "phone" | "address") {
                continue;
            }
            if let v = field(item, k)
                && !v.is_empty()
            {
                lines.push(format!(
                    "{label}{}{}",
                    esc(v),
                    if k == "address" { ";;;;" } else { "" }
                ))
            }
        }
        lines.push("END:VCARD".into());
    }
    // Fold at 75 octets without bisecting a UTF-8 sequence.
    let mut result = String::new();
    for line in lines {
        let mut count = 0;
        for c in line.chars() {
            if count + c.len_utf8() > 75 {
                result.push_str("\r\n ");
                count = 1
            }
            result.push(c);
            count += c.len_utf8();
        }
        result.push_str("\r\n");
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_dates_utf8_and_inclusive_ends() -> Result<()> {
        let event = json!({"id":"event","allDay":true,"name":"München 🏔".repeat(17),"start":"2028-02-29T00:00","end":"2028-02-29T00:00"});
        let body = raw("event", &event)?;
        assert!(body.lines().all(|l| l.len() <= 75));
        assert!(body.contains("DTEND;VALUE=DATE:20280301"));
        assert_eq!(index("event", &body)?["name"], event["name"]);
        let timed = json!({"id":"two","name":"Daylight","start":"2026-12-18T09:00","end":"2026-12-18T10:00"});
        assert!(raw("event", &timed)?.contains("DTSTART:20261218T090000\r\n"));
        Ok(())
    }

    #[test]
    fn reject_incomplete_or_multiple_records() {
        let card = "BEGIN:VCARD\r\nUID:abc\r\nFN:Hi\r\nEND:VCARD\r\n";
        assert!(index("event", card).is_err());
        assert!(index("contact", &card.repeat(2)).is_err());
        assert!(index("contact", &card.replace("UID", "NOTE")).is_err());
    }
}

#[test]
fn hosted_repeats_and_contact_types() -> Result<()> {
    let mut event = json!({"id":"e","name":"Repeat","start":"2026-01-07T09:00","end":"2026-01-07T10:00","repeat":"Weekly","byDay":"WE","interval":"2","exceptions":"2026-01-21","until":"2026-03-31"});
    let wire = raw("event", &event)?;
    assert!(wire.contains("RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=WE;UNTIL=20260331T235959"));
    assert!(wire.contains("EXDATE:20260121T090000"));
    event["allDay"] = json!(true);
    assert!(raw("event", &event)?.contains("EXDATE;VALUE=DATE:20260121"));
    let card = json!({"id":"c","name":"Contact","email":"one@test.com","fields":[
        {"kind":"email","label":"home","value":"one@test.com"},
        {"kind":"email","label":"work","value":"two@test.com"},
        {"kind":"phone","label":"cell","value":"+61400123456"},
        {"kind":"address","label":"work","value":"Office"}
    ]});
    let wire = raw("contact", &card)?;
    assert!(wire.contains("EMAIL;TYPE=WORK:two@test.com"));
    assert!(wire.contains("TEL;TYPE=CELL:+61400123456"));
    assert!(wire.contains("ADR;TYPE=WORK:;;Office;;;;"));
    let parsed = index("contact", &wire)?;
    assert_eq!(parsed["fields"][1]["value"], "two@test.com");
    Ok(())
}
