//! Share one configuration across the native TLS and reverse-proxy listeners.
use super::*;
use axum::http::Uri;
use sha2::{Digest, Sha256};

const LIMIT_BYTES: usize = 65536;
const PROFILE: &str = "/email.mobileconfig";
const AUTOCONFIG: &str = "/mail/config-v1.1.xml";
const WELL_KNOWN: &str = "/.well-known/autoconfig/mail/config-v1.1.xml";
const OUTLOOK: &str = "/autodiscover/autodiscover.xml";
const FORM: &str = r#"<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Apple Mail setup · Glass Mail</title>
<style>body{color-scheme:light dark;background:Canvas;color:CanvasText;max-width:30rem;margin:10vh auto;padding:1rem;font:1rem/1.5 system-ui}input,button{display:block;font:inherit;padding:.6rem;margin:.6rem 0;border:1px solid GrayText;border-radius:.6rem}input{width:100%;box-sizing:border-box}</style>
<h1>Apple Mail setup</h1><p>Download the IMAP and SMTP settings for your mailbox. Install the profile in Settings and enter your password on your device.</p>
<form action="/email.mobileconfig" method="post"><label>Mailbox address<input type="email" name="email" autocomplete="email" required></label><button>Download Apple Mail profile</button></form></html>"#;

pub fn pop3() -> bool {
    env::var("GLASS_ADVERTISE_POP3").as_deref() == Ok("1")
}

pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route(AUTOCONFIG, get(web))
        .route(WELL_KNOWN, get(web))
        .route(PROFILE, get(web).post(web))
        .route("/autodiscover/{file}", any(web))
        .route("/Autodiscover/{file}", any(web))
        .route("/AutoDiscover/{file}", any(web))
}

// A proxy that forwards an entire discovery subdomain must not expose the
// webmail sign-in, API, static assets or session cookies on that subdomain.
pub async fn start_proxy_listener() -> Result<()> {
    if env::var("GLASS_DISCOVERY_PROXY").as_deref() == Ok("1") {
        let tcp = tokio::net::TcpListener::bind("0.0.0.0:8081").await?;
        let app = routes().route("/", get(web));
        tokio::spawn(async move {
            if let Err(e) = axum::serve(tcp, app).await {
                eprintln!("Discovery listener stopped: {e}");
            }
        });
    }
    Ok(())
}

struct Document {
    mime: &'static str,
    body: String,
    download: bool,
}

async fn web(req: Request) -> Response {
    if !enabled() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, LIMIT_BYTES).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let result =
        tokio::task::spawn_blocking(move || respond(parts.method.as_str(), &parts.uri, &bytes))
            .await;
    let doc = match result {
        Ok(Ok(doc)) => doc,
        Ok(Err(status)) => return status.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let mut response = (
        [
            (header::CONTENT_TYPE, doc.mime),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::X_FRAME_OPTIONS, "DENY"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        doc.body,
    )
        .into_response();
    if doc.download {
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            "attachment; filename=Glass-Mail.mobileconfig"
                .parse()
                .unwrap(),
        );
    }
    response
}

