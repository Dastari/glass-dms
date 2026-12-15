// Run only via run.py, in a throwaway project with SQLCipher enabled.
use anyhow::{Result, ensure};
use graphql_orm::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::Path;

#[derive(RepositoryEntity, Clone, Serialize, Deserialize)]
#[repository_entity(
    backend = "sqlite",
    table = "drafts",
    plural = "Drafts",
    default_sort = "id ASC"
)]
struct Draft {
    #[primary_key]
    #[sortable]
    id: String,
    content: String,
}

async fn check(file: &Path, key: &str, other: &str, data: &str) -> Result<()> {
    let db = rusqlite::Connection::open(file)?;
    let version: String = db.query_row("PRAGMA cipher_version", [], |row| row.get(0))?;
    ensure!(!version.is_empty());
    db.pragma_update(None, "key", key)?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL; CREATE TABLE drafts(id TEXT PRIMARY KEY,content TEXT NOT NULL);",
    )?;
    db.execute("INSERT INTO drafts VALUES ('1',?)", [data])?;
    let options = SqliteConnectOptions::new()
        .filename(file)
        .pragma("key", format!("'{key}'"));
    let pool = SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await?;
    let orm = Database::<SqliteBackend>::new(pool.clone());
    // Keep the first connection checked out to exercise key setup on a second.
    let first = pool.acquire().await?;
    let rows = Draft::query(&orm).default_order().fetch_all().await?;
    ensure!(rows.len() == 1 && rows[0].content == data);
    drop(first);
    pool.close().await;
    for path in [file.to_owned(), file.with_extension("db-wal")] {
        let bytes = std::fs::read(path)?;
        ensure!(
            !bytes
                .windows(data.len())
                .any(|chunk| chunk == data.as_bytes())
        );
    }
    drop(db);
    for wrong in [None, Some(other)] {
        let db = rusqlite::Connection::open(file)?;
        if let Some(key) = wrong {
            db.pragma_update(None, "key", key)?;
        }
        ensure!(db.prepare("SELECT content FROM drafts").is_err());
    }
    println!(
        "SQLCipher {version} · {} passed ORM read, WAL and key isolation checks",
        file.display()
    );
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    let a = uuid::Uuid::new_v4().simple().to_string();
    let b = uuid::Uuid::new_v4().simple().to_string();
    check(Path::new("one.db"), &a, &b, "synthetic first draft").await?;
    check(Path::new("two.db"), &b, &a, "synthetic second draft").await
}
