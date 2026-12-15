//! OAuth grants authorize a linked mailbox. They never create a Glass Mail login.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Google,
    Microsoft,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Link {
    pub provider: Provider,
    owner: String,
}
impl Link {
    pub fn new(owner: &str, provider: &str) -> Result<Self> {
        Ok(Self {
            owner: owner.into(),
            provider: Provider::parse(provider)?,
        })
    }
}
struct Credentials {
    client_id: String,
    secret: String,
    redirect: String,
}

impl Provider {
    fn parse(s: &str) -> Result<Self> {
        match s {
            "google" => Ok(Self::Google),
            "microsoft" => Ok(Self::Microsoft),
            _ => bail!("unknown provider"),
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Google => "google",
            Self::Microsoft => "microsoft",
        }
    }
    fn credentials(self) -> Result<Credentials> {
        let (id, key) = match self {
            Self::Google => ("GOOGLE_CLIENT_ID", "GOOGLE_CLIENT_SECRET"),
            Self::Microsoft => ("MICROSOFT_CLIENT_ID", "MICROSOFT_CLIENT_SECRET"),
        };
        let client_id = config::get(id)?;
        let secret = config::get(key)?;
        ensure!(!client_id.is_empty() && !secret.is_empty());
        let redirect = config::get("OAUTH_REDIRECT_URI")?;
        redirect_origin(&redirect)?;
        Ok(Credentials {
            client_id,
            secret,
            redirect,
        })
    }
    fn auth_url(self) -> &'static str {
        match self {
            Self::Google => "https://accounts.google.com/o/oauth2/v2/auth",
            Self::Microsoft => "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
        }
    }
    fn token_url(self) -> &'static str {
        match self {
            Self::Google => "https://oauth2.googleapis.com/token",
            Self::Microsoft => "https://login.microsoftonline.com/common/oauth2/v2.0/token",
        }
    }
    fn scope(self, protocol: &str) -> &'static str {
        match self {
            Self::Google => "https://mail.google.com/",
            Self::Microsoft if protocol == "pop" => {
                "offline_access https://outlook.office.com/POP.AccessAsUser.All https://outlook.office.com/SMTP.Send"
            }
            Self::Microsoft => {
                "offline_access https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send"
            }
        }
    }
    pub fn incoming(self, protocol: &str) -> &'static str {
        match self {
            Self::Google if protocol == "pop" => "pop.gmail.com",
            Self::Google => "imap.gmail.com",
            Self::Microsoft => "outlook.office365.com",
        }
    }
    pub fn smtp(self) -> &'static str {
        match self {
            Self::Google => "smtp.gmail.com",
            Self::Microsoft => "smtp.office365.com",
        }
    }
}

pub fn redirect_origin(raw: &str) -> Result<String> {
    let url = Url::parse(raw)?;
    ensure!(
        url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
    );
    let origin = url.origin().ascii_serialization();
    ensure!(raw == format!("{origin}/api/oauth-callback"));
    Ok(origin)
}

pub fn providers() -> Vec<Provider> {
    [Provider::Google, Provider::Microsoft]
        .into_iter()
        .filter(|p| engine::enabled() && p.credentials().is_ok())
        .collect()
}
pub fn can_send(r: &Remote) -> bool {
    match &r.oauth {
        Some(link) => link.provider.credentials().is_ok(),
        None => engine::pull::allowed().contains(&r.smtp),
    }
}
// Both Gmail and Exchange Online save authenticated SMTP submissions.
// POP still needs the local Sent copy because it cannot list remote folders.
pub fn saves_sent(u: &User) -> bool {
    u.protocol == "imap" && u.remote.as_ref().is_some_and(|r| r.oauth.is_some())
}

fn random() -> Result<String> {
    let mut bytes = [0; 32];
    openssl::rand::rand_bytes(&mut bytes)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
struct Pending {
    at: Instant,
    identity: String,
    link: Link,
    email: String,
    protocol: String,
    redirect: String,
    client_id: String,
    verifier: String,
}
impl Pending {
    fn authorization(&self, state: &str) -> Result<Url> {
        let provider = self.link.provider;
        let mut url = Url::parse(provider.auth_url())?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier.as_bytes()));
        url.query_pairs_mut().extend_pairs([
            ("client_id", self.client_id.as_str()),
            ("redirect_uri", &self.redirect),
            ("response_type", "code"),
            ("login_hint", &self.email),
            ("scope", provider.scope(&self.protocol)),
            ("state", state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ]);
        if provider == Provider::Google {
            url.query_pairs_mut()
                .extend_pairs([("access_type", "offline"), ("prompt", "consent")]);
        }
        Ok(url)
    }
}
// Short-lived one-shot state. Restarts cancel outstanding consent requests.
static PENDING: LazyLock<Mutex<HashMap<String, Pending>>> = LazyLock::new(Default::default);
const TTL: Duration = Duration::from_secs(600);

