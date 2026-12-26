//! Linking a user's Immich API key and choosing albums.

use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    App,
    immich::{self, Immich, Permission},
    tunables::keys,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no Immich API key is linked")]
    NotLinked,
    #[error("unknown album")]
    UnknownAlbum,
    #[error(transparent)]
    Immich(#[from] immich::Error),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

#[derive(Serialize)]
pub struct AlbumRef {
    pub id: Uuid,
    pub name: String,
}

#[derive(Serialize)]
pub struct SyncState {
    pub running: bool,
    pub pending: bool,
    /// ISO 8601, when the library was last refreshed successfully.
    pub synced_at: Option<String>,
    pub error: Option<String>,
    pub assets: i64,
}

#[derive(Serialize)]
pub struct Account {
    pub key_name: String,
    pub immich_user: Option<String>,
    pub permissions: Vec<Permission>,
    pub albums: Vec<AlbumRef>,
    pub sync: SyncState,
}

#[derive(Serialize)]
pub struct KeyCheck {
    pub permissions: Vec<Permission>,
    /// Every required permission is granted.
    pub ok: bool,
    #[serde(skip)]
    pub key_name: String,
    #[serde(skip)]
    pub immich_user: Option<String>,
}

fn context(user: Uuid) -> String {
    format!("immich_api_key:{user}")
}

fn base_url(app: &App) -> String {
    app.tunables.snapshot().string(keys::IMMICH_URL)
}

/// The stored key, decrypted.
pub async fn api_key(app: &App, user: Uuid) -> Result<String, Error> {
    let (sealed,): (String,) =
        sqlx::query_as("SELECT api_key FROM immich_accounts WHERE user_id = $1")
            .bind(user)
            .fetch_optional(&app.db)
            .await?
            .ok_or(Error::NotLinked)?;
    Ok(app.secrets.open(&context(user), &sealed)?)
}

/// Tries the given key, or the linked one.
pub async fn check_key(app: &App, user: Uuid, key: Option<&str>) -> Result<KeyCheck, Error> {
    let stored;
    let key = match key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(key) => key,
        None => {
            stored = api_key(app, user).await?;
            &stored
        }
    };
    let base = base_url(app);
    let client = Immich::new(&app.http, &base, key);
    let (info, permissions) = client.check_permissions().await?;
    let immich_user = client.user_name().await.ok();
    Ok(KeyCheck {
        ok: permissions.iter().all(|p| p.granted || !p.required),
        permissions,
        key_name: info.name,
        immich_user,
    })
}

/// Stores the key if it can do everything required, and schedules a sync.
pub async fn link(app: &App, user: Uuid, key: &str) -> Result<KeyCheck, Error> {
    let key = key.trim();
    if key.is_empty() {
        return Err(Error::Immich(immich::Error::Unauthorized));
    }
    let check = check_key(app, user, Some(key)).await?;
    if !check.ok {
        return Ok(check);
    }
    sqlx::query(
        "INSERT INTO immich_accounts
             (user_id, api_key, key_name, immich_user, permissions, sync_requested_at)
         VALUES ($1, $2, $3, $4, $5::jsonb, now())
         ON CONFLICT (user_id) DO UPDATE SET
             api_key = excluded.api_key,
             key_name = excluded.key_name,
             immich_user = excluded.immich_user,
             permissions = excluded.permissions,
             checked_at = now(),
             generation = immich_accounts.generation + 1,
             sync_requested_at = now(),
             sync_error = NULL",
    )
    .bind(user)
    .bind(app.secrets.seal(&context(user), key))
    .bind(&check.key_name)
    .bind(&check.immich_user)
    .bind(serde_json::to_string(&check.permissions).map_err(anyhow::Error::from)?)
    .execute(&app.db)
    .await?;
    app.sync_wake.notify_one();
    Ok(check)
}

/// Removes the key and everything synced with it.
pub async fn unlink(db: &PgPool, user: Uuid) -> Result<(), Error> {
    sqlx::query("DELETE FROM immich_accounts WHERE user_id = $1")
        .bind(user)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn account(db: &PgPool, user: Uuid) -> Result<Option<Account>, Error> {
    type Row = (
        String,
        Option<String>,
        String,
        bool,
        bool,
        Option<String>,
        Option<String>,
        i64,
    );
    let row: Option<Row> = sqlx::query_as(
        r#"SELECT key_name, immich_user, permissions::text,
                  coalesce(sync_lease_until > now(), false),
                  sync_requested_at IS NOT NULL,
                  to_char(synced_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'),
                  sync_error,
                  (SELECT count(*) FROM assets WHERE assets.user_id = immich_accounts.user_id)
           FROM immich_accounts WHERE user_id = $1"#,
    )
    .bind(user)
    .fetch_optional(db)
    .await?;
    let Some((key_name, immich_user, permissions, running, pending, synced_at, error, assets)) =
        row
    else {
        return Ok(None);
    };
    let albums: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT album_id, name FROM immich_albums WHERE user_id = $1 ORDER BY lower(name)",
    )
    .bind(user)
    .fetch_all(db)
    .await?;
    Ok(Some(Account {
        key_name,
        immich_user,
        permissions: serde_json::from_str(&permissions).map_err(anyhow::Error::from)?,
        albums: albums
            .into_iter()
            .map(|(id, name)| AlbumRef { id, name })
            .collect(),
        sync: SyncState {
            running,
            pending,
            synced_at,
            error,
            assets,
        },
    }))
}

/// The albums the linked key can see, straight from Immich.
pub async fn available_albums(app: &App, user: Uuid) -> Result<Vec<immich::Album>, Error> {
    let key = api_key(app, user).await?;
    let base = base_url(app);
    let mut albums = Immich::new(&app.http, &base, &key).albums().await?;
    albums.sort_by_key(|a| a.name.to_lowercase());
    Ok(albums)
}

pub async fn select_albums(app: &App, user: Uuid, ids: &[Uuid]) -> Result<(), Error> {
    let available = available_albums(app, user).await?;
    let mut selected = ids
        .iter()
        .map(|id| {
            available
                .iter()
                .find(|a| a.id == *id)
                .ok_or(Error::UnknownAlbum)
        })
        .collect::<Result<Vec<_>, _>>()?;
    selected.sort_by_key(|a| a.id);
    selected.dedup_by_key(|a| a.id);
    let (ids, names): (Vec<Uuid>, Vec<&str>) =
        selected.iter().map(|a| (a.id, a.name.as_str())).unzip();

    let mut tx = app.db.begin().await?;
    // Locks the account row first, the same order a finishing sync uses.
    let updated = sqlx::query(
        "UPDATE immich_accounts
         SET generation = generation + 1, sync_requested_at = now()
         WHERE user_id = $1",
    )
    .bind(user)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(Error::NotLinked);
    }
    sqlx::query("DELETE FROM immich_albums WHERE user_id = $1")
        .bind(user)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO immich_albums (user_id, album_id, name)
         SELECT $1, * FROM UNNEST($2::uuid[], $3::text[])",
    )
    .bind(user)
    .bind(ids)
    .bind(names)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    app.sync_wake.notify_one();
    Ok(())
}

pub async fn request_sync(app: &App, user: Uuid) -> Result<(), Error> {
    let updated =
        sqlx::query("UPDATE immich_accounts SET sync_requested_at = now() WHERE user_id = $1")
            .bind(user)
            .execute(&app.db)
            .await?;
    if updated.rows_affected() == 0 {
        return Err(Error::NotLinked);
    }
    app.sync_wake.notify_one();
    Ok(())
}
