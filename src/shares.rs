//! Public links: unguessable, optionally expiring, revocable, and only for items that are still
//! in the owner's library.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Serialize;
use uuid::Uuid;

use crate::{App, oidc::digest};

pub const MAX_HOURS: i64 = 24 * 366;

#[derive(Serialize)]
pub struct Share {
    pub id: Uuid,
    pub asset_id: Uuid,
    #[serde(skip)]
    pub token: String,
    pub expires_at: Option<String>,
    pub created_at: String,
    pub expired: bool,
    /// The item left the library (removed, trashed), so the link currently shows nothing.
    pub unavailable: bool,
    /// Thumbnail cache version, when the item is there.
    pub version: Option<String>,
    pub games: Vec<String>,
}

/// What a public link shows. Deliberately no people, file names or owner.
#[derive(sqlx::FromRow)]
pub struct Shared {
    pub owner: Uuid,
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
}

const ISO: &str = r#"'YYYY-MM-DD"T"HH24:MI:SS"Z"'"#;

/// 128 random bits, short enough to paste.
fn new_token() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 16]>())
}

fn context(token_digest: &str) -> String {
    format!("share:{token_digest}")
}

/// Creates a link to an item in the user's library; `None` if it is not there.
pub async fn create(
    app: &App,
    user: Uuid,
    asset: Uuid,
    hours: Option<i64>,
) -> Result<Option<Share>, anyhow::Error> {
    let token = new_token();
    let token_digest = digest(&token);
    let inserted: Option<(Uuid,)> = sqlx::query_as(
        "INSERT INTO shares (user_id, asset_id, token_digest, token, expires_at)
         SELECT $1, $2, $3, $4, now() + make_interval(hours => $5)
         WHERE EXISTS (SELECT 1 FROM assets WHERE user_id = $1 AND asset_id = $2)
         RETURNING id",
    )
    .bind(user)
    .bind(asset)
    .bind(&token_digest)
    .bind(app.secrets.seal(&context(&token_digest), &token))
    // NULL hours make a NULL expiry.
    .bind(hours.map(|h| h.clamp(1, MAX_HOURS) as i32))
    .fetch_optional(&app.db)
    .await?;
    let Some((id,)) = inserted else {
        return Ok(None);
    };
    Ok(list(app, user, Some(asset))
        .await?
        .into_iter()
        .find(|share| share.id == id))
}

pub async fn list(app: &App, user: Uuid, asset: Option<Uuid>) -> Result<Vec<Share>, anyhow::Error> {
    type Row = (
        Uuid,
        Uuid,
        String,
        String,
        Option<String>,
        String,
        bool,
        Option<String>,
        Vec<String>,
    );
    let query = format!(
        "SELECT s.id, s.asset_id, s.token_digest, s.token,
                to_char(s.expires_at AT TIME ZONE 'UTC', {ISO}),
                to_char(s.created_at AT TIME ZONE 'UTC', {ISO}),
                coalesce(s.expires_at <= now(), false),
                a.version,
                ARRAY(SELECT game FROM asset_games g
                      WHERE g.user_id = s.user_id AND g.asset_id = s.asset_id ORDER BY game)
         FROM shares s
         LEFT JOIN assets a ON a.user_id = s.user_id AND a.asset_id = s.asset_id
         WHERE s.user_id = $1 AND ($2::uuid IS NULL OR s.asset_id = $2)
         ORDER BY s.created_at DESC"
    );
    // Only the constant date format is interpolated.
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(query))
        .bind(user)
        .bind(asset)
        .fetch_all(&app.db)
        .await?;
    rows.into_iter()
        .map(
            |(
                id,
                asset_id,
                token_digest,
                sealed,
                expires_at,
                created_at,
                expired,
                version,
                games,
            )| {
                Ok(Share {
                    id,
                    asset_id,
                    token: app.secrets.open(&context(&token_digest), &sealed)?,
                    expires_at,
                    created_at,
                    expired,
                    unavailable: version.is_none(),
                    version,
                    games,
                })
            },
        )
        .collect()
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

/// What the token currently gives access to. Expired, revoked and unknown all look the same.
pub async fn resolve(app: &App, token: &str) -> Result<Option<Shared>, sqlx::Error> {
    let query = format!(
        "SELECT s.user_id AS owner, a.asset_id, a.kind, a.file_name, a.mime_type, a.size_bytes,
                a.width, a.height, a.duration_ms,
                to_char(a.taken_at AT TIME ZONE 'UTC', {ISO}) AS taken_at,
                to_char(a.taken_at AT TIME ZONE 'UTC', 'Mon FMDD, YYYY') AS taken_on,
                to_char(s.expires_at AT TIME ZONE 'UTC', {ISO}) AS expires_at,
                ARRAY(SELECT game FROM asset_games g
                      WHERE g.user_id = a.user_id AND g.asset_id = a.asset_id ORDER BY game) AS games
         FROM shares s
         JOIN assets a ON a.user_id = s.user_id AND a.asset_id = s.asset_id
         WHERE s.token_digest = $1 AND (s.expires_at IS NULL OR s.expires_at > now())"
    );
    sqlx::query_as(sqlx::AssertSqlSafe(query))
        .bind(digest(token))
        .fetch_optional(&app.db)
        .await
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
