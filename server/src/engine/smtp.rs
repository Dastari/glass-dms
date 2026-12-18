mod chunk;
use super::*;
use chunk::{Chunks, Frame};
use mail_auth::{
    common::{
        crypto::{RsaKey, Sha256},
        headers::HeaderWriter,
    },
    dkim::DkimSigner,
};
use smtp_proto::{AUTH_LOGIN, AUTH_PLAIN, MAIL_BODY_7BIT, MAIL_SMTPUTF8, Request as Cmd};

struct ReversePath {
    address: String,
    utf8: bool,
    seven_bit: bool,
    encrypted: bool,
}

// Local domain keys are ASCII. Use the same A-label for lookup and the
// disabled-domain check, without changing the case of an external local part.
pub(super) fn mailbox(address: &str) -> Option<String> {
    if address.len() > 254 || address.parse::<lettre::Address>().is_err() {
        return None;
    }
    let (user, domain) = address.rsplit_once('@')?;
    let domain = idna::domain_to_ascii_strict(domain).ok()?;
    let canonical = format!("{user}@{domain}");
    (canonical.len() <= 254 && user.len() <= 64).then_some(canonical)
}

/// A non-ASCII body alone requires 8BITMIME, not SMTPUTF8. Inspect the raw
/// header bytes before any RFC 2047 decoding, including MIME part headers.
pub(crate) fn has_utf8_headers(raw: &[u8]) -> Result<bool> {
    if raw.is_ascii() {
        return Ok(false);
    }
    let message = mail_parser::MessageParser::default()
        .parse(raw)
        .context("invalid message headers")?;
    international_headers(&message)
}
fn international_headers(message: &mail_parser::Message<'_>) -> Result<bool> {
    let mut international = false;
    for part in &message.parts {
        let headers = message
            .raw_message
            .get(part.offset_header as usize..part.offset_body as usize)
            .context("invalid message headers")?;
        if !headers.is_ascii() {
            std::str::from_utf8(headers).context("invalid message headers")?;
            international = true;
        }
        if let mail_parser::PartType::Message(nested) = &part.body
            && part.encoding == mail_parser::Encoding::None
        {
            international |= international_headers(nested)?;
        }
    }
    Ok(international)
}

fn resolve(db: &Connection, to: &str) -> Result<Option<String>> {
    let to = to.to_ascii_lowercase();
    if let Some(address) = lookup(db, &to)? {
        return Ok(Some(address));
    }
    // An unqualified Postmaster reaches the server operator. Only use the
    // fallback for qualified addresses if the domain is enabled here.
    if let Some(domain) = to.strip_prefix("postmaster@") {
        if !db
            .prepare("SELECT 1 FROM domains WHERE name=? AND enabled=1")?
            .exists([domain])?
        {
            return Ok(None);
        }
    } else if to != "postmaster" {
        return Ok(None);
    }
    admin::postmaster(db)
}
pub(crate) fn check_recipient(address: &str) -> Result<()> {
    let db = storage::open(&file())?;
    db.execute_batch("PRAGMA query_only=ON")?;
    let address = mailbox(address)
        .context("invalid recipient")?
        .to_ascii_lowercase();
    let target = lookup(&db, &address)?.context("no active local delivery")?;
    println!("{address} -> {target}");
    Ok(())
}
fn lookup(db: &Connection, to: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "WITH recipient(email) AS (SELECT email FROM enabled_mailboxes WHERE email=?1
         UNION ALL
         SELECT m.email FROM aliases a JOIN enabled_mailboxes m USING(email)
         JOIN domain_grants g ON g.owner=m.owner
         JOIN domains d ON d.name=g.domain AND d.enabled=1
         WHERE a.address=?1 AND a.address LIKE '%@'||d.name)
         SELECT m.email FROM recipient r LEFT JOIN local_redirects f ON f.source=r.email
         JOIN enabled_mailboxes m ON m.email=coalesce(f.target,r.email)",
            [to],
            |r| r.get(0),
        )
        .optional()?)
}
fn local(db: &Connection, address: &str) -> Result<bool> {
    Ok(db
        .prepare("SELECT 1 FROM domains WHERE name=?")?
        .exists([address
            .rsplit_once('@')
            .context("address")?
            .1
            .to_ascii_lowercase()])?)
}
// Strip untrusted trace fields after inbound verification and before submission
// signing. Preserve bytes, continuation lines and MIME parts of everything else.
fn clean_headers(raw: &mut Vec<u8>, submission: bool) {
    let mut offset = 0;
    let mut kept = 0;
    let mut skip = false;
    while offset < raw.len() {
        let Some(len) = raw[offset..].iter().position(|b| *b == b'\n') else {
            break;
        };
        let end = offset + len + 1;
        let line = &raw[offset..end];
        if line == b"\r\n" {
            break;
        }
        if !matches!(line[0], b' ' | b'\t') {
            skip = line.iter().position(|b| *b == b':').is_some_and(|colon| {
                let key = line[..colon].trim_ascii_end();
                key.eq_ignore_ascii_case(b"Authentication-Results")
                    || key.eq_ignore_ascii_case(b"Return-Path")
                    || key.eq_ignore_ascii_case(b"BIMI-Indicator")
                    || key.eq_ignore_ascii_case(b"BIMI-Location")
                    || key.eq_ignore_ascii_case(b"BIMI-Logo-Preference")
                    || (submission
                        && (key.eq_ignore_ascii_case(b"Bcc")
                            || key.eq_ignore_ascii_case(b"Resent-Bcc")))
            });
        }
        if !skip {
            if kept != offset {
                raw.copy_within(offset..end, kept);
            }
            kept += end - offset;
        }
        offset = end;
    }
    if kept != offset {
        raw.copy_within(offset.., kept);
        raw.truncate(raw.len() - (offset - kept));
    }
}
// RFC 5321 sections 4.1.3 and 4.4. The greeting identifies the claimed
// host, while the address in parentheses always comes from the TCP peer.
fn trace_source(helo: &str, ip: IpAddr) -> String {
    let peer = match ip {
        IpAddr::V4(addr) => format!("[{addr}]"),
        IpAddr::V6(addr) => format!("[IPv6:{addr}]"),
    };
    let valid_name = helo.len() <= 253
        && helo.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
        });
    let valid_literal = helo
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .is_some_and(|s| {
            s.parse::<std::net::Ipv4Addr>().is_ok()
                || (s
                    .get(..5)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("IPv6:"))
                    && s[5..].parse::<std::net::Ipv6Addr>().is_ok())
        });
    let source = if valid_name || valid_literal {
        helo
    } else {
        "unknown"
    };
    format!("{source} ({peer})")
}

