//! Public links: unguessable, optionally expiring, revocable, and only for items that are still
//! in the owner's library. A link opens one item, or whatever a collection holds at the time.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Serialize;
use uuid::Uuid;

use crate::{App, oidc::digest};

pub const MAX_HOURS: i64 = 24 * 366;

#[derive(Serialize, sqlx::FromRow)]
pub struct Share {
    pub id: Uuid,
    pub asset_id: Option<Uuid>,
    pub collection_id: Option<Uuid>,
    /// The collection's name, or the item's own title.
    pub name: Option<String>,
    #[serde(skip)]
    pub token_digest: String,
    /// Sealed as read from the database.
    #[serde(skip)]
    pub token: String,
    pub expires_at: Option<String>,
    pub created_at: String,
    pub expired: bool,
    /// Nothing of it is in the library (removed, trashed, empty), so the link shows nothing.
    pub unavailable: bool,
    /// The item, or the collection's newest, for a thumbnail.
    pub cover_id: Option<Uuid>,
    pub version: Option<String>,
    pub games: Vec<String>,
}

/// What a link opens.
#[derive(Clone, Copy)]
pub enum Target {
    Asset(Uuid),
    Collection(Uuid),
}

impl Target {
    fn ids(self) -> (Option<Uuid>, Option<Uuid>) {
        match self {
            Target::Asset(id) => (Some(id), None),
            Target::Collection(id) => (None, Some(id)),
        }
    }
}

/// An item as a public link shows it. Deliberately no people, file names or owner.
#[derive(sqlx::FromRow)]
pub struct Shared {
    pub owner: Uuid,
    /// How the item is named within a shared collection.
    pub public_id: Option<Uuid>,
    pub asset_id: Uuid,
    pub kind: String,
    pub file_name: String,
    pub mime_type: Option<String>,
    pub size_bytes: Option<i64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub duration_ms: Option<i64>,
    pub taken_at: String,
    /// The capture date in words.
    pub taken_on: String,
    pub expires_at: Option<String>,
    pub games: Vec<String>,
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(sqlx::FromRow)]
pub struct SharedCollection {
    pub name: String,
    pub expires_at: Option<String>,
}

const ISO: &str = r#"'YYYY-MM-DD"T"HH24:MI:SS"Z"'"#;
/// The link with this token digest, unless it has expired.
const LIVE: &str = "s.token_digest = $1 AND (s.expires_at IS NULL OR s.expires_at > now())";

/// 128 random bits, short enough to paste.
fn new_token() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 16]>())
}

fn context(token_digest: &str) -> String {
    format!("share:{token_digest}")
}

/// Creates a link to something of the user's; `None` if it is not theirs.
pub async fn create(
    app: &App,
    user: Uuid,
    target: Target,
    hours: Option<i64>,
) -> Result<Option<Share>, anyhow::Error> {
    let token = new_token();
    let token_digest = digest(&token);
    let (asset, collection) = target.ids();
    let inserted: Option<(Uuid,)> = sqlx::query_as(
        "INSERT INTO shares (user_id, asset_id, collection_id, token_digest, token, expires_at)
         SELECT $1, $2, $6, $3, $4, now() + make_interval(hours => $5)
         WHERE EXISTS (SELECT 1 FROM assets WHERE user_id = $1 AND asset_id = $2)
            OR EXISTS (SELECT 1 FROM collections c JOIN immich_accounts i USING (user_id)
                       WHERE c.user_id = $1 AND c.id = $6)
         RETURNING id",
    )
    .bind(user)
    .bind(asset)
    .bind(&token_digest)
    .bind(app.secrets.seal(&context(&token_digest), &token))
    // NULL hours make a NULL expiry.
    .bind(hours.map(|h| h.clamp(1, MAX_HOURS) as i32))
    .bind(collection)
    .fetch_optional(&app.db)
    .await?;
    let Some((id,)) = inserted else {
        return Ok(None);
    };
    Ok(list(app, user, Some(target))
        .await?
        .into_iter()
        .find(|share| share.id == id))
}

