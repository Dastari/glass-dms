use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use native_tls::{TlsConnector, TlsStream};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
};
pub type Socket = TlsStream<TcpStream>;
pub type Imap = imap::Session<Socket>;

pub fn tls(port: &str, default: u16) -> Result<Socket> {
    let host = if engine::enabled() {
        env::var("GLASS_TLS_SERVER_NAME").unwrap_or_else(|_| host())
    } else {
        host()
    };
    let port = env::var(port)
        .ok()
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(default);
    let timeout = Duration::from_secs(25);
    let (dest, port) = if engine::enabled() {
        ("127.0.0.1", default + 10000)
    } else {
        (host.as_str(), port)
    };
    let tcp = (dest, port)
        .to_socket_addrs()?
        .find_map(|a| TcpStream::connect_timeout(&a, timeout).ok())
        .context("unreachable")?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    let pin = env::var("MAIL_CERT_SHA256").unwrap_or_default();
    let mut builder = TlsConnector::builder();
    if !pin.is_empty() {
        builder
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true);
    }
    let socket = builder.build()?.connect(&host, tcp)?;
    if !pin.is_empty() {
        let der = socket
            .peer_certificate()?
            .context("missing certificate")?
            .to_der()?;
        ensure!(
            format!("{:x}", Sha256::digest(der)) == pin.to_lowercase(),
            "certificate mismatch"
        );
    }
    Ok(socket)
}
pub fn imap(user: &User) -> Result<Imap> {
    if let Some(r) = &user.remote {
        if let Some(link) = &r.oauth {
            return oauth_imap(link.provider, &user.email, &oauth::access(user, link)?);
        }
        return imap_login(
            engine::pull::socket(&r.server, 993)?,
            &r.username,
            &user.password,
        );
    }
    imap_login(tls("IMAP_PORT", 993)?, &user.email, &user.password)
}

struct XOAuth2<'a>(&'a str, &'a str);
impl imap::Authenticator for XOAuth2<'_> {
    type Response = String;
    fn process(&self, challenge: &[u8]) -> String {
        if challenge.is_empty() {
            xoauth2(self.0, self.1)
        } else {
            String::new()
        }
    }
}
fn xoauth2(email: &str, access: &str) -> String {
    format!("user={email}\x01auth=Bearer {access}\x01\x01")
}
pub(crate) fn oauth_imap(provider: oauth::Provider, email: &str, access: &str) -> Result<Imap> {
    let mut client = imap::Client::new(source_tls(provider.incoming("imap"))?);
    client.read_greeting()?;
    client
        .authenticate("XOAUTH2", &XOAuth2(email, access))
        .map_err(|_| anyhow::anyhow!("authentication"))
}
pub(crate) fn oauth_pop(provider: oauth::Provider, email: &str, access: &str) -> Result<Wire> {
    let mut wire = Wire(BufReader::new(source_tls_port(
        provider.incoming("pop"),
        995,
    )?));
    wire.pop_cmd("")?;
    let sasl = STANDARD.encode(xoauth2(email, access));
    if provider == oauth::Provider::Microsoft {
        wire.write("AUTH XOAUTH2")?;
        ensure!(wire.line()?.starts_with(b"+"), "authentication");
        wire.pop_cmd(&sasl)?;
    } else {
        wire.pop_cmd(&format!("AUTH XOAUTH2 {sasl}"))?;
    }
    Ok(wire)
}

struct Plain<'a>(&'a str, &'a str);
impl imap::Authenticator for Plain<'_> {
    type Response = String;
    fn process(&self, _: &[u8]) -> String {
        format!("\0{}\0{}", self.0, self.1)
    }
}