pub fn start(session: &links::Session, d: &Value, origin: &str) -> Result<Response> {
    let email = engine::canonical(field(d, "email").trim());
    let protocol = field(d, "protocol");
    if !matches!(protocol, "imap" | "pop")
        || email.len() > 320
        || email.chars().any(char::is_control)
        || email.parse::<lettre::Address>().is_err()
    {
        return Ok(error(
            400,
            "Enter the provider mailbox address and protocol.",
        ));
    }
    if session.primary.email == email && session.primary.protocol == protocol {
        return Ok(error(409, "This is your primary mailbox."));
    }
    let Ok(link) = Link::new(&session.primary.owner, field(d, "provider")) else {
        return Ok(error(400, "Choose an OAuth provider."));
    };
    let Ok(c) = link.provider.credentials() else {
        return Ok(error(400, "The provider is not configured."));
    };
    if redirect_origin(&c.redirect)? != origin {
        return Ok(error(
            400,
            "Open Glass Mail at its configured OAuth address.",
        ));
    }
    let state = random()?;
    let pending = Pending {
        at: Instant::now(),
        identity: session.active.identity.clone(),
        link,
        email,
        protocol: protocol.into(),
        redirect: c.redirect,
        client_id: c.client_id,
        verifier: random()?,
    };
    let url = pending.authorization(&state)?;
    let mut requests = PENDING.lock().unwrap();
    requests.retain(|_, v| v.at.elapsed() < TTL && v.identity != pending.identity);
    if requests.len() >= 1024 {
        return Ok(error(429, "Too many pending connections. Try again later."));
    }
    requests.insert(state, pending);
    Ok(Json(json!({"url":url.as_str()})).into_response())
}

// SameSite=Strict intentionally withholds the session on the provider redirect.
// A minimal same-origin document removes the code from the address bar before
// making the authenticated POST. No tokens are exposed to the browser.
pub fn callback() -> Response {
    axum::response::Html(r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>Glass Mail</title><body>Connecting mailbox…<script src="/api/oauth-finish.js"></script></body></html>"#).into_response()
}
pub fn script() -> Response {
    ([(header::CONTENT_TYPE,"application/javascript; charset=utf-8")],r#"(async()=>{
        const args=new URLSearchParams(location.search);
        history.replaceState(null,"","/api/oauth-callback");
        let result="error";
        try {
            const res=await fetch("/api/oauth-finish",{method:"POST",headers:{"Content-Type":"application/json","X-Glass-Mail":"1"},
                body:JSON.stringify({code:args.get("code"),state:args.get("state")})});
            if(res.ok){
                result="success";
                localStorage.setItem("glass-session",crypto.randomUUID());
            }
        } finally { location.replace("/?oauth="+result); }
    })();"#).into_response()
}

fn consume(state: &str, owner: &str, identity: &str) -> Result<Pending> {
    let mut store = PENDING.lock().unwrap();
    let value = store.get(state).context("expired")?;
    ensure!(value.at.elapsed() < TTL && value.link.owner == owner && value.identity == identity);
    store.remove(state).context("expired")
}
pub fn finish(cookie: &str, mut session: links::Session, d: &Value) -> Result<Response> {
    let primary = &session.primary;
    let previous = session.active.identity.clone();
    let Ok(p) = consume(field(d, "state"), &primary.owner, &previous) else {
        return Ok(error(403, "Retry mailbox authorization."));
    };
    let code = field(d, "code");
    if code.is_empty() || code.len() > 16384 {
        return Ok(error(400, "Authorization was cancelled."));
    }
    let provider = p.link.provider;
    let c = provider.credentials()?;
    ensure!(p.client_id == c.client_id && p.redirect == c.redirect);
    let tokens = exchange(
        provider,
        &c,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &p.redirect),
            ("code_verifier", &p.verifier),
        ],
        None,
    )?;
    // Verify the token actually grants the requested mailbox, including any
    // delegated access. The provider account picker can ignore login_hint.
    if p.protocol == "imap" {
        let mut imap = protocol::oauth_imap(provider, &p.email, &tokens.access)?;
        let _ = imap.logout();
    } else {
        protocol::oauth_pop(provider, &p.email, &tokens.access)?.pop_cmd("QUIT")?;
    }
    let remote = Remote {
        server: provider.incoming(&p.protocol).into(),
        username: p.email.clone(),
        smtp: provider.smtp().into(),
        oauth: Some(p.link),
    };
    let mut user = User {
        email: p.email,
        protocol: p.protocol,
        password: random()?,
        owner: String::new(),
        remote: Some(remote),
        identity: Uuid::new_v4().to_string(),
        expires: primary.expires,
    };
    user.scope(&primary.owner);
    // A sign-out or mailbox change while the provider was responding cancels the link.
    ensure!(auth::Sessions::resolve(cookie)?.is_some_and(|s| s.active.identity == previous));
    let store = storage::account(&primary.owner)?;
    let tx = store.unchecked_transaction()?;
    links::save(&tx, primary, &user)?;
    tx.execute(
        "INSERT OR REPLACE INTO oauth_tokens VALUES (?,?,?,?,?)",
        params![
            primary.owner,
            user.email,
            user.protocol,
            provider.id(),
            seal(&user, &tokens)?
        ],
    )?;
    tx.commit()?;
    auth::Sessions::unlink(cookie, &primary.email, &user.email, &user.protocol)?;
    session.active = Arc::new(user);
    session.active_hash.clear();
    ensure!(auth::Sessions::switch(&db()?, cookie, &previous, &session)?);
    Ok(Json(json!({})).into_response())
}

