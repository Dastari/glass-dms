//! Ordered, per-message rules. Build the whole plan before mutating the mailbox.
//! Provider responses can only select a preconfigured branch, never supply actions.
use super::*;
use mail_parser::{Address, MessageParser, MimeHeaders};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    name: String,
    pub enabled: bool,
    r#match: String,
    conditions: Vec<Condition>,
    question: String,
    branches: Vec<Branch>,
}

impl Rule {
    pub fn targets(&self) -> impl Iterator<Item = &Action> {
        self.branches
            .iter()
            .flat_map(|b| &b.actions)
            .filter(|a| !a.mailbox.is_empty())
    }
    pub fn uses_ai(&self) -> bool {
        !self.question.is_empty() || self.conditions.iter().any(|c| c.op == "ai")
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Condition {
    field: String,
    op: String,
    value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    threshold: Option<u8>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Branch {
    answer: String,
    threshold: u8,
    actions: Vec<Action>,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Action {
    pub kind: String,
    pub folder: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mailbox: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub protocol: String,
}

impl Action {
    fn terminal(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "move" | "archive" | "junk" | "trash" | "delete" | "stop"
        )
    }
}

fn text(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.chars().count() <= limit
}

pub(crate) fn validate(rules: &[Rule]) -> Result<()> {
    ensure!(rules.len() <= 50, "At most 50 rules per mailbox.");
    for rule in rules {
        ensure!(
            text(&rule.name, 100),
            "Enter a rule name of up to 100 characters."
        );
        ensure!(
            matches!(rule.r#match.as_str(), "all" | "any") && rule.conditions.len() <= 12,
            "Choose all or any of up to 12 conditions."
        );
        for c in &rule.conditions {
            ensure!(
                text(&c.value, 500),
                "Enter a condition value of up to 500 characters."
            );
            if c.op == "ai" {
                ensure!(
                    matches!(
                        c.field.as_str(),
                        "from" | "to" | "cc" | "subject" | "body" | "replyTo" | "attachment"
                    ) && matches!(c.threshold, Some(50..=99)),
                    "Choose a text field and a GlassAI confidence threshold from 50 to 99%."
                );
                continue;
            }
            ensure!(
                c.threshold.is_none(),
                "Only GlassAI comparisons use confidence."
            );
            if c.field == "size" {
                ensure!(
                    matches!(c.op.as_str(), "greater" | "less" | "equals" | "notEquals")
                        && c.value.parse::<u64>().is_ok(),
                    "Compare size to a whole number of bytes."
                );
            } else {
                ensure!(
                    matches!(
                        c.field.as_str(),
                        "from" | "to" | "cc" | "subject" | "body" | "replyTo" | "attachment"
                    ) && matches!(
                        c.op.as_str(),
                        "contains" | "equals" | "starts" | "ends" | "notContains" | "notEquals"
                    ),
                    "Choose a valid field and comparison."
                );
            }
        }
        if !rule.question.is_empty() {
            ensure!(
                text(&rule.question, 2000) && (2..=12).contains(&rule.branches.len()),
                "Enter a GlassAI question of up to 2000 characters and 2 to 12 answers."
            );
            let mut seen = HashSet::new();
            for b in &rule.branches {
                ensure!(
                    text(&b.answer, 100)
                        && b.answer.trim() == b.answer
                        && seen.insert(b.answer.to_lowercase()),
                    "Use distinct GlassAI answers of up to 100 characters."
                );
            }
        } else {
            ensure!(
                rule.branches.len() == 1 && rule.branches[0].answer.is_empty(),
                "A rule without GlassAI needs one unnamed action list."
            );
        }
        for b in &rule.branches {
            ensure!(
                b.threshold <= 99 && b.actions.len() <= 12,
                "Use a threshold from 0 to 99 and up to 12 actions."
            );
            for (i, a) in b.actions.iter().enumerate() {
                ensure!(
                    a.terminal()
                        || matches!(
                            a.kind.as_str(),
                            "flag" | "unflag" | "read" | "unread" | "copy"
                        ),
                    "Unknown rule action."
                );
                ensure!(
                    !a.terminal() || i + 1 == b.actions.len(),
                    "Move, archive, junk, trash, delete and stop must be the last action."
                );
                ensure!(
                    (a.mailbox.is_empty() && a.protocol.is_empty())
                        || (matches!(a.kind.as_str(), "move" | "copy")
                            && matches!(a.protocol.as_str(), "imap" | "pop")
                            && !a.mailbox.is_empty()
                            && a.mailbox.len() <= 320
                            && !a.mailbox.chars().any(char::is_control)),
                    "Select a valid destination mailbox."
                );
                if matches!(a.kind.as_str(), "copy" | "move") {
                    ensure!(
                        !a.folder.trim().is_empty()
                            && (!a.mailbox.is_empty() || !a.folder.eq_ignore_ascii_case("INBOX"))
                            && a.folder.len() <= 200
                            && !a.folder.chars().any(char::is_control),
                        "Choose an existing folder other than the source Inbox."
                    );
                } else {
                    ensure!(a.folder.is_empty(), "Unexpected destination.");
                }
            }
        }
    }
    Ok(())
}

fn addresses(header: Option<&Address<'_>>) -> Vec<String> {
    header
        .into_iter()
        .flat_map(|h| h.iter())
        .filter_map(|a| a.address())
        .map(str::to_lowercase)
        .collect()
}

impl Condition {
    fn matches(&self, values: &HashMap<&str, Vec<String>>, size: u64) -> bool {
        if self.field == "size" {
            let Ok(n) = self.value.parse::<u64>() else {
                return false;
            };
            return match self.op.as_str() {
                "greater" => size > n,
                "less" => size < n,
                "equals" => size == n,
                "notEquals" => size != n,
                _ => false,
            };
        }
        let needle = self.value.to_lowercase();
        let hit = values[self.field.as_str()]
            .iter()
            .any(|s| match self.op.as_str() {
                "contains" | "notContains" => s.contains(&needle),
                "equals" | "notEquals" => s == &needle,
                "starts" => s.starts_with(&needle),
                "ends" => s.ends_with(&needle),
                _ => false,
            });
        // Negative tests must exclude matches in *every* recipient or attachment.
        hit != matches!(self.op.as_str(), "notEquals" | "notContains")
    }
}

pub(crate) fn evaluate(rules: &[Rule], raw: &[u8]) -> Result<Vec<Action>> {
    evaluate_with(rules, raw, |_, _, _| bail!("AI authorization required"))
}

pub(crate) fn authorized(rules: &[Rule], raw: &[u8], access: &ai::Access) -> Result<Vec<Action>> {
    let deadline = Instant::now() + Duration::from_secs(10);
    access.screen(raw)?;
    evaluate_with(rules, raw, |evidence, question, answers| {
        let sample = access.sample(evidence)?;
        if sample
            .as_object()
            .is_some_and(|o| o.values().all(|v| v.as_str() == Some("")))
        {
            bail!(ai::Block("AI body sharing disabled."));
        }
        let (payload, binary) =
            decisions::rule_payload(&access.policy.model(), sample, question, answers);
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .context("Rule timeout")?;
        access.send(payload, remaining, |v| {
            decisions::parse_rule(&v, binary, answers)
        })
    })
}

#[cfg(test)]
fn plan(
    rules: &[Rule],
    raw: &[u8],
    mut send: impl FnMut(Value) -> Result<Value>,
) -> Result<Vec<Action>> {
    evaluate_with(rules, raw, |evidence, question, answers| {
        let (payload, binary) = decisions::rule_payload("jev-latest", evidence, question, answers);
        decisions::parse_rule(&send(payload)?, binary, answers)
    })
}

fn evaluate_with(
    rules: &[Rule],
    raw: &[u8],
    mut ask: impl FnMut(Value, &str, &[(&str, u8)]) -> Result<Option<usize>>,
) -> Result<Vec<Action>> {
    validate(rules)?;
    let mut actions = Vec::new();
    if !rules.iter().any(|r| r.enabled) {
        return Ok(actions);
    }
    // Common sender and subject filters need no MIME decoding, even on
    // messages with large attachments. Decode body text only for rules that
    // use it, keeping the Jev sample bounded independently of local matching.
    let active = rules.iter().filter(|r| r.enabled);
    let needs = |field: &str| {
        active
            .clone()
            .any(|r| r.conditions.iter().any(|c| c.field == field))
    };
    let checks_body = needs("body");
    let asks_jev = active.clone().any(|r| !r.question.is_empty());
    let parser = MessageParser::default();
    let m = if checks_body || asks_jev || needs("attachment") {
        parser.parse(raw)
    } else {
        parser.parse_headers(raw)
    }
    .context("invalid message")?;
    let mut body = String::new();
    if checks_body || asks_jev {
        for part in (0..m.text_body_count()).filter_map(|i| m.body_text(i)) {
            if !body.is_empty() {
                body.push('\n');
            }
            if checks_body {
                body.push_str(&part);
            } else {
                body.extend(part.chars().take(12000 - body.chars().count()));
                if body.chars().count() == 12000 {
                    break;
                }
            }
        }
    }
    let subject = m.subject().unwrap_or_default();
    let values = HashMap::from([
        ("from", addresses(m.from())),
        ("replyTo", addresses(m.reply_to())),
        ("to", addresses(m.to())),
        ("cc", addresses(m.cc())),
        ("subject", vec![subject.to_lowercase()]),
        (
            "body",
            if checks_body {
                vec![body.to_lowercase()]
            } else {
                vec![]
            },
        ),
        (
            "attachment",
            m.attachments()
                .filter_map(|p| p.attachment_name())
                .map(str::to_lowercase)
                .collect(),
        ),
    ]);
    let mut copies = 0;
    for rule in active {
        // Resolve inexpensive local predicates first. Only disclose a field if
        // its answer can still affect the result of the rule.
        let any = rule.r#match == "any";
        let mut matched = rule.conditions.is_empty() || !any;
        let local = rule.conditions.iter().filter(|c| c.op != "ai");
        let ai = rule.conditions.iter().filter(|c| c.op == "ai");
        for c in local.chain(ai) {
            matched = if c.op == "ai" {
                let key = c.field.as_str();
                let limit = if key == "body" { 12000 } else { 1000 };
                let value = match key {
                    "body" => body.chars().take(limit).collect::<String>(),
                    "subject" => subject.chars().take(limit).collect(),
                    _ => values[key].join(", ").chars().take(limit).collect(),
                };
                !value.trim().is_empty()
                    && ask(
                        json!({(key):value}),
                        &c.value,
                        &[
                            ("Yes", c.threshold.context("Missing confidence")?),
                            ("No", 0),
                        ],
                    )? == Some(0)
            } else {
                c.matches(&values, raw.len() as u64)
            };
            if matched == any {
                break;
            }
        }
        if !matched {
            continue;
        }
        let branch = if !rule.question.is_empty() {
            let evidence = json!({
                "sender":values["from"].join(", ").chars().take(1000).collect::<String>(),
                "replyTo":values["replyTo"].join(", ").chars().take(1000).collect::<String>(),
                "subject":subject.chars().take(1000).collect::<String>(),
                "body":body.chars().take(12000).collect::<String>()
            });
            let answers = rule
                .branches
                .iter()
                .map(|b| (b.answer.as_str(), b.threshold))
                .collect::<Vec<_>>();
            let Some(index) = ask(evidence, &rule.question, &answers)? else {
                continue;
            };
            &rule.branches[index]
        } else {
            &rule.branches[0]
        };
        for a in &branch.actions {
            if a.kind == "copy" {
                copies += 1;
                ensure!(copies <= 12, "Too many copies for a single message.");
            }
            if a.kind != "stop" {
                actions.push(a.clone());
            }
            if a.terminal() {
                return Ok(actions);
            }
        }
    }
    Ok(actions)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MAIL: &[u8] = b"From: Store <Store@example.test>\r\nReply-To: sales@example.test\r\nTo: me@example.test, other@example.test\r\nCc: third@example.test\r\nSubject: =?utf-8?q?Steam_Sale?= today\r\nContent-Type: multipart/mixed; boundary=part\r\n\r\n--part\r\nContent-Type: text/plain\r\n\r\nDiscount on space games.\r\n--part\r\nContent-Disposition: attachment; filename=private.txt\r\nContent-Type: text/plain\r\n\r\nPrivateData\r\n--part--\r\n";
    fn games() -> Value {
        json!({"name":"Games","enabled":true,"match":"all","conditions":[],"question":"Is this email related to computer games?","branches":[
            {"answer":"Yes","threshold":80,"actions":[{"kind":"move","folder":"Games"}]},
            {"answer":"No","threshold":0,"actions":[]}
        ]})
    }

    fn parse(value: Value) -> Vec<Rule> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn field_evaluation_short_circuits_and_limits_evidence() -> Result<()> {
        let mut rule = json!({"name":"Sales","enabled":true,"match":"all","question":"","conditions":[
            {"field":"replyTo","op":"ai","value":"Is this a sales address?","threshold":80},
            {"field":"subject","op":"contains","value":"sale"}
        ],"branches":[{"answer":"","threshold":0,"actions":[{"kind":"flag","folder":""}]}]});
        let rules = parse(json!([rule]));
        assert!(rules[0].uses_ai());
        for p in [0.2, 0.8, 0.81] {
            let actions = plan(&rules, MAIL, |payload| {
                assert_eq!(
                    serde_json::from_str::<Value>(payload["state"].as_str().unwrap())?,
                    json!({"replyTo":"sales@example.test"})
                );
                Ok(json!({"answers":{"rule":{"type":"noul","noul":p}}}))
            })?;
            assert_eq!(actions.len(), usize::from(p > 0.8));
        }
        rule["match"] = json!("any");
        assert_eq!(plan(&parse(json!([rule])), MAIL, |_| panic!())?.len(), 1);
        rule["match"] = json!("all");
        rule["conditions"][1]["value"] = json!("missing");
        assert!(plan(&parse(json!([rule])), MAIL, |_| panic!())?.is_empty());
        rule["conditions"][0]["threshold"] = json!(100);
        assert!(validate(&parse(json!([rule]))).is_err());
        Ok(())
    }

    #[test]
    fn games_threshold_and_privacy() -> Result<()> {
        let rules = parse(json!([games()]));
        for p in [0.1, 0.5, 0.75, 0.80, 0.801, 1.0] {
            let result = plan(&rules, MAIL, |payload| {
                assert_eq!(payload["questions"]["rule"]["type"], "noul");
                let state = payload["state"].as_str().unwrap();
                assert!(state.contains("space games"));
                for excluded in [
                    "private.txt",
                    "PrivateData",
                    "third@example.test",
                    "me@example.test",
                ] {
                    assert!(!state.contains(excluded));
                }
                Ok(json!({"answers":{"rule":{"type":"noul","noul":p}}}))
            })?;
            if p > 0.8 {
                assert_eq!(
                    result,
                    [Action {
                        kind: "move".into(),
                        folder: "Games".into(),
                        mailbox: String::new(),
                        protocol: String::new()
                    }]
                );
            } else {
                assert!(result.is_empty());
            }
        }
        let mut no = games();
        no["branches"][1] =
            json!({"answer":"NO","threshold":30,"actions":[{"kind":"flag","folder":""}]});
        let rules = parse(json!([no]));
        for (p, count) in [(0.7, 0), (0.5, 0), (0.4, 1)] {
            let result = plan(&rules, MAIL, |_| {
                Ok(json!({"answers":{"rule":{"type":"noul","noul":p}}}))
            })?;
            assert_eq!(result.len(), count);
        }
        Ok(())
    }

    #[test]
    fn steam_sale_branch_actions() -> Result<()> {
        let rules = parse(json!([{"name":"Store","enabled":true,"match":"all",
            "conditions":[{"field":"subject","op":"contains","value":"steam sale"}],
            "question":"Which game is this about?","branches":[
            {"answer":"Grand Theft Auto","threshold":80,"actions":[{"kind":"delete","folder":""}]},
            {"answer":"Skyrim","threshold":0,"actions":[]},
            {"answer":"Star Citizen","threshold":0,"actions":[{"kind":"flag","folder":""}]},
            {"answer":"Other","threshold":0,"actions":[{"kind":"junk","folder":""}]}]}]));
        for (choice, confidence, expected) in [
            ("Grand Theft Auto", 0.8, None),
            ("Grand Theft Auto", 0.81, Some("delete")),
            ("Skyrim", 0.95, None),
            ("Star Citizen", 0.9, Some("flag")),
            ("Other", 0.9, Some("junk")),
        ] {
            let result = plan(&rules, MAIL, |payload| {
                let spec = &payload["questions"]["rule"];
                assert_eq!(spec["type"], "choice");
                assert_eq!(spec["criteria"][choice], choice);
                Ok(
                    json!({"answers":{"rule":{"type":"choice","choice":choice,"confidence":confidence}}}),
                )
            })?;
            assert_eq!(result.first().map(|a| a.kind.as_str()), expected);
        }
        assert!(
            plan(&rules, b"Subject: Other\r\n\r\nSteam Sale", |_| panic!(
                "Subject gate failed"
            ))?
            .is_empty()
        );
        for answer in [
            json!({"type":"choice","choice":"delete","confidence":1}),
            json!({"type":"choice","choice":"Grand Theft Auto","confidence":1.2}),
            json!({"type":"choice","choice":"Grand Theft Auto"}),
            json!({"type":"noul","noul":0.99}),
        ] {
            assert!(plan(&rules, MAIL, |_| Ok(json!({"answers":{"rule":answer}}))).is_err());
        }
        Ok(())
    }

    #[test]
    fn local_matching_order_and_stop() -> Result<()> {
        let mut rule = json!({"name":"Test","enabled":true,"match":"all","question":"","conditions":[
            {"field":"from","op":"equals","value":"store@example.test"},
            {"field":"to","op":"equals","value":"Other@example.test"},
            {"field":"replyTo","op":"starts","value":"Sales@"},
            {"field":"cc","op":"ends","value":"@example.test"},
            {"field":"body","op":"contains","value":"GAMES"},
            {"field":"attachment","op":"ends","value":".TXT"},
            {"field":"size","op":"greater","value":"99"},
            {"field":"size","op":"equals","value":MAIL.len().to_string()}
        ],"branches":[{"answer":"","threshold":0,"actions":[{"kind":"read","folder":""},{"kind":"copy","folder":"Copies"},{"kind":"stop","folder":""}]}]});
        let mut disabled = games();
        disabled["enabled"] = json!(false);
        let actions = plan(&parse(json!([disabled, rule, games()])), MAIL, |_| {
            panic!("Reached Jev after stop")
        })?;
        assert_eq!(
            actions.iter().map(|a| a.kind.as_str()).collect::<Vec<_>>(),
            ["read", "copy"]
        );
        rule["conditions"][1]["op"] = json!("notEquals");
        assert!(evaluate(&parse(json!([rule])), MAIL)?.is_empty());
        rule["match"] = json!("any");
        assert_eq!(evaluate(&parse(json!([rule])), MAIL)?.len(), 2);
        Ok(())
    }

    #[test]
    fn copy_budget_is_shared_by_matching_rules() -> Result<()> {
        let rule: Rule = serde_json::from_value(json!({
            "name":"Copy","enabled":true,"match":"any","conditions":[],"question":"",
            "branches":[{"answer":"","threshold":0,"actions":[{"kind":"copy","folder":"Records"}]}]
        }))?;
        let mut rules = vec![rule; 13];
        assert!(evaluate(&rules, MAIL).is_err());
        rules[0].enabled = false;
        assert_eq!(evaluate(&rules, MAIL)?.len(), 12);
        Ok(())
    }

    #[test]
    fn invalid_rules_rejected_before_processing() {
        for (path, value) in [
            ("/branches/0/answer", json!("no")),
            ("/branches/0/threshold", json!(100)),
            ("/branches/0/actions/0/folder", json!("games\r\nfoo")),
            ("/branches/0/actions/0/kind", json!("forward")),
            (
                "/branches/0/actions",
                json!([{"kind":"delete","folder":""},{"kind":"read","folder":""}]),
            ),
            (
                "/conditions",
                json!([{"field":"size","op":"contains","value":"1"}]),
            ),
            (
                "/conditions",
                json!([{"field":"header","op":"contains","value":"name"}]),
            ),
            ("/question", json!("")),
        ] {
            let mut bad = games();
            *bad.pointer_mut(path).unwrap() = value;
            assert!(validate(&parse(json!([bad]))).is_err(), "{path}");
        }
    }
}
