use super::*;
use axum::http::{HeaderMap, HeaderValue};
use base64::{Engine, engine::general_purpose::STANDARD};
use roxmltree::Document;
pub mod remote;
pub mod resource;
use resource::*;

const NS: &str = r#"xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav" xmlns:a="urn:ietf:params:xml:ns:carddav" xmlns:cs="http://calendarserver.org/ns/""#;
const ALLOW: &str = "OPTIONS, PROPFIND, REPORT, GET, HEAD, PUT, DELETE";
const ROOT: &str = "/dav/";
const PRINCIPAL: &str = "/dav/principal/";
const CAL: &str = "/dav/calendars/";
const BOOK: &str = "/dav/addressbooks/";
const EVENTS: &str = "/dav/calendars/default/";
const PEOPLE: &str = "/dav/addressbooks/default/";
fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\r', "&#13;")
}
fn mime(kind: &str) -> &'static str {
    if kind == "event" {
        "text/calendar; charset=utf-8"
    } else {
        "text/vcard; charset=utf-8"
    }
}
pub async fn redirect() -> Response {
    (StatusCode::MOVED_PERMANENTLY, [(header::LOCATION, ROOT)]).into_response()
}
fn challenge() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(
            header::WWW_AUTHENTICATE,
            "Basic realm=\"Glass DAV\", charset=\"UTF-8\"",
        )],
    )
        .into_response()
}
fn header_value<'a>(h: &'a HeaderMap, key: &str) -> &'a str {
    h.get(key).and_then(|v| v.to_str().ok()).unwrap_or("")
}
struct Access {
    owner: String,
    calendar: bool,
    contacts: bool,
}
fn access(h: &HeaderMap, path: &str) -> Result<Option<Access>> {
    let Some(auth) = header_value(h, "authorization")
        .strip_prefix("Basic ")
        .and_then(|s| STANDARD.decode(s).ok())
        .and_then(|s| String::from_utf8(s).ok())
    else {
        return Ok(None);
    };
    let Some((email, pass)) = auth.split_once(':') else {
        return Ok(None);
    };
    let email = engine::canonical(email);
    if !pass.starts_with("gdms_") || pass.len() != 37 {
        let Ok((_, independent)) = engine::verify_login(&email, pass) else {
            return Ok(None);
        };
        let protocol = if independent { "account" } else { "imap" };
        return Ok(Some(Access {
            owner: format!("[{}, {}, {}]", json!(host()), json!(protocol), json!(email)),
            calendar: true,
            contacts: true,
        }));
    }
    let db = engine::store()?;
    let services = if path.starts_with(BOOK) {
        ["CardDAV", "CalDAV"]
    } else {
        ["CalDAV", "CardDAV"]
    };
    for service in services {
        if let Some(id) = engine::app_passwords::verify(&db, &email, pass, service)? {
            let row = db
                .query_row(
                    "SELECT p.owner,l.independent,p.protocols FROM app_passwords p
                 JOIN login_identities l ON l.email=p.owner AND l.enabled WHERE p.id=?",
                    [id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, bool>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?;
            if let Some((owner, independent, scopes)) = row {
                let protocol = if independent { "account" } else { "imap" };
                return Ok(Some(Access {
                    owner: format!("[{}, {}, {}]", json!(host()), json!(protocol), json!(owner)),
                    calendar: scopes.contains("CalDAV"),
                    contacts: scopes.contains("CardDAV"),
                }));
            }
        }
    }
    Ok(None)
}
pub async fn serve(
    State(app): State<Arc<App>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    if !engine::enabled() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 1024 * 1024).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let Ok(body) = String::from_utf8(bytes.to_vec()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let result = tokio::task::spawn_blocking(move || -> Result<Response> {
        let method = parts.method.as_str();
        if method == "OPTIONS" {
            return Ok(StatusCode::OK.into_response());
        }
        if !parts.headers.contains_key(header::AUTHORIZATION) {
            return Ok(challenge());
        }
        let now = Instant::now();
        if !begin_attempt(&app, addr.ip(), now) {
            return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
        }
        let Some(a) = access(&parts.headers, parts.uri.path())? else {
            return Ok(challenge());
        };
        finish_attempt(&app, addr.ip(), now);
        let mut path = parts.uri.path().to_string();
        if [ROOT, PRINCIPAL, CAL, BOOK, EVENTS, PEOPLE].contains(&format!("{path}/").as_str()) {
            path.push('/')
        }
        let mut r = dispatch(&a, &path, method, &parts.headers, &body)?;
        r.headers_mut()
            .insert(header::VARY, HeaderValue::from_static("Authorization"));
        Ok(r)
    })
    .await;
    let mut r = match result {
        Ok(Ok(r)) => r,
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    r.headers_mut().insert(
        "dav",
        HeaderValue::from_static("1, calendar-access, addressbook, sync-collection"),
    );
    r.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static(ALLOW));
    r
}
struct Entry {
    path: String,
    id: String,
    raw: String,
    etag: String,
}
// Read changes and current resources in a single snapshot. A pruned or foreign
// token makes clients perform another initial sync instead of missing deletes.
fn cursor(db: &Connection, owner: &str, kind: &str) -> Result<String> {
    let last: Option<String> = db
        .query_row(
            "SELECT token FROM dav_changes WHERE account=? AND kind=? ORDER BY seq DESC LIMIT 1",
            params![owner, kind],
            |r| r.get(0),
        )
        .optional()?;
    Ok(format!(
        "urn:glass:{kind}:{}",
        last.unwrap_or_else(|| digest(owner))
    ))
}
fn dispatch(a: &Access, path: &str, method: &str, h: &HeaderMap, body: &str) -> Result<Response> {
    let mut nodes = vec![ROOT, PRINCIPAL];
    if a.calendar {
        nodes.extend([CAL, EVENTS])
    }
    if a.contacts {
        nodes.extend([BOOK, PEOPLE])
    }
    let (collection, kind) = if path.starts_with(EVENTS) {
        (EVENTS, "event")
    } else {
        (PEOPLE, "contact")
    };
    let file = path.strip_prefix(collection).unwrap_or("");
    if !nodes.contains(&path)
        && (!nodes.contains(&collection)
            || file.is_empty()
            || file.len() > 512
            || file.starts_with('.')
            || !file
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.~@+%".contains(&c)))
    {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    let mut db = storage::account(&a.owner)?;
    let write = matches!(method, "PUT" | "DELETE");
    let tx = db.transaction_with_behavior(if write {
        rusqlite::TransactionBehavior::Immediate
    } else {
        rusqlite::TransactionBehavior::Deferred
    })?;
    let mut entries = vec![];
    let collection_kind = if path.starts_with(CAL) {
        "event"
    } else {
        "contact"
    };
    let token = cursor(&tx, &a.owner, collection_kind)?;
    let mut changes = None;
    if method == "REPORT" && path == collection {
        let Ok(doc) = Document::parse(body) else {
            return Ok(StatusCode::BAD_REQUEST.into_response());
        };
        let root = doc.root_element();
        if root.has_tag_name("sync-collection") {
            let Some(t) = root.children().find(|n| n.has_tag_name("sync-token")) else {
                return Ok(StatusCode::BAD_REQUEST.into_response());
            };
            if let Some(previous) = t.text().map(str::trim).filter(|s| !s.is_empty()) {
                let mut names = std::collections::HashSet::new();
                if previous != token {
                    let expected = format!("urn:glass:{kind}:");
                    let key = previous.strip_prefix(&expected).unwrap_or("");
                    let seq: Option<i64> = tx
                        .query_row(
                            "SELECT seq FROM dav_changes WHERE account=? AND kind=? AND token=?",
                            params![a.owner, kind, key],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let initial = previous == format!("{expected}{}", digest(&a.owner))
                        && !tx
                            .prepare("SELECT 1 FROM dav_changes WHERE seq>10000")?
                            .exists([])?;
                    if seq.is_none() && !initial {
                        return Ok((
                            StatusCode::FORBIDDEN,
                            [(header::CONTENT_TYPE, "application/xml")],
                            r#"<d:error xmlns:d="DAV:"><d:valid-sync-token/></d:error>"#,
                        )
                            .into_response());
                    }
                    let mut stmt = tx.prepare(
                        "SELECT id,path FROM dav_changes WHERE account=? AND kind=? AND seq>?",
                    )?;
                    for change in stmt.query_map(params![a.owner, kind, seq.unwrap_or(0)], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                    })? {
                        let (id, path) = change?;
                        names.insert(format!(
                            "{collection}{}",
                            filename(&json!({"id":id,"davPath":path}), kind)
                        ));
                    }
                }
                changes = Some(names);
            }
        }
    }
    if path.starts_with(collection)
        && changes.as_ref().is_none_or(|c| !c.is_empty())
        && !(method == "PROPFIND" && path == collection && header_value(h, "depth") == "0")
    {
        let mut stmt =
            tx.prepare("SELECT data FROM organizer WHERE account=? AND kind=? ORDER BY id")?;
        for rec in stmt.query_map(params![a.owner, kind], |r| r.get::<_, String>(0))? {
            let item: Value = serde_json::from_str(&rec?)?;
            let name = format!("{collection}{}", filename(&item, kind));
            if changes.as_ref().is_some_and(|c| !c.contains(&name))
                || (!write && !file.is_empty() && path != name)
            {
                continue;
            }
            let raw = raw(kind, &item)?;
            entries.push(Entry {
                path: name,
                id: field(&item, "id").into(),
                etag: tag(&raw),
                raw,
            });
        }
    }
    let entry = entries.iter().find(|i| i.path == path);
    if !file.is_empty() {
        let matches = |key| {
            header_value(h, key)
                .split(',')
                .any(|val| entry.is_some_and(|e| val.trim() == "*" || val.trim() == e.etag))
        };
        if h.contains_key("if-match") && !matches("if-match") {
            return Ok(StatusCode::PRECONDITION_FAILED.into_response());
        }
        if matches("if-none-match") {
            return Ok(if matches!(method, "GET" | "HEAD") {
                StatusCode::NOT_MODIFIED
            } else {
                StatusCode::PRECONDITION_FAILED
            }
            .into_response());
        }
        if method == "PUT" {
            let Ok(mut data) = index(kind, body) else {
                return Ok(StatusCode::UNPROCESSABLE_ENTITY.into_response());
            };
            data["davPath"] = json!(file);
            let id = field(&data, "id");
            if entries.iter().any(|e| (e.path == path) != (e.id == id)) {
                return Ok(StatusCode::CONFLICT.into_response());
            }
            tx.execute(
                "INSERT OR REPLACE INTO organizer VALUES(?,?,?,?)",
                params![a.owner, kind, id, data.to_string()],
            )?;
            tx.commit()?;
            return Ok((
                if entry.is_some() {
                    StatusCode::NO_CONTENT
                } else {
                    StatusCode::CREATED
                },
                [(header::ETAG, tag(body))],
            )
                .into_response());
        }
        let Some(e) = entry else {
            return Ok(StatusCode::NOT_FOUND.into_response());
        };
        if method == "DELETE" {
            tx.execute(
                "DELETE FROM organizer WHERE account=? AND kind=? AND id=?",
                params![a.owner, kind, e.id],
            )?;
            tx.commit()?;
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        if matches!(method, "GET" | "HEAD") {
            return Ok((
                [
                    (header::ETAG, e.etag.as_str()),
                    (header::CONTENT_TYPE, mime(kind)),
                ],
                if method == "GET" {
                    e.raw.clone()
                } else {
                    String::new()
                },
            )
                .into_response());
        }
    }
    if !matches!(method, "PROPFIND" | "REPORT") {
        return Ok(StatusCode::METHOD_NOT_ALLOWED.into_response());
    }
    let Ok(doc) = Document::parse(if body.trim().is_empty() {
        "<propfind/>"
    } else {
        body
    }) else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };
    let root = doc.root_element();
    let requested = root.children().find(|n| n.has_tag_name("prop"));
    let mut out = format!("<d:multistatus {NS}>");
    let mut emit = |href: &str, record: Option<&Entry>| {
        let mut props = String::new();
        let mut add = |key: &str, v: &str| {
            if requested.is_none_or(|p| {
                p.children()
                    .any(|n| n.has_tag_name(key.split_once(':').unwrap().1))
            }) {
                props += &format!("<{key}>{v}</{key}>")
            }
        };
        let display = match href {
            ROOT => "Glass Mail",
            PRINCIPAL => "My account",
            CAL => "Calendars",
            BOOK => "Address books",
            EVENTS => "Calendar",
            PEOPLE => "Contacts",
            _ => href.rsplit('/').next().unwrap(),
        };
        add("d:displayname", &xml(display));
        add(
            "d:current-user-principal",
            "<d:href>/dav/principal/</d:href>",
        );
        add("d:owner", "<d:href>/dav/principal/</d:href>");
        add(
            "d:current-user-privilege-set",
            "<d:privilege><d:read/></d:privilege><d:privilege><d:write/></d:privilege>",
        );
        if let Some(e) = record {
            add("d:resourcetype", "");
            add("d:getetag", &e.etag);
            add("d:getcontenttype", mime(kind));
            add("d:getcontentlength", &e.raw.len().to_string());
            if method == "REPORT" {
                add(
                    if kind == "event" {
                        "c:calendar-data"
                    } else {
                        "a:address-data"
                    },
                    &xml(&e.raw),
                )
            }
        } else {
            add(
                "d:resourcetype",
                match href {
                    PRINCIPAL => "<d:collection/><d:principal/>",
                    EVENTS => "<d:collection/><c:calendar/>",
                    PEOPLE => "<d:collection/><a:addressbook/>",
                    _ => "<d:collection/>",
                },
            );
            if a.calendar {
                add("c:calendar-home-set", "<d:href>/dav/calendars/</d:href>")
            }
            if a.contacts {
                add(
                    "a:addressbook-home-set",
                    "<d:href>/dav/addressbooks/</d:href>",
                )
            }
            if href == EVENTS {
                add(
                    "c:supported-calendar-component-set",
                    "<c:comp name=\"VEVENT\"/>",
                )
            }
            if matches!(href, EVENTS | PEOPLE) {
                let prefix = if href == EVENTS {
                    "c:calendar"
                } else {
                    "a:addressbook"
                };
                add(
                    "d:supported-report-set",
                    &format!(
                        "<d:supported-report><d:report><{prefix}-query/></d:report></d:supported-report><d:supported-report><d:report><{prefix}-multiget/></d:report></d:supported-report><d:supported-report><d:report><d:sync-collection/></d:report></d:supported-report>"
                    ),
                );
                add("cs:getctag", &token);
                add("d:sync-token", &token);
            }
        }
        out += &format!(
            "<d:response><d:href>{}</d:href><d:propstat><d:prop>{props}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>",
            xml(href)
        );
    };
    if method == "PROPFIND" {
        emit(path, entry);
        if header_value(h, "depth") != "0" {
            for n in nodes {
                if n != path
                    && n.strip_prefix(path)
                        .is_some_and(|tail| !tail.trim_end_matches('/').contains('/'))
                {
                    emit(n, None)
                }
            }
            if path == collection {
                for e in &entries {
                    emit(&e.path, Some(e))
                }
            }
        }
    } else {
        let report = root.tag_name().name();
        if path != collection
            || !matches!(
                (kind, report),
                (_, "sync-collection")
                    | ("event", "calendar-query" | "calendar-multiget")
                    | ("contact", "addressbook-query" | "addressbook-multiget")
            )
        {
            return Ok(StatusCode::FORBIDDEN.into_response());
        }
        let multi = report.ends_with("multiget");
        let mut hrefs = root
            .children()
            .filter(|n| n.has_tag_name("href"))
            .filter_map(|n| n.text())
            .map(|s| {
                reqwest::Url::parse(s)
                    .map(|u| u.path().to_owned())
                    .unwrap_or_else(|_| s.to_owned())
            })
            .collect::<std::collections::HashSet<_>>();
        if let Some(changed) = changes {
            hrefs = changed
        }
        let filter = root.children().find(|n| n.has_tag_name("filter"));
        for e in &entries {
            if !hrefs.remove(&e.path) && multi {
                continue;
            }
            if !multi && filter.is_some_and(|f| !query_matches(f, &e.raw)) {
                continue;
            }
            emit(&e.path, Some(e));
        }
        for href in hrefs {
            out += &format!(
                "<d:response><d:href>{}</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>",
                xml(&href)
            )
        }
        if report == "sync-collection" {
            out += &format!("<d:sync-token>{token}</d:sync-token>")
        }
    }
    out += "</d:multistatus>";
    Ok((
        StatusCode::MULTI_STATUS,
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        out,
    )
        .into_response())
}
fn query_matches(filter: roxmltree::Node<'_, '_>, raw: &str) -> bool {
    let text = raw.replace("\r\n ", "").to_lowercase();
    let prop = |k: &str| {
        text.lines().find_map(|l| {
            let (p, v) = l.split_once(':')?;
            (p.split(';').next() == Some(k)).then_some(v)
        })
    };
    for node in filter.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "comp-filter" if !matches!(node.attribute("name"), Some("VCALENDAR" | "VEVENT")) => {
                return false;
            }
            "time-range" if prop("rrule").is_none() => {
                let start = prop("dtstart").unwrap_or("");
                let end = prop("dtend").unwrap_or(start);
                if node
                    .attribute("start")
                    .is_some_and(|v| end <= v.to_lowercase().as_str())
                    || node
                        .attribute("end")
                        .is_some_and(|v| start >= v.to_lowercase().as_str())
                {
                    return false;
                }
            }
            "prop-filter" => {
                let value = prop(&node.attribute("name").unwrap_or("").to_lowercase());
                if node.children().any(|n| n.has_tag_name("is-not-defined")) {
                    if value.is_some() {
                        return false;
                    }
                    continue;
                }
                let Some(value) = value else { return false };
                for t in node.children().filter(|n| n.has_tag_name("text-match")) {
                    let search = t.text().unwrap_or("").to_lowercase();
                    let found = match t.attribute("match-type") {
                        Some("equals") => value == search,
                        Some("starts-with") => value.starts_with(&search),
                        Some("ends-with") => value.ends_with(&search),
                        _ => value.contains(&search),
                    };
                    if found == (t.attribute("negate-condition") == Some("yes")) {
                        return false;
                    }
                }
            }
            _ => {}
        }
    }
    true
}