pub fn clear(db: &Connection, owner: &str, email: &str, protocol: &str) -> Result<()> {
    db.execute(
        "DELETE FROM oauth_tokens WHERE owner=? AND email=? AND protocol=?",
        params![owner, email, protocol],
    )?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Tokens {
    access: String,
    refresh: String,
    expires: i64,
    client_id: String,
}
fn parse_tokens(
    response: &Value,
    client_id: &str,
    old_refresh: Option<&str>,
    now: i64,
) -> Result<Tokens> {
    let access = field(response, "access_token");
    let refresh = response["refresh_token"]
        .as_str()
        .or(old_refresh)
        .context("offline access required")?;
    let ttl = response["expires_in"].as_i64().context("missing expiry")?;
    ensure!(
        field(response, "token_type").eq_ignore_ascii_case("bearer")
            && (61..=604800).contains(&ttl)
    );
    ensure!(
        [access, refresh]
            .iter()
            .all(|s| !s.is_empty() && s.len() <= 32768 && s.bytes().all(|c| c.is_ascii_graphic()))
    );
    Ok(Tokens {
        access: access.into(),
        refresh: refresh.into(),
        expires: now + ttl,
        client_id: client_id.into(),
    })
}
fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}
fn exchange(
    provider: Provider,
    client: &Credentials,
    parameters: &[(&str, &str)],
    old: Option<&str>,
) -> Result<Tokens> {
    let mut form = parameters.to_vec();
    form.extend([
        ("client_id", client.client_id.as_str()),
        ("client_secret", client.secret.as_str()),
    ]);
    let response = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(25))
        .redirect(reqwest::redirect::Policy::none())
        .build()?
        .post(provider.token_url())
        .form(&form)
        .send()?
        .error_for_status()?
        .json()?;
    parse_tokens(&response, &client.client_id, old, now())
}

