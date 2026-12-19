use super::*;
use regex::Regex;
use std::sync::LazyLock;

static SENSITIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:pass(?:word|code)|one[- ]?time|otp|2fa|mfa|two[- ]factor|(?:verif(?:y|ication)|security|sign[- ]?in|log[- ]?in|authentication|access|confirmation|reset) (?:your |the )?(?:identity|account|device|code|link|login|attempt)|magic link|medical (?:report|record|result)|patient|confidential|tax file number|social security number|bank statement|private key|recovery (?:code|phrase))\b").unwrap()
});
static LINKS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)(?:https?://|www\.)[^\s<>"']+"#).unwrap());
static CODES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:(?:code|otp|pin|passcode|token)\s*(?:is\s*)?[:=\-]?\s*[a-z0-9_-]{4,}|\d{4,8}|\d{3}[- ]\d{3})\b").unwrap()
});
static FINANCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:[a-z]{2}\d{2}(?:[ ]?[a-z0-9]){11,30}|(?:bsb|iban|account|acct|routing|card|cvv|cvc)(?: number| no\.?)?\s*[:#-]?\s*\d(?:[ -]?\d){2,33}|\d(?:[ -]?\d){8,33})\b").unwrap()
});

pub fn sensitive(raw: &[u8]) -> Result<bool> {
    let m = mail_parser::MessageParser::default()
        .parse(raw)
        .context("Invalid mail")?;
    Ok(SENSITIVE.is_match(m.subject().unwrap_or_default())
        || (0..m.text_body_count())
            .filter_map(|i| m.body_text(i))
            .any(|s| SENSITIVE.is_match(&s)))
}
pub(super) fn redact(p: &Policy, text: &str) -> String {
    let mut text = text.to_string();
    for (enabled, pattern, replacement) in [
        (p.redact_links, &*LINKS, "[link]"),
        (p.redact_finance, &*FINANCE, "[financial ID]"),
        (p.redact_codes, &*CODES, "[code]"),
    ] {
        if enabled {
            text = pattern.replace_all(&text, replacement).into_owned();
        }
    }
    text
}
pub fn sample(p: &Policy, mut evidence: Value) -> Result<Value> {
    for (key, value) in evidence.as_object_mut().context("Missing evidence")? {
        let limit = if key == "body" { p.body_limit } else { 1000 };
        let s = redact(p, value.as_str().context("Invalid evidence")?);
        *value = json!(s.chars().take(limit).collect::<String>());
    }
    Ok(evidence)
}
