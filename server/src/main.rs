mod activity;
mod admin;
mod ai;
mod auth;
mod behaviour;
mod brand;
mod config;
mod dav;
mod decisions;
mod engine;
mod face;
mod graph;
mod links;
mod mail;
mod mailbox_name;
mod mailbox_settings;
mod mime;
mod oauth;
mod organizer;
mod outbox;
mod preferences;
mod protocol;
mod push;
mod routing;
mod rule_eval;
mod rule_grants;
mod storage;
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Json, Router,
    extract::{
        ConnectInfo, DefaultBodyLimit, Form, FromRequest, Multipart, Path, Query, Request, State,
    },
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{any, get},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;
type Map = HashMap<String, String>;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct User {
    remote: Option<Remote>,
    email: String,
    password: String,
    protocol: String,
    identity: String,
    owner: String,
    #[serde(skip, default = "Instant::now")]
    expires: Instant,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Remote {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    oauth: Option<oauth::Link>,
    server: String,
    username: String,
    smtp: String,
}
impl User {
    fn scope(&mut self, primary: &str) {
        if let Some(r) = &self.remote {
            self.owner = json!([
                "provider",
                primary,
                self.protocol,
                self.email,
                r.server,
                r.username
            ])
            .to_string();
        } else {
            self.owner = format!(
                "[{}, {}, {}]",
                json!(host()),
                json!(self.protocol),
                json!(self.email)
            );
        }
    }
}
struct Upload {
    name: String,
    bytes: Vec<u8>,
}
struct App {
    sessions: auth::Sessions,
    attempts: Mutex<HashMap<IpAddr, Vec<Instant>>>,
    schema: graph::MailSchema,
}
fn host() -> String {
    env::var("MAIL_HOST").unwrap_or("localhost".into())
}
fn path() -> String {
    format!(
        "{}/cache.sqlite",
        env::var("DATA_DIR").unwrap_or("data".into())
    )
}
fn db() -> Result<Connection> {
    open_db(&path())
}
fn open_db(path: &str) -> Result<Connection> {
    #[cfg(test)]
    if path == ":memory:" {
        let db = Connection::open_in_memory()?;
        db.execute_batch("PRAGMA foreign_keys=ON")?;
        return Ok(db);
    }
    storage::open(path)
}
fn error(code: u16, msg: &str) -> Response {
    (
        StatusCode::from_u16(code).unwrap(),
        Json(json!({"error":msg})),
    )
        .into_response()
}
fn field<'a>(data: &'a Value, key: &str) -> &'a str {
    data[key].as_str().unwrap_or_default()
}
async fn parse(req: Request) -> Result<(Value, Vec<Upload>)> {
    let ct = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if ct.starts_with("multipart/form-data") {
        let mut body = Multipart::from_request(req, &()).await?;
        let mut data = json!({});
        let mut files = Vec::new();
        while let Some(item) = body.next_field().await? {
            let key = item.name().context("missing name")?.to_string();
            if let Some(name) = item.file_name() {
                files.push(Upload {
                    name: name.to_string(),
                    bytes: item.bytes().await?.to_vec(),
                })
            } else {
                data[key] = json!(item.text().await?);
            }
        }
        Ok((data, files))
    } else if ct.starts_with("application/x-www-form-urlencoded") {
        Ok((json!(Form::<Map>::from_request(req, &()).await?.0), vec![]))
    } else {
        Ok((Json::<Value>::from_request(req, &()).await?.0, vec![]))
    }
}
fn begin_attempt(app: &App, ip: IpAddr, now: Instant) -> bool {
    let mut attempts = app.attempts.lock().unwrap();
    attempts.retain(|_, a| {
        a.retain(|t| t.elapsed().as_secs() < 300);
        !a.is_empty()
    });
    let recent = attempts.entry(ip).or_default();
    if recent.len() >= 12 {
        return false;
    }
    recent.push(now);
    true
}
fn finish_attempt(app: &App, ip: IpAddr, now: Instant) {
    app.attempts
        .lock()
        .unwrap()
        .entry(ip)
        .or_default()
        .retain(|t| *t != now);
}
async fn authenticate(
    app: &App,
    ip: IpAddr,
    d: &Value,
    web: bool,
    provider: Option<(&str, Remote)>,
) -> Result<std::result::Result<(Arc<User>, String), Response>> {
    let email = field(d, "email").trim();
    let normalized;
    let email = if engine::enabled() {
        normalized = engine::canonical(email);
        normalized.as_str()
    } else {
        email
    };
    let password = field(d, "password");
    let protocol = field(d, "protocol");
    if email.parse::<lettre::Address>().is_err()
        || password.is_empty()
        || password.contains(['\r', '\n', '\0'])
        || !matches!(protocol, "imap" | "pop")
    {
        return Ok(Err(error(400, "Enter a valid mailbox and password.")));
    }
    let now = Instant::now();
    if !begin_attempt(app, ip, now) {
        return Ok(Err(error(
            429,
            "Too many attempts. Try again in five minutes.",
        )));
    }
    let mut user = User {
        remote: provider.as_ref().map(|(_, r)| r.clone()),
        email: email.into(),
        password: password.into(),
        protocol: protocol.into(),
        identity: Uuid::new_v4().to_string(),
        owner: format!("[{}, {}, {}]", json!(host()), json!(protocol), json!(email)),
        expires: now + Duration::from_secs(auth::TTL),
    };
    if let Some((primary, _)) = provider {
        user.scope(primary);
    }
    let u = user.clone();
    let auth = tokio::task::spawn_blocking(move || {
        if engine::enabled() && u.remote.is_none() {
            if web {
                {
                    let auth = engine::verify_login(&u.email, &u.password);
                    if auth.is_ok() {
                        engine::record(&u.email, "Sign-in", "Web")
                    } else {
                        engine::record("", "Sign-in failed", "Web")
                    }
                    auth
                }
            } else {
                engine::verify_account(&u.email, &u.password).map(|h| (h, false))
            }
        } else if u.protocol == "imap" {
            protocol::imap(&u).map(|_| (String::new(), false))
        } else {
            protocol::pop(&u).map(|_| (String::new(), false))
        }
    })
    .await?;
    if let Err(e) = auth {
        if e.to_string() == "authentication" {
            return Ok(Err(error(401, "Check your email address and password.")));
        }
        return Err(e);
    }
    finish_attempt(app, ip, now);
    let (hash, independent) = auth?;
    if independent {
        user.protocol = "account".into();
        user.scope("");
    }
    Ok(Ok((Arc::new(user), hash)))
}
async fn login(app: &App, ip: IpAddr, old: &str, mut d: Value) -> Result<Response> {
    if !d.is_object() {
        return Ok(error(400, "Enter your email address and password."));
    }
    if engine::enabled() || d.get("protocol").is_none() {
        d["protocol"] = json!("imap");
    }
    let (user, hash) = match authenticate(app, ip, &d, true, None).await? {
        Ok(user) => user,
        Err(response) => return Ok(response),
    };
    let email = &user.email;
    let protocol = &user.protocol;
    let login_user = user.clone();
    let old = old.to_string();
    let token = tokio::task::spawn_blocking(move || {
        auth::Sessions::login(&db()?, auth::service(), &old, login_user, hash)
    })
    .await??;
    Ok((
        [(header::SET_COOKIE, session_cookie(&token))],
        Json(json!({"email":email,"protocol":protocol})),
    )
        .into_response())
}

