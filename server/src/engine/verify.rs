use super::*;
use mail_auth::{
    AuthenticatedMessage, AuthenticationResults, DmarcResult, MessageAuthenticator,
    common::headers::HeaderWriter,
    dmarc::{Policy, verify::DmarcParameters},
    spf::verify::SpfParameters,
};
pub fn check(
    raw: &[u8],
    ip: IpAddr,
    helo: &str,
    sender: &str,
) -> Result<(String, bool, Option<String>)> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let resolver = MessageAuthenticator::new_system_conf()?;
        let message = AuthenticatedMessage::parse(raw).context("invalid mail")?;
        let spf = resolver
            .verify_spf(SpfParameters::verify_mail_from(ip, helo, &host(), sender))
            .await;
        let dkim = resolver.verify_dkim(&message).await;
        let domain = sender.rsplit_once('@').map(|v| v.1).unwrap_or(helo);
        let dmarc = resolver
            .verify_dmarc(DmarcParameters::new(&message, &dkim, domain, &spf))
            .await;
        // Require the exact signing domain, an enforced DMARC policy and one
        // unambiguous author in both the authenticator and our MIME parser.
        let branded = matches!(dmarc.dkim_result(), DmarcResult::Pass)
            && matches!(dmarc.policy(), Policy::Quarantine | Policy::Reject)
            && dmarc
                .dmarc_record()
                .is_some_and(|r| !r.t && matches!(r.p, Policy::Quarantine | Policy::Reject))
            && dkim.iter().any(|v| {
                matches!(v.result(), mail_auth::DkimResult::Pass)
                    && v.signature()
                        .is_some_and(|s| s.d.eq_ignore_ascii_case(dmarc.domain()))
            })
            && message.from.len() == 1
            && single_author(raw, dmarc.domain());
        let failed = matches!(dmarc.result(), DmarcResult::Fail(_));
        ensure!(!failed || dmarc.policy() != Policy::Reject, "DMARC reject");
        let hostname = host();
        let results = AuthenticationResults::new(&hostname)
            .with_spf_mailfrom_result(&spf, ip, sender, helo)
            .with_dkim_results(&dkim, message.from.first().map_or("", String::as_str))
            .with_dmarc_result(&dmarc);
        Ok((
            results.to_header(),
            failed && dmarc.policy() == Policy::Quarantine,
            branded.then(|| dmarc.domain().to_ascii_lowercase()),
        ))
    })
}

fn single_author(raw: &[u8], domain: &str) -> bool {
    let Some(m) = mail_parser::MessageParser::default().parse(raw) else {
        return false;
    };
    m.headers()
        .iter()
        .filter(|h| h.name.as_str().eq_ignore_ascii_case("from"))
        .count()
        == 1
        && m.from().is_some_and(|a| {
            a.iter().count() == 1
                && a.first()
                    .and_then(|a| a.address())
                    .and_then(|s| s.parse::<lettre::Address>().ok())
                    .is_some_and(|a| a.domain().eq_ignore_ascii_case(domain))
        })
}

#[test]
fn reject_ambiguous_or_mismatched_author_for_logos() {
    for from in [
        "a@example.test, b@example.test",
        "a@example.test\r\nFrom: b@example.test",
        "a@sub.example.test",
        "a@other.test",
    ] {
        assert!(!single_author(
            format!("From: {from}\r\n\r\n").as_bytes(),
            "example.test"
        ));
    }
    assert!(single_author(
        b"From: Name <a@EXAMPLE.test>\r\n\r\n",
        "example.test"
    ));
}
