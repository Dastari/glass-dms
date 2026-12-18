use super::*;
use lettre::transport::smtp::{
    authentication::{Credentials, Mechanism},
    client::{SmtpConnection, TlsParameters},
    commands::{Data, Mail, Rcpt},
    extension::{ClientId, Extension, MailBodyParameter, MailParameter},
};
use mail_auth::{MessageAuthenticator, common::cache::NoCache};
use std::net::ToSocketAddrs;
pub fn enabled() -> bool {
    config::get("GLASS_OUTBOUND").is_ok_and(|v| v == "1")
}
pub fn set_mode(db: &Connection, domain: &str, mode: &str, backup: bool) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    let backup_key = format!("fallback/{domain}");
    tx.execute("DELETE FROM settings WHERE key=?", [&backup_key])?;
    if backup {
        tx.execute(
            "INSERT INTO settings VALUES(?,?)",
            params![
                backup_key,
                config::seal(backup_key.as_bytes(), mode.as_bytes())?
            ],
        )?;
    }
    ensure!(crate::admin::valid_domain(domain) && matches!(mode, "direct" | "smtp2go"));
    let key = format!("delivery/{domain}");
    tx.execute(
        "INSERT OR REPLACE INTO settings VALUES(?,?)",
        params![
            key,
            config::seal(format!("route/{key}").as_bytes(), mode.as_bytes())?
        ],
    )?;
    tx.commit()?;
    Ok(())
}
pub fn fallback(db: &Connection, domain: &str, primary: &str) -> Result<Option<&'static str>> {
    let key = format!("fallback/{}", domain.to_ascii_lowercase());
    let sealed: Option<Vec<u8>> = db
        .query_row("SELECT value FROM settings WHERE key=?", [&key], |r| {
            r.get(0)
        })
        .optional()?;
    if let Some(value) = sealed
        && config::open(key.as_bytes(), &value)? == primary.as_bytes()
    {
        return Ok(Some(if primary == "direct" {
            "smtp2go"
        } else {
            "direct"
        }));
    }
    Ok(None)
}
pub fn uses_relay(db: &Connection, domain: &str) -> Result<bool> {
    let primary = mode(db, domain)?;
    Ok(primary == "smtp2go" || fallback(db, domain, &primary)?.is_some())
}
pub fn mode(db: &Connection, domain: &str) -> Result<String> {
    // Preserve the server-wide route for installations predating per-domain settings.
    for key in [
        format!("delivery/{}", domain.to_ascii_lowercase()),
        "delivery".into(),
    ] {
        let sealed: Option<Vec<u8>> = db
            .query_row("SELECT value FROM settings WHERE key=?", [&key], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(bytes) = sealed {
            let value =
                String::from_utf8(config::open(format!("route/{key}").as_bytes(), &bytes)?)?;
            ensure!(matches!(value.as_str(), "direct" | "smtp2go"));
            return Ok(value);
        }
    }
    Ok("direct".into())
}
#[derive(Debug)]
struct NoMail;
impl std::fmt::Display for NoMail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Domain does not accept mail")
    }
}
impl std::error::Error for NoMail {}

fn destinations<'a>(domain: &str, exchanges: impl Iterator<Item = &'a str>) -> Result<Vec<String>> {
    let mut hosts = Vec::new();
    let mut explicit = false;
    for exchange in exchanges {
        explicit = true;
        let mx = exchange.trim_end_matches('.');
        if !mx.is_empty() {
            hosts.push(mx.to_owned());
        }
    }
    // RFC 5321 §5.1 implicit MX and RFC 7505 explicit null MX.
    if !explicit {
        hosts.push(domain.to_owned());
    }
    if hosts.is_empty() {
        return Err(NoMail.into());
    }
    Ok(hosts)
}