// LOGIN quoted strings cannot carry arbitrary UTF-8. SASL PLAIN transports
// both fields in a base64 response on an already verified TLS connection.
pub fn imap_login(socket: Socket, name: &str, pass: &str) -> Result<Imap> {
    ensure!(!name.contains('\0') && !pass.contains('\0'));
    let mut client = imap::Client::new(socket);
    client.read_greeting()?;
    let auth = if !name.is_ascii() || !pass.is_ascii() {
        client.authenticate("PLAIN", &Plain(name, pass))
    } else {
        client.login(name, pass)
    };
    auth.map_err(|_| anyhow::anyhow!("authentication"))
}
pub struct Wire<T = Socket>(BufReader<T>);
impl<T: Read + Write> Wire<T> {
    fn line(&mut self) -> Result<Vec<u8>> {
        let mut line = Vec::new();
        ensure!(
            (&mut self.0).take(65536).read_until(b'\n', &mut line)? > 0 && line.ends_with(b"\r\n"),
            "connection closed"
        );
        Ok(line)
    }
    fn write(&mut self, cmd: &str) -> Result<()> {
        ensure!(!cmd.contains(['\r', '\n', '\0']));
        write!(self.0.get_mut(), "{cmd}\r\n")?;
        Ok(())
    }
    pub(crate) fn pop_cmd(&mut self, cmd: &str) -> Result<()> {
        if !cmd.is_empty() {
            self.write(cmd)?;
        }
        ensure!(self.line()?.starts_with(b"+OK"), "POP command failed");
        Ok(())
    }
    pub(crate) fn multiline(&mut self, cmd: &str) -> Result<Vec<u8>> {
        self.pop_cmd(cmd)?;
        let mut raw = Vec::new();
        loop {
            let line = self.line()?;
            if line == b".\r\n" {
                return Ok(raw);
            }
            ensure!(
                raw.len() + line.len() <= 25 * 1024 * 1024,
                "POP response too large"
            );
            raw.extend_from_slice(if line.starts_with(b"..") {
                &line[1..]
            } else {
                &line
            });
        }
    }
    fn smtp(&mut self, cmd: &str) -> Result<u16> {
        Ok(self.reply(cmd)?.0)
    }
    fn reply(&mut self, cmd: &str) -> Result<(u16, Vec<String>)> {
        if !cmd.is_empty() {
            self.write(cmd)?
        }
        let mut lines = Vec::new();
        let mut code = None;
        loop {
            let raw = self.line()?;
            let line = &raw[..raw.len() - 2];
            ensure!((3..=510).contains(&line.len()) && lines.len() < 128);
            let status = std::str::from_utf8(&line[..3])?.parse::<u16>()?;
            ensure!(
                (200..=599).contains(&status) && code.replace(status).is_none_or(|c| c == status)
            );
            if line.len() > 3 {
                ensure!(matches!(line[3], b'-' | b' '));
                lines.push(String::from_utf8_lossy(&line[4..]).into_owned());
            }
            if line.get(3) != Some(&b'-') {
                return Ok((status, lines));
            }
        }
    }
}
pub fn pop(user: &User) -> Result<Wire> {
    if let Some(r) = &user.remote {
        if let Some(link) = &r.oauth {
            return oauth_pop(link.provider, &user.email, &oauth::access(user, link)?);
        }
        return pop_login(
            engine::pull::socket(&r.server, 995)?,
            &r.username,
            &user.password,
        );
    }
    pop_login(tls("POP_PORT", 995)?, &user.email, &user.password)
}
pub fn pop_login(socket: Socket, username: &str, password: &str) -> Result<Wire> {
    let mut c = Wire(BufReader::new(socket));
    c.pop_cmd("")?;
    c.pop_cmd(&format!("USER {username}"))?;
    c.pop_cmd(&format!("PASS {password}"))
        .context("authentication")?;
    Ok(c)
}
pub fn retrieve(user: &User, db: &mut Connection) -> Result<()> {
    let rules = behaviour::rules(user)?;
    let mut client = pop(user)?;
    for (num, id, occurrence) in pop_ids(&client.multiline("UIDL")?)? {
        // Preserve old keys. Spaces cannot occur in a valid server UIDL.
        let key;
        let uid = if occurrence == 1 {
            id
        } else {
            key = format!("{id} {occurrence}");
            &key
        };
        if db
            .prepare("SELECT 1 FROM retrieved WHERE account=? AND uid=?")?
            .exists(params![user.owner, uid])?
        {
            continue;
        }
        let raw = client.multiline(&format!("RETR {num}"))?;
        let dest = rules.destination(&raw, "INBOX");
        let mut actions = if dest == Some("INBOX") && !rules.custom.is_empty() {
            behaviour::incoming(user, &rules, db, &raw).unwrap_or_else(|_| {
                engine::record(&user.email, "Rule failed", "POP evaluation");
                vec![]
            })
        } else {
            vec![]
        };
        if !actions.is_empty() && behaviour::rules(user)?.revision != rules.revision {
            actions.clear();
        }
        let mut tx = db.transaction()?;
        if tx.execute(
            "INSERT OR IGNORE INTO retrieved VALUES(?,?)",
            params![user.owner, uid],
        )? > 0
            && let Some(folder) = dest
        {
            if actions.iter().any(|a| !a.mailbox.is_empty()) {
                // Commit a recoverable local copy before any independent APPEND.
                routing::pop(&tx, &user.owner, uid, &raw, folder, &[])?;
                tx.commit()?;
                match routing::pop_transfer(user, &raw, actions) {
                    Ok(local) if behaviour::rules(user)?.revision == rules.revision => {
                        let tx = db.transaction()?;
                        if tx.execute("DELETE FROM messages WHERE account=? AND folder=? AND generation='pop' AND uid=?",params![user.owner,folder,uid])?==1 {
                            if routing::pop(&tx,&user.owner,uid,&raw,folder,&local).is_ok(){
                                tx.commit()?;
                                engine::record(&user.email,"Rule applied","POP transfer");
                            }else{engine::record(&user.email,"Rule failed","POP local action");}
                        }
                    }
                    _ => engine::record(&user.email, "Rule failed", "POP transfer"),
                }
                continue;
            }
            let mut sp = tx.savepoint()?;
            if routing::pop(&sp, &user.owner, uid, &raw, folder, &actions).is_err() {
                engine::record(&user.email, "Rule failed", "POP action");
                sp.rollback()?;
                routing::pop(&sp, &user.owner, uid, &raw, folder, &[])?;
            } else if !actions.is_empty() {
                engine::record(&user.email, "Rule applied", "POP");
            }
            sp.commit()?;
        }
        tx.commit()?;
    }
    let _ = client.pop_cmd("QUIT");
    Ok(())
}