/// The user's links, or only those to `target`.
pub async fn list(
    app: &App,
    user: Uuid,
    target: Option<Target>,
) -> Result<Vec<Share>, anyhow::Error> {
    let (asset, collection) = target.map_or((None, None), Target::ids);
    let query = format!(
        "SELECT s.id, s.asset_id, s.collection_id, coalesce(c.name, t.title) AS name,
                s.token_digest, s.token,
                to_char(s.expires_at AT TIME ZONE 'UTC', {ISO}) AS expires_at,
                to_char(s.created_at AT TIME ZONE 'UTC', {ISO}) AS created_at,
                coalesce(s.expires_at <= now(), false) AS expired,
                cover.asset_id IS NULL AS unavailable,
                cover.asset_id AS cover_id, cover.version,
                ARRAY(SELECT game FROM asset_games g
                      WHERE g.user_id = s.user_id AND g.asset_id = s.asset_id ORDER BY game) AS games
         FROM shares s
         LEFT JOIN collections c ON c.id = s.collection_id
         LEFT JOIN asset_titles t ON t.user_id = s.user_id AND t.asset_id = s.asset_id
         LEFT JOIN LATERAL (
             SELECT a.asset_id, a.version FROM assets a
             WHERE a.user_id = s.user_id AND (a.asset_id = s.asset_id OR a.asset_id IN
                 (SELECT ci.asset_id FROM collection_items ci
                  WHERE ci.collection_id = s.collection_id))
             ORDER BY a.taken_at DESC, a.asset_id DESC LIMIT 1) cover ON true
         WHERE s.user_id = $1 AND ($2::uuid IS NULL OR s.asset_id = $2)
           AND ($3::uuid IS NULL OR s.collection_id = $3)
         ORDER BY s.created_at DESC"
    );
    // Only the constant date format is interpolated.
    let mut shares: Vec<Share> = sqlx::query_as(sqlx::AssertSqlSafe(query))
        .bind(user)
        .bind(asset)
        .bind(collection)
        .fetch_all(&app.db)
        .await?;
    for share in &mut shares {
        share.token = app
            .secrets
            .open(&context(&share.token_digest), &share.token)?;
    }
    Ok(shares)
}

/// Returns whether the link existed and was the user's.
pub async fn revoke(app: &App, user: Uuid, id: Uuid) -> Result<bool, sqlx::Error> {
    let deleted = sqlx::query("DELETE FROM shares WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user)
        .execute(&app.db)
        .await?;
    Ok(deleted.rows_affected() == 1)
}

/// Everything live links show, newest first: a shared item, or a collection's.
fn items_query(filter: &str) -> sqlx::AssertSqlSafe<String> {
    // Only constants are interpolated.
    sqlx::AssertSqlSafe(format!(
        "SELECT s.user_id AS owner, ci.public_id, a.asset_id, a.kind, a.file_name, a.mime_type,
                a.size_bytes, a.width, a.height, a.duration_ms,
                to_char(a.taken_at AT TIME ZONE 'UTC', {ISO}) AS taken_at,
                to_char(a.taken_at AT TIME ZONE 'UTC', 'Mon FMDD, YYYY') AS taken_on,
                to_char(s.expires_at AT TIME ZONE 'UTC', {ISO}) AS expires_at,
                ARRAY(SELECT game FROM asset_games g
                      WHERE g.user_id = a.user_id AND g.asset_id = a.asset_id ORDER BY game) AS games,
                t.title, t.description
         FROM shares s
         LEFT JOIN collection_items ci ON ci.collection_id = s.collection_id
         JOIN assets a ON a.user_id = s.user_id AND a.asset_id = coalesce(s.asset_id, ci.asset_id)
         LEFT JOIN asset_titles t ON t.user_id = a.user_id AND t.asset_id = a.asset_id
         WHERE {LIVE} AND {filter}
         ORDER BY a.taken_at DESC, a.asset_id DESC"
    ))
}

/// The item the token gives access to: the shared one, or `item` of a shared collection.
/// Expired, revoked and unknown all look the same.
pub async fn resolve(
    app: &App,
    token: &str,
    item: Option<Uuid>,
) -> Result<Option<Shared>, sqlx::Error> {
    sqlx::query_as(items_query("ci.public_id IS NOT DISTINCT FROM $2"))
        .bind(digest(token))
        .bind(item)
        .fetch_optional(&app.db)
        .await
}

/// The shared collection, if the token is for one, and what is in it now.
pub async fn resolve_collection(
    app: &App,
    token: &str,
) -> Result<Option<(SharedCollection, Vec<Shared>)>, sqlx::Error> {
    let query = format!(
        "SELECT c.name, to_char(s.expires_at AT TIME ZONE 'UTC', {ISO}) AS expires_at
         FROM shares s JOIN collections c ON c.id = s.collection_id WHERE {LIVE}"
    );
    let found: Option<SharedCollection> = sqlx::query_as(sqlx::AssertSqlSafe(query))
        .bind(digest(token))
        .fetch_optional(&app.db)
        .await?;
    let Some(collection) = found else {
        return Ok(None);
    };
    let items = sqlx::query_as(items_query("s.collection_id IS NOT NULL"))
        .bind(digest(token))
        .fetch_all(&app.db)
        .await?;
    Ok(Some((collection, items)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_short_and_distinct() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 22);
        assert_ne!(a, b);
    }
}
