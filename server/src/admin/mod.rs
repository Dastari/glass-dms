mod native;
mod routes;
use super::*;
use reqwest::blocking::Client;
pub(crate) use routes::mail_routes;
mod delivery;
mod dns;
mod domains;
mod import;

static CHANGE: Mutex<()> = Mutex::new(());
pub fn postmaster(db: &Connection) -> Result<Option<String>> {
    native::initialize(db)?;
    Ok(db.query_row("SELECT email FROM admin_roles JOIN enabled_mailboxes USING(email) ORDER BY admin_roles.rowid LIMIT 1",[],|r|r.get(0)).optional()?)
}
pub fn allowed(u: &User) -> bool {
    if engine::enabled() {
        if u.remote.is_some() {
            return false;
        }
        return engine::store().and_then(|db|{
            native::initialize(&db)?;
            Ok(db.prepare("SELECT 1 FROM admin_roles JOIN enabled_mailboxes USING(email) WHERE email=? AND owner=email")?.exists([u.email.to_ascii_lowercase()])?)
        }).unwrap_or(false);
    }
    false
}
fn http() -> reqwest::blocking::ClientBuilder {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(40))
}
fn configured(k: &str) -> bool {
    crate::config::get(k).is_ok_and(|v| !v.trim().is_empty())
}
pub(crate) fn valid_domain(s: &str) -> bool {
    s.len() <= 253
        && s.contains('.')
        && s.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}
fn valid_local(local: &str, native: bool) -> bool {
    !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || "_+.-".contains(c)
                || (native && !c.is_ascii() && !c.is_control() && !c.is_whitespace())
        })
}
fn address<'a>(email: &'a str, domains: &'a [Value]) -> Result<(&'a str, &'a Value)> {
    let (local, name) = email.split_once('@').context("invalid address")?;
    ensure!(
        email.len() <= 254
            && email.parse::<lettre::Address>().is_ok()
            && valid_local(local, engine::enabled()),
        "invalid address"
    );
    let d = domains
        .iter()
        .find(|d| d["name"] == name && d["enable"] == true)
        .context("inactive domain")?;
    Ok((local, d))
}
fn quota(d: &Value) -> Result<Value> {
    match d.get("quota") {
        Some(Value::Null) => Ok(Value::Null),
        Some(n) if n.as_u64().is_some_and(|v| v > 0 && v <= 9007199254740991) => Ok(n.clone()),
        _ => bail!("invalid quota"),
    }
}
fn password(d: &Value) -> Result<&str> {
    let pwd = field(d, "password");
    ensure!(
        pwd.chars().count() >= 12 && !pwd.chars().any(char::is_control),
        "invalid password"
    );
    Ok(pwd)
}
fn apply(app: &App, u: &User, d: &Value, files: Vec<Upload>) -> Result<Value> {
    let op = field(d, "action");
    let _guard = if matches!(
        op,
        "ai-report" | "summary" | "queue" | "smtp-view" | "import"
    ) {
        None
    } else {
        Some(CHANGE.lock().map_err(|_| anyhow::anyhow!("busy"))?)
    };
    ensure!(engine::enabled());
    native::apply(app, u, d, files)
}
pub fn handle(app: &App, u: &User, d: Value, files: Vec<Upload>) -> Response {
    let action = field(&d, "action");
    match apply(app, u, &d, files) {
        Ok(v) => {
            if !matches!(
                action,
                "ai-report" | "summary" | "queue" | "activity" | "dns-detect" | "smtp-view"
            ) {
                engine::record(&u.email, "Administration", action);
                eprintln!("Admin {} completed {}", u.email, action);
            }
            Json(v).into_response()
        }
        Err(e) => {
            let (code, msg) = match e.to_string().as_str() {
                "protected account" => (403, "Administrator accounts are protected."),
                "last admin" => (409, "Keep at least one administrator on an enabled domain."),
                "invalid redirect" => (
                    400,
                    "Choose another active local mailbox. Redirects cannot be chained.",
                ),
                "alias grant" => (
                    400,
                    "Choose an active mailbox and a domain granted to its owner.",
                ),
                "unknown login" | "unknown domain" | "invalid grants" => {
                    (400, "Choose existing domains for a sign-in account.")
                }
                "admin domain" => (
                    409,
                    "Keep the primary domain enabled for an administrator or revoke their role first.",
                ),
                "invalid login" => (400, "Enter a valid sign-in email address."),
                "invalid admin" => (400, "Choose an existing mailbox on an enabled domain."),
                "settings key" => (
                    503,
                    "Check the server encryption key before accessing these settings.",
                ),
                "godaddy" => (
                    502,
                    "Check your GoDaddy personal access token, domain and DNS permissions. Preview again before retrying. Some records may already have been created.",
                ),
                "cloudflare" => (
                    502,
                    "Check your Cloudflare token, active zone and DNS permissions. Preview again before retrying. Some records may already have been created.",
                ),
                "dns lookup" => (
                    502,
                    "DNS lookup failed. Try again or select a provider manually.",
                ),
                "dns credential" => (
                    400,
                    "Save a token for the selected DNS provider before enabling it.",
                ),
                "dns sandbox" => (403, "DNS publication is disabled in the sandbox."),
                "dns changed" => (
                    409,
                    "DNS records changed or conflict. Run the preview again.",
                ),
                "sender missing" => (400, "Register this sender domain with SMTP2GO first."),
                "invalid setting" => (400, "Check the setting names and values."),
                "invalid import hosts" => (
                    400,
                    "Use external mail hostnames with an optional port from 1 to 65535.",
                ),
                "sandbox" => (403, "External delivery is disabled in the sandbox."),
                "confirm address" => (400, "Type the exact email address to delete this account."),
                "owned mailboxes" => (
                    409,
                    "Remove the hosted mailboxes owned by this account first.",
                ),
                "own domain" => (400, "You cannot disable your own domain."),
                "invalid password" => (
                    400,
                    "Use at least 12 characters without control characters.",
                ),
                "invalid domain" => (400, "Enter a valid domain name."),
                "duplicate domain" => (409, "This domain is already configured."),
                "address in use"
                | "UNIQUE constraint failed: login_users.email"
                | "UNIQUE constraint failed: accounts.email"
                | "UNIQUE constraint failed: aliases.address"
                | "duplicate address" => (409, "This address is already in use."),
                "invalid address" | "inactive domain" => {
                    (400, "Use a valid address on an enabled domain.")
                }
                "invalid AI policy" => (400, "Check the provider, limits and pricing settings."),
                "invalid quota" => (400, "Enter a positive storage limit or clear the field."),
                "relay unverified" => (
                    409,
                    "Verify DKIM and return path in SMTP2GO for this sender domain first.",
                ),
                "relay credentials" => (
                    400,
                    "Set the SMTP2GO API key, username and password in Delivery.",
                ),
                "import busy" => (409, "Another import is running. Wait for it to finish."),
                "invalid import" => (
                    400,
                    "Choose valid EML or mbox files, or a configured IMAP source.",
                ),
                "authentication" => (400, "Check the source and destination mailbox credentials."),
                _ => (
                    502,
                    "The server could not complete this action. Check the configuration and try again.",
                ),
            };
            eprintln!("Administration request failed (HTTP {code})");
            error(code, msg)
        }
    }
}
