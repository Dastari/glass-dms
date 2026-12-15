// RFC 8461. DNS is a hint to refresh, never authority to revoke a cached policy.
use super::*;
use mail_auth::{MessageAuthenticator, common::cache::NoCache, mta_sts::MtaSts};
use openssl::x509::X509;
use std::net::ToSocketAddrs;

#[derive(Debug)]
pub(super) struct Policy {
    mode: String,
    mx: Vec<String>,
    age: i64,
}
fn dns_name(s: &str) -> bool {
    s.len() <= 253
        && s.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}
fn matches_name(pattern: &str, name: &str) -> bool {
    if let Some(suffix) = pattern.strip_prefix("*.") {
        name.split_once('.')
            .is_some_and(|(label, rest)| !label.is_empty() && rest.eq_ignore_ascii_case(suffix))
    } else {
        pattern.eq_ignore_ascii_case(name)
    }
}
impl Policy {
    fn parse(body: &str) -> Result<Self> {
        ensure!(body.len() <= 65536);
        let mut version = None;
        let mut mode = None;
        let mut age = None;
        let mut mx = vec![];
        for line in body.lines() {
            let (key, value) = line.split_once(':').context("policy field")?;
            let value = value.trim_matches([' ', '\t']);
            match key {
                "version" => ensure!(version.replace(value).is_none() && value == "STSv1"),
                "mode" => ensure!(
                    mode.replace(value).is_none()
                        && matches!(value, "enforce" | "testing" | "none")
                ),
                "max_age" => {
                    ensure!(
                        age.is_none()
                            && value.len() <= 10
                            && value.bytes().all(|b| b.is_ascii_digit())
                    );
                    age = Some(value.parse::<i64>()?);
                }
                "mx" => {
                    ensure!(dns_name(value.strip_prefix("*.").unwrap_or(value)));
                    mx.push(value.to_owned());
                }
                _ => ensure!(
                    !key.is_empty()
                        && key
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                ),
            }
        }
        let mode = mode.context("missing mode")?;
        ensure!(version.is_some() && (mode == "none" || !mx.is_empty()));
        Ok(Self {
            mode: mode.to_owned(),
            mx,
            age: age.context("missing max_age")?,
        })
    }
    pub(super) fn enforce(&self) -> bool {
        self.mode == "enforce"
    }
    pub(super) fn permits(&self, host: &str) -> bool {
        !self.enforce() || self.mx.iter().any(|p| matches_name(p, host))
    }
}

// Chain and hostname are already verified by the TLS client. Require DNS SAN
// explicitly to rule out a certificate accepted via legacy common-name fallback.
pub(super) fn san(der: &[u8], host: &str) -> bool {
    X509::from_der(der)
        .ok()
        .and_then(|c| c.subject_alt_names())
        .is_some_and(|names| {
            names
                .iter()
                .filter_map(|n| n.dnsname())
                .any(|p| matches_name(p, host))
        })
}

fn fetch(domain: &str) -> Result<String> {
    let name = format!("mta-sts.{domain}");
    ensure!(dns_name(&name));
    let addresses = (name.as_str(), 443)
        .to_socket_addrs()?
        .filter(|a| outbound::public_mx(a.ip()))
        .take(8)
        .collect::<Vec<_>>();
    ensure!(!addresses.is_empty());
    let response = reqwest::blocking::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .tls_info(true)
        .resolve_to_addrs(&name, &addresses)
        .build()?
        .get(format!("https://{name}/.well-known/mta-sts.txt"))
        .send()?;
    ensure!(response.status() == reqwest::StatusCode::OK);
    let cert = response
        .extensions()
        .get::<reqwest::tls::TlsInfo>()
        .and_then(|info| info.peer_certificate())
        .context("policy TLS certificate")?;
    ensure!(san(cert, &name));
    let mut body = String::new();
    response.take(65537).read_to_string(&mut body)?;
    Ok(body)
}

fn refresh(
    db: &Connection,
    domain: &str,
    id: Option<&str>,
    download: impl FnOnce() -> Result<String>,
) -> Result<Option<Policy>> {
    let cached = db
        .query_row(
            "SELECT policy_id,body FROM sts_cache WHERE domain=? AND expires>unixepoch()",
            [domain],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    let old = cached
        .as_ref()
        .map(|(_, body)| Policy::parse(body))
        .transpose()?;
    let Some(id) =
        id.filter(|v| (1..=32).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphanumeric()))
    else {
        return Ok(old);
    };
    if cached.as_ref().is_some_and(|(known, _)| known == id) {
        return Ok(old);
    }
    let Ok((body, policy)) = download().and_then(|s| Ok((s.clone(), Policy::parse(&s)?))) else {
        return Ok(old);
    };
    db.execute("INSERT OR REPLACE INTO sts_cache(domain,policy_id,body,expires) VALUES(?,?,?,unixepoch()+?)",params![domain,id,body,policy.age])?;
    db.execute("DELETE FROM sts_cache WHERE expires<=unixepoch()", [])?;
    Ok(Some(policy))
}

pub(super) fn lookup(db: &Connection, domain: &str) -> Result<Option<Policy>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let record = rt
        .block_on(async {
            let resolver = MessageAuthenticator::new_system_conf()?;
            resolver
                .txt_lookup::<MtaSts>(format!("_mta-sts.{domain}."), None::<&NoCache<_, _>>)
                .await
        })
        .ok();
    refresh(db, domain, record.as_ref().map(|v| v.id.as_str()), || {
        fetch(domain)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const BODY: &str = "version: STSv1\r\nmode: enforce\r\nmx: *.example.org\r\nmx: relay.example.net\r\nmax_age: 600\r\n";
    #[test]
    fn policy_and_names() -> Result<()> {
        let policy = Policy::parse(BODY)?;
        assert!(policy.permits("MX.example.org") && policy.permits("relay.example.net"));
        for name in [
            "example.org",
            "a.b.example.org",
            "mx.example.org.evil",
            "xrelay.example.net",
        ] {
            assert!(!policy.permits(name));
        }
        for extra in [
            "mode: none",
            "mx: *.*.org",
            "max_age: 1",
            "mx: https://bad.example",
        ] {
            assert!(Policy::parse(&format!("{BODY}{extra}")).is_err())
        }
        assert!(Policy::parse("mode: enforce\nversion: STSv1\nmax_age: 1").is_err());
        assert!(Policy::parse(&BODY.replace("enforce", "testing"))?.permits("other.test"));
        Ok(())
    }
    #[test]
    fn dns_cannot_downgrade_cached_tls() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        let domain = "example.org";
        refresh(&db, domain, Some("abc"), || Ok(BODY.into()))?;
        for id in [None, Some("abc"), Some("bad!")] {
            assert!(
                refresh(&db, domain, id, || panic!("unexpected HTTP"))?
                    .unwrap()
                    .enforce()
            );
        }
        assert!(
            refresh(&db, domain, Some("new"), || bail!("TLS failed"))?
                .unwrap()
                .enforce()
        );
        assert!(
            refresh(&db, domain, Some("new"), || Ok("invalid".into()))?
                .unwrap()
                .enforce()
        );
        db.execute("UPDATE sts_cache SET expires=0", [])?;
        assert!(refresh(&db, domain, None, || panic!())?.is_none());
        assert!(
            !refresh(&db, domain, Some("none"), || Ok(
                "mode: none\nversion: STSv1\nmax_age: 0".into()
            ))?
            .unwrap()
            .enforce()
        );
        Ok(())
    }
}
