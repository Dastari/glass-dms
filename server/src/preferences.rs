use super::*;

fn appearance(db: &Connection, email: &str, body: &Value) -> Result<Response> {
    let aad = format!("user/appearance/{email}");
    let value = match field(body, "action") {
        "get" => {
            let stored: Option<Vec<u8>> = db
                .query_row(
                    "SELECT appearance FROM user_preferences WHERE email=?",
                    [email],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(bytes) = stored {
                serde_json::from_slice(&config::open(aad.as_bytes(), &bytes)?)?
            } else {
                Value::Null
            }
        }
        "save" => {
            let value = &body["appearance"];
            let json = serde_json::to_vec(value)?;
            if !value.is_object() || json.len() > 65536 {
                return Ok(error(400, "Invalid appearance settings."));
            }
            let bytes = config::seal(aad.as_bytes(), &json)?;
            db.execute("INSERT INTO user_preferences VALUES(?,?) ON CONFLICT(email) DO UPDATE SET appearance=excluded.appearance",params![email,bytes])?;
            value.clone()
        }
        _ => return Ok(error(400, "Unknown user setting.")),
    };
    Ok(Json(json!({"appearance":value,"email":email})).into_response())
}

pub fn handle(app: &App, primary: &User, body: &Value) -> Result<Response> {
    if field(body, "action") == "swipes" {
        let value = &body["swipes"];
        if !valid_swipes(value) {
            return Ok(error(400, "Invalid swipe actions."));
        }
        storage::account(&primary.owner)?.execute(
            "INSERT OR REPLACE INTO swipe_preferences VALUES(?,?)",
            params![primary.email, value.to_string()],
        )?;
        return Ok(Json(json!({"swipes":value})).into_response());
    }
    if field(body, "action") == "send-delay" {
        let Some(delay @ (0 | 5 | 10 | 20 | 30)) = body["sendDelay"].as_i64() else {
            return Ok(error(400, "Choose a valid Undo Send delay."));
        };
        storage::account(&primary.owner)?.execute(
            "INSERT OR REPLACE INTO send_preferences VALUES(?,?)",
            params![primary.email, delay],
        )?;
        return Ok(Json(json!({"sendDelay":delay})).into_response());
    }
    if field(body, "action") == "reactions" {
        let Some(enabled) = body["confirmReactions"].as_bool() else {
            return Ok(error(400, "Choose a confirmation preference."));
        };
        storage::account(&primary.owner)?.execute(
            "INSERT OR REPLACE INTO reaction_preferences VALUES(?,?)",
            params![primary.email, enabled],
        )?;
        return Ok(Json(json!({"confirmReactions":enabled})).into_response());
    }
    let mut db = engine::store()?;
    if matches!(
        field(body, "action"),
        "app-passwords" | "app-password-create" | "app-password-revoke"
    ) {
        return engine::app_passwords::handle(&mut db, primary, body);
    }
    if field(body, "action") != "password" {
        return appearance(&storage::account(&primary.owner)?, &primary.email, body);
    }
    let password = field(body, "password");
    if !(12..=1024).contains(&password.len()) || password.contains(['\r', '\n', '\0']) {
        return Ok(error(
            400,
            "Use a password of 12 to 1024 bytes without line breaks.",
        ));
    }
    // Verify both the presented password and the existing session before
    // rewrapping credentials. Reuse the login attempt limit at the route.
    let old = engine::verify_login(&primary.email, &primary.password)?.0;
    let replacement = engine::hash(password)?;
    storage::attach(&db, &storage::account_file(&primary.owner)?)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    ensure!(
        tx.execute(
            if primary.protocol == "account" {
                "UPDATE login_users SET hash=? WHERE email=? AND hash=?"
            } else {
                "UPDATE accounts SET hash=? WHERE email=? AND hash=?"
            },
            params![replacement, primary.email, old]
        )? == 1
    );
    links::rekey(&tx, primary, password)?;
    tx.commit()?;
    app.sessions.revoke(&primary.email)?;
    Ok(Json(json!({"ok":true})).into_response())
}
#[test]
fn encrypted_per_user() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("engine/schema.sql"))?;
    db.execute_batch(
        "INSERT INTO domains(name,dkim) VALUES('test',X'00');
    INSERT INTO accounts(email,domain,hash) VALUES('one@test','test','a'),('two@test','test','b');",
    )?;
    for name in ["one@test", "two@test"] {
        let r = appearance(
            &db,
            name,
            &json!({"action":"save","appearance":{"theme":name}}),
        )?;
        assert_eq!(r.status(), 200);
    }
    let raw: Vec<u8> = db.query_row(
        "SELECT appearance FROM user_preferences WHERE email='one@test'",
        [],
        |r| r.get(0),
    )?;
    assert!(!String::from_utf8_lossy(&raw).contains("one@test"));
    assert!(config::open(b"user/appearance/two@test", &raw).is_err());
    assert_eq!(
        config::open(b"user/appearance/one@test", &raw)?,
        br#"{"theme":"one@test"}"#
    );
    Ok(())
}

pub fn confirm_reactions(user: &User) -> Result<bool> {
    if !engine::enabled() {
        return Ok(true);
    }
    reaction_setting(&storage::account(&user.owner)?, &user.email)
}

fn reaction_setting(db: &Connection, email: &str) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT confirm_send FROM reaction_preferences WHERE email=?",
            [email],
            |r| r.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(true))
}

#[test]
fn reaction_confirmations_default_on_and_are_personal() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("schema.sql"))?;
    assert!(reaction_setting(&db, "one@test")?);
    db.execute("INSERT INTO reaction_preferences VALUES('one@test',0)", [])?;
    assert!(!reaction_setting(&db, "one@test")?);
    assert!(reaction_setting(&db, "two@test")?);
    Ok(())
}

pub fn send_delay(user: &User) -> Result<i64> {
    if !engine::enabled() {
        return Ok(10);
    }
    Ok(storage::account(&user.owner)?
        .query_row(
            "SELECT delay FROM send_preferences WHERE email=?",
            [&user.email],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(10))
}

fn valid_swipes(v: &Value) -> bool {
    v.as_object().is_some_and(|m| m.len() == 5)
        && v["full"].is_boolean()
        && ["left", "right", "leftExtra", "rightExtra"]
            .iter()
            .all(|k| matches!(field(v, k), "read" | "trash" | "archive" | "flag" | "none"))
}
pub fn swipes(user: &User) -> Result<Option<Value>> {
    if !engine::enabled() {
        return Ok(None);
    }
    let value: Option<String> = storage::account(&user.owner)?
        .query_row(
            "SELECT actions FROM swipe_preferences WHERE email=?",
            [&user.email],
            |r| r.get(0),
        )
        .optional()?;
    Ok(value.map(|s| serde_json::from_str(&s)).transpose()?)
}
#[test]
fn validate_swipes() {
    let mut v =
        json!({"left":"trash","right":"read","leftExtra":"flag","rightExtra":"none","full":true});
    assert!(valid_swipes(&v));
    v["left"] = json!("purge");
    assert!(!valid_swipes(&v));
}
