use super::*;
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailboxes, Message, MultiPart, SinglePart};
use mail_parser::{Address, MessageParser, MimeHeaders};

pub(crate) fn addresses(list: Option<&Address<'_>>) -> String {
    list.into_iter()
        .flat_map(|a| a.iter())
        .map(|a| {
            let addr = a.address().unwrap_or_default();
            match a.name() {
                Some(name) => format!("\"{}\" <{addr}>", name.replace('"', "'")),
                None => addr.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}
pub fn summary(raw: &[u8], uid: &str, seen: bool, flagged: bool) -> Value {
    let m = MessageParser::default().parse(raw).unwrap_or_default();
    json!({"id":uid,"hasAttachments":m.attachments().next().is_some(),"subject":m.subject().unwrap_or("(No subject)"),"sender":addresses(m.from()),"to":addresses(m.to()),"date":m.date().map(|d|d.to_timestamp()).unwrap_or(0),"preview":m.body_preview(180).unwrap_or_default(),"seen":seen,"flagged":flagged})
}
pub fn detail(raw: &[u8], id: &str) -> Result<Value> {
    let m = MessageParser::default()
        .parse(raw)
        .context("invalid message")?;
    let mut result = summary(raw, id, true, false);
    result["reaction"] = json!(reaction(&m));
    let html = m
        .html_bodies()
        .any(|p| matches!(p.body, mail_parser::PartType::Html(_)));
    let body = if html { m.body_html(0) } else { m.body_text(0) };
    let files = m
        .attachments()
        .enumerate()
        .map(|(i, p)| {
            let mime = p
                .content_type()
                .and_then(|ct| ct.subtype().map(|sub| format!("{}/{}", ct.ctype(), sub)));
            json!({"cid":p.content_id().filter(|_|image_type(p.contents()).is_some()),"index":i,"name":p.attachment_name().unwrap_or("Attachment"),"mime":mime,"size":p.contents().len()})
        })
        .collect::<Vec<_>>();
    let header = |key| {
        m.header_raw(key)
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let fields = json!({"body":body.unwrap_or_default(),"html":html,"attachments":files,"cc":addresses(m.cc()),"bcc":addresses(m.bcc()),"replyTo":addresses(m.reply_to().or_else(||m.from())),"messageId":header("Message-ID"),"references":header("References"),"inReplyTo":header("In-Reply-To")});
    result
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    Ok(result)
}
pub fn download(raw: Vec<u8>, part: Option<usize>) -> Result<Response> {
    let (data, name) = if let Some(index) = part {
        let m = MessageParser::default()
            .parse(&raw)
            .context("invalid message")?;
        let file = m.attachments().nth(index).context("missing attachment")?;
        (
            file.contents().to_vec(),
            file.attachment_name().unwrap_or("attachment").to_owned(),
        )
    } else {
        (raw, "message.eml".to_owned())
    };
    Ok(download_bytes(&name, data))
}

pub fn download_bytes(name: &str, data: Vec<u8>) -> Response {
    let encoded = name
        .as_bytes()
        .iter()
        .map(|b| format!("%{b:02X}"))
        .collect::<String>();
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename*=UTF-8''{encoded}"),
            ),
        ],
        data,
    )
        .into_response()
}

fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

pub fn compose(
    user: &User,
    owner: &str,
    db: &Connection,
    sender_db: &Connection,
    data: &Value,
    uploads: Vec<Upload>,
    draft: bool,
) -> Result<(Vec<u8>, Vec<u8>, Vec<String>)> {
    let get = |k: &str| data[k].as_str().unwrap_or("");
    let profile = mailbox_settings::preferences(sender_db, &user.owner)?;
    let name = field(&profile, "displayName");
    let reply = field(&profile, "replyTo");
    let from = lettre::message::Mailbox::new(
        (!name.is_empty()).then(|| name.to_owned()),
        match get("sendAs") {
            "" => user.email.as_str(),
            alias => alias,
        }
        .parse()?,
    );
    let mut builder = Message::builder()
        .from(from)
        .subject(get("Subject"))
        .date_now()
        .message_id(None);
    if !reply.is_empty() {
        builder = builder.reply_to(lettre::message::Mailbox::new(None, reply.parse()?));
    }
    let card = &profile["myCard"];
    if !draft && card["sharePhoto"] == true {
        use lettre::message::header::{HeaderName, HeaderValue};
        let face = field(card, "face");
        if !face.is_empty() {
            builder = builder.raw_header(HeaderValue::new(
                HeaderName::new_from_ascii_str("Face"),
                face.to_owned(),
            ));
        }
    }
    let mut recipients = Vec::new();
    let mut blind = Vec::new();
    for field in ["To", "Cc", "Bcc"] {
        if get(field).trim().is_empty() {
            continue;
        }
        for mailbox in get(field).parse::<Mailboxes>()? {
            let address = mailbox.email.to_string();
            if !recipients.contains(&address) {
                recipients.push(address);
            }
            match field {
                "To" => builder = builder.to(mailbox),
                "Cc" => builder = builder.cc(mailbox),
                _ => blind.push(mailbox),
            }
        }
    }
    if !get("In-Reply-To").is_empty() {
        builder = builder.in_reply_to(get("In-Reply-To").into());
    }
    if !get("References").is_empty() {
        builder = builder.references(get("References").into());
    }
    let emoji = get("reaction");
    if !emoji.is_empty() {
        use lettre::message::header::{HeaderName, HeaderValue};
        ensure!(
            !draft
                && recipients.len() == 1
                && blind.is_empty()
                && uploads.is_empty()
                && valid_parent(get("In-Reply-To"))
                && emojis::get(emoji).is_some()
        );
        let wire = builder
            .header(ContentType::TEXT_PLAIN)
            .raw_header(HeaderValue::new(
                HeaderName::new_from_ascii_str("Content-Disposition"),
                "reaction".into(),
            ))
            .body(format!("{emoji}\r\n"))?
            .formatted();
        return Ok((wire.clone(), wire, recipients));
    }
    let mut stmt = db.prepare(
        "SELECT id,filename,body FROM draft_files WHERE account=? AND draft=? ORDER BY rowid",
    )?;
    let mut files = Vec::new();
    let mut inline = Vec::new();
    let html = get("html");
    for row in stmt.query_map(params![owner, get("id")], |r| {
        Ok((
            r.get::<_, String>(0)?,
            Upload {
                name: r.get(1)?,
                bytes: r.get(2)?,
            },
        ))
    })? {
        let (id, file) = row?;
        let cid = format!("{id}@glass-mail");
        if html.contains(&format!("src=\"cid:{cid}\"")) {
            let mime = image_type(&file.bytes).context("Unsupported inline image")?;
            inline.push(
                Attachment::new_inline_with_name(cid, file.name)
                    .body(file.bytes, ContentType::parse(mime)?),
            );
        } else if !get("inlineFiles").split(',').any(|v| v == id) {
            // Removed images stay available for editor undo, never send them as attachments.
            files.push(file);
        }
    }
    files.extend(uploads);
    let text = SinglePart::plain(get("body").to_owned());
    let mut mixed = if html.is_empty() {
        MultiPart::mixed().singlepart(text)
    } else {
        let alternative = MultiPart::alternative().singlepart(text);
        let body = SinglePart::html(html.to_owned());
        let parts = if inline.is_empty() {
            alternative.singlepart(body)
        } else {
            let mut related = MultiPart::related().singlepart(body);
            for image in inline {
                related = related.singlepart(image);
            }
            alternative.multipart(related)
        };
        MultiPart::mixed().multipart(parts)
    };
    for f in files {
        mixed = mixed.singlepart(
            Attachment::new(f.name).body(f.bytes, ContentType::parse("application/octet-stream")?),
        );
    }
    for addr in &blind {
        builder = builder.bcc(addr.clone());
    }
    if recipients.is_empty() {
        ensure!(draft, "recipients refused");
        builder = builder.envelope(lettre::address::Envelope::new(
            None,
            vec![user.email.parse()?],
        )?);
    }
    let sent = builder
        .clone()
        .keep_bcc()
        .multipart(mixed.clone())?
        .formatted();
    let outgoing = builder.multipart(mixed)?.formatted();
    Ok((outgoing, sent, recipients))
}

#[test]
fn blind_copy_and_attachment_round_trip() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("schema.sql"))?;
    let user = User {
        remote: None,
        email: "a@example.test".into(),
        owner: "a".into(),
        protocol: "imap".into(),
        identity: String::new(),
        password: String::new(),
        expires: std::time::Instant::now(),
    };
    mailbox_settings::save(
        &db,
        &user.owner,
        &json!({"displayName":"Alice","replyTo":"support@example.test","signature":""}),
    )?;
    db.execute(
        "INSERT INTO draft_files VALUES('a','inline','picture','logo.png',X'89504E470D0A1A0A')",
        [],
    )?;
    let (inline, _, _) = compose(
        &user,
        "a",
        &db,
        &db,
        &json!({"id":"inline","To":"b@example.test","body":"Logo","html":"<img src=\"cid:picture@glass-mail\" alt=\"Logo\">"}),
        vec![],
        false,
    )?;
    let parsed = detail(&inline, "inline")?;
    assert_eq!(parsed["attachments"][0]["cid"], "picture@glass-mail");
    assert_eq!(parsed["attachments"][0]["mime"], "image/png");
    assert!(field(&parsed, "body").contains("cid:picture@glass-mail"));
    assert!(String::from_utf8_lossy(&inline).contains("multipart/related"));
    let (removed, _, _) = compose(
        &user,
        "a",
        &db,
        &db,
        &json!({"id":"inline","inlineFiles":"picture","To":"b@example.test","body":"Text","html":"<p>Text</p>"}),
        vec![],
        false,
    )?;
    assert_eq!(detail(&removed, "removed")?["attachments"], json!([]));
    let (wire, saved, recipients) = compose(
        &user,
        &user.owner,
        &db,
        &db,
        &json!({"To":"b@example.test","Bcc":"c@example.test","Subject":"Invoice","body":"Test","html":"<strong>Test</strong>"}),
        vec![Upload {
            name: "private.bin".into(),
            bytes: vec![0, 1, 2],
        }],
        false,
    )?;
    assert_eq!(recipients, ["b@example.test", "c@example.test"]);
    let message = MessageParser::default().parse(&wire).unwrap();
    assert_eq!(
        message.from().unwrap().first().unwrap().name(),
        Some("Alice")
    );
    assert_eq!(
        message.reply_to().unwrap().first().unwrap().address(),
        Some("support@example.test")
    );
    assert_eq!(message.body_text(0).unwrap().trim(), "Test");
    assert_eq!(
        message.body_html(0).unwrap().trim(),
        "<strong>Test</strong>"
    );
    assert_eq!(detail(&wire, "1")?["bcc"], "");
    assert_eq!(detail(&saved, "1")?["bcc"], "c@example.test");
    assert_eq!(detail(&wire, "1")?["attachments"][0]["name"], "private.bin");
    assert_eq!(
        detail(&wire, "1")?["messageId"],
        detail(&saved, "1")?["messageId"]
    );
    assert!(
        compose(
            &user,
            &user.owner,
            &db,
            &db,
            &json!({"body":"draft"}),
            vec![],
            true
        )
        .is_ok()
    );
    Ok(())
}