fn deliver(
    db: &Connection,
    user: Option<&str>,
    path: &ReversePath,
    targets: &[String],
    mut raw: Vec<u8>,
    ip: IpAddr,
    helo: &str,
) -> Result<()> {
    let sender = path.address.as_str();
    if user.is_some() {
        clean_headers(&mut raw, true);
    }
    let parsed = if user.is_some() || !raw.is_ascii() {
        Some(
            mail_parser::MessageParser::default()
                .parse(&raw)
                .context("invalid message headers")?,
        )
    } else {
        None
    };
    let subject = parsed
        .as_ref()
        .and_then(|m| m.subject())
        .unwrap_or("")
        .chars()
        .take(998)
        .collect::<String>();
    let mut batch = None;
    let international = parsed
        .as_ref()
        .map(international_headers)
        .transpose()?
        .unwrap_or(false);
    ensure!(!international || path.utf8, "SMTPUTF8 required");
    if let Some(email) = user {
        ensure!(
            ownership::can_send_as(db, email, sender)?,
            "sender disabled"
        );
        let m = parsed.as_ref().context("invalid From")?;
        ensure!(
            m.from().is_some_and(|a| a.iter().count() == 1
                && a.first()
                    .and_then(|a| a.address())
                    .and_then(mailbox)
                    .is_some_and(|s| s.eq_ignore_ascii_case(sender)))
                && m.headers()
                    .iter()
                    .filter(|h| h.name.as_str().eq_ignore_ascii_case("from"))
                    .count()
                    == 1,
            "invalid From"
        );
        let domain = sender.rsplit_once('@').context("domain")?.1;
        let key: Vec<u8> = db.query_row(
            "SELECT dkim FROM domains WHERE name=? AND enabled=1",
            [domain],
            |r| r.get(0),
        )?;
        let key = config::open(format!("dkim/{domain}").as_bytes(), &key)?;
        let rsa =
            RsaKey::<Sha256>::from_key_der(rustls_pki_types::PrivateKeyDer::Pkcs1(key.into()))
                .map_err(|_| anyhow::anyhow!("DKIM key"))?;
        let sig = DkimSigner::from_key(rsa)
            .domain(domain)
            .selector("glass")
            .headers([
                "From",
                "To",
                "Subject",
                "Date",
                "Message-ID",
                "Content-Type",
                "MIME-Version",
            ])
            .sign(&raw)
            .map_err(|_| anyhow::anyhow!("DKIM"))?
            .to_header();
        raw = [sig.as_bytes(), &raw].concat();
    }
    let mut folder = "INBOX";
    let mut authenticated_domain = user.and_then(|_| {
        sender
            .rsplit_once('@')
            .map(|(_, domain)| domain.to_ascii_lowercase())
    });
    if user.is_none() {
        let (header, junk, domain) = verify::check(&raw, ip, helo, sender)?;
        authenticated_domain = domain;
        clean_headers(&mut raw, false);
        raw = [header.as_bytes(), &raw].concat();
        if junk {
            folder = "Junk"
        }
    }
    let protocol = match (path.utf8, path.encrypted, user.is_some()) {
        (true, true, true) => "UTF8SMTPSA",
        (false, true, true) => "ESMTPSA",
        (true, true, false) => "UTF8SMTPS",
        (false, true, false) => "ESMTPS",
        (true, false, _) => "UTF8SMTP",
        (false, false, _) => "ESMTP",
    };
    let trace = format!(
        "Received: from {} by {} with {protocol}; {}\r\n",
        trace_source(helo, ip),
        host(),
        chrono::Utc::now().to_rfc2822()
    );
    let raw = [trace.as_bytes(), &raw].concat();
    let tx = db.unchecked_transaction()?;
    if let Some(email) = user {
        ensure!(
            ownership::can_send_as(&tx, email, sender)?,
            "sender disabled"
        );
    }
    let mut seen = HashSet::new();
    let mut local_copy = None;
    for to in targets {
        if let Some(mail) = resolve(&tx, to)? {
            if seen.insert(mail.clone()) {
                let copy = local_copy.get_or_insert_with(|| {
                    [format!("Return-Path: <{sender}>\r\n").as_bytes(), &raw].concat()
                });
                let Some(destination) = behaviour::delivery(&tx, &mail, copy, folder)? else {
                    engine::log(&tx, &mail, "Blocked delivery discarded", "SMTP", copy.len());
                    continue;
                };
                let target = boxid(&tx, &mail, destination)?;
                let uid = insert(&tx, target, copy, "", None)?;
                routing::enqueue(&tx, destination, target, uid)?;
                engine::log(&tx, &mail, "SMTP received", destination, copy.len());
                if let Some(domain) = &authenticated_domain {
                    brand::record(&tx, target, uid, domain)?;
                }
            }
        } else {
            ensure!(user.is_some() && !local(&tx, to)? && outbound::enabled());
            tx.execute(
                "INSERT INTO spool(sender,rcpt,raw) VALUES(?,?,?)",
                params![user.context("authenticated sender")?, to, raw],
            )?;
            let id = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO spool_message(id,batch,subject) VALUES(?,?,?)",
                params![id, *batch.get_or_insert(id), subject],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}
// The protocol parser also understands extensions that we do not advertise.
fn parameters(raw: &[u8], mail: bool, extended: bool) -> std::result::Result<(), &'static str> {
    let invalid = "501 5.5.4 Invalid parameter";
    let unsupported = "555 5.5.4 Unsupported parameter";
    let (_, tail) = std::str::from_utf8(raw)
        .map_err(|_| invalid)?
        .rsplit_once('>')
        .ok_or(invalid)?;
    if !tail.starts_with([' ', '\r']) {
        return Err(invalid);
    }
    let mut body = false;
    let mut size = false;
    let mut utf8 = false;
    for param in tail.split_ascii_whitespace() {
        if !mail || !extended {
            return Err(unsupported);
        }
        let upper = param.to_ascii_uppercase();
        if let Some(value) = upper.strip_prefix("SIZE=") {
            if size
                || !(1..=20).contains(&value.len())
                || !value.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(invalid);
            }
            size = true;
        } else if upper == "SMTPUTF8" {
            if utf8 {
                return Err(invalid);
            }
            utf8 = true;
        } else if matches!(upper.as_str(), "BODY=7BIT" | "BODY=8BITMIME") {
            if body {
                return Err(invalid);
            }
            body = true;
        } else {
            return Err(unsupported);
        }
    }
    Ok(())
}