// The connection has already been authenticated by system trust or an exact certificate pin.
pub fn submit(
    user: &User,
    envelope: &str,
    recipients: &[String],
    raw: &[u8],
    uncertain: &mut bool,
) -> Result<Vec<String>> {
    let oauth = user.remote.as_ref().and_then(|r| r.oauth.as_ref());
    let mut wire = if let Some(link) = oauth {
        oauth_smtp(link.provider)?
    } else {
        let mut wire = Wire(BufReader::new(if let Some(r) = &user.remote {
            engine::pull::socket(&r.smtp, 465)?
        } else {
            tls("SMTP_PORT", 465)?
        }));
        ensure!(wire.smtp("")? == 220);
        wire
    };
    let (status, lines) = wire.reply("EHLO [127.0.0.1]")?;
    ensure!(status == 250);
    let capabilities = lines
        .iter()
        .skip(1)
        .map(|s| s.to_ascii_uppercase())
        .collect::<Vec<_>>();
    let supports = |name: &str| {
        capabilities
            .iter()
            .any(|s| s.split_ascii_whitespace().next() == Some(name))
    };
    let mechanism = if oauth.is_some() { "XOAUTH2" } else { "PLAIN" };
    ensure!(
        capabilities.iter().any(|s| s
            .strip_prefix("AUTH ")
            .is_some_and(|v| v.split_ascii_whitespace().any(|m| m == mechanism))),
        "authentication mechanism unavailable"
    );
    let mut options = String::new();
    if !envelope.is_ascii()
        || recipients.iter().any(|s| !s.is_ascii())
        || engine::has_utf8_headers(raw)?
    {
        ensure!(supports("SMTPUTF8"), "SMTPUTF8 unavailable");
        options.push_str(" SMTPUTF8");
    }
    if !raw.is_ascii() {
        ensure!(supports("8BITMIME"), "8BITMIME unavailable");
        options.push_str(" BODY=8BITMIME");
    }
    let auth = if let Some(link) = oauth {
        STANDARD.encode(xoauth2(&user.email, &oauth::access(user, link)?))
    } else {
        STANDARD.encode(format!(
            "\0{}\0{}",
            user.remote.as_ref().map_or(&user.email, |r| &r.username),
            user.password
        ))
    };
    ensure!(wire.smtp(&format!("AUTH {mechanism} {auth}"))? == 235);
    ensure!(wire.smtp(&format!("MAIL FROM:<{envelope}>{options}"))? == 250);
    let mut refused = Vec::new();
    for rcpt in recipients {
        if !matches!(wire.smtp(&format!("RCPT TO:<{rcpt}>"))?, 250..=252) {
            refused.push(rcpt.clone());
        }
    }
    ensure!(refused.len() < recipients.len(), "recipients refused");
    ensure!(wire.smtp("DATA")? == 354);
    let mut body = Vec::with_capacity(raw.len() + 5);
    for line in raw.split_inclusive(|b| *b == b'\n') {
        if line.starts_with(b".") {
            body.push(b'.');
        }
        body.extend_from_slice(line);
    }
    if !body.ends_with(b"\r\n") {
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b".\r\n");
    *uncertain = true;
    wire.0.get_mut().write_all(&body)?;
    let code = wire.smtp("")?;
    *uncertain = false;
    ensure!(code == 250, "delivery rejected");
    let _ = wire.write("QUIT");
    Ok(refused)
}

