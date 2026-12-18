pub mod app_passwords;
pub mod discovery;
pub mod ownership;
pub mod pull;
mod sts;
mod tls;
mod upgrade;
mod verify;
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use native_tls::{Identity, TlsAcceptor};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    thread,
};
mod access;
mod fetch;
pub mod outbound;
mod pop;
mod search;
mod smtp;
pub(crate) use smtp::{check_recipient, has_utf8_headers};
pub const LIMIT: usize = 25 * 1024 * 1024;
pub fn enabled() -> bool {
    env::var("GLASS_NATIVE").as_deref() == Ok("1")
}
pub fn store() -> Result<Connection> {
    open_db(&file())
}
pub fn file() -> String {
    format!(
        "{}/mail.sqlite",
        env::var("DATA_DIR").unwrap_or("data".into())
    )
}
// Upgrade existing DER signing keys and route in one transaction before
// opening any listeners. Existing ciphertext must authenticate on startup.
fn protect_settings(db: &Connection) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    brand::migrate(&tx)?;
    let rows = tx
        .prepare("SELECT name,dkim FROM domains")?
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (domain, key) in rows {
        let aad = format!("dkim/{domain}");
        if key.first() == Some(&0x30) {
            openssl::rsa::Rsa::private_key_from_der(&key)?;
            let sealed = config::seal(aad.as_bytes(), &key)?;
            ensure!(config::open(aad.as_bytes(), &sealed)? == key);
            tx.execute(
                "UPDATE domains SET dkim=? WHERE name=?",
                params![sealed, domain],
            )?;
        } else {
            let der = config::open(aad.as_bytes(), &key)?;
            openssl::rsa::Rsa::private_key_from_der(&der)?;
        }
    }
    if let Some(route) = tx
        .query_row(
            "SELECT value FROM settings WHERE key='delivery' AND typeof(value)='text'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        ensure!(matches!(route.as_str(), "direct" | "smtp2go"));
        tx.execute(
            "UPDATE settings SET value=? WHERE key='delivery'",
            [config::seal(b"route/delivery", route.as_bytes())?],
        )?;
    }
    outbound::mode(&tx, "")?;
    tx.commit()?;
    Ok(())
}

pub fn domain(db: &Connection, name: &str) -> Result<()> {
    let key = openssl::rsa::Rsa::generate(2048)?.private_key_to_der()?;
    let key = config::seal(format!("dkim/{name}").as_bytes(), &key)?;
    db.execute(
        "INSERT INTO domains(name,dkim) VALUES(?,?)",
        params![name, key],
    )?;
    Ok(())
}
pub fn hash(password: &str) -> Result<String> {
    ensure!(
        password.len() >= 12 && password.len() <= 1024,
        "invalid password"
    );
    Ok(auth::service().hash_password(password)?)
}
pub fn account(
    db: &Connection,
    email: &str,
    password: &str,
    description: &str,
    quota: i64,
) -> Result<()> {
    ownership::add_account(db, None, email, password, description, quota)
}
static ATTEMPTS: Mutex<Option<HashMap<IpAddr, Vec<Instant>>>> = Mutex::new(None);
// Each listener gives one OS thread to a connection. Recheck the login on
// each command so password changes and disabled domains revoke live clients.
enum Credential {
    Password(String),
    Device(String),
}
thread_local! {
 static LOGIN:std::cell::OnceCell<(String,Credential)>=const {std::cell::OnceCell::new()};
}
fn check_login(db: &Connection) -> Result<()> {
    LOGIN.with(|login| -> Result<()> {
        if let Some((email, credential)) = login.get() {
            let valid = match credential {
                Credential::Password(value) => db
                    .prepare_cached(
                        "SELECT 1 FROM accessible_accounts WHERE email=? AND hash=? AND enabled=1",
                    )?
                    .exists(params![email, value])?,
                Credential::Device(id) => db
                    .prepare_cached(
                        "SELECT 1 FROM app_passwords JOIN enabled_mailboxes USING(email,owner)
                     WHERE email=? AND id=?",
                    )?
                    .exists(params![email, id])?,
            };
            ensure!(valid, "revoked");
        }
        Ok(())
    })
}
pub fn verify_account(email: &str, pass: &str) -> Result<String> {
    let user = auth::lookup(email)?.filter(|u| !u.disabled);
    verify_hash(pass, user.map(|u| u.password_hash.clone()))
}

pub fn verify_login(email: &str, pass: &str) -> Result<(String, bool)> {
    let login = store()?
        .query_row(
            "SELECT hash, independent FROM login_identities WHERE email=? AND enabled=1",
            [email],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)),
        )
        .optional()?;
    let independent = login.as_ref().is_some_and(|(_, independent)| *independent);
    Ok((verify_hash(pass, login.map(|(hash, _)| hash))?, independent))
}