fn delivery_reply(result: Result<()>) -> &'static str {
    let reply = match result {
        Ok(()) => "250 2.0.0 Accepted",
        Err(e) if e.to_string() == "SMTPUTF8 required" => "554 5.6.9 SMTPUTF8 required for headers",
        Err(e) if e.to_string() == "invalid message headers" => "554 5.6.0 Invalid message headers",
        Err(e) if e.to_string() == "DMARC reject" => "550 5.7.1 DMARC policy",
        Err(e) if e.to_string() == "invalid From" => "553 Invalid From",
        Err(e) if e.to_string() == "quota" => "452 Mailbox full",
        Err(_) => "451 Temporary storage error",
    };
    if !reply.starts_with('2') {
        record("", "SMTP delivery failed", reply);
    }
    reply
}

fn valid_line(content: &[u8], seven_bit: bool, headers: &mut bool) -> bool {
    *headers &= content != b"\r\n";
    content.len() <= 1000
        && (*headers || !seven_bit || content.is_ascii())
        && content
            .strip_suffix(b"\r\n")
            .is_some_and(|line| !line.iter().any(|b| matches!(b, 0 | b'\r' | b'\n')))
}

fn challenge(io: &mut Wire, text: &str) -> Result<Vec<u8>> {
    say(io, format!("334 {}", STANDARD.encode(text)))?;
    let l = line(io, 12288)?;
    ensure!(l != b"*\r\n", "cancelled");
    Ok(STANDARD.decode(&l[..l.len() - 2])?)
}
pub fn run(io: Wire, ip: IpAddr, port: u16, tls: Option<TlsAcceptor>) -> Result<()> {
    session(io, ip, port, tls, &store()?)
}
fn session(
    mut io: Wire,
    ip: IpAddr,
    port: u16,
    mut tls: Option<TlsAcceptor>,
    db: &Connection,
) -> Result<()> {
    let mut extended = false;
    let submission = port != 10025;
    say(&mut io, format!("220 {} ESMTP Glass Mail", host()))?;
    let mut user: Option<String> = None;
    let mut greeting = false;
    let mut helo = String::new();
    let mut sender: Option<ReversePath> = None;
    let mut targets = Vec::<String>::new();
    let mut chunks = Chunks::Ready;
    loop {
        let raw = line(&mut io, 4096)?;
        check_login(db)?;
        let text = &raw[..raw.len() - 2];
        if text
            .split(|b| *b == b' ')
            .next()
            .is_some_and(|v| v.eq_ignore_ascii_case(b"BDAT"))
        {
            let reply = match chunks.receive(&mut io, text, extended && !targets.is_empty())? {
                Frame::Close => return say(&mut io, "501 5.5.4 Invalid BDAT size"),
                Frame::Reply(reply) => reply,
                Frame::Complete(body) => {
                    check_login(db)?;
                    let from = sender.take().context("sender")?;
                    let recipients = std::mem::take(&mut targets);
                    // A chunk may split a CRLF pair, a MIME header or a UTF-8 sequence.
                    // CHUNKING alone does not permit BINARYMIME or dot unstuffing.
                    let mut headers = true;
                    if !body
                        .split_inclusive(|b| *b == b'\n')
                        .all(|line| valid_line(line, from.seven_bit, &mut headers))
                    {
                        "554 5.6.0 Invalid message line"
                    } else {
                        let result =
                            deliver(db, user.as_deref(), &from, &recipients, body, ip, &helo);
                        if result.is_ok() {
                            chunks = Chunks::Ready;
                        }
                        delivery_reply(result)
                    }
                }
            };
            say(&mut io, reply)?;
            continue;
        }
        let max = if text
            .get(..5)
            .is_some_and(|v| v.eq_ignore_ascii_case(b"MAIL "))
            && extended
        {
            512 + 26 + 16 + 10
        } else {
            512
        };
        let allow_utf8 = text.get(..5).is_some_and(|verb| {
            verb.eq_ignore_ascii_case(b"MAIL ")
                || verb.eq_ignore_ascii_case(b"RCPT ")
                || (extended && verb.eq_ignore_ascii_case(b"VRFY "))
        });
        if raw.len() > max
            || (!allow_utf8 && !text.is_ascii())
            || std::str::from_utf8(text).map_or(true, |s| s.chars().any(char::is_control))
        {
            say(&mut io, "500 Invalid command line")?;
            continue;
        }
        let command = match Cmd::parse(&mut raw.iter()) {
            Ok(cmd) => cmd,
            Err(e) => {
                say(
                    &mut io,
                    match e {
                        smtp_proto::Error::UnknownCommand => "500 Unknown command",
                        smtp_proto::Error::UnsupportedParameter { .. } => {
                            "555 Unsupported parameter"
                        }
                        _ => "501 Syntax error in parameters",
                    },
                )?;
                continue;
            }
        };
        let fields = text.split(|c| *c == b' ').count();
        let valid = match &command {
            Cmd::StartTls | Cmd::Quit | Cmd::Rset | Cmd::Data => fields == 1,
            Cmd::Ehlo { .. } | Cmd::Helo { .. } => fields == 2,
            Cmd::Auth { .. } => fields <= 3,
            _ => true,
        };
        if !valid {
            say(&mut io, "501 Syntax error in parameters")?;
            continue;
        }
        let reply = match command {
            Cmd::Bdat { .. } => return say(&mut io, "501 5.5.4 Invalid BDAT syntax"),
            Cmd::Quit => return say(&mut io, "221 Closing connection"),
            Cmd::Rset => {
                chunks = Chunks::Ready;
                sender = None;
                targets.clear();
                "250 OK"
            }
            _ if matches!(chunks, Chunks::Failed) => "503 5.5.1 RSET required",
            Cmd::Data if matches!(chunks, Chunks::Receiving(_)) => {
                chunks = Chunks::Failed;
                "503 5.5.1 Cannot mix DATA and BDAT, RSET required"
            }
            Cmd::Rcpt { .. } if matches!(chunks, Chunks::Receiving(_)) => "503 5.5.1 Bad sequence",
            Cmd::Noop { .. } => "250 OK",
            Cmd::Help { .. } => "214 HELO EHLO MAIL RCPT DATA RSET NOOP VRFY HELP QUIT",
            Cmd::Vrfy { .. } => "252 Cannot verify",
            Cmd::Helo { host: h } => {
                extended = false;
                chunks = Chunks::Ready;
                helo = h.to_string();
                greeting = true;
                sender = None;
                targets.clear();
                say(&mut io, format!("250 {}", host()))?;
                continue;
            }
            Cmd::Ehlo { host: h } => {
                extended = true;
                chunks = Chunks::Ready;
                helo = h.to_string();
                greeting = true;
                sender = None;
                targets.clear();
                say(
                    &mut io,
                    format!(
                        "250-{}\r\n250-SIZE {LIMIT}\r\n250-8BITMIME\r\n250-SMTPUTF8\r\n250-CHUNKING",
                        host()
                    ),
                )?;
                if tls.is_some() {
                    say(&mut io, "250-STARTTLS")?
                } else if submission && user.is_none() {
                    say(&mut io, "250-AUTH PLAIN LOGIN")?
                }
                "250 PIPELINING"
            }
            Cmd::StartTls if tls.is_some() && extended && sender.is_none() => {
                if !io.buffer().is_empty() {
                    return say(&mut io, "554 STARTTLS cannot be pipelined");
                }
                say(&mut io, "220 Begin TLS")?;
                let socket = tls
                    .take()
                    .unwrap()
                    .accept(io.into_inner())
                    .map_err(|_| anyhow::anyhow!("TLS"))?;
                io = BufReader::new(Box::new(socket));
                greeting = false;
                extended = false;
                helo.clear();
                continue;
            }
            Cmd::Auth { .. } if !submission => "502 AUTH unsupported",
            Cmd::Auth { .. } if !extended || user.is_some() || sender.is_some() => {
                "503 Bad sequence"
            }
            Cmd::Auth { .. } if tls.is_some() => "538 5.7.11 Encryption required",
            Cmd::Auth { mechanism, .. } if !matches!(mechanism, AUTH_PLAIN | AUTH_LOGIN) => {
                "504 5.5.4 Unsupported authentication mechanism"
            }
            Cmd::Auth {
                mechanism,
                initial_response,
            } => {
                let result = (|| -> Result<String> {
                    let first = if initial_response.is_empty() {
                        challenge(
                            &mut io,
                            if mechanism == AUTH_LOGIN {
                                "Username:"
                            } else {
                                ""
                            },
                        )?
                    } else {
                        STANDARD.decode(initial_response.as_bytes())?
                    };
                    if mechanism == AUTH_PLAIN {
                        plain(&first, ip, "SMTP")
                    } else {
                        ensure!(mechanism == AUTH_LOGIN);
                        authenticate(
                            std::str::from_utf8(&first)?,
                            std::str::from_utf8(&challenge(&mut io, "Password:")?)?,
                            ip,
                            "SMTP",
                        )
                    }
                })();
                match result {
                    Ok(email) if !ownership::allowed(db, &email)? => {
                        return say(&mut io, "535 5.7.8 Authentication failed");
                    }
                    Ok(email) => {
                        user = Some(email);
                        "235 2.7.0 Authenticated"
                    }
                    Err(e) if e.to_string() == "cancelled" || e.is::<base64::DecodeError>() => {
                        "501 5.5.2 Invalid or cancelled authentication response"
                    }
                    Err(e) if e.is::<std::io::Error>() || e.to_string() == "invalid line" => {
                        return Err(e);
                    }
                    Err(_) => "535 5.7.8 Authentication failed",
                }
            }
            Cmd::Mail { .. } if submission && user.is_none() => "530 Authentication required",
            Cmd::Mail { .. }
                if let Some(email) = user.as_deref()
                    && !ownership::allowed(db, email)? =>
            {
                "553 5.7.1 Sender disabled"
            }
            Cmd::Mail { from } if greeting && sender.is_none() => {
                let utf8 = from.flags & MAIL_SMTPUTF8 != 0;
                let address = if from.address.is_empty() {
                    Some(String::new())
                } else {
                    mailbox(&from.address)
                };
                if let Err(reply) = parameters(&raw, true, extended) {
                    reply
                } else if !utf8 && !text.is_ascii() {
                    "550 5.6.7 SMTPUTF8 required for sender"
                } else if address.is_none()
                    || (from.address.is_empty()
                        && !text.ends_with(b"<>")
                        && !text.windows(3).any(|w| w == b"<> "))
                {
                    "501 Invalid reverse path"
                } else if matches!(user.as_deref(),Some(s) if !ownership::can_send_as(db,s,address.as_deref().unwrap_or_default())?)
                {
                    "553 Sender not authorized"
                } else if from.size > LIMIT {
                    "552 Message too large"
                } else {
                    sender = Some(ReversePath {
                        address: address.context("sender")?,
                        utf8,
                        seven_bit: from.flags & MAIL_BODY_7BIT != 0,
                        encrypted: tls.is_none(),
                    });
                    "250 Sender accepted"
                }
            }
            Cmd::Rcpt { to } if sender.is_some() => {
                let operator =
                    to.address.is_empty() && text.to_ascii_lowercase().ends_with(b"<postmaster>");
                let addr = if operator {
                    "postmaster".to_owned()
                } else {
                    mailbox(&to.address).unwrap_or_default()
                };
                if let Err(reply) = parameters(&raw, false, extended) {
                    reply
                } else if !text.is_ascii() && !sender.as_ref().is_some_and(|s| s.utf8) {
                    "553 5.6.7 SMTPUTF8 required for recipient"
                } else if addr.is_empty() {
                    "501 Invalid forward path"
                } else if targets.len() >= 100 {
                    "452 Too many recipients"
                } else if operator && resolve(db, &addr)?.is_none() {
                    "550 5.1.1 No local postmaster"
                } else if !operator
                    && !(resolve(db, &addr)?.is_some()
                        || (user.is_some() && outbound::enabled() && !local(db, &addr)?))
                {
                    "550 5.1.1 Recipient unavailable or relay denied"
                } else {
                    if !targets.contains(&addr) {
                        targets.push(addr)
                    }
                    "250 Recipient accepted"
                }
            }
            Cmd::Data if !targets.is_empty() => {
                say(&mut io, "354 End with <CRLF>.<CRLF>")?;
                let mut body = vec![];
                let mut malformed = false;
                let mut headers = true;
                let seven_bit = sender.as_ref().is_some_and(|s| s.seven_bit);
                loop {
                    let l = line(&mut io, 65536)?;
                    if l == b".\r\n" {
                        break;
                    }
                    let content = l.strip_prefix(b".").unwrap_or(&l);
                    malformed |= !valid_line(content, seven_bit, &mut headers);
                    if !malformed && body.len() <= LIMIT {
                        body.extend_from_slice(content);
                    }
                }
                check_login(db)?;
                let from = sender.take().context("sender")?;
                let recipients = std::mem::take(&mut targets);
                if malformed {
                    "554 5.6.0 Invalid message line"
                } else if body.len() > LIMIT {
                    "552 Message too large"
                } else {
                    delivery_reply(deliver(
                        db,
                        user.as_deref(),
                        &from,
                        &recipients,
                        body,
                        ip,
                        &helo,
                    ))
                }
            }
            Cmd::Mail { .. } | Cmd::Rcpt { .. } | Cmd::Data | Cmd::StartTls => {
                "503 Command unavailable or out of sequence"
            }
            _ => "502 Command not implemented",
        };
        say(&mut io, reply)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, io::Cursor, rc::Rc};
    struct Transcript(Cursor<Vec<u8>>, Rc<RefCell<Vec<u8>>>);
    impl Read for Transcript {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(buf)
        }
    }
    impl Write for Transcript {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.1.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn replies(port: u16, lines: &[&str]) -> Result<Vec<u16>> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch("INSERT INTO domains(name,dkim) VALUES ('glass.test',X'FF');
                          INSERT INTO accounts(email,domain,hash) VALUES ('a@glass.test','glass.test','unused');")?;
        db.execute_batch("INSERT INTO domains(name,dkim) VALUES ('xn--bcher-kva.test',X'FF');
                          INSERT INTO accounts(email,domain,hash) VALUES ('élise@glass.test','glass.test','unused'), ('a@xn--bcher-kva.test','xn--bcher-kva.test','unused');")?;
        let out = Rc::new(RefCell::new(Vec::new()));
        let input = format!("{}\r\nQUIT\r\n", lines.join("\r\n"));
        let stream = Transcript(Cursor::new(input.into_bytes()), out.clone());
        session(
            BufReader::new(Box::new(stream)),
            "127.0.0.1".parse()?,
            port,
            None,
            &db,
        )?;
        let response = String::from_utf8(out.take())?;
        if lines.contains(&"EHLO client.test") {
            assert!(response.contains("250-8BITMIME\r\n250-SMTPUTF8\r\n250-CHUNKING\r\n"));
        }
        Ok(response
            .lines()
            .filter(|line| line.as_bytes()[3] != b'-')
            .map(|line| line[..3].parse().unwrap())
            .collect())
    }

    #[test]
    fn remove_untrusted_trace_and_submission_bcc_only_in_headers() {
        let mut raw = b"Return-Path: <bogus>\r\nSubject: original\r\n folded\r\nAUTHENTICATION-RESULTS: fake;\r\n spf=pass\r\nBimi-Indicator: fake\r\n fake\r\nBIMI-Location: fake\r\nbimi-logo-preference: fake\r\nBcc: address\r\n other\r\nResent-Bcc: private\r\n\r\nBcc: body\r\n".to_vec();
        let mut inbound = raw.clone();
        clean_headers(&mut raw, true);
        clean_headers(&mut inbound, false);
        assert_eq!(raw, b"Subject: original\r\n folded\r\n\r\nBcc: body\r\n");
        assert_eq!(inbound, b"Subject: original\r\n folded\r\nBcc: address\r\n other\r\nResent-Bcc: private\r\n\r\nBcc: body\r\n");
    }
    #[test]
    fn received_header_separates_greeting_and_peer_address() -> Result<()> {
        let ip = "2001:db8::1".parse()?;
        assert_eq!(
            trace_source("client.test", ip),
            "client.test ([IPv6:2001:db8::1])"
        );
        assert_eq!(
            trace_source("[IPv6:::1]", "192.0.2.1".parse()?),
            "[IPv6:::1] ([192.0.2.1])"
        );
        for bad in [
            "-bad.test",
            "a..test",
            "a)by(b",
            "a\r\nBcc: x",
            "[IPv6:bad]",
        ] {
            assert_eq!(trace_source(bad, ip), "unknown ([IPv6:2001:db8::1])");
        }
        Ok(())
    }

    #[test]
    fn alias_needs_both_domains_and_enabled_target() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(
            "INSERT INTO domains(name,dkim) VALUES ('one.test',X'FF'), ('two.test',X'FF');
            INSERT INTO accounts(email,domain,hash) VALUES ('me@one.test','one.test','x');
            INSERT INTO aliases VALUES ('alias@two.test','me@one.test');",
        )?;
        let owner = "me@one.test";
        let alias = "alias@two.test";
        assert!(resolve(&db, alias)?.is_none());
        ownership::set_domains(&db, owner, &["one.test".into(), "two.test".into()])?;
        assert!(ownership::can_send_as(&db, owner, alias)?);
        assert_eq!(resolve(&db, alias)?.as_deref(), Some(owner));
        db.execute_batch(
            "INSERT INTO accounts(email,domain,hash) VALUES ('dest@one.test','one.test','x');
        INSERT INTO local_redirects VALUES ('me@one.test','dest@one.test');",
        )?;
        assert!(!ownership::can_send_as(&db, "dest@one.test", alias)?);
        assert_eq!(resolve(&db, alias)?.as_deref(), Some("dest@one.test"));
        assert_eq!(resolve(&db, owner)?.as_deref(), Some("dest@one.test"));
        db.execute(
            "INSERT INTO suspended_accounts VALUES ('dest@one.test')",
            [],
        )?;
        assert!(resolve(&db, alias)?.is_none());
        db.execute("DELETE FROM local_redirects", [])?;
        ownership::set_domains(&db, owner, &["one.test".into()])?;
        assert!(!ownership::can_send_as(&db, owner, alias)?);
        ownership::set_domains(&db, owner, &["two.test".into()])?;
        assert!(resolve(&db, alias)?.is_none());
        assert!(resolve(&db, owner)?.is_none());
        Ok(())
    }

    #[test]
    fn signed_local_submission_is_deduplicated_and_private() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        domain(&db, "glass.test")?;
        db.execute_batch("INSERT INTO accounts(email,domain,hash) VALUES ('a@glass.test','glass.test','unused');
                          INSERT INTO boxes(email,name) VALUES ('a@glass.test','INBOX');
                          INSERT INTO aliases(address,email) VALUES ('postmaster@glass.test','a@glass.test');")?;
        let raw = b"From: a@glass.test\r\nBcc: private@glass.test\r\nSubject: Test\r\n\r\nMail\r\n"
            .to_vec();
        deliver(
            &db,
            Some("a@glass.test"),
            &ReversePath {
                address: "a@glass.test".into(),
                utf8: false,
                seven_bit: false,
                encrypted: true,
            },
            &["A@glass.test".into(), "postmaster@glass.test".into()],
            raw,
            "127.0.0.1".parse()?,
            "client.test",
        )?;
        let (count, stored): (u32, Vec<u8>) =
            db.query_row("SELECT count(*), raw FROM letters", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let stored = String::from_utf8(stored)?;
        assert_eq!(count, 1);
        assert!(stored.starts_with("Return-Path: <a@glass.test>\r\nReceived:"));
        assert!(stored.contains("DKIM-Signature:"));
        assert!(!stored.contains("private@glass.test"));
        let author: String = db.query_row(
            "SELECT domain FROM authenticated_senders JOIN letters ON id=letter",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(author, "glass.test");
        Ok(())
    }

    #[test]
    fn transaction_sequence_and_parameters() -> Result<()> {
        let codes = replies(
            10025,
            &[
                "MAIL FROM:<>",
                "HELO client.test",
                "MAIL FROM:<> SIZE=10",
                "EHLO client.test",
                "MAIL FROM:<> SIZE=30000000",
                "MAIL FROM:<> BODY=BINARYMIME",
                "MAIL FROM:<> SIZE=1 SIZE=2",
                "MAIL FROM:<> BODY=8BITMIME SIZE=10",
                "MAIL FROM:<>",
                "DATA",
                "RCPT TO:<a@glass.test> NOTIFY=FAILURE",
                "RCPT TO:<a@glass.test>",
                "RSET",
                "DATA",
                "DATA foo",
                "QUIT now",
                &format!("NOOP {}", "x".repeat(506)),
                "HELP",
            ],
        )?;
        assert_eq!(
            codes,
            [
                220, 503, 250, 555, 250, 552, 555, 501, 250, 503, 503, 555, 250, 250, 503, 501,
                501, 500, 214, 221
            ]
        );
        Ok(())
    }

    #[test]
    fn invalid_data_drains_to_terminator_and_resets() -> Result<()> {
        for bad in ["bad\0data", "bad\rdata", &"x".repeat(999)] {
            assert_eq!(
                replies(
                    10025,
                    &[
                        "EHLO client.test",
                        "MAIL FROM:<>",
                        "RCPT TO:<a@glass.test>",
                        "DATA",
                        bad,
                        "..",
                        "QUIT",
                        ".",
                        "DATA",
                        "NOOP"
                    ]
                )?,
                [220, 250, 250, 250, 354, 554, 503, 250, 221]
            );
        }
        Ok(())
    }

    #[test]
    fn bdat_drains_rejected_frames_and_requires_reset() -> Result<()> {
        assert_eq!(
            replies(
                10025,
                &[
                    "HELO client.test",
                    "MAIL FROM:<>",
                    "RCPT TO:<a@glass.test>",
                    "BDAT 6 LAST",
                    "QUIT",
                    "RSET",
                    "EHLO client.test",
                    "MAIL FROM:<>",
                    "RCPT TO:<a@glass.test>",
                    "BDAT 3",
                    "x",
                    "RCPT TO:<a@glass.test>",
                    "DATA",
                    "BDAT 6 LAST",
                    "QUIT",
                    "MAIL FROM:<>",
                    "RSET",
                    "MAIL FROM:<>",
                    "RCPT TO:<a@glass.test>",
                    "BDAT 6 LAST extra",
                    "QUIT",
                    "BDAT 6 LAST",
                    "QUIT",
                    "RSET",
                    "MAIL FROM:<>",
                ]
            )?,
            [
                220, 250, 250, 250, 503, 250, 250, 250, 250, 250, 503, 503, 503, 503, 250, 250,
                250, 501, 503, 250, 250, 221
            ]
        );
        Ok(())
    }

    #[test]
    fn bdat_applies_data_checks_across_chunk_boundaries() -> Result<()> {
        for bad in [
            "x\0y\r\n",
            "bad\n",
            "bad\rline\r\n",
            "no CRLF",
            "café\r\n",
            &format!("{}\r\n", "x".repeat(999)),
        ] {
            let payload = format!("\n{bad}");
            assert_eq!(
                replies(
                    10025,
                    &[
                        "EHLO client.test",
                        "MAIL FROM:<> BODY=7BIT",
                        "RCPT TO:<a@glass.test>",
                        "BDAT 1",
                        &format!("\rBDAT {}\r\n{payload}BDAT 0 LAST", payload.len()),
                        "MAIL FROM:<>",
                        "RSET",
                        "MAIL FROM:<>",
                    ]
                )?,
                [220, 250, 250, 250, 250, 250, 554, 503, 250, 250, 221]
            );
        }
        Ok(())
    }

    #[test]
    fn bdat_reassembles_exact_octets_before_signed_delivery() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        domain(&db, "glass.test")?;
        db.execute_batch(
            "INSERT INTO accounts(email,domain,hash) VALUES ('a@glass.test','glass.test','unused');
                          INSERT INTO boxes(email,name) VALUES ('a@glass.test','INBOX');",
        )?;
        let raw =
            "From: a@glass.test\r\nSubject: Message\r\n\r\n.\r\n..café\r\nQUIT\r\n".as_bytes();
        let mut input = raw;
        let mut chunks = Chunks::Ready;
        for _ in raw {
            assert!(matches!(
                chunks.receive(&mut input, b"BDAT 1", true)?,
                Frame::Reply("250 2.0.0 Chunk received")
            ));
        }
        let Frame::Complete(body) = chunks.receive(&mut input, b"bdat 0 last", true)? else {
            panic!("missing final message")
        };
        assert_eq!(body, raw);
        deliver(
            &db,
            Some("a@glass.test"),
            &ReversePath {
                address: "a@glass.test".into(),
                utf8: false,
                seven_bit: false,
                encrypted: true,
            },
            &["a@glass.test".into()],
            body,
            "127.0.0.1".parse()?,
            "client.test",
        )?;
        let stored: Vec<u8> = db.query_row("SELECT raw FROM letters", [], |r| r.get(0))?;
        assert!(stored.ends_with(raw));
        Ok(())
    }

    #[test]
    fn bdat_caps_whole_message_and_rejects_short_or_ambiguous_frames() -> Result<()> {
        let mut chunks = Chunks::Receiving(vec![0]);
        let mut input = std::io::repeat(1).take(LIMIT as u64 + 5);
        assert!(matches!(
            chunks.receive(&mut input, format!("BDAT {LIMIT} LAST").as_bytes(), true)?,
            Frame::Reply("552 5.3.4 Message too large")
        ));
        assert_eq!(input.limit(), 5);
        assert!(matches!(
            chunks.receive(&mut input, b"BDAT 18446744073709551616", true)?,
            Frame::Close
        ));
        assert!(
            Chunks::Ready
                .receive(&mut input, b"BDAT 6 LAST", true)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn authentication_challenges_require_advertised_mechanism() -> Result<()> {
        assert_eq!(
            replies(
                10465,
                &[
                    "HELO client.test",
                    "AUTH LOGIN",
                    "EHLO client.test",
                    "AUTH CRAM-MD5",
                    "AUTH PLAIN",
                    "*",
                    "AUTH PLAIN !!!",
                    "MAIL FROM:<>"
                ]
            )?,
            [220, 250, 503, 250, 504, 334, 501, 501, 530, 221]
        );
        Ok(())
    }
    #[test]
    fn smtp_utf8_is_scoped_to_one_transaction() -> Result<()> {
        let codes = replies(
            10025,
            &[
                "HELO client.test",
                "MAIL FROM:<> SMTPUTF8",
                "EHLO client.test",
                "MAIL FROM:<élise@sender.test>",
                "MAIL FROM:<> SMTPUTF8 SMTPUTF8",
                "MAIL FROM:<élise@sender.test> SMTPUTF8 BODY=8BITMIME",
                "RCPT TO:<élise@glass.test>",
                "RCPT TO:<a@bücher.test>",
                "RSET",
                "MAIL FROM:<>",
                "RCPT TO:<élise@glass.test>",
                "RCPT TO:<a@glass.test>",
                "DATA",
                "From: a@glass.test",
                "Subject: Grüße",
                "",
                "body",
                ".",
                "MAIL FROM:<> BODY=7BIT",
                "RCPT TO:<a@glass.test>",
                "DATA",
                "From: a@glass.test",
                "",
                "Grüße",
                ".",
            ],
        )?;
        assert_eq!(
            codes,
            [
                220, 250, 555, 250, 550, 501, 250, 250, 250, 250, 250, 553, 250, 354, 554, 250,
                250, 354, 554, 221
            ]
        );
        Ok(())
    }

    #[test]
    fn smtp_utf8_domains_and_local_parts_are_validated() -> Result<()> {
        assert_eq!(
            mailbox("Müller@BÜCHER.test").as_deref(),
            Some("Müller@xn--bcher-kva.test")
        );
        assert!(mailbox(&format!("{}@glass.test", "é".repeat(33))).is_none());
        assert!(mailbox("a@bad_domain.test").is_none());
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(
            "INSERT INTO domains(name,enabled,dkim) VALUES ('xn--bcher-kva.test',0,X'FF');",
        )?;
        let address = mailbox("test@bücher.test").unwrap();
        assert!(local(&db, &address)?);
        assert_eq!(resolve(&db, &address)?, None);
        Ok(())
    }

    #[test]
    fn header_internationalization_distinguishes_body_and_mime_headers() -> Result<()> {
        let parser = mail_parser::MessageParser::default();
        let body = parser
            .parse("Subject: =?UTF-8?B?w6k=?=\r\n\r\ncafé\r\n".as_bytes())
            .unwrap();
        assert!(!international_headers(&body)?);
        let multipart = parser.parse("Content-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Disposition: attachment; filename=\"café\"\r\n\r\nbody\r\n--x--\r\n".as_bytes()).unwrap();
        assert!(international_headers(&multipart)?);
        let nested = "Content-Type: message/rfc822\r\n\r\nSubject: café\r\n\r\nbody\r\n";
        assert!(has_utf8_headers(nested.as_bytes())?);
        let bad = parser.parse(b"Subject: bad\xff\r\n\r\nbody\r\n").unwrap();
        assert!(international_headers(&bad).is_err());
        Ok(())
    }

    #[test]
    fn international_headers_survive_signing_and_local_delivery() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        domain(&db, "glass.test")?;
        db.execute_batch(
            "INSERT INTO accounts(email,domain,hash) VALUES ('a@glass.test','glass.test','unused');
                          INSERT INTO boxes(email,name) VALUES ('a@glass.test','INBOX');",
        )?;
        let path = ReversePath {
            address: "a@glass.test".into(),
            utf8: true,
            seven_bit: false,
            encrypted: true,
        };
        let message = "From: a@glass.test\r\nSubject: Grüße\r\n\r\nbody\r\n".as_bytes();
        let submit = |targets: &[String]| {
            deliver(
                &db,
                Some(&path.address),
                &path,
                targets,
                message.to_vec(),
                "127.0.0.1".parse()?,
                "client.test",
            )
        };
        submit(&["a@glass.test".into()])?;
        let raw = db.query_row("SELECT raw FROM letters", [], |r| r.get::<_, Vec<u8>>(0))?;
        assert!(has_utf8_headers(&raw)?);
        let stored = std::str::from_utf8(&raw)?;
        assert!(stored.contains("with UTF8SMTPSA;"));
        assert!(stored.contains("Subject: Grüße"));
        Ok(())
    }
}