fn respond(method: &str, uri: &Uri, body: &[u8]) -> Result<Document, StatusCode> {
    let path = uri.path().to_ascii_lowercase();
    let form = |data: &[u8]| {
        serde_urlencoded::from_bytes::<Map>(data).map_err(|_| StatusCode::BAD_REQUEST)
    };
    let mut fields = form(uri.query().unwrap_or_default().as_bytes())?;
    let email = match (method, path.as_str()) {
        ("GET" | "HEAD", AUTOCONFIG | WELL_KNOWN) => {
            fields.remove("emailaddress").filter(|s| !s.is_empty())
        }
        ("POST", OUTLOOK) => {
            let xml = std::str::from_utf8(body).map_err(|_| StatusCode::BAD_REQUEST)?;
            let doc = roxmltree::Document::parse(xml).map_err(|_| StatusCode::BAD_REQUEST)?;
            let email = doc
                .descendants()
                .find(|n| {
                    n.is_element()
                        && n.tag_name().name().eq_ignore_ascii_case("EMailAddress")
                        && n.parent().is_some_and(|p| p.has_tag_name("Request"))
                })
                .and_then(|n| n.text())
                .ok_or(StatusCode::BAD_REQUEST)?;
            Some(email.trim().to_owned())
        }
        ("POST", PROFILE) => Some(form(body)?.remove("email").ok_or(StatusCode::BAD_REQUEST)?),
        ("GET" | "HEAD", PROFILE | "/") => {
            if let Some(address) = fields.remove("email").filter(|_| path == PROFILE) {
                Some(address)
            } else {
                return Ok(Document {
                    mime: "text/html; charset=utf-8",
                    body: FORM.into(),
                    download: false,
                });
            }
        }
        _ => return Err(StatusCode::NOT_FOUND),
    };
    let domains = (|| -> Result<Vec<String>> {
        Ok(store()?
            .prepare("SELECT name FROM domains WHERE enabled=1 ORDER BY name")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    })()
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    render(&host(), &domains, &path, email.as_deref(), pop3())
}

fn render(
    h: &str,
    domains: &[String],
    path: &str,
    email: Option<&str>,
    pop: bool,
) -> Result<Document, StatusCode> {
    if !admin::valid_domain(h) {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let mut names = domains
        .iter()
        .filter(|name| admin::valid_domain(name))
        .collect::<Vec<_>>();
    if let Some(address) = email {
        let addr = address
            .parse::<lettre::Address>()
            .map_err(|_| StatusCode::BAD_REQUEST)?;
        if address.chars().any(char::is_control) {
            return Err(StatusCode::BAD_REQUEST);
        }
        names.retain(|s| s.eq_ignore_ascii_case(addr.domain()));
    }
    if names.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }
    let user = email
        .unwrap_or_default()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let body = match path {
        AUTOCONFIG | WELL_KNOWN => {
            let domains = names
                .into_iter()
                .map(|v| format!("<domain>{v}</domain>"))
                .collect::<String>();
            let server = |tag: &str, kind: &str, port: u16, socket: &str| {
                format!(
                    r#"<{tag} type="{kind}"><hostname>{h}</hostname><port>{port}</port><socketType>{socket}</socketType><authentication>password-cleartext</authentication><username>%EMAILADDRESS%</username></{tag}>"#
                )
            };
            format!(
                r#"<clientConfig version="1.1"><emailProvider id="{h}">{domains}<displayName>Glass Mail</displayName><displayShortName>Glass Mail</displayShortName>{}{}{}{}</emailProvider></clientConfig>"#,
                server("incomingServer", "imap", 993, "SSL"),
                if pop {
                    server("incomingServer", "pop3", 995, "SSL")
                } else {
                    String::new()
                },
                server("outgoingServer", "smtp", 465, "SSL"),
                server("outgoingServer", "smtp", 587, "STARTTLS")
            )
        }
        OUTLOOK => {
            let protocol = |kind: &str, port: u16| {
                let smtp = if kind == "SMTP" {
                    "<UsePOPAuth>off</UsePOPAuth><SMTPLast>off</SMTPLast>"
                } else {
                    ""
                };
                format!(
                    "<Protocol><Type>{kind}</Type><Server>{h}</Server><Port>{port}</Port><LoginName>{user}</LoginName><SPA>off</SPA><SSL>on</SSL><AuthRequired>on</AuthRequired>{smtp}</Protocol>"
                )
            };
            format!(
                r#"<Autodiscover xmlns="http://schemas.microsoft.com/exchange/autodiscover/responseschema/2006"><Response xmlns="http://schemas.microsoft.com/exchange/autodiscover/outlook/responseschema/2006a"><Account><AccountType>email</AccountType><Action>settings</Action>{}{}{}</Account></Response></Autodiscover>"#,
                protocol("IMAP", 993),
                if pop {
                    protocol("POP3", 995)
                } else {
                    String::new()
                },
                protocol("SMTP", 465)
            )
        }
        PROFILE => {
            return Ok(Document {
                mime: "application/x-apple-aspen-config",
                body: profile(h, &user),
                download: true,
            });
        }
        _ => return Err(StatusCode::NOT_FOUND),
    };
    Ok(Document {
        mime: "application/xml; charset=utf-8",
        body: format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>{body}"),
        download: false,
    })
}

// Stable identifiers let a second download update the same account.
fn profile(h: &str, user: &str) -> String {
    let id = |kind: &str| {
        let digest = Sha256::digest(format!("glass-mail/{kind}/{h}/{user}"));
        uuid::Builder::from_custom_bytes(digest[..16].try_into().unwrap()).into_uuid()
    };
    let outer = id("profile");
    let inner = id("account");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>PayloadType</key><string>Configuration</string>
<key>PayloadVersion</key><integer>1</integer>
<key>PayloadIdentifier</key><string>net.glassmail.profile.{outer}</string>
<key>PayloadUUID</key><string>{outer}</string>
<key>PayloadDisplayName</key><string>Glass Mail · {user}</string>
<key>PayloadContent</key><array><dict>
<key>PayloadType</key><string>com.apple.mail.managed</string>
<key>PayloadVersion</key><integer>1</integer>
<key>PayloadIdentifier</key><string>net.glassmail.account.{inner}</string>
<key>PayloadUUID</key><string>{inner}</string>
<key>PayloadDisplayName</key><string>{user}</string>
<key>EmailAccountDescription</key><string>{user}</string>
<key>EmailAccountType</key><string>EmailTypeIMAP</string>
<key>EmailAddress</key><string>{user}</string>
<key>IncomingMailServerHostName</key><string>{h}</string>
<key>IncomingMailServerPortNumber</key><integer>993</integer>
<key>IncomingMailServerUseSSL</key><true/>
<key>IncomingMailServerUsername</key><string>{user}</string>
<key>IncomingMailServerAuthentication</key><string>EmailAuthPassword</string>
<key>OutgoingMailServerHostName</key><string>{h}</string>
<key>OutgoingMailServerPortNumber</key><integer>465</integer>
<key>OutgoingMailServerUseSSL</key><true/>
<key>OutgoingMailServerUsername</key><string>{user}</string>
<key>OutgoingMailServerAuthentication</key><string>EmailAuthPassword</string>
<key>OutgoingPasswordSameAsIncomingPassword</key><true/>
</dict></array></dict></plist>"#
    )
}