fn route(domain: &str) -> Result<Vec<String>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let resolver = MessageAuthenticator::new_system_conf()?;
        let answer = match resolver.mx_lookup(domain, None::<&NoCache<_, _>>).await {
            Ok(answer) => answer,
            Err(mail_auth::Error::Dns(mail_auth::DnsError::RecordNotFound(code))) => {
                return match u16::from(code) {
                    0 => destinations(domain, std::iter::empty()),
                    3 => Err(NoMail.into()),
                    _ => bail!("Temporary DNS error"),
                };
            }
            Err(error) => return Err(error.into()),
        };
        let mut mx = answer.rrset.iter().collect::<Vec<_>>();
        mx.sort_by_key(|x| x.preference);
        destinations(
            domain,
            mx.into_iter()
                .flat_map(|x| x.exchanges.iter().map(|name| name.as_ref())),
        )
    })
}
// Keep direct SMTP away from local networks and special-purpose ranges.
// Use an allowlist for IPv6 global unicast, excluding transition mechanisms.
pub(super) fn public_mx(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_multicast()
                || ip.is_documentation()
                || matches!(
                    ip.octets(),
                    [0 | 240..=255, ..]
                        | [100, 64..=127, ..]
                        | [198, 18 | 19, ..]
                        | [192, 0, 0, _]
                        | [192, 88, 99, _]
                ))
        }
        IpAddr::V6(ip) => {
            let [first, second, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&first)
                && !matches!(
                    (first, second),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}
// Use explicit MAIL parameters even when only the MIME headers need UTF-8.
// Test capabilities after STARTTLS, before transmitting either address.
struct Submission<'a> {
    from: &'a str,
    to: &'a str,
    raw: &'a [u8],
    utf8: bool,
    eight_bit: bool,
}
impl<'a> Submission<'a> {
    fn new(from: &'a str, to: &'a str, raw: &'a [u8]) -> Result<Self> {
        Ok(Self {
            from,
            to,
            raw,
            utf8: !from.is_ascii() || !to.is_ascii() || has_utf8_headers(raw)?,
            eight_bit: !raw.is_ascii(),
        })
    }
    fn compatible(&self, c: &SmtpConnection) -> bool {
        let server = c.server_info();
        (!self.utf8 || server.supports_feature(Extension::SmtpUtfEight))
            && (!self.eight_bit || server.supports_feature(Extension::EightBitMime))
    }
    fn send(&self, c: &mut SmtpConnection) -> Result<()> {
        ensure!(self.compatible(c), "Required SMTP extension unavailable");
        let mut options = vec![];
        if self.utf8 {
            options.push(MailParameter::SmtpUtfEight);
        }
        if self.eight_bit {
            options.push(MailParameter::Body(MailBodyParameter::EightBitMime));
        }
        c.set_timeout(Some(Duration::from_secs(300)))?;
        ensure!(
            c.command(Mail::new(Some(self.from.parse()?), options))?
                .has_code(250)
        );
        let rcpt = c.command(Rcpt::new(self.to.parse()?, vec![]))?;
        ensure!(rcpt.has_code(250) || rcpt.has_code(251) || rcpt.has_code(252));
        ensure!(c.command(Data)?.has_code(354));
        c.set_timeout(Some(Duration::from_secs(600)))?;
        ensure!(c.message(self.raw)?.has_code(250));
        if c.set_timeout(Some(Duration::from_secs(5))).is_ok() {
            let _ = c.quit();
        }
        Ok(())
    }
}
fn deliver(
    db: &Connection,
    mailbox: &str,
    mode: &str,
    from: &str,
    to: &str,
    raw: &[u8],
) -> Result<()> {
    let msg = Submission::new(from, to, raw)?;
    let domain = from.rsplit_once('@').context("sender domain")?.1;
    let backup = fallback(db, domain, mode)?;
    let mut connection = choose_route(mode, backup, |route| {
        let result = connect_route(db, route, &msg, to)?;
        if route != mode && result.is_some() {
            log(db, from, "Delivery fallback", route, 0);
        }
        Ok(result)
    })?;
    ensure!(
        ownership::can_send_as(db, mailbox, from)?,
        "sender disabled"
    );
    msg.send(&mut connection)
}
// Only an unavailable transport can try the next route. Authentication,
// policy errors and SMTP transactions never trigger immediate resubmission.
fn choose_route<T>(
    primary: &str,
    backup: Option<&str>,
    mut open: impl FnMut(&str) -> Result<Option<T>>,
) -> Result<T> {
    for route in std::iter::once(primary).chain(backup) {
        if let Some(c) = open(route)? {
            return Ok(c);
        }
    }
    bail!("No available delivery route")
}
fn connect_route(
    db: &Connection,
    mode: &str,
    msg: &Submission<'_>,
    to: &str,
) -> Result<Option<SmtpConnection>> {
    let hello = ClientId::Domain(host());
    if mode == "smtp2go" {
        let relay = "mail.smtp2go.com";
        let tls = TlsParameters::new(relay.into())?;
        let mut c = match SmtpConnection::connect(
            (relay, 465),
            Some(Duration::from_secs(60)),
            &hello,
            Some(&tls),
            None,
        ) {
            Ok(c) => c,
            Err(e)
                if !e.is_tls()
                    && (e.is_timeout()
                        || std::error::Error::source(&e)
                            .is_some_and(|cause| cause.is::<std::io::Error>())) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        ensure!(c.is_encrypted());
        let credentials = Credentials::new(
            config::get("SMTP2GO_USERNAME")?,
            config::get("SMTP2GO_PASSWORD")?,
        );
        ensure!(
            c.auth(&[Mechanism::Plain, Mechanism::Login], &credentials)?
                .has_code(235)
        );
        return Ok(Some(c));
    }
    ensure!(mode == "direct");
    let domain = to.rsplit_once('@').context("domain")?.1;
    let domain = idna::domain_to_ascii_strict(domain).map_err(|_| NoMail)?;
    let exchanges = route(&domain)?;
    let policy = sts::lookup(db, &domain)?;
    let enforce = policy.as_ref().is_some_and(sts::Policy::enforce);
    let mut connected = false;
    for mx in exchanges
        .into_iter()
        .filter(|mx| policy.as_ref().is_none_or(|p| p.permits(mx)))
        .take(8)
    {
        let Ok(addrs) = (mx.as_str(), 25).to_socket_addrs() else {
            continue;
        };
        for addr in addrs.filter(|a| public_mx(a.ip())).take(8) {
            // Connect only to the vetted address, never a second resolution of the MX.
            let Ok(mut connection) =
                SmtpConnection::connect(addr, Some(Duration::from_secs(30)), &hello, None, None)
            else {
                continue;
            };
            connected = true;
            if connection.can_starttls()
                && connection
                    .starttls(&TlsParameters::new(mx.clone())?, &hello)
                    .is_err()
            {
                continue;
            }
            if enforce
                && (!connection.is_encrypted() || !sts::san(&connection.peer_certificate()?, &mx))
            {
                continue;
            }
            // A missing final DATA response is ambiguous. Do not immediately
            // resubmit to another MX or reinterpret a failed QUIT as a failed send.
            if msg.compatible(&connection) {
                return Ok(Some(connection));
            }
        }
    }
    ensure!(!enforce && !connected, "MX delivery failed");
    Ok(None)
}
type SpoolItem = (i64, String, String, Vec<u8>, u32);
fn claim(db: &Connection) -> Result<Option<SpoolItem>> {
    // Reserve before I/O so a second worker cannot send the same queue item.
    Ok(db
        .query_row(
            "UPDATE spool SET retry=unixepoch()+3600 WHERE id=(
         SELECT id FROM spool JOIN enabled_mailboxes ON email=lower(sender) WHERE retry<=unixepoch() AND attempts<12 ORDER BY retry,id LIMIT 1
         ) RETURNING id,sender,rcpt,raw,attempts",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?)
}
// Twelve attempts with delays from 30 minutes up to 16 hours span just
// over four days (RFC 5321 §4.5.4.1). Permanent failures go straight to hold.
fn finish(db: &Connection, id: i64, attempt: u32, result: Result<()>) -> Result<()> {
    if let Err(error) = result {
        let permanent = error.is::<NoMail>()
            || error
                .downcast_ref::<lettre::transport::smtp::Error>()
                .is_some_and(|e| e.is_permanent());
        let tx = db.unchecked_transaction()?;
        let attempts = if permanent { 12 } else { attempt + 1 };
        let changed = tx.execute(
            "UPDATE spool SET attempts=?,retry=unixepoch()+? WHERE id=? AND attempts=?",
            params![attempts, 1800 * (1 << attempt.min(5)), id, attempt],
        )?;
        if changed == 1 && attempts == 12 {
            let status = if error.is::<NoMail>() {
                "5.1.2"
            } else if permanent {
                "5.0.0"
            } else {
                "5.4.7"
            };
            notify_sender(&tx, id, status)?;
        }
        tx.commit()?;
    } else {
        let tx = db.unchecked_transaction()?;
        tx.execute("INSERT INTO activity(mailbox,event,bytes) SELECT sender,'Outbound delivered',length(raw) FROM spool WHERE id=?",[id])?;
        tx.execute("DELETE FROM spool WHERE id=?", [id])?;
        tx.commit()?;
    }
    Ok(())
}
// Only authenticated local submissions enter the queue. Reports are inserted
// locally, with an empty reverse path and without quoting private message data.
fn notify_sender(db: &Connection, id: i64, status: &str) -> Result<()> {
    let row = db.query_row(
        "SELECT b.id,b.email,s.rcpt FROM spool s JOIN boxes b ON b.email=lower(s.sender) AND b.name='INBOX' WHERE s.id=?",
        [id], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))
    ).optional()?;
    let Some((inbox, sender, target)) = row else {
        return Ok(());
    };
    let host = host();
    if ![&host, &sender, &target]
        .iter()
        .all(|v| !v.chars().any(char::is_control))
    {
        eprintln!("Invalid delivery report address for queue {id}");
        return Ok(());
    }
    let boundary = Uuid::new_v4();
    let date = chrono::Utc::now().to_rfc2822();
    let (report_type, address_type, transfer) = if sender.is_ascii() && target.is_ascii() {
        ("delivery-status", "rfc822", "7bit")
    } else {
        ("global-delivery-status", "utf-8", "8bit")
    };
    let report = format!(
        "Return-Path: <>\r\n\
         From: Mail Delivery System <postmaster@{host}>\r\n\
         To: {sender}\r\nDate: {date}\r\nMessage-ID: <{boundary}@{host}>\r\n\
         Auto-Submitted: auto-replied\r\nSubject: Delivery failed (queue {id})\r\n\
         MIME-Version: 1.0\r\nContent-Type: multipart/report; report-type={report_type};\r\n boundary=\"{boundary}\"\r\n\
         Content-Transfer-Encoding: {transfer}\r\n\r\n\
         --{boundary}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: {transfer}\r\n\r\n\
         Delivery to {target} failed. Automatic retries have stopped.\r\n\
         Contact your administrator with queue number {id} and status {status}.\r\n\r\n\
         --{boundary}\r\nContent-Type: message/{report_type}\r\nContent-Transfer-Encoding: {transfer}\r\n\r\n\
         Reporting-MTA: dns; {host}\r\n\r\nFinal-Recipient: {address_type}; {target}\r\n\
         Action: failed\r\nStatus: {status}\r\n\r\n--{boundary}--\r\n"
    );
    if let Err(e) = insert(db, inbox, report.as_bytes(), "", None) {
        // A full mailbox must never restart delivery of a failed message.
        if e.to_string() != "quota" {
            return Err(e);
        }
        eprintln!("Delivery report for queue {id} skipped due to quota");
    }
    Ok(())
}
// The queue belongs to the authenticated mailbox. SMTP required the signed
// From address to match the envelope at submission. Recheck it on every retry.
fn envelope_sender(db: &Connection, mailbox: &str, raw: &[u8]) -> Result<String> {
    let message = mail_parser::MessageParser::default()
        .parse_headers(raw)
        .context("invalid headers")?;
    let from = message
        .from()
        .and_then(|a| a.first())
        .and_then(|a| a.address())
        .and_then(super::smtp::mailbox)
        .context("invalid From")?;
    ensure!(
        ownership::can_send_as(db, mailbox, &from)?,
        "sender disabled"
    );
    Ok(from)
}
fn drain() -> Result<bool> {
    let db = store()?;
    let Some((id, mailbox, to, raw, attempt)) = claim(&db)? else {
        return Ok(false);
    };
    let result = envelope_sender(&db, &mailbox, &raw).and_then(|from| {
        let domain = from.rsplit_once('@').context("missing sender domain")?.1;
        deliver(&db, &mailbox, &mode(&db, domain)?, &from, &to, &raw)
    });
    finish(&db, id, attempt, result)?;
    Ok(true)
}
pub fn start() {
    if !config::sandbox() {
        thread::spawn(|| {
            loop {
                if !enabled() || !matches!(drain(), Ok(true)) {
                    thread::sleep(Duration::from_secs(5))
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_alias_requires_original_owner_and_current_grant() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch("INSERT INTO domains(name,dkim) VALUES ('one.test',X'FF'), ('two.test',X'FF');
            INSERT INTO accounts(email,domain,hash) VALUES ('me@one.test','one.test','x'), ('other@one.test','one.test','x');
            INSERT INTO aliases VALUES ('alias@two.test','me@one.test');")?;
        let owner = "me@one.test";
        let raw = b"From: Example <alias@two.test>\r\n\r\nbody";
        ownership::set_domains(&db, owner, &["one.test".into(), "two.test".into()])?;
        assert_eq!(envelope_sender(&db, owner, raw)?, "alias@two.test");
        assert!(envelope_sender(&db, "other@one.test", raw).is_err());
        ownership::set_domains(&db, owner, &["one.test".into()])?;
        assert!(envelope_sender(&db, owner, raw).is_err());
        Ok(())
    }

    #[test]
    fn utf8_headers_require_negotiation_even_on_ascii_envelope() -> Result<()> {
        let raw = "From: a@x.test\r\nTo: b@y.test\r\nSubject: Café\r\n\r\n.dot\r\n".as_bytes();
        let message = Submission::new("a@x.test", "b@y.test", raw)?;
        for supported in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let addr = listener.local_addr()?;
            let server = thread::spawn(move || -> Result<()> {
                let mut stream = BufReader::new(listener.accept()?.0);
                stream
                    .get_mut()
                    .set_read_timeout(Some(Duration::from_secs(5)))?;
                stream.get_mut().write_all(b"220 test ready\r\n")?;
                let mut line = String::new();
                stream.read_line(&mut line)?;
                ensure!(line.starts_with("EHLO "));
                stream.get_mut().write_all(b"250-test\r\n")?;
                if supported {
                    stream.get_mut().write_all(b"250-SMTPUTF8\r\n")?;
                }
                stream.get_mut().write_all(b"250 8BITMIME\r\n")?;
                line.clear();
                stream.read_line(&mut line)?;
                if !supported {
                    ensure!(line.is_empty() || line == "QUIT\r\n");
                    return Ok(());
                }
                ensure!(
                    line.starts_with("MAIL FROM:<a@x.test>")
                        && line.contains(" SMTPUTF8")
                        && line.contains(" BODY=8BITMIME")
                );
                for (reply, expected) in [
                    ("250 ok", "RCPT TO:<b@y.test>"),
                    ("250 ok", "DATA"),
                    ("354 send", "From: a@x.test"),
                ] {
                    write!(stream.get_mut(), "{reply}\r\n")?;
                    line.clear();
                    stream.read_line(&mut line)?;
                    ensure!(line.trim_end() == expected);
                }
                let mut content = String::new();
                loop {
                    line.clear();
                    ensure!(stream.read_line(&mut line)? > 0);
                    if line == ".\r\n" {
                        break;
                    }
                    content.push_str(&line);
                }
                ensure!(content.contains("Café") && content.contains("\r\n..dot\r\n"));
                stream.get_mut().write_all(b"250 queued\r\n")?;
                line.clear();
                stream.read_line(&mut line)?;
                ensure!(line == "QUIT\r\n");
                stream.get_mut().write_all(b"221 bye\r\n")?;
                Ok(())
            });
            let mut c = SmtpConnection::connect(
                addr,
                Some(Duration::from_secs(5)),
                &ClientId::Domain("x.test".into()),
                None,
                None,
            )?;
            let result = message.send(&mut c);
            drop(c);
            server.join().unwrap()?;
            assert_eq!(result.is_ok(), supported, "{result:?}");
        }
        Ok(())
    }

    #[test]
    fn mx_scope() {
        for ip in [
            "::1",
            "fc00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
            "2002::1",
            "2001:db8::1",
            "3fff::1",
            "127.0.0.1",
            "169.254.169.254",
            "10.0.0.1",
        ] {
            assert!(!public_mx(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["2606:4700:4700::1111", "1.1.1.1"] {
            assert!(public_mx(ip.parse().unwrap()));
        }
    }
    #[test]
    fn failure_report_is_local_once() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(
            "INSERT INTO domains(name,dkim) VALUES('a.test',X'FF');
        INSERT INTO accounts(email,domain,hash) VALUES('x@a.test','a.test','hash');
        INSERT INTO boxes(email,name) VALUES('x@a.test','INBOX');
        INSERT INTO spool(sender,rcpt,raw) VALUES('x@a.test','y@b.test',X'FF');",
        )?;
        for _ in 0..2 {
            finish(&db, 1, 0, Err(NoMail.into()))?;
        }
        let raw: Vec<u8> = db.query_row("SELECT raw FROM letters", [], |r| r.get(0))?;
        assert!(
            String::from_utf8(raw)?
                .contains("Final-Recipient: rfc822; y@b.test\r\nAction: failed\r\nStatus: 5.1.2")
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM letters", [], |r| r.get::<_, i64>(0))?,
            1
        );
        Ok(())
    }

    #[test]
    fn implicit_and_null_mx_are_distinct() {
        assert_eq!(
            destinations("mail.test", std::iter::empty()).unwrap(),
            ["mail.test"]
        );
        assert!(
            destinations("mail.test", ["."].into_iter())
                .unwrap_err()
                .is::<NoMail>()
        );
        assert_eq!(
            destinations("mail.test", [".", "mx.test."].into_iter()).unwrap(),
            ["mx.test"]
        );
    }

    #[test]
    fn spool_reserves_retries_holds_and_removes() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(
            "INSERT INTO domains(name,dkim) VALUES ('test',X'FF');
             INSERT INTO accounts(email,domain,hash) VALUES ('a@test','test','x'),('c@test','test','x');
             INSERT INTO spool(sender,rcpt,raw) VALUES ('a@test','b',X'FF'),('c@test','d',X'FF')"
        )?;
        db.execute("UPDATE domains SET enabled=0", [])?;
        assert!(claim(&db)?.is_none());
        db.execute("UPDATE domains SET enabled=1", [])?;
        ownership::set_domains(&db, "a@test", &[])?;
        ownership::set_domains(&db, "c@test", &[])?;
        assert!(claim(&db)?.is_none());
        ownership::set_domains(&db, "a@test", &["test".into()])?;
        ownership::set_domains(&db, "c@test", &["test".into()])?;
        let first = claim(&db)?.unwrap();
        let second = claim(&db)?.unwrap();
        assert_ne!(first.0, second.0);
        assert!(claim(&db)?.is_none());
        finish(&db, first.0, 0, Err(NoMail.into()))?;
        finish(&db, second.0, 0, Err(anyhow::anyhow!("temporary")))?;
        assert!(claim(&db)?.is_none());
        let delay: i64 = db.query_row(
            "SELECT retry - unixepoch() FROM spool WHERE id=?",
            [second.0],
            |r| r.get(0),
        )?;
        assert!((1790..=1800).contains(&delay));
        db.execute("UPDATE spool SET retry=0", [])?;
        let retry = claim(&db)?.unwrap();
        assert_eq!((retry.0, retry.4), (second.0, 1));
        finish(&db, retry.0, retry.4, Ok(()))?;
        assert!(claim(&db)?.is_none());
        assert_eq!(
            db.query_row("SELECT count(*) FROM spool", [], |r| r.get::<_, i64>(0))?,
            1
        );
        Ok(())
    }
}

#[test]
fn route_priority() -> Result<()> {
    let mut tried = vec![];
    let chosen = choose_route("direct", Some("smtp2go"), |r| {
        tried.push(r.to_owned());
        Ok((r == "smtp2go").then_some(42))
    })?;
    assert_eq!(chosen, 42);
    assert_eq!(tried, ["direct", "smtp2go"]);
    assert!(
        choose_route::<()>("direct", Some("smtp2go"), |r| {
            assert_eq!(r, "direct");
            Err(NoMail.into())
        })
        .is_err()
    );
    assert!(choose_route::<()>("direct", None, |_| Ok(None)).is_err());
    Ok(())
}