fn session_cookie(token: &str) -> String {
    let secure = if env::var("COOKIE_SECURE").as_deref() == Ok("0") {
        ""
    } else {
        "; Secure"
    };
    format!(
        "glass={token}; HttpOnly; Path=/; SameSite=Strict; Max-Age={}{secure}",
        auth::TTL
    )
}
async fn route(app: Arc<App>, ip: IpAddr, op: String, args: Map, req: Request) -> Result<Response> {
    let method = req.method().clone();
    let headers = req.headers().clone();
    let h = |key: &str| headers.get(key).and_then(|v| v.to_str().ok());
    if method != Method::GET && h("x-glass-mail") != Some("1") {
        return Ok(error(403, "Invalid request"));
    }
    if method == Method::GET && op == "oauth-callback" {
        return Ok(oauth::callback());
    }
    if method == Method::GET && op == "oauth-finish.js" {
        return Ok(oauth::script());
    }
    let cookie = h("cookie")
        .unwrap_or("")
        .split(';')
        .find_map(|s| s.trim().strip_prefix("glass="))
        .unwrap_or("")
        .to_owned();
    if op == "login" && method == Method::POST {
        return login(&app, ip, &cookie, parse(req).await?.0).await;
    }
    let token = cookie.clone();
    let Some(session) =
        tokio::task::spawn_blocking(move || auth::Sessions::resolve(&token)).await??
    else {
        return Ok(error(401, "Session expired"));
    };
    if h("x-glass-identity").is_some_and(|id| id != session.active.identity)
        || args
            .get("identity")
            .is_some_and(|id| id != &session.active.identity)
    {
        return Ok(error(409, "The active mailbox changed. Reload this tab."));
    }
    let user = session.active.clone();
    if op == "logout" && method == Method::POST {
        tokio::task::spawn_blocking(move || auth::Sessions::logout(&db()?, &cookie)).await??;
        return Ok((
            [(
                header::SET_COOKIE,
                "glass=; Max-Age=0; Path=/; HttpOnly; SameSite=Strict",
            )],
            Json(json!({})),
        )
            .into_response());
    }
    if op == "session" {
        let active = h("x-glass-mail") == Some("1") && h("x-glass-idle").is_none();
        return tokio::task::spawn_blocking(move || {
            let admin = user.remote.is_none() && admin::allowed(&session.primary)
                && (user.owner == session.primary.owner || admin::allowed(&user));
            use sha2::{Digest, Sha256};
            // A separate domain from the session encryption key. Only an active
            // session may unlock its own mailbox summaries after a reload.
            let snapshot_key = Sha256::new()
                .chain_update(b"Glass Mail list snapshots v1\0")
                .chain_update(auth::handle(&cookie).as_bytes())
                .chain_update([0])
                .chain_update(user.identity.as_bytes())
                .finalize().to_vec();
            let mut response = Json(json!({
                "snapshotKey":snapshot_key,
                "email":user.email,
                "protocol":user.protocol,
                "identity":user.identity,
                "primaryEmail":session.primary.email,
                "swipes":preferences::swipes(&session.primary)?, "sendDelay":preferences::send_delay(&session.primary)?,
                "confirmReactions":preferences::confirm_reactions(&session.primary)?,
                "providers":decisions::providers(),
                "oauth":oauth::providers(),
                "settings":mailbox_settings::settings(&user)?,
                "mailboxes":links::mailboxes(&session.primary)?,
                "admin":admin,
                "native":engine::enabled(),
                "advertisePop3":engine::discovery::pop3(),
                "remote":user.remote.is_some(),
                "domains":if engine::enabled(){engine::ownership::domains(&engine::store()?,&session.primary.email)?}else{vec![]},
                "servers":engine::pull::allowed(),
                "host":host(),
                "sandbox":config::sandbox()
            }))
            .into_response();
            if active
                && auth::Sessions::due(&cookie, &session)
                && let Some(renewed) = auth::Sessions::renew(&db()?, auth::service(), &cookie, &session)?
            {
                response.headers_mut().insert(header::SET_COOKIE, session_cookie(&renewed).parse()?);
            }
            Ok(response)
        })
        .await?;
    }
    let (body, files) = if method == Method::GET {
        (json!(&args), vec![])
    } else {
        match parse(req).await {
            Ok(data) => data,
            Err(_) => return Ok(error(400, "Invalid request or upload over 25 MiB.")),
        }
    };
    if op == "push" && engine::enabled() {
        if method != Method::POST || h("x-glass-identity") != Some(&user.identity) {
            return Ok(error(403, "Missing mailbox identity."));
        }
        return tokio::task::spawn_blocking(move || push::handle(&cookie, &session.primary, &body))
            .await?;
    }
    if op == "oauth-finish" && method == Method::POST && engine::enabled() {
        return tokio::task::spawn_blocking(move || oauth::finish(&cookie, session, &body)).await?;
    }
    if (user.protocol == "account" && !matches!(op.as_str(), "preferences" | "mailboxes"))
        || (user.remote.is_some() && op == "admin")
    {
        return Ok(error(403, "Choose a hosted mailbox first."));
    }
    if matches!(
        op.as_str(),
        "react" | "reaction-preview" | "process-plan" | "process" | "check"
    ) && h("x-glass-identity") != Some(&user.identity)
    {
        return Ok(error(403, "Missing mailbox identity."));
    }
    if op == "ai-mailbox" {
        if method != Method::POST || h("x-glass-identity") != Some(&user.identity) {
            return Ok(error(403, "Missing mailbox identity."));
        }
        return tokio::task::spawn_blocking(move || ai::mailbox(&session, &body)).await?;
    }
    if op == "behaviour" && engine::enabled() {
        if method != Method::POST || h("x-glass-identity") != Some(&user.identity) {
            return Ok(error(403, "Missing mailbox identity."));
        }
        return tokio::task::spawn_blocking(move || behaviour::handle(&session, &body)).await?;
    }
    if op == "mailbox-settings" && engine::enabled() {
        if method != Method::POST || h("x-glass-identity") != Some(&user.identity) {
            return Ok(error(403, "Missing mailbox identity."));
        }
        return tokio::task::spawn_blocking(move || {
            if field(&body, "action") == "sender" {
                let Ok(sender) = links::sender(&session, &body) else {
                    return Ok(error(403, "Reconnect the sender mailbox."));
                };
                if sender.remote.is_none()
                    && engine::verify_account(&sender.email, &sender.password).is_err()
                {
                    return Ok(error(403, "Reconnect the sender mailbox."));
                }
                return Ok(Json(mailbox_settings::settings(&sender)?).into_response());
            }
            let Ok(target) = links::settings_target(&session, &body) else {
                return Ok(error(403, "Reconnect the selected mailbox."));
            };
            if field(&body, "action") == "profile" {
                return Ok(Json(mailbox_settings::settings(&target)?).into_response());
            }
            mailbox_settings::handle(&target, &session.primary.email, &body, files)
        })
        .await?;
    }
    if op == "mailbox-export" && engine::enabled() {
        if method != Method::GET || args.get("identity") != Some(&user.identity) {
            return Ok(error(403, "Missing mailbox identity."));
        }
        return tokio::task::spawn_blocking(move || {
            let Ok(target) = links::settings_target(&session, &body) else {
                return Ok(error(403, "Reconnect the selected mailbox."));
            };
            mailbox_settings::export(&target, &args, &user.identity)
        })
        .await?;
    }
    if matches!(op.as_str(), "preferences" | "admin")
        && engine::enabled()
        && (field(&body, "action") == "password"
            || (op == "preferences" && field(&body, "action") == "app-password-create"))
    {
        if method != Method::POST || h("x-glass-identity") != Some(&user.identity) {
            return Ok(error(403, "Missing mailbox identity."));
        }
        if op == "admin"
            && (!admin::allowed(&session.primary)
                || !admin::allowed(&user)
                || field(&body, "id") == session.primary.email
                || field(&body, "id") == user.email)
        {
            return Ok(error(403, "Use Settings to change your own password."));
        }
        let credentials = json!({"email":session.primary.email,"password":field(&body,"currentPassword"),"protocol":"imap"});
        if let Err(response) = authenticate(&app, ip, &credentials, true, None).await? {
            return Ok(if response.status() == StatusCode::UNAUTHORIZED {
                error(403, "Check your current password.")
            } else {
                response
            });
        }
    }
    if op == "preferences" && engine::enabled() {
        if method != Method::POST || h("x-glass-identity") != Some(&user.identity) {
            return Ok(error(403, "Missing mailbox identity."));
        }
        return tokio::task::spawn_blocking(move || {
            preferences::handle(&app, &session.primary, &body)
        })
        .await?;
    }
    if op == "badge" && method == Method::GET {
        return tokio::task::spawn_blocking(move || push::badge(&session.primary)).await?;
    }
    if matches!(
        op.as_str(),
        "folder-mapping" | "organizer" | "outbox" | "dav"
    ) && method == Method::POST
    {
        if h("x-glass-identity") != Some(&user.identity) {
            return Ok(error(403, "Missing mailbox identity."));
        }
        return tokio::task::spawn_blocking(move || match op.as_str() {
            "folder-mapping" => {
                mail::folders::configure(links::settings_target(&session, &body)?.as_ref(), &body)
            }
            "dav" => dav::remote::handle(&session, &body),
            "organizer" => organizer::handle(&session.primary, &body),
            _ => outbox::handle(&session, &body, &cookie),
        })
        .await?;
    }
    if op == "sources" && engine::enabled() {
        if method != Method::POST || h("x-glass-identity") != Some(&user.identity) {
            return Ok(error(403, "Missing mailbox identity."));
        }
        return Ok(tokio::task::spawn_blocking(move || {
            let Ok(target) = links::settings_target(&session, &body) else {
                return error(403, "Reconnect the selected mailbox.");
            };
            if target.remote.is_some() {
                return error(403, "Choose a hosted mailbox first.");
            }
            match engine::pull::handle(&target, &body) {
                Ok(v) => Json(v).into_response(),
                Err(_) => error(400, "Check the source server, folder and credentials."),
            }
        })
        .await?);
    }
    if op == "mailboxes" {
        if method != Method::POST || h("x-glass-identity") != Some(&user.identity) {
            return Ok(error(403, "Missing mailbox identity."));
        }
        if field(&body, "action") == "oauth" && engine::enabled() {
            let origin = h("origin").unwrap_or_default().to_owned();
            return tokio::task::spawn_blocking(move || oauth::start(&session, &body, &origin))
                .await?;
        }
        return links::change(&app, ip, &cookie, session, body).await;
    }
    if op == "admin" {
        if method != Method::POST
            || h("x-glass-identity") != Some(user.identity.as_str())
            || !admin::allowed(&session.primary)
            || !admin::allowed(&user)
        {
            return Ok(error(403, "Administrator access required."));
        }
        return Ok(
            tokio::task::spawn_blocking(move || admin::handle(&app, &user, body, files)).await?,
        );
    }
    if op == "graphql" && method == Method::POST {
        let query: async_graphql::Request = serde_json::from_value(body)?;
        let owner = user.owner.clone();
        let file = tokio::task::spawn_blocking(move || storage::account_file(&owner)).await??;
        let query = graph::bind(query, &file).await?;
        return Ok(Json(
            app.schema
                .execute(query.data(user.owner.clone()).data(user))
                .await,
        )
        .into_response());
    }
    tokio::task::spawn_blocking(move || {
        if op == "react"
            && method == Method::POST
            && field(&body, "confirmedAuthor").is_empty()
            && preferences::confirm_reactions(&session.primary)?
        {
            return Ok(error(
                409,
                "Confirm the reaction before sending. Refresh to load your settings.",
            ));
        }
        if matches!(op.as_str(), "process-plan" | "process") && method == Method::POST {
            return mail::process::handle(&session, &body, op == "process-plan");
        }
        if op == "recipients" && method == Method::GET {
            return mail::recipients::suggestions(&session, &body);
        }
        if method != Method::GET
            && matches!(
                op.as_str(),
                "send" | "save-to-mailbox" | "drafts" | "draft-files"
            )
        {
            let draft = if op == "draft-files" {
                args.get("draft").map(String::as_str).unwrap_or("")
            } else {
                field(&body, "id")
            };
            if outbox::pending(&user.owner, draft)? {
                return Ok(error(
                    409,
                    "Unsend this message from Outbox before changing it.",
                ));
            }
        }
        if matches!(op.as_str(), "send" | "save-to-mailbox") && method == Method::POST {
            let Ok(sender) = links::sender(&session, &body) else {
                return Ok(error(403, "Reconnect the selected sender mailbox."));
            };
            if !links::can_send(&sender)? {
                return Ok(error(403, "Sending is disabled for this mailbox."));
            }
            return mail::send(
                &user,
                &sender,
                &storage::account(&user.owner)?,
                &body,
                files,
                op != "send",
            );
        }
        mail::handle(&user, &op, method.as_str(), body, args, files)
    })
    .await?
}
async fn handler(
    State(app): State<Arc<App>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Path(op): Path<String>,
    Query(args): Query<Map>,
    req: Request,
) -> Response {
    match route(app, addr.ip(), op.clone(), args, req).await {
        Ok(res) => res,
        Err(e) => {
            eprintln!("Operation {op} failed at depth {}", e.chain().count());
            error(502, "The mail service could not complete this operation.")
        }
    }
}
#[tokio::main]
async fn main() -> Result<()> {
    std::fs::create_dir_all(std::path::Path::new(&path()).parent().unwrap())?;
    match env::args().nth(1).as_deref() {
        Some("--check-recipient") => {
            let address = env::args().nth(2).context("recipient address required")?;
            return engine::check_recipient(&address);
        }
        Some("--acme-export") => return config::acme_bridge(false),
        Some("--acme-import-godaddy") => return config::acme_bridge(true),
        _ => {}
    }
    let schema = graph::schema();
    if env::args().any(|a| a == "--schema") {
        print!("{}", schema.sdl());
        return Ok(());
    }
    if env::args().any(|a| a == "--verify-storage" || a == "--revoke-sessions") {
        return storage::check(env::args().any(|a| a == "--revoke-sessions"));
    }
    storage::initialize()?;
    if env::args().any(|a| a == "--migrate-storage") {
        return storage::check(false);
    }
    auth::initialize(&db()?)?;
    ai::initialize()?;
    outbox::start()?;
    if engine::enabled() {
        engine::start()?;
        engine::discovery::start_proxy_listener().await?;
        push::start();
    }
    let state = Arc::new(App {
        schema,
        sessions: auth::Sessions,
        attempts: Mutex::default(),
    });
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            if !matches!(
                tokio::task::spawn_blocking(|| auth::Sessions::purge(&db()?)).await,
                Ok(Ok(()))
            ) {
                eprintln!("Could not purge expired browser sessions");
            }
        }
    });
    let app = Router::new()
        .merge(engine::discovery::routes())
        .route("/api/{op}",any(handler))
        .route("/.well-known/caldav",any(dav::redirect))
        .route("/.well-known/carddav",any(dav::redirect))
        .route("/dav",any(dav::redirect))
        .route("/dav/",any(dav::serve))
        .route("/dav/{*rest}",any(dav::serve))
        .route("/healthz",get(||async{"ok"}))
        .route_service("/mail",tower_http::services::ServeFile::new("dist/index.html"))
        .route_service("/calendar",tower_http::services::ServeFile::new("dist/index.html"))
        .route_service("/contacts",tower_http::services::ServeFile::new("dist/index.html"))
        .route_service("/admin",tower_http::services::ServeFile::new("dist/index.html"))
        .fallback_service(tower_http::services::ServeDir::new("dist"))
        .layer(DefaultBodyLimit::max(25 * 1024 * 1024))
        .layer(axum::middleware::map_response(|mut res:Response|async move{
            const CSP:&str="default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; font-src 'self' data:; frame-src 'self' about:; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'self'";
            for (name,val) in [
              ("cache-control","no-store"),
              ("x-content-type-options","nosniff"),
              ("referrer-policy","no-referrer"),
              ("x-frame-options","DENY"),
              ("content-security-policy", CSP)
            ] { res.headers_mut().insert(name,val.parse().unwrap()); }
            res
        }))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    Ok(())
}
