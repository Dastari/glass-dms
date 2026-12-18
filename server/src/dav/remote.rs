// Remote collections are accessed in place. Never forward credentials across
// origins, even when an approved provider returns absolute DAV hrefs.
use super::*;
use reqwest::{Url, blocking::Client};
use std::io::Read;

struct Provider {
    client: Client,
    base: Url,
    username: String,
    password: String,
    kind: String,
}
fn approved(url: &Url) -> bool {
    let Some(name) = url.domain() else {
        return false;
    };
    let port = url.port_or_known_default().unwrap_or_default();
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.query().is_none()
        && engine::pull::allowed()
            .iter()
            .any(|h| h == &format!("{name}:{port}") || (port == 443 && h == name))
}
impl Provider {
    fn new(base: Url, username: String, password: String, kind: &str) -> Result<Self> {
        ensure!(
            approved(&base)
                && !username.is_empty()
                && !username.contains(':')
                && !password.is_empty()
        );
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(25))
            .connect_timeout(Duration::from_secs(6))
            .build()?;
        Ok(Self {
            client,
            base,
            username,
            password,
            kind: kind.to_owned(),
        })
    }
    fn href(&self, at: &Url, path: &str) -> Result<Url> {
        let url = at.join(path)?;
        ensure!(url.origin() == self.base.origin() && approved(&url));
        Ok(url)
    }
    fn request(
        &self,
        method: &str,
        url: &Url,
        body: &str,
        depth: &str,
        etag: &str,
    ) -> Result<(StatusCode, String)> {
        ensure!(url.origin() == self.base.origin() && approved(url));
        let mut req = self
            .client
            .request(Method::from_bytes(method.as_bytes())?, url.clone())
            .basic_auth(&self.username, Some(&self.password));
        if !depth.is_empty() {
            req = req
                .header("Depth", depth)
                .header("Content-Type", "application/xml; charset=utf-8");
        } else {
            req = req.header("Content-Type", mime(&self.kind));
            if etag.is_empty() {
                req = req.header("If-None-Match", "*")
            } else {
                ensure!(
                    etag.starts_with('"')
                        && etag.ends_with('"')
                        && !etag[1..].trim_end_matches('"').contains('"')
                );
                req = req.header("If-Match", etag);
            }
        }
        let res = req.body(body.to_string()).send()?;
        let status = res.status();
        let mut text = String::new();
        if method == "PUT" && status.is_success() {
            text = res
                .headers()
                .get(header::ETAG)
                .and_then(|h| h.to_str().ok())
                .unwrap_or_default()
                .to_owned();
        } else if status == StatusCode::MULTI_STATUS {
            res.take(16 * 1024 * 1024 + 1).read_to_string(&mut text)?;
            ensure!(text.len() <= 16 * 1024 * 1024);
        } else if matches!(status.as_u16(), 301 | 302 | 307 | 308) {
            text = res
                .headers()
                .get(header::LOCATION)
                .context("redirect")?
                .to_str()?
                .into()
        }
        Ok((status, text))
    }
    fn discover(&self) -> Result<Vec<Value>> {
        let (home, resource) = if self.kind == "event" {
            ("calendar-home-set", "calendar")
        } else {
            ("addressbook-home-set", "addressbook")
        };
        let query = format!(
            "<d:propfind {NS}><d:prop><d:current-user-principal/><d:resourcetype/><d:displayname/><c:calendar-home-set/><a:addressbook-home-set/></d:prop></d:propfind>"
        );
        let mut at = self.base.clone();
        let mut depth = "0";
        for _ in 0..7 {
            let (status, text) = self.request("PROPFIND", &at, &query, depth, "")?;
            if status.is_redirection() {
                at = self.href(&at, &text)?;
                continue;
            }
            ensure!(status == StatusCode::MULTI_STATUS);
            let doc = parse_xml(&text)?;
            let mut found = vec![];
            for row in doc.descendants().filter(|n| n.has_tag_name("response")) {
                if row.descendants().any(|n| n.has_tag_name(resource)) {
                    let mut url = self.href(&at, child(row, "href").context("href")?)?;
                    if !url.path().ends_with('/') {
                        url.path_segments_mut()
                            .map_err(|_| anyhow::anyhow!("invalid collection"))?
                            .push("");
                    }
                    let name = value(row, "displayname").unwrap_or(url.path());
                    found.push(json!({"url":url.as_str(),"label":name}));
                }
            }
            if !found.is_empty() || depth == "1" {
                return Ok(found);
            }
            let link = |key: &str| {
                doc.descendants()
                    .find(|n| n.has_tag_name(key))
                    .and_then(|n| child(n, "href"))
            };
            if let Some(href) = link(home) {
                at = self.href(&at, href)?;
                depth = "1"
            } else if let Some(href) = link("current-user-principal")
                && self.href(&at, href)? != at
            {
                at = self.href(&at, href)?
            } else {
                depth = "1"
            }
        }
        bail!("discovery")
    }
    fn list(&self) -> Result<Vec<Value>> {
        let (report, data, filter) = if self.kind == "event" {
            (
                "c:calendar-query",
                "calendar-data",
                "<c:filter><c:comp-filter name=\"VCALENDAR\"><c:comp-filter name=\"VEVENT\"/></c:comp-filter></c:filter>",
            )
        } else {
            ("a:addressbook-query", "address-data", "")
        };
        let query = format!(
            "<{report} {NS}><d:prop><d:getetag/><{}:{data}/></d:prop>{filter}</{report}>",
            &report[..1]
        );
        let (status, text) = self.request("REPORT", &self.base, &query, "1", "")?;
        ensure!(status == StatusCode::MULTI_STATUS);
        let doc = parse_xml(&text)?;
        let mut rows = vec![];
        for row in doc.descendants().filter(|n| n.has_tag_name("response")) {
            let url = self.href(&self.base, child(row, "href").context("href")?)?;
            if url == self.base {
                continue;
            }
            let file = url
                .path()
                .strip_prefix(self.base.path())
                .context("collection")?;
            ensure!(safe_file(file));
            let raw = value(row, data).context("missing data")?;
            let etag = value(row, "getetag").unwrap_or("");
            rows.push(json!({"davPath":file,"davRaw":raw,"davTag":etag}));
        }
        Ok(rows)
    }
}
fn safe_file(file: &str) -> bool {
    !file.is_empty()
        && !file.starts_with('.')
        && !file.contains(['/', '\\', '?', '#', ':'])
        && !file.to_lowercase().contains("%2f")
        && !file.to_lowercase().contains("%5c")
        && !file.to_lowercase().contains("%2e")
}
fn parse_xml(s: &str) -> Result<Document<'_>> {
    let doc = Document::parse_with_options(
        s,
        roxmltree::ParsingOptions {
            nodes_limit: 300000,
            ..Default::default()
        },
    )?;
    ensure!(doc.root_element().has_tag_name("multistatus"));
    Ok(doc)
}
fn child<'a>(n: roxmltree::Node<'a, '_>, key: &str) -> Option<&'a str> {
    n.children().find(|n| n.has_tag_name(key))?.text()
}
fn value<'a>(n: roxmltree::Node<'a, '_>, key: &str) -> Option<&'a str> {
    n.descendants().find(|n| n.has_tag_name(key))?.text()
}
fn aad(owner: &str, id: &str, url: &str) -> Vec<u8> {
    json!(["dav", owner, id, url]).to_string().into_bytes()
}
pub fn handle(session: &links::Session, d: &Value) -> Result<Response> {
    let owner = &session.primary.owner;
    let db = storage::account(owner)?;
    let kind = field(d, "kind");
    let action = field(d, "action");
    let id = field(d, "source");
    if action == "sources" {
        let items=db.prepare("SELECT id,email,protocol,kind,label,url FROM dav_sources WHERE owner=? ORDER BY email,label")?.query_map([owner],|r|Ok(json!({"id":r.get::<_,String>(0)?,"email":r.get::<_,String>(1)?,"protocol":r.get::<_,String>(2)?,"kind":r.get::<_,String>(3)?,"label":r.get::<_,String>(4)?,"url":r.get::<_,String>(5)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        return Ok(Json(items).into_response());
    }
    if action == "disconnect" {
        db.execute(
            "DELETE FROM dav_sources WHERE owner=? AND id=?",
            params![owner, id],
        )?;
        return Ok(Json(json!(true)).into_response());
    }
    ensure!(matches!(kind, "event" | "contact"));
    if matches!(action, "endpoint" | "discover" | "connect") {
        let target = links::settings_target(session, d)?;
        if target.remote.is_none() {
            return Ok(error(
                400,
                "Connect provider calendars and contacts from an external mailbox.",
            ));
        }
        if action == "endpoint" {
            let domain = target.email.rsplit_once('@').context("domain")?.1;
            let domain = idna::domain_to_ascii_strict(domain)?;
            let service = if kind == "event" { "caldav" } else { "carddav" };
            let urls = tokio::runtime::Handle::current().block_on(endpoints(&domain, service));
            return Ok(Json(urls).into_response());
        }
        let Ok(url) = Url::parse(field(d, "url")) else {
            return Ok(error(400, "Enter an HTTPS DAV URL."));
        };
        if !approved(&url) {
            return Ok(error(
                400,
                "Use HTTPS and ask your administrator to approve this DAV hostname and port in Server settings.",
            ));
        }
        let user = field(d, "username");
        let pass = field(d, "password");
        let provider = Provider::new(url, user.into(), pass.into(), kind)?;
        let Ok(found) = provider.discover() else {
            return Ok(error(
                400,
                "Discovery failed. Check the URL and app password. For another host, enter the provider’s final collection URL.",
            ));
        };
        if found.is_empty() {
            return Ok(error(
                400,
                "No matching collections found. Try a direct collection URL.",
            ));
        }
        if action == "discover" {
            return Ok(Json(found).into_response());
        }
        let url = provider.base.as_str();
        let Some(choice) = found.iter().find(|v| field(v, "url") == url) else {
            return Ok(error(400, "Select a collection first."));
        };
        let id = Uuid::new_v4().to_string();
        let secret = config::seal(&aad(owner, &id, url), &serde_json::to_vec(&(user, pass))?)?;
        let label = field(choice, "label").chars().take(120).collect::<String>();
        db.execute(
            "INSERT OR REPLACE INTO dav_sources VALUES(?,?,?,?,?,?,?,?)",
            params![
                id,
                owner,
                target.email,
                target.protocol,
                kind,
                label,
                url,
                secret
            ],
        )?;
        return Ok(Json(json!(true)).into_response());
    }
    let Some((url, secret)) = db
        .query_row(
            "SELECT url,secret FROM dav_sources WHERE owner=? AND kind=? AND id=?",
            params![owner, kind, id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )
        .optional()?
    else {
        return Ok(error(404, "This collection is disconnected."));
    };
    let (user, pass) = serde_json::from_slice(&config::open(&aad(owner, id, &url), &secret)?)?;
    let Ok(provider) = Provider::new(Url::parse(&url)?, user, pass, kind) else {
        return Ok(error(403, "This DAV server is no longer approved."));
    };
    if action == "list" {
        return Ok(match provider.list() {
            Ok(items) => Json(items).into_response(),
            Err(_) => error(
                502,
                "Could not read this collection. Check its URL, access and credentials.",
            ),
        });
    }
    let file = field(d, "path");
    let tag = field(d, "tag");
    let raw = field(d, "raw");
    let delete = action == "delete";
    ensure!(delete || action == "save");
    if !delete && index(kind, raw).is_err() {
        return Ok(error(400, "Choose a single event or contact up to 1 MB."));
    }
    let file = if file.is_empty() && !delete {
        format!(
            "{}.{}",
            Uuid::new_v4(),
            if kind == "event" { "ics" } else { "vcf" }
        )
    } else {
        if !safe_file(file) || !tag.starts_with('"') || !tag.ends_with('"') {
            return Ok(error(
                409,
                "The server did not provide a strong ETag. This entry is read-only.",
            ));
        }
        file.into()
    };
    let url = provider.href(&provider.base, &file)?;
    ensure!(url.path().strip_prefix(provider.base.path()) == Some(file.as_str()));
    // A remote collection cannot commit two resources atomically. Create
    // the replacement first so a failed write never truncates the series.
    let additional = field(d, "additional");
    let created = if !additional.is_empty() {
        ensure!(kind == "event" && !delete && !tag.is_empty() && !field(d, "path").is_empty());
        let extra = index(kind, additional)?;
        ensure!(extra["id"] != index(kind, raw)?["id"]);
        let dest = provider.href(&provider.base, &format!("{}.ics", Uuid::new_v4()))?;
        match provider.request("PUT", &dest, additional, "", "") {
            Ok((s, etag)) if s.is_success() => Some((dest, etag)),
            _ => {
                return Ok(error(
                    409,
                    "Could not confirm the new event. The original series was left intact. Refresh before trying again.",
                ));
            }
        }
    } else {
        None
    };
    let Ok((status, _)) =
        provider.request(if delete { "DELETE" } else { "PUT" }, &url, raw, "", tag)
    else {
        return Ok(error(
            502,
            "The provider did not confirm the change. Refresh before retrying.",
        ));
    };
    if let Some((dest, etag)) = created
        && !status.is_success()
    {
        // Never delete the new event if the original PUT was ambiguous or
        // another device updated the new resource in the meantime.
        if !status.is_client_error()
            || etag.is_empty()
            || !provider
                .request("DELETE", &dest, "", "", &etag)
                .is_ok_and(|(s, _)| s.is_success())
        {
            return Ok(error(
                409,
                "The new event was created but the series update was not confirmed. Refresh and check both events before retrying.",
            ));
        }
    }
    Ok(match status.as_u16() {
        200 | 201 | 204 => Json(json!(true)).into_response(),
        404 | 409 | 412 => error(
            409,
            "This entry changed on the provider. Cancel and refresh before editing again.",
        ),
        _ => error(
            400,
            "The provider declined this change. Check write access to the collection.",
        ),
    })
}

// RFC 6764. Suggestions only. Users confirm the host before supplying credentials.
async fn endpoints(domain: &str, service: &str) -> Vec<String> {
    use mail_auth::hickory_resolver::{TokioResolver, proto::rr::RData};
    let fallback = format!("https://{domain}/.well-known/{service}");
    let lookup = async {
        let resolver = TokioResolver::builder_tokio().ok()?.build().ok()?;
        let name = format!("_{service}s._tcp.{domain}.");
        let (srv, txt) = tokio::join!(resolver.srv_lookup(name.clone()), resolver.txt_lookup(name));
        let path = txt
            .ok()
            .and_then(|r| {
                r.answers().iter().find_map(|a| {
                    if let RData::TXT(t) = &a.data {
                        t.to_string()
                            .strip_prefix("path=/")
                            .map(|s| format!("/{s}"))
                    } else {
                        None
                    }
                })
            })
            .unwrap_or_else(|| format!("/.well-known/{service}"));
        service_urls(
            srv.ok()?.answers().iter().filter_map(|a| match &a.data {
                RData::SRV(s) => Some(s),
                _ => None,
            }),
            &path,
        )
    };
    tokio::time::timeout(Duration::from_secs(6), lookup)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| vec![fallback])
}

use mail_auth::hickory_resolver::proto::rr::rdata::SRV;
fn service_urls<'a>(records: impl Iterator<Item = &'a SRV>, path: &str) -> Option<Vec<String>> {
    let mut targets = Vec::new();
    for s in records {
        if s.target.is_root() {
            return Some(Vec::new());
        }
        let host = s.target.to_utf8();
        let Ok(mut url) = Url::parse(&format!(
            "https://{}:{}",
            host.trim_end_matches('.'),
            s.port
        )) else {
            continue;
        };
        url.set_path(path);
        targets.push((s.priority, s.weight, url.to_string()));
    }
    targets.sort_by_key(|x| x.0);
    let mut urls = Vec::new();
    while let Some(first) = targets.first() {
        let n = targets.partition_point(|v| v.0 == first.0);
        let mut total = 0;
        let mut pick = 0;
        for (i, (_, weight, _)) in targets[..n].iter().enumerate() {
            total += u64::from(*weight);
            if total > 0 && Uuid::new_v4().as_u128() as u64 % total < u64::from(*weight) {
                pick = i
            }
        }
        urls.push(targets.remove(pick).2);
    }
    (!urls.is_empty()).then_some(urls)
}

#[test]
fn dav_service_priority_and_path() {
    let servers = [
        SRV::new(10, 1, 443, "backup.example.org.".parse().unwrap()),
        SRV::new(0, 1, 8443, "dav.example.org.".parse().unwrap()),
    ];
    assert_eq!(
        service_urls(servers.iter(), "/dav/").unwrap(),
        [
            "https://dav.example.org:8443/dav/",
            "https://backup.example.org/dav/"
        ]
    );
    let unavailable = SRV::new(0, 0, 0, ".".parse().unwrap());
    assert_eq!(service_urls([&unavailable].into_iter(), "/"), Some(vec![]));
    assert_eq!(service_urls([].into_iter(), "/"), None);
}