// RFC 9078 places the reaction on the single body or first MIME part.
fn reaction(m: &mail_parser::Message<'_>) -> Option<String> {
    let parent = m.header_raw("In-Reply-To")?.trim();
    if !valid_parent(parent) {
        return None;
    }
    let root = m.root_part();
    let part = match root.sub_parts() {
        Some(parts) => m.part(*parts.first()?)?,
        None => root,
    };
    if !part
        .content_disposition()?
        .ctype()
        .eq_ignore_ascii_case("reaction")
        || !part.is_content_type("text", "plain")
        || !part
            .content_type()?
            .attribute("charset")?
            .eq_ignore_ascii_case("utf-8")
    {
        return None;
    }
    let value = part.text_contents()?.trim_end_matches(['\r', '\n']);
    if value.is_empty()
        || value.len() > 1024
        || !value.split([' ', '\t']).all(|e| emojis::get(e).is_some())
    {
        return None;
    }
    Some(value.into())
}

fn valid_parent(id: &str) -> bool {
    id.strip_prefix('<')
        .and_then(|v| v.strip_suffix('>'))
        .is_some_and(|inner| {
            inner.contains('@')
                && inner
                    .bytes()
                    .all(|c| c.is_ascii_graphic() && !matches!(c, b'<' | b'>'))
        })
}