pub(super) fn serve(io: &mut Wire) -> Result<()> {
    let req = line(io, 4096)?;
    let mut fields = std::str::from_utf8(&req)?.split_ascii_whitespace();
    let method = fields.next().context("method")?;
    let uri = fields.next().context("path")?.parse::<Uri>()?;
    let mut length = 0;
    let mut headers = 0;
    loop {
        let l = line(io, 8192)?;
        headers += l.len();
        ensure!(headers <= 32768);
        if l == b"\r\n" {
            break;
        }
        if let Some((key, value)) = std::str::from_utf8(&l)?.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>()?;
            ensure!(length <= LIMIT_BYTES)
        }
    }
    let mut bytes = vec![0; length];
    io.read_exact(&mut bytes)?;
    let doc = match respond(method, &uri, &bytes) {
        Ok(doc) => doc,
        Err(status) => {
            return say(
                io,
                format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: 0\r\n"),
            );
        }
    };
    let disposition = if doc.download {
        "Content-Disposition: attachment; filename=Glass-Mail.mobileconfig\r\n"
    } else {
        ""
    };
    write!(
        io.get_mut(),
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\n{disposition}Cache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        doc.mime,
        doc.body.len()
    )?;
    if method != "HEAD" {
        io.get_mut().write_all(doc.body.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const HOST: &str = "dms.example.org";

    #[test]
    fn only_enabled_domains_and_explicit_pop() {
        let names = ["example.org".into(), "other.example".into()];
        for pop in [false, true] {
            let doc = render(HOST, &names, WELL_KNOWN, Some("a@EXAMPLE.ORG"), pop).unwrap();
            assert!(!doc.body.contains("other.example"));
            assert_eq!(doc.body.contains("pop3"), pop);
            assert!(doc.body.contains("%EMAILADDRESS%"));
            assert!(
                doc.body
                    .contains("<port>587</port><socketType>STARTTLS</socketType>")
            );
        }
        for user in ["a@elsewhere.example", "a\n@example.org", "bob"] {
            assert!(render(HOST, &names, PROFILE, Some(user), false).is_err());
        }
        assert!(
            render(
                "invalid/host",
                &names,
                OUTLOOK,
                Some("a@example.org"),
                false
            )
            .is_err()
        );
    }

    #[test]
    fn escaped_login_and_stable_profile() {
        let make = |path, user| {
            render(HOST, &["example.org".into()], path, Some(user), false)
                .unwrap()
                .body
        };
        let user = "a&b@example.org";
        let response = make(OUTLOOK, user);
        let doc = roxmltree::Document::parse(&response).unwrap();
        let logins: Vec<_> = doc
            .descendants()
            .filter(|n| n.tag_name().name() == "LoginName")
            .collect();
        assert_eq!(logins.len(), 2);
        assert!(logins.iter().all(|n| n.text() == Some(user)));
        let p = make(PROFILE, user);
        assert!(p.contains("a&amp;b@example.org"));
        assert_eq!(p, make(PROFILE, user));
        assert_ne!(
            p.split("PayloadUUID").nth(1),
            make(PROFILE, "next@example.org")
                .split("PayloadUUID")
                .nth(1)
        );
    }
}