fn verify_hash(pass: &str, hash_value: Option<String>) -> Result<String> {
    ensure!(pass.len() <= 1024, "authentication");
    // Bound concurrent password hashing across all listeners and web sign-ins.
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let _permit = SLOTS.try_acquire().context("authentication")?;
    if DUMMY.get().is_none() {
        let _ = DUMMY.set(hash(&Uuid::new_v4().to_string())?);
    }
    let password_hash = hash_value.as_ref().unwrap_or_else(|| DUMMY.get().unwrap());
    auth::service()
        .verify_password(pass, password_hash)
        .context("authentication")?;
    hash_value.context("authentication")
}
pub fn canonical(email: &str) -> String {
    if let Some((local, domain)) = email.rsplit_once('@')
        && let Ok(domain) = idna::domain_to_ascii_strict(domain)
    {
        return format!("{}@{domain}", local.to_ascii_lowercase());
    }
    email.to_ascii_lowercase()
}
fn authenticate(email: &str, pass: &str, ip: IpAddr, protocol: &str) -> Result<String> {
    let email = canonical(email);
    ensure!(pass.len() <= 1024);
    let now = Instant::now();
    {
        let mut guard = ATTEMPTS.lock().unwrap();
        let map = guard.get_or_insert_with(HashMap::new);
        map.retain(|_, a| {
            a.retain(|t| t.elapsed().as_secs() < 120);
            !a.is_empty()
        });
        let a = map.entry(ip).or_default();
        ensure!(a.len() < 20);
        a.push(now);
    }
    let hash = if pass.starts_with("gdms_") && pass.len() == 37 {
        app_passwords::verify(&store()?, &email, pass, protocol)?
    } else {
        None
    }
    .map_or_else(
        || verify_account(&email, pass).map(Credential::Password),
        |id| Ok(Credential::Device(id)),
    )
    .inspect_err(|_| record("", "Sign-in failed", protocol))?;
    if !ip.is_loopback() || !matches!(protocol, "IMAP" | "POP3") {
        record(&email, "Sign-in", protocol);
    }
    if let Some(a) = ATTEMPTS
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|m| m.get_mut(&ip))
    {
        a.retain(|t| *t != now)
    }
    LOGIN.with(|login| {
        let _ = login.set((email.clone(), hash));
    });
    Ok(email)
}
fn plain(auth: &[u8], ip: IpAddr, protocol: &str) -> Result<String> {
    let mut parts = std::str::from_utf8(auth)?.split('\0');
    let authz = parts.next().context("auth")?;
    let name = parts.next().context("auth")?;
    let pass = parts.next().context("auth")?;
    ensure!((authz.is_empty() || authz == name) && parts.next().is_none());
    authenticate(name, pass, ip, protocol)
}
pub(crate) fn boxid(db: &Connection, email: &str, name: &str) -> Result<i64> {
    Ok(db.query_row(
        "SELECT id FROM boxes WHERE email=? AND name=?",
        params![email, name],
        |r| r.get(0),
    )?)
}
// The caller holds a write transaction, including for multi-recipient delivery.
pub(crate) fn insert(
    db: &Connection,
    id: i64,
    raw: &[u8],
    flags: &str,
    date: Option<i64>,
) -> Result<i64> {
    let (email, quota): (String, i64) = db.query_row(
        "SELECT email,quota FROM boxes JOIN accounts USING(email) WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if quota > 0 {
        let used:i64=db.query_row("SELECT coalesce(sum(length(raw)),0) FROM letters JOIN boxes b ON b.id=box WHERE email=?",[email],|r|r.get(0))?;
        ensure!(used + raw.len() as i64 <= quota, "quota");
    }
    let uid: i64 = db.query_row(
        "UPDATE boxes SET next=next+1 WHERE id=? AND next<4294967295 RETURNING next-1",
        [id],
        |r| r.get(0),
    )?;
    db.execute(
        "INSERT INTO letters(box,uid,flags,raw,received) VALUES(?,?,?,?,coalesce(?,unixepoch()))",
        params![id, uid, flags, raw, date],
    )?;
    Ok(uid)
}
trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}
type Wire = BufReader<Box<dyn Stream>>;
fn line(io: &mut Wire, max: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    io.take(max as u64).read_until(b'\n', &mut bytes)?;
    ensure!(bytes.ends_with(b"\r\n"), "invalid line");
    Ok(bytes)
}
fn say(io: &mut Wire, s: impl std::fmt::Display) -> Result<()> {
    write!(io.get_mut(), "{s}\r\n")?;
    Ok(())
}
fn serve(tcp: TcpStream, port: u16, tls: TlsAcceptor) -> Result<()> {
    let ip = tcp.peer_addr()?.ip();
    tcp.set_read_timeout(Some(Duration::from_secs(match port {
        10110 | 10995 => 600,
        10143 | 10993 => 1800,
        _ => 300,
    })))?;
    tcp.set_write_timeout(Some(Duration::from_secs(60)))?;
    tcp.set_nodelay(true)?;
    if matches!(port, 10143 | 10110) {
        return upgrade::run(tcp, tls, ip, port == 10143);
    }
    if matches!(port, 10025 | 10587) {
        return smtp::run(BufReader::new(Box::new(tcp)), ip, port, Some(tls));
    }
    let control = tcp.try_clone()?;
    let mut io: Wire = BufReader::new(Box::new(tls.accept(tcp)?));
    match port {
        10443 => discovery::serve(&mut io),
        10993 => access::run(&mut io, ip, &control, true),
        10995 => pop::run(&mut io, ip, true),
        _ => smtp::run(io, ip, port, None),
    }
}
pub fn start() -> Result<()> {
    eprintln!(
        "Glass Mail native storage · SQLCipher 4 · SQLite {}",
        rusqlite::version()
    );
    let db = store()?;
    db.execute_batch(include_str!("schema.sql"))?;
    db.execute_batch(include_str!("recent.sql"))?;
    protect_settings(&db)?;
    storage::move_preferences(&db)?;
    search::initialize(&db)?;
    pop::initialize(&db)?;
    if !db.prepare("SELECT 1 FROM accounts")?.exists([])? {
        let email = env::var("GLASS_BOOTSTRAP_EMAIL")?.to_ascii_lowercase();
        let name = email.rsplit_once('@').context("domain")?.1;
        if !db
            .prepare("SELECT 1 FROM domains WHERE name=?")?
            .exists([name])?
        {
            domain(&db, name)?;
        }
        account(
            &db,
            &email,
            std::fs::read_to_string(env::var("GLASS_PASSWORD_FILE")?)?.trim_end(),
            "Administrator",
            0,
        )?;
    }
    let tls = tls::start()?;
    routing::start();
    let slots = Arc::new(tokio::sync::Semaphore::new(96));
    for port in [10993, 10995, 10465, 10587, 10025, 10443, 10143, 10110] {
        let listener = TcpListener::bind(("0.0.0.0", port))?;
        let tls = tls.clone();
        let slots = slots.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let Ok(permit) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let tls = tls.lock().unwrap_or_else(|e| e.into_inner()).clone();
                thread::spawn(move || {
                    let _permit = permit;
                    let _ = serve(stream, port, tls);
                });
            }
        });
    }
    search::start();
    pull::start();
    outbound::start();
    Ok(())
}

