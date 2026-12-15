use super::*;
pub fn serve(io: &mut Wire) -> Result<()> {
    let req = line(io, 4096)?;
    let mut fields = std::str::from_utf8(&req)?.split_ascii_whitespace();
    let method = fields.next().context("method")?;
    let path = fields
        .next()
        .context("path")?
        .split('?')
        .next()
        .unwrap_or_default()
        .to_lowercase();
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
            ensure!(length <= 65536)
        }
    }
    io.read_exact(&mut vec![0; length])?;
    let h = host();
    ensure!(
        h.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
    );
    let body = match (method, path.as_str()) {
        ("GET", "/mail/config-v1.1.xml" | "/.well-known/autoconfig/mail/config-v1.1.xml") => {
            let names = store()?
                .prepare("SELECT name FROM domains WHERE enabled=1")?
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let domains = names
                .iter()
                .map(|v| format!("<domain>{v}</domain>"))
                .collect::<String>();
            let server = |tag: &str, kind: &str, port: u16| {
                format!(
                    r#"<{tag} type="{kind}"><hostname>{h}</hostname><port>{port}</port><socketType>SSL</socketType><authentication>password-cleartext</authentication><username>%EMAILADDRESS%</username></{tag}>"#
                )
            };
            format!(
                r#"<clientConfig version="1.1"><emailProvider id="{h}">{domains}<displayName>Glass Mail</displayName><displayShortName>Glass Mail</displayShortName>{}{}{}</emailProvider></clientConfig>"#,
                server("incomingServer", "imap", 993),
                server("incomingServer", "pop3", 995),
                server("outgoingServer", "smtp", 465)
            )
        }
        ("POST", "/autodiscover/autodiscover.xml") => {
            let protocol = |kind: &str, port: u16| {
                format!(
                    "<Protocol><Type>{kind}</Type><Server>{h}</Server><Port>{port}</Port><SSL>on</SSL><SPA>off</SPA><AuthRequired>on</AuthRequired></Protocol>"
                )
            };
            format!(
                r#"<Autodiscover xmlns="http://schemas.microsoft.com/exchange/autodiscover/responseschema/2006"><Response xmlns="http://schemas.microsoft.com/exchange/autodiscover/outlook/responseschema/2006a"><Account><AccountType>email</AccountType><Action>settings</Action>{}{}</Account></Response></Autodiscover>"#,
                protocol("IMAP", 993),
                protocol("SMTP", 465)
            )
        }
        _ => {
            return say(
                io,
                "HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n",
            );
        }
    };
    write!(
        io.get_mut(),
        "HTTP/1.1 200 OK\r\nContent-Type: application/xml; charset=utf-8\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    Ok(())
}