// The random link secret is kept in the existing password-wrapped credential
// store. Binding each sealed grant to that secret invalidates stale sessions
// on reconnect, even if the same username and server are chosen.
fn context(user: &User) -> Vec<u8> {
    json!(["oauth/v1", user.owner, user.password])
        .to_string()
        .into_bytes()
}
fn seal(u: &User, t: &Tokens) -> Result<Vec<u8>> {
    config::seal(&context(u), &serde_json::to_vec(t)?)
}
fn read(db: &Connection, user: &User, link: &Link) -> Result<(Tokens, Vec<u8>)> {
    let sealed: Vec<u8> = db.query_row(
        "SELECT sealed FROM oauth_tokens WHERE owner=? AND email=? AND protocol=? AND provider=?",
        params![link.owner, user.email, user.protocol, link.provider.id()],
        |r| r.get(0),
    )?;
    Ok((
        serde_json::from_slice(&config::open(&context(user), &sealed)?)?,
        sealed,
    ))
}
// Serialize simultaneous refreshes of a single grant without holding a
// database write transaction across a network call.
static REFRESH: [Mutex<()>; 64] = [const { Mutex::new(()) }; 64];
pub fn access(user: &User, link: &Link) -> Result<String> {
    let client = link.provider.credentials()?;
    let db = storage::account(&link.owner)?;
    let bucket = usize::from(Sha256::digest(user.owner.as_bytes())[0]) % REFRESH.len();
    let _guard = REFRESH[bucket].lock().unwrap();
    let (tokens, old) = read(&db, user, link)?;
    ensure!(tokens.client_id == client.client_id, "reconnect required");
    if tokens.expires > now() + 90 {
        return Ok(tokens.access);
    }
    let new = exchange(
        link.provider,
        &client,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &tokens.refresh),
        ],
        Some(&tokens.refresh),
    )?;
    ensure!(db.execute("UPDATE oauth_tokens SET sealed=? WHERE owner=? AND email=? AND protocol=? AND sealed=?",params![seal(user,&new)?,link.owner,user.email,user.protocol,old])?==1);
    Ok(new.access)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(provider: Provider, protocol: &str) -> Result<Pending> {
        Ok(Pending {
            at: Instant::now(),
            identity: "identity".into(),
            link: Link {
                provider,
                owner: "owner".into(),
            },
            email: "mail+label@example.org".into(),
            protocol: protocol.into(),
            redirect: "https://mail.example.org/api/oauth-callback".into(),
            client_id: "client".into(),
            verifier: random()?,
        })
    }

    #[test]
    fn redirect_stays_on_configured_origin() -> Result<()> {
        assert_eq!(
            redirect_origin("http://localhost:8890/api/oauth-callback")?,
            "http://localhost:8890"
        );
        for uri in [
            "https://evil@host.test/api/oauth-callback",
            "http://mail.test/api/oauth-callback",
            "https://host.test/api/oauth-callback#redirect",
            "https://host.test/api/oauth-callback?bad=1",
            "https://host.test/other",
        ] {
            assert!(redirect_origin(uri).is_err());
        }
        Ok(())
    }

    #[test]
    fn pkce_offline_scopes_and_single_use_binding() -> Result<()> {
        for (provider, protocol) in [
            (Provider::Google, "imap"),
            (Provider::Microsoft, "imap"),
            (Provider::Microsoft, "pop"),
        ] {
            let p = pending(provider, protocol)?;
            let state = random()?;
            let url = p.authorization(&state)?;
            let fields = url.query_pairs().into_owned().collect::<Map>();
            assert_eq!(fields["state"], state);
            assert_eq!(fields["redirect_uri"], p.redirect);
            assert_eq!(fields["login_hint"], p.email);
            assert_eq!(fields["code_challenge_method"], "S256");
            assert_eq!(
                fields["code_challenge"],
                URL_SAFE_NO_PAD.encode(Sha256::digest(p.verifier.as_bytes()))
            );
            assert!(!url.as_str().contains(&p.verifier));
            if provider == Provider::Google {
                assert_eq!(fields["scope"], "https://mail.google.com/");
                assert_eq!(fields["access_type"], "offline");
            } else {
                assert!(fields["scope"].contains("offline_access"));
                assert!(fields["scope"].contains("SMTP.Send"));
                assert_eq!(fields["scope"].contains("POP.Access"), protocol == "pop");
                assert_eq!(fields["scope"].contains("IMAP.Access"), protocol == "imap");
            }
            PENDING.lock().unwrap().insert(state.clone(), p);
            assert!(consume(&state, "someone", "identity").is_err());
            assert!(consume(&state, "owner", "other session").is_err());
            consume(&state, "owner", "identity")?;
            assert!(consume(&state, "owner", "identity").is_err());
        }
        let mut expired = pending(Provider::Google, "imap")?;
        expired.at -= TTL;
        PENDING.lock().unwrap().insert("expired".into(), expired);
        assert!(consume("expired", "owner", "identity").is_err());
        Ok(())
    }
    #[test]
    fn refresh_rotation_and_ciphertext_scope() -> Result<()> {
        let mut response =
            json!({"access_token":"access-credential","token_type":"Bearer","expires_in":3600});
        assert!(parse_tokens(&response, "client", None, 10).is_err());
        let reused = parse_tokens(&response, "client", Some("old"), 10)?;
        assert_eq!(reused.refresh, "old");
        assert_eq!(reused.expires, 3610);
        response["refresh_token"] = json!("refresh-credential");
        let rotated = parse_tokens(&response, "client", Some("old"), 10)?;
        assert_eq!(rotated.refresh, "refresh-credential");
        response["access_token"] = json!("bad\nvalue");
        assert!(parse_tokens(&response, "client", Some("old"), 10).is_err());

        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        let p = pending(Provider::Google, "imap")?;
        let mut user = User {
            email: p.email,
            protocol: p.protocol,
            password: random()?,
            owner: "mailbox".into(),
            remote: None,
            identity: p.identity,
            expires: Instant::now(),
        };
        let bytes = seal(&user, &rotated)?;
        assert!(!String::from_utf8_lossy(&bytes).contains("credential"));
        db.execute(
            "INSERT INTO oauth_tokens VALUES(?,?,?,?,?)",
            params![
                p.link.owner,
                user.email,
                user.protocol,
                p.link.provider.id(),
                bytes
            ],
        )?;
        assert_eq!(read(&db, &user, &p.link)?.0.refresh, rotated.refresh);
        let old = std::mem::replace(&mut user.password, random()?);
        assert!(read(&db, &user, &p.link).is_err());
        user.password = old;
        clear(&db, &p.link.owner, &user.email, &user.protocol)?;
        assert!(read(&db, &user, &p.link).is_err());
        Ok(())
    }
}
