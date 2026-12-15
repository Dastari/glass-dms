use async_graphql::{Context, EmptyMutation, EmptySubscription, Object, Schema, SimpleObject};
use graphql_orm::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(RepositoryEntity, Clone, Serialize, Deserialize)]
#[repository_entity(
    backend = "sqlite",
    table = "drafts",
    plural = "Drafts",
    default_sort = "id ASC"
)]
struct StoredDraft {
    #[primary_key]
    #[filterable(type = "string")]
    account: String,
    #[primary_key]
    #[sortable]
    id: String,
    content: String,
}

#[derive(RepositoryEntity, Clone, Serialize, Deserialize)]
#[repository_entity(
    backend = "sqlite",
    table = "message_checks",
    plural = "Checks",
    default_sort = "provider ASC"
)]
struct StoredCheck {
    #[primary_key]
    #[filterable(type = "string")]
    account: String,
    #[primary_key]
    #[filterable(type = "string")]
    folder: String,
    #[primary_key]
    #[filterable(type = "string")]
    generation: String,
    #[primary_key]
    #[filterable(type = "string")]
    uid: String,
    #[primary_key]
    #[sortable]
    provider: String,
    result: String,
}

#[derive(SimpleObject)]
struct Draft {
    id: String,
    content: String,
}
#[derive(SimpleObject, Deserialize)]
struct Folder {
    name: String,
    role: String,
    delimiter: Option<String>,
    subscribed: Option<bool>,
    unread: Option<u32>,
    total: Option<u32>,
    #[serde(default, rename = "canNest")]
    can_nest: bool,
}
#[derive(SimpleObject, Deserialize)]
struct Decision {
    provider: String,
    category: String,
    spam: f64,
    phishing: f64,
    #[serde(default)]
    urgent: f64,
}
#[derive(SimpleObject, Deserialize)]
struct Summary {
    id: String,
    subject: String,
    sender: String,
    brand: Option<String>,
    to: String,
    date: f64,
    #[serde(default)]
    preview: String,
    flagged: bool,
    #[serde(default, rename = "hasAttachments")]
    has_attachments: bool,
    seen: bool,
    #[serde(default)]
    decisions: Vec<Decision>,
}
#[derive(SimpleObject, Deserialize)]
struct MailboxPage {
    items: Vec<Summary>,
    generation: String,
    total: i32,
    cached: bool,
}
struct CacheFile(String);
pub struct Query;
pub type MailSchema = Schema<Query, EmptyMutation, EmptySubscription>;
type Db = Database<SqliteBackend>;

