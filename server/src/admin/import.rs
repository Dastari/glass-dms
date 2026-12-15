use super::*;
use crate::mailbox_name::{decode, encode};
use imap::types::Flag;
use imap_proto::NameAttribute;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub(super) fn sources() -> Vec<String> {
    crate::config::get("IMPORT_HOSTS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| {
            let h = match s.split_once(':') {
                Some((h, port)) if port.parse::<u16>().is_ok_and(|v| v > 0) => h,
                Some(_) => return false,
                None => s.as_str(),
            };
            valid_domain(h) && !h.eq_ignore_ascii_case(&host())
        })
        .collect()
}
fn messages(file: &Upload) -> Result<Vec<Vec<u8>>> {
    let name = file.name.to_ascii_lowercase();
    let mut out = vec![];
    if name.ends_with(".eml") {
        out.push(file.bytes.clone());
    } else if name.ends_with(".mbox") && file.bytes.starts_with(b"From ") {
        for line in file.bytes.split_inclusive(|b| *b == b'\n') {
            if line.starts_with(b"From ") {
                out.push(Vec::new());
                continue;
            }
            let part = out.last_mut().context("invalid import")?;
            part.extend_from_slice(if line.starts_with(b">From ") {
                &line[1..]
            } else {
                line
            });
        }
    }
    ensure!(
        !out.is_empty()
            && out.iter().all(|raw| mail_parser::MessageParser::default()
                .parse(raw)
                .is_some_and(|m| !m.headers().is_empty())),
        "invalid import"
    );
    Ok(out)
}
struct Target {
    imap: protocol::Imap,
    known: HashSet<String>,
    copied: usize,
    skipped: usize,
    counts: HashMap<String, usize>,
    existing: HashMap<String, usize>,
}
impl Target {
    fn open(&mut self, name: &str) -> Result<()> {
        let folder = encode(name);
        if !self.known.contains(&folder) {
            self.imap.create(&folder)?;
            self.known.insert(folder.clone());
        }
        self.imap.select(folder)?;
        self.counts.clear();
        self.existing.clear();
        // Arbitrary headers need not be indexed by IMAP SEARCH. Read the
        // markers once per folder and keep multiplicity for identical mail.
        let ids: Vec<_> = self
            .imap
            .uid_search("ALL")?
            .into_iter()
            .map(|id| id.to_string())
            .collect();
        for group in ids.chunks(200) {
            let headers = self
                .imap
                .uid_fetch(group.join(","), "(UID BODY.PEEK[HEADER])")?;
            for header in headers.iter().filter_map(|f| f.header()) {
                for line in header.split(|b| *b == b'\n') {
                    if line.is_empty() || line == b"\r" {
                        break;
                    }
                    let Some((key, value)) = std::str::from_utf8(line)
                        .ok()
                        .and_then(|l| l.split_once(':'))
                    else {
                        continue;
                    };
                    if key.eq_ignore_ascii_case("X-Glass-Import-ID") {
                        *self.existing.entry(value.trim().to_string()).or_default() += 1;
                        break;
                    }
                }
            }
        }
        Ok(())
    }
    fn append(
        &mut self,
        raw: &[u8],
        flags: &[Flag<'_>],
        folder: &str,
        date: Option<chrono::DateTime<chrono::FixedOffset>>,
    ) -> Result<()> {
        let hash = format!("{:x}", Sha256::digest(raw));
        let index = self.counts.entry(hash.clone()).or_default();
        *index += 1;
        if self.existing.get(&hash).copied().unwrap_or_default() >= *index {
            self.skipped += 1;
            return Ok(());
        }
        let mut mail = format!("X-Glass-Import-ID: {hash}\r\n").into_bytes();
        mail.extend_from_slice(raw);
        let name = encode(folder);
        let mut cmd = self.imap.append(&name, &mail);
        cmd.flags(flags.iter().cloned());
        if let Some(d) = date {
            cmd.internal_date(d);
        }
        cmd.finish()?;
        self.copied += 1;
        Ok(())
    }
}
pub(super) fn run(u: &User, accounts: &[Value], d: &Value, files: Vec<Upload>) -> Result<Value> {
    static IMPORT: Mutex<()> = Mutex::new(());
    let _guard = IMPORT
        .try_lock()
        .map_err(|_| anyhow::anyhow!("import busy"))?;
    let email = field(d, "address");
    ensure!(
        accounts
            .iter()
            .any(|x| x["emailAddress"] == email && x["@type"] == "User"),
        "invalid import"
    );
    let pwd = if email == u.email {
        &u.password
    } else {
        field(d, "password")
    };
    ensure!(!pwd.is_empty(), "authentication");
    let user = User {
        email: email.into(),
        password: pwd.into(),
        protocol: "imap".into(),
        owner: String::new(),
        identity: String::new(),
        remote: None,
        expires: u.expires,
    };
    let prefix = field(d, "folder").trim();
    ensure!(
        !prefix.is_empty() && !prefix.chars().any(char::is_control) && prefix.len() <= 160,
        "invalid import"
    );
    let mut imap = protocol::imap(&user)?;
    let known = imap
        .list(Some(""), Some("*"))?
        .iter()
        .map(|x| x.name().to_owned())
        .collect();
    let mut target = Target {
        imap,
        known,
        copied: 0,
        skipped: 0,
        counts: HashMap::new(),
        existing: HashMap::new(),
    };
    let source = field(d, "source");
    if source.is_empty() {
        ensure!(!files.is_empty(), "invalid import");
        let batches = files.iter().map(messages).collect::<Result<Vec<_>>>()?;
        target.open(prefix)?;
        for raw in batches.iter().flatten() {
            let date = mail_parser::MessageParser::default()
                .parse(raw)
                .and_then(|m| m.date().map(|date| date.to_timestamp()))
                .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
                .map(|x| x.fixed_offset());
            target.append(raw, &[], prefix, date)?;
        }
    } else {
        ensure!(sources().iter().any(|s| s == source), "invalid import");
        let socket = match source.split_once(':') {
            Some((h, p)) => protocol::source_tls_port(h, p.parse()?)?,
            None => protocol::source_tls(source)?,
        };
        let mut src = protocol::imap_login(socket, field(d, "username"), field(d, "secret"))?;
        let names = src.list(Some(""), Some("*"))?;
        for n in names
            .iter()
            .filter(|n| !n.attributes().contains(&NameAttribute::NoSelect))
        {
            let folder = format!(
                "{prefix}/{}",
                decode(n.name())
                    .unwrap_or_else(|| n.name().into())
                    .replace(n.delimiter().unwrap_or("/"), "/")
            );
            src.examine(n.name())?;
            target.open(&folder)?;
            let mut ids: Vec<_> = src.uid_search("UNDELETED")?.into_iter().collect();
            ids.sort_unstable();
            for id in ids {
                let rows = src.uid_fetch(id.to_string(), "(UID FLAGS INTERNALDATE BODY.PEEK[])")?;
                let Some(row) = rows.iter().find(|x| x.uid == Some(id)) else {
                    continue;
                };
                let flags = row
                    .flags()
                    .iter()
                    .filter(|v| {
                        matches!(v, Flag::Seen | Flag::Flagged | Flag::Answered | Flag::Draft)
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                target.append(
                    row.body().context("missing mail")?,
                    &flags,
                    &folder,
                    row.internal_date(),
                )?;
            }
        }
    }
    Ok(json!({"copied":target.copied,"skipped":target.skipped}))
}
