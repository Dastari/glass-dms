//! Native settings are write-only overrides. A missing row inherits the environment,
//! an encrypted empty string explicitly disables a value, and null resets the override.
use super::*;
use openssl::symm::{Cipher, decrypt_aead, encrypt_aead};

const NAMES: &[&str] = &[
    "CLOUDFLARE_API_TOKEN",
    "TYPESAFE_API_KEY",
    "OPENAI_API_KEY",
    "SMTP2GO_API_KEY",
    "SMTP2GO_USERNAME",
    "SMTP2GO_PASSWORD",
    "GLASS_OUTBOUND",
    "IMPORT_HOSTS",
    "GOOGLE_CLIENT_ID",
    "GOOGLE_CLIENT_SECRET",
    "MICROSOFT_CLIENT_ID",
    "MICROSOFT_CLIENT_SECRET",
    "OAUTH_REDIRECT_URI",
];

#[cfg(not(test))]
pub(crate) fn key() -> Result<[u8; 32]> {
    let bytes = std::fs::read(env::var("GLASS_SYNC_KEY_FILE").context("settings key")?)
        .context("settings key")?;
    bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("settings key"))
}
#[cfg(test)]
pub(crate) fn key() -> Result<[u8; 32]> {
    Ok([42; 32])
}

fn context(aad: &[u8]) -> Vec<u8> {
    [b"glass-mail/sealed/v1\0".as_slice(), aad].concat()
}
pub fn seal(aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; 12];
    openssl::rand::rand_bytes(&mut nonce)?;
    let mut tag = [0u8; 16];
    let encrypted = encrypt_aead(
        Cipher::aes_256_gcm(),
        &key()?,
        Some(&nonce),
        &context(aad),
        plaintext,
        &mut tag,
    )?;
    Ok([&[1u8][..], &nonce, &tag, &encrypted].concat())
}
pub fn open(aad: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>> {
    ensure!(ciphertext.len() >= 29 && ciphertext[0] == 1, "settings key");
    decrypt_aead(
        Cipher::aes_256_gcm(),
        &key()?,
        Some(&ciphertext[1..13]),
        &context(aad),
        &ciphertext[29..],
        &ciphertext[13..29],
    )
    .context("settings key")
}
pub fn sandbox() -> bool {
    env::var("GLASS_SANDBOX").as_deref() == Ok("1")
}
fn check_name(name: &str) -> Result<()> {
    ensure!(NAMES.contains(&name), "invalid setting");
    Ok(())
}
fn has_table(db: &Connection) -> Result<bool> {
    Ok(db
        .prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='server_settings'")?
        .exists([])?)
}
fn read(db: &Connection, name: &str) -> Result<Option<String>> {
    if !has_table(db)? {
        return Ok(None);
    }
    let value: Option<Vec<u8>> = db
        .query_row(
            "SELECT sealed FROM server_settings WHERE name=?",
            [name],
            |r| r.get(0),
        )
        .optional()?;
    value
        .map(|v| {
            Ok(String::from_utf8(open(
                format!("setting/{name}").as_bytes(),
                &v,
            )?)?)
        })
        .transpose()
}
pub fn get(name: &str) -> Result<String> {
    check_name(name)?;
    if name == "GLASS_OUTBOUND" && sandbox() {
        return Ok("0".into());
    }
    if engine::enabled()
        && let Some(value) = read(&engine::store()?, name)?
    {
        return Ok(value);
    }
    Ok(env::var(name).unwrap_or_default())
}

pub fn overrides(db: &Connection) -> Result<Vec<String>> {
    if !has_table(db)? {
        return Ok(vec![]);
    }
    Ok(db
        .prepare("SELECT name FROM server_settings ORDER BY name")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

fn approved_hosts(raw: &str) -> Result<String> {
    let mut hosts = vec![];
    for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let item = item.to_ascii_lowercase();
        let hostname = if let Some((h, p)) = item.split_once(':') {
            ensure!(
                p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok_and(|p| p > 0),
                "invalid import hosts"
            );
            h
        } else {
            &item
        };
        ensure!(
            admin::valid_domain(hostname)
                && !hostname.eq_ignore_ascii_case(&host())
                && hostname.parse::<IpAddr>().is_err(),
            "invalid import hosts"
        );
        if !hosts.contains(&item) {
            hosts.push(item)
        }
    }
    Ok(hosts.join(","))
}

pub fn save(db: &Connection, values: &Value) -> Result<()> {
    let patch = values.as_object().context("invalid setting")?;
    ensure!(!patch.is_empty(), "invalid setting");
    let tx = db.unchecked_transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS server_settings(name TEXT PRIMARY KEY,sealed BLOB NOT NULL)",
    )?;
    for (name, value) in patch {
        check_name(name)?;
        if value.is_null() {
            tx.execute("DELETE FROM server_settings WHERE name=?", [name])?;
            continue;
        }
        let raw = value.as_str().context("invalid setting")?;
        ensure!(
            raw.len() <= 4096 && !raw.chars().any(char::is_control),
            "invalid setting"
        );
        let normalized = match name.as_str() {
            "OAUTH_REDIRECT_URI" => {
                ensure!(
                    raw.is_empty() || oauth::redirect_origin(raw).is_ok(),
                    "invalid setting"
                );
                raw.into()
            }
            "IMPORT_HOSTS" => approved_hosts(raw)?,
            "GLASS_OUTBOUND" => {
                ensure!(matches!(raw, "1" | "0"), "invalid setting");
                ensure!(!sandbox() || raw == "0", "sandbox");
                raw.into()
            }
            "TYPESAFE_API_KEY" | "OPENAI_API_KEY" | "SMTP2GO_API_KEY" => {
                ensure!(raw.bytes().all(|c| c.is_ascii_graphic()), "invalid setting");
                raw.into()
            }
            _ => {
                ensure!(raw.is_empty() || !raw.trim().is_empty(), "invalid setting");
                raw.into()
            }
        };
        let sealed = seal(format!("setting/{name}").as_bytes(), normalized.as_bytes())?;
        tx.execute(
            "INSERT OR REPLACE INTO server_settings(name,sealed) VALUES(?,?)",
            params![name, sealed],
        )?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secrets_are_bound_to_their_field_and_authenticated() -> Result<()> {
        let mut blob = seal(b"setting/one", b"secret value")?;
        assert_ne!(blob, seal(b"setting/one", b"secret value")?);
        assert_eq!(open(b"setting/one", &blob)?, b"secret value");
        assert!(open(b"setting/two", &blob).is_err());
        blob[29] ^= 1;
        assert!(open(b"setting/one", &blob).is_err());
        assert!(open(b"setting/one", &blob[..10]).is_err());
        Ok(())
    }
    #[test]
    fn overrides_are_atomic_and_distinguish_clear_from_inherit() -> Result<()> {
        let db = Connection::open_in_memory()?;
        let k = "SMTP2GO_PASSWORD";
        save(
            &db,
            &json!({(k):"hidden123","IMPORT_HOSTS":" Imap.Example.Org:993,imap.example.org:993 "}),
        )?;
        assert_eq!(
            read(&db, "IMPORT_HOSTS")?.as_deref(),
            Some("imap.example.org:993")
        );
        assert!(save(&db, &json!({(k):"other","UNSUPPORTED":"x"})).is_err());
        assert_eq!(read(&db, k)?.as_deref(), Some("hidden123"));
        assert!(approved_hosts("server.example:0").is_err());
        assert!(approved_hosts("localhost,https://example.org").is_err());
        save(&db, &json!({(k):""}))?;
        assert_eq!(read(&db, k)?.as_deref(), Some(""));
        save(&db, &json!({(k):null}))?;
        assert_eq!(read(&db, k)?, None);
        Ok(())
    }
}