#[test]
fn quota_is_atomic_and_uids_are_never_reused() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("schema.sql"))?;
    db.execute_batch(
        "INSERT INTO domains VALUES('test',1,x'01');
 INSERT INTO accounts VALUES('t@test','test','hash','',5);
 INSERT INTO boxes(email,name) VALUES('t@test','INBOX');",
    )?;
    let tx = db.unchecked_transaction()?;
    assert_eq!(insert(&tx, 1, b"1234", "", None)?, 1);
    assert!(insert(&tx, 1, b"56", "", None).is_err());
    tx.commit()?;
    db.execute("DELETE FROM letters", [])?;
    let tx = db.unchecked_transaction()?;
    assert_eq!(insert(&tx, 1, b"12345", "", None)?, 2);
    tx.commit()?;
    Ok(())
}

#[test]
fn upgrade_preserves_signing_identity_and_route() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("schema.sql"))?;
    let legacy = openssl::rsa::Rsa::generate(2048)?.private_key_to_der()?;
    db.execute("INSERT INTO domains(name,dkim) VALUES('test',?)", [&legacy])?;
    db.execute("INSERT INTO settings VALUES('delivery','smtp2go')", [])?;
    for _ in 0..2 {
        protect_settings(&db)?;
    }
    let blob: Vec<u8> = db.query_row("SELECT dkim FROM domains", [], |r| r.get(0))?;
    assert_ne!(blob, legacy);
    assert_eq!(config::open(b"dkim/test", &blob)?, legacy);
    outbound::set_mode(&db, "glass.test", "direct", false)?;
    assert_eq!(outbound::mode(&db, "GLASS.TEST")?, "direct");
    assert_eq!(outbound::mode(&db, "relay.example.org")?, "smtp2go");
    db.execute("DELETE FROM settings WHERE key='delivery'", [])?;
    outbound::set_mode(&db, "relay.example.org", "smtp2go", true)?;
    assert_eq!(outbound::mode(&db, "relay.example.org")?, "smtp2go");
    assert_eq!(outbound::mode(&db, "other.test")?, "direct");
    assert_eq!(
        outbound::fallback(&db, "relay.example.org", "smtp2go")?,
        Some("direct")
    );
    assert_eq!(outbound::fallback(&db, "other.test", "direct")?, None);
    outbound::set_mode(&db, "relay.example.org", "direct", true)?;
    assert!(outbound::uses_relay(&db, "relay.example.org")?);
    outbound::set_mode(&db, "relay.example.org", "direct", false)?;
    assert!(!outbound::uses_relay(&db, "relay.example.org")?);
    db.execute("UPDATE domains SET name='other'", [])?;
    assert!(protect_settings(&db).is_err());
    Ok(())
}

pub(crate) fn log(db: &Connection, email: &str, event: &str, detail: &str, bytes: usize) {
    if db
        .execute(
            "INSERT INTO activity(mailbox,event,detail,bytes) VALUES(?,?,?,?)",
            params![email, event, detail, bytes as i64],
        )
        .is_err()
    {
        eprintln!("Could not record mail activity");
    }
}
pub(crate) fn record(email: &str, event: &str, detail: &str) {
    if enabled()
        && let Ok(db) = store()
    {
        log(&db, email, event, detail, 0)
    }
}