pub fn source_tls(host: &str) -> Result<Socket> {
    source_tls_port(host, 993)
}
pub fn source_tls_port(host: &str, port: u16) -> Result<Socket> {
    Ok(TlsConnector::new()?.connect(host, source_tcp(host, port)?)?)
}
fn source_tcp(host: &str, port: u16) -> Result<TcpStream> {
    let timeout = Duration::from_secs(45);
    let tcp = (host, port)
        .to_socket_addrs()?
        .find_map(|a| TcpStream::connect_timeout(&a, timeout).ok())
        .context("unreachable")?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    Ok(tcp)
}

fn oauth_smtp(provider: oauth::Provider) -> Result<Wire> {
    let host = provider.smtp();
    if provider == oauth::Provider::Google {
        let mut wire = Wire(BufReader::new(source_tls_port(host, 465)?));
        ensure!(wire.smtp("")? == 220);
        return Ok(wire);
    }
    // SMTP submission on 587 requires upgrading before sending credentials.
    let mut plain = Wire(BufReader::new(source_tcp(host, 587)?));
    ensure!(plain.smtp("")? == 220);
    let (code, lines) = plain.reply("EHLO [127.0.0.1]")?;
    ensure!(
        code == 250
            && lines
                .iter()
                .any(|s| s.trim().eq_ignore_ascii_case("STARTTLS"))
    );
    ensure!(plain.smtp("STARTTLS")? == 220 && plain.0.buffer().is_empty());
    let tls = TlsConnector::new()?.connect(host, plain.0.into_inner())?;
    Ok(Wire(BufReader::new(tls)))
}
// RFC 1939 allows identical copies to have the same unique-id.
pub fn pop_ids(list: &[u8]) -> Result<Vec<(u32, &str, i64)>> {
    let mut numbers = std::collections::HashSet::new();
    let mut copies = HashMap::new();
    let mut ids = Vec::new();
    for line in std::str::from_utf8(list)?.lines() {
        let (num, id) = line.split_once(' ').context("missing UIDL")?;
        ensure!(num.bytes().all(|b| b.is_ascii_digit()));
        let num = num.parse::<u32>()?;
        ensure!(num > 0 && numbers.insert(num));
        ensure!((1..=70).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic()));
        let occurrence = copies.entry(id).or_insert(0);
        *occurrence += 1;
        ids.push((num, id, *occurrence));
    }
    Ok(ids)
}

#[test]
fn validates_pop_maildrop() {
    assert_eq!(
        pop_ids(b"1 a\r\n3 a\r\n").unwrap(),
        [(1, "a", 1), (3, "a", 2)]
    );
    for list in ["1 a\r\n1 b", "0 a", "2 ", "1 ab cd", "1 a\0", "-1 a"] {
        assert!(pop_ids(list.as_bytes()).is_err());
    }
}

#[test]
fn oauth_sasl_wire_format() {
    use imap::Authenticator;
    let auth = XOAuth2("test@example.org", "test-token");
    assert_eq!(
        auth.process(b""),
        "user=test@example.org\x01auth=Bearer test-token\x01\x01"
    );
    assert_eq!(auth.process(b"error"), "");
}
