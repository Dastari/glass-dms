use super::*;

fn identify(servers: &[String]) -> Option<&'static str> {
    if servers.is_empty() {
        return None;
    }
    [
        ("godaddy", ".domaincontrol.com"),
        ("cloudflare", ".ns.cloudflare.com"),
    ]
    .into_iter()
    .find_map(|(provider, suffix)| {
        servers
            .iter()
            .all(|s| s.ends_with(suffix))
            .then_some(provider)
    })
}

pub(super) fn detect(zone: &str) -> Result<Value> {
    ensure!(valid_domain(zone), "invalid domain");
    let response: Value = http()
        .timeout(Duration::from_secs(8))
        .build()?
        .get("https://dns.google/resolve")
        .query(&[("name", zone), ("type", "NS")])
        .send()?
        .error_for_status()?
        .json()?;
    ensure!(
        matches!(response["Status"].as_u64(), Some(0 | 3)),
        "dns lookup"
    );
    let mut servers: Vec<String> = response["Answer"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| {
            r["type"] == 2
                && field(r, "name")
                    .trim_end_matches('.')
                    .eq_ignore_ascii_case(zone)
        })
        .map(|r| field(r, "data").trim_end_matches('.').to_ascii_lowercase())
        .filter(|s| valid_domain(s))
        .collect();
    servers.sort();
    servers.dedup();
    Ok(json!({"name":zone,"nameservers":servers,"provider":identify(&servers)}))
}

pub(super) fn status() -> Value {
    let name = env::var("GLASS_TLS_SERVER_NAME").ok();
    let expiry = env::var("GLASS_TLS_CERT")
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|bytes| openssl::x509::X509::from_pem(&bytes).ok())
        .map(|cert| cert.not_after().to_string());
    json!({"hostname":name.as_deref().unwrap_or(&host()),"managed":name.is_some(),"expires":expiry,
        "provider":config::get("ACME_PROVIDER").unwrap_or_default()})
}

#[test]
fn provider_requires_consistent_ns_suffixes() {
    assert_eq!(identify(&["ns1.domaincontrol.com".into()]), Some("godaddy"));
    assert_eq!(
        identify(&["ann.ns.cloudflare.com".into()]),
        Some("cloudflare")
    );
    for bad in [
        vec![],
        vec!["notdomaincontrol.com".into()],
        vec![
            "ns1.domaincontrol.com".into(),
            "ann.ns.cloudflare.com".into(),
        ],
    ] {
        assert!(identify(&bad).is_none());
    }
}