pub fn reaction_reply(raw: &[u8], emoji: &str, request: &str) -> Result<Value> {
    ensure!(emojis::get(emoji).is_some());
    let request = Uuid::parse_str(request)?;
    let original = MessageParser::default()
        .parse(raw)
        .context("invalid original")?;
    let mut authors = original.from().context("author")?.iter();
    let author = authors
        .next()
        .and_then(|a| a.address())
        .context("address")?
        .parse::<lettre::Address>()?;
    ensure!(authors.next().is_none());
    let parent = original.header_raw("Message-ID").unwrap_or("").trim();
    ensure!(valid_parent(parent));
    let subject = original
        .subject()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let subject = if subject.to_ascii_lowercase().starts_with("re:") {
        subject
    } else {
        format!("Re: {subject}")
    };
    Ok(
        json!({"id":format!("reaction-{request}"),"To":author.to_string(),"Subject":subject,
        "In-Reply-To":parent,"References":parent,"reaction":emoji}),
    )
}

#[test]
fn emoji_reply_round_trip() -> Result<()> {
    let raw=b"From: Jane <jane@example.org>\r\nTo: team@example.org\r\nReply-To: list@example.org\r\nMessage-ID: <123@example.org>\r\nSubject: Re: Plan\r\n\r\nPlan";
    let request = Uuid::new_v4().to_string();
    let d = reaction_reply(raw, "👍🏽", &request)?;
    assert!(reaction_reply(raw, "hello", &request).is_err());
    assert!(reaction_reply(raw, "👍\r\nBcc: bad@example.org", &request).is_err());
    assert!(reaction_reply(b"From: a@example.org\r\n\r\nTest", "👍", &request).is_err());
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("schema.sql"))?;
    let user = User {
        remote: None,
        email: "me@example.org".into(),
        owner: "me".into(),
        protocol: "imap".into(),
        identity: String::new(),
        password: String::new(),
        expires: Instant::now() + Duration::from_secs(300),
    };
    let (wire, sent, to) = compose(&user, "me", &db, &db, &d, vec![], false)?;
    assert_eq!(wire, sent);
    assert_eq!(to, ["jane@example.org"]);
    let result = detail(&wire, "1")?;
    assert_eq!(result["inReplyTo"], "<123@example.org>");
    assert_eq!(result["reaction"], "👍🏽");
    assert_eq!(result["subject"], "Re: Plan");
    Ok(())
}
