use super::*;
use agql_auth::{
    AccessTokenOnlyRequest, AuthConfig, AuthError, AuthMethod, AuthResult, AuthService,
    RefreshTokenRevocationReason as Reason, RefreshTokenStore, SessionContext, StoredRefreshToken,
    StoredUser, UserStore,
};
use async_trait::async_trait;
use time::OffsetDateTime as Date;
pub struct Accounts;
#[async_trait]
impl UserStore for Accounts {
    async fn find_user_by_principal(&self, p: &str) -> AuthResult<Option<StoredUser>> {
        self.find_user_by_id(&p.to_ascii_lowercase()).await
    }
    async fn find_user_by_id(&self, id: &str) -> AuthResult<Option<StoredUser>> {
        lookup(id).map_err(|_| AuthError::Unauthenticated)
    }
}
pub fn lookup(id: &str) -> Result<Option<StoredUser>> {
    Ok(engine::store()?
        .query_row(
            "SELECT hash,enabled FROM accessible_accounts a WHERE email=?",
            [id],
            |r| {
                Ok(StoredUser::new(id, id, r.get::<_, String>(0)?)
                    .with_disabled(!r.get::<_, bool>(1)?))
            },
        )
        .optional()?)
}
// Browser renewal requires a live registry entry. No standalone refresh tokens.
pub struct NoRefresh;
#[async_trait]
impl RefreshTokenStore for NoRefresh {
    async fn insert_refresh_token(&self, _: StoredRefreshToken) -> AuthResult<()> {
        Err(AuthError::Forbidden)
    }
    async fn find_refresh_token_by_hash(&self, _: &str) -> AuthResult<Option<StoredRefreshToken>> {
        Ok(None)
    }
    async fn revoke_refresh_token(
        &self,
        _: Uuid,
        _: Date,
        _: Option<Uuid>,
        _: Reason,
    ) -> AuthResult<()> {
        Err(AuthError::Forbidden)
    }
    async fn revoke_refresh_token_family(&self, _: Uuid, _: Date, _: Reason) -> AuthResult<()> {
        Err(AuthError::Forbidden)
    }
    async fn revoke_refresh_tokens_for_user(&self, _: &str, _: Date, _: Reason) -> AuthResult<u64> {
        Ok(0)
    }
    async fn rotate_refresh_token(
        &self,
        _: Uuid,
        _: StoredRefreshToken,
        _: Date,
        _: Option<String>,
        _: Option<String>,
    ) -> AuthResult<bool> {
        Ok(false)
    }
}
mod sessions;
pub(crate) use sessions::{Sessions, handle};

pub const TTL: u64 = 30 * 24 * 60 * 60;
pub const RENEW_AFTER: u64 = 60 * 60;
type Service = AuthService<Accounts, NoRefresh>;
static SERVICE: std::sync::OnceLock<Service> = std::sync::OnceLock::new();

fn signer(db: &Connection) -> Result<Service> {
    db.execute_batch(include_str!("auth/sessions.sql"))?;
    db.execute(
        "INSERT OR IGNORE INTO browser_signing_key VALUES(1,hex(randomblob(48)))",
        [],
    )?;
    let key: String = db.query_row(
        "SELECT secret FROM browser_signing_key WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    Ok(AuthService::new(
        AuthConfig::new(key)
            .with_max_access_token_ttl(time::Duration::seconds(TTL as i64))
            .with_access_token_ttl(time::Duration::seconds(TTL as i64)),
        Arc::new(Accounts),
        Arc::new(NoRefresh),
    )?)
}
pub fn initialize(db: &Connection) -> Result<()> {
    ensure!(
        SERVICE.set(signer(db)?).is_ok(),
        "session service already initialized"
    );
    Sessions::purge(db)
}
pub fn service() -> &'static Service {
    #[cfg(test)]
    SERVICE.get_or_init(|| {
        let db = Connection::open_in_memory().unwrap();
        signer(&db).unwrap()
    });
    SERVICE
        .get()
        .expect("session service must be initialized before listeners")
}
fn issue(signer: &Service, id: &str) -> Result<String> {
    let req = AccessTokenOnlyRequest::new(
        id,
        vec![],
        vec![],
        SessionContext::for_auth_method(AuthMethod::Password),
    );
    Ok(signer.issue_access_token_only(req)?.access_token)
}
