//! What users add of their own: titles and hand-picked collections. Every query is scoped to one
//! user.

use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

pub const MAX_TITLE: usize = 100;
pub const MAX_DESCRIPTION: usize = 500;

#[derive(Serialize, sqlx::FromRow)]
pub struct Collection {
    pub id: Uuid,
    pub name: String,
    /// Items that are currently in the library.
    pub count: i64,
    pub cover_id: Option<Uuid>,
    pub cover_version: Option<String>,
}

pub async fn collections(db: &PgPool, user: Uuid) -> Result<Vec<Collection>, sqlx::Error> {
    sqlx::query_as(
        "SELECT c.id, c.name, count(a.asset_id) AS count,
                (array_agg(a.asset_id ORDER BY a.taken_at DESC NULLS LAST, a.asset_id DESC))[1]
                    AS cover_id,
                (array_agg(a.version ORDER BY a.taken_at DESC NULLS LAST, a.asset_id DESC))[1]
                    AS cover_version
         FROM collections c
         LEFT JOIN collection_items ci ON ci.collection_id = c.id
         LEFT JOIN assets a ON a.user_id = c.user_id AND a.asset_id = ci.asset_id
         WHERE c.user_id = $1
         GROUP BY c.id ORDER BY lower(c.name)",
    )
    .bind(user)
    .fetch_all(db)
    .await
}

/// `None` if the user already has a collection of that name.
pub async fn create(db: &PgPool, user: Uuid, name: &str) -> Result<Option<Uuid>, sqlx::Error> {
    let row: Option<(Uuid,)> = sqlx::query_as(
        "INSERT INTO collections (user_id, name) VALUES ($1, $2)
         ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(user)
    .bind(name)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(id,)| id))
}

pub async fn rename(db: &PgPool, user: Uuid, id: Uuid, name: &str) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("UPDATE collections SET name = $3 WHERE user_id = $1 AND id = $2")
        .bind(user)
        .bind(id)
        .bind(name)
        .execute(db)
        .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn delete(db: &PgPool, user: Uuid, id: Uuid) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("DELETE FROM collections WHERE user_id = $1 AND id = $2")
        .bind(user)
        .bind(id)
        .execute(db)
        .await?;
    Ok(done.rows_affected() == 1)
}

/// False unless both the collection and the item are the user's.
pub async fn add(db: &PgPool, user: Uuid, id: Uuid, asset: Uuid) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "INSERT INTO collection_items (collection_id, asset_id)
         SELECT $2, $3
         WHERE EXISTS (SELECT 1 FROM collections WHERE user_id = $1 AND id = $2)
           AND EXISTS (SELECT 1 FROM assets WHERE user_id = $1 AND asset_id = $3)
         ON CONFLICT (collection_id, asset_id) DO UPDATE SET asset_id = excluded.asset_id",
    )
    .bind(user)
    .bind(id)
    .bind(asset)
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn remove(db: &PgPool, user: Uuid, id: Uuid, asset: Uuid) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "DELETE FROM collection_items ci USING collections c
         WHERE c.id = ci.collection_id AND c.user_id = $1 AND c.id = $2 AND ci.asset_id = $3",
    )
    .bind(user)
    .bind(id)
    .bind(asset)
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Sets or, with neither, clears the item's title. False if it is not in the user's library.
pub async fn set_title(
    db: &PgPool,
    user: Uuid,
    asset: Uuid,
    title: Option<&str>,
    description: Option<&str>,
) -> Result<bool, sqlx::Error> {
    if !crate::library::contains(db, user, asset).await? {
        return Ok(false);
    }
    let query = if title.is_none() && description.is_none() {
        sqlx::query("DELETE FROM asset_titles WHERE user_id = $1 AND asset_id = $2")
            .bind(user)
            .bind(asset)
    } else {
        sqlx::query(
            "INSERT INTO asset_titles (user_id, asset_id, title, description)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (user_id, asset_id) DO UPDATE
             SET title = excluded.title, description = excluded.description",
        )
        .bind(user)
        .bind(asset)
        .bind(title)
        .bind(description)
    };
    query.execute(db).await?;
    Ok(true)
}