fn eq(value: &str) -> Option<StringFilter> {
    Some(StringFilter {
        eq: Some(value.to_owned()),
        ..Default::default()
    })
}
#[Object]
impl Query {
    async fn folders(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Folder>> {
        let file = ctx.data::<CacheFile>()?.0.clone();
        let u = ctx.data::<std::sync::Arc<super::User>>()?.clone();
        let rows =
            tokio::task::spawn_blocking(move || super::mail::folders(&u, &super::open_db(&file)?))
                .await?
                .map_err(|_| "Cannot list folders")?;
        Ok(serde_json::from_value(serde_json::json!(rows))?)
    }
    async fn messages(
        &self,
        ctx: &Context<'_>,
        folder: String,
        q: String,
        page: u32,
        view: String,
        sort: Option<String>,
    ) -> async_graphql::Result<MailboxPage> {
        let file = ctx.data::<CacheFile>()?.0.clone();
        let u = ctx.data::<std::sync::Arc<super::User>>()?.clone();
        let f = folder.clone();
        let result = tokio::task::spawn_blocking(move || {
            super::mail::listing(
                &u,
                &mut super::open_db(&file)?,
                &f,
                &q,
                &view,
                page as usize,
                sort.as_deref().unwrap_or_default(),
            )
        })
        .await?
        .map_err(|_| "Cannot load messages")?;
        let mut result: MailboxPage = serde_json::from_value(result)?;
        if !result.items.is_empty() {
            let rows = StoredCheck::query(ctx.data::<Db>()?)
                .filter(StoredCheckWhereInput {
                    account: eq(ctx.data::<String>()?),
                    folder: eq(&folder),
                    generation: eq(&result.generation),
                    uid: Some(StringFilter {
                        in_list: Some(result.items.iter().map(|v| v.id.clone()).collect()),
                        ..Default::default()
                    }),
                    ..Default::default()
                })
                .default_order()
                .fetch_all()
                .await
                .map_err(|_| "Cannot read message checks")?;
            for row in rows {
                if let Some(item) = result.items.iter_mut().find(|m| m.id == row.uid) {
                    item.decisions.push(serde_json::from_str(&row.result)?);
                }
            }
        }
        Ok(result)
    }

    async fn drafts(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Draft>> {
        let db = ctx.data::<Db>()?;
        let owner = ctx.data::<String>()?;
        let rows = StoredDraft::query(db)
            .filter(StoredDraftWhereInput {
                account: eq(owner),
                ..Default::default()
            })
            .default_order()
            .fetch_all()
            .await
            .map_err(|_| "Cannot read drafts")?;
        Ok(rows
            .into_iter()
            .map(|row| Draft {
                id: row.id,
                content: row.content,
            })
            .collect())
    }
}
pub async fn bind(
    query: async_graphql::Request,
    file: &str,
) -> anyhow::Result<async_graphql::Request> {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(2)
        .connect_lazy_with(super::storage::options(file)?);
    Ok(query.data(CacheFile(file.to_owned())).data(Db::new(pool)))
}
pub fn schema() -> MailSchema {
    Schema::build(Query, EmptyMutation, EmptySubscription)
        .limit_depth(8)
        .limit_complexity(300)
        .finish()
}

#[tokio::test]
async fn account_scoped_cache_reads() -> anyhow::Result<()> {
    use super::{Duration, Instant, User, Uuid};
    use serde_json::json;
    let file = std::env::temp_dir().join(format!("glass-test-{}.sqlite", Uuid::new_v4()));
    super::storage::migrate(file.to_str().unwrap())?;
    let db = super::storage::open(file.to_str().unwrap())?;
    db.execute_batch(include_str!("schema.sql"))?;
    for (owner, category) in [("a", "work"), ("b", "finance")] {
        let item = json!({"id":"1","subject":owner,"sender":"sender","to":"user","date":123.0,"flagged":false,"seen":false});
        let check = json!({"provider":"Jev","spam":0.1,"phishing":0.15,"category":category});
        db.execute("INSERT INTO drafts VALUES(?,'same',?)", [owner, owner])?;
        db.execute(
            "INSERT INTO messages VALUES(?,'Archive','pop','1',?,NULL)",
            [owner, &item.to_string()],
        )?;
        db.execute(
            "INSERT INTO message_checks VALUES(?,'Archive','pop','1','Jev',?)",
            [owner, &check.to_string()],
        )?;
    }
    let schema = schema();
    let u = std::sync::Arc::new(User {
        remote: None,
        email: "a@example.test".into(),
        owner: "a".into(),
        protocol: "pop".into(),
        identity: String::new(),
        password: String::new(),
        expires: Instant::now() + Duration::from_secs(300),
    });
    let folders = async_graphql::Request::new("{folders{name unread total}}").data(u.clone());
    let result = schema
        .execute(bind(folders, file.to_str().unwrap()).await?)
        .await;
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let data = result.data.into_json()?;
    let archive = data["folders"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "Archive")
        .unwrap();
    assert_eq!(archive, &json!({"name":"Archive","total":1,"unread":1}));
    let request=async_graphql::Request::new(r#"{drafts{content} messages(folder:"Archive",q:"",view:"category/work",page:0){items{subject preview hasAttachments decisions{category}}}}"#).data(u.owner.clone()).data(u);
    let result = schema
        .execute(bind(request, file.to_str().unwrap()).await?)
        .await;
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(
        result.data.into_json()?,
        json!({"drafts":[{"content":"a"}],"messages":{"items":[{"subject":"a","preview":"","hasAttachments":false,"decisions":[{"category":"work"}]}]}})
    );
    drop(schema);
    drop(db);
    std::fs::remove_file(file)?;
    Ok(())
}
