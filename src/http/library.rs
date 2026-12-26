//! Linking an Immich account, browsing the synced library and proxying its pictures.

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ApiError, CurrentUser};
use crate::{
    AppState, accounts,
    immich::Immich,
    library::{self, Filter},
    tunables::keys,
};

/// JSON endpoints; the caller marks them uncacheable.
pub fn api() -> Router<AppState> {
    Router::new()
        .route("/api/immich/account", get(account))
        .route("/api/immich/key", put(link).delete(unlink))
        .route("/api/immich/key/test", post(test_key))
        .route("/api/immich/albums", get(albums).put(select_albums))
        .route("/api/immich/sync", post(sync))
        .route("/api/library/facets", get(facets))
        .route("/api/library/assets", get(assets))
        .route("/api/library/assets/{id}", get(asset))
}

/// Pictures, which the browser (and only the browser) may cache.
pub fn media() -> Router<AppState> {
    Router::new()
        .route("/api/library/assets/{id}/thumbnail", get(thumbnail))
        .route("/api/library/people/{id}/thumbnail", get(person_thumbnail))
}

async fn account(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let account = accounts::account(&app.db, user.user_id).await?;
    Ok(Json(json!({ "account": account })))
}

#[derive(Deserialize)]
struct KeyInput {
    #[serde(default)]
    api_key: Option<String>,
}

async fn test_key(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(input): Json<KeyInput>,
) -> Result<Json<accounts::KeyCheck>, ApiError> {
    let check = accounts::check_key(&app, user.user_id, input.api_key.as_deref()).await?;
    Ok(Json(check))
}

async fn link(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(input): Json<KeyInput>,
) -> Result<Json<Value>, ApiError> {
    let check = accounts::link(
        &app,
        user.user_id,
        input.api_key.as_deref().unwrap_or_default(),
    )
    .await?;
    Ok(Json(
        json!({ "permissions": check.permissions, "ok": check.ok, "saved": check.ok }),
    ))
}

async fn unlink(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<StatusCode, ApiError> {
    accounts::unlink(&app.db, user.user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn albums(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let albums = accounts::available_albums(&app, user.user_id).await?;
    Ok(Json(json!({ "albums": albums })))
}

#[derive(Deserialize)]
struct Selection {
    album_ids: Vec<Uuid>,
}

async fn select_albums(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(input): Json<Selection>,
) -> Result<StatusCode, ApiError> {
    accounts::select_albums(&app, user.user_id, &input.album_ids).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn sync(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<StatusCode, ApiError> {
    accounts::request_sync(&app, user.user_id).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn facets(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<library::Facets>, ApiError> {
    Ok(Json(library::facets(&app.db, user.user_id).await?))
}

async fn assets(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Query(filter): Query<Filter>,
) -> Result<Json<library::Page>, ApiError> {
    Ok(Json(library::assets(&app.db, user.user_id, &filter).await?))
}

fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not found")
}

async fn asset(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<library::Detail>, ApiError> {
    let detail = library::asset(&app.db, user.user_id, id).await?;
    detail.map(Json).ok_or_else(not_found)
}

#[derive(Deserialize)]
struct ThumbnailQuery {
    #[serde(default)]
    size: Size,
    /// The asset version; present means the URL never changes meaning.
    v: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Size {
    #[default]
    Thumbnail,
    Preview,
}

/// Streams a picture from Immich with the viewer's own key.
async fn proxy(
    app: &AppState,
    user: Uuid,
    path: &str,
    cache: &'static str,
) -> Result<Response, ApiError> {
    let key = accounts::api_key(app, user).await?;
    let base = app.tunables.snapshot().string(keys::IMMICH_URL);
    let upstream = Immich::new(&app.http, &base, &key).media(path).await?;
    let content_type = upstream.headers().get(header::CONTENT_TYPE).cloned();
    let length = upstream.headers().get(header::CONTENT_LENGTH).cloned();
    let mut response = Body::from_stream(upstream.bytes_stream()).into_response();
    let headers = response.headers_mut();
    if let Some(value) = content_type {
        headers.insert(header::CONTENT_TYPE, value);
    }
    if let Some(value) = length {
        headers.insert(header::CONTENT_LENGTH, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    Ok(response)
}

async fn thumbnail(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ThumbnailQuery>,
) -> Result<Response, ApiError> {
    if !library::contains(&app.db, user.user_id, id).await? {
        return Err(not_found());
    }
    let size = match query.size {
        Size::Thumbnail => "thumbnail",
        Size::Preview => "preview",
    };
    // `private`: shared caches such as Cloudflare must never keep someone's pictures.
    let cache = if query.v.is_some() {
        "private, max-age=31536000, immutable"
    } else {
        "private, max-age=300"
    };
    proxy(
        &app,
        user.user_id,
        &format!("assets/{id}/thumbnail?size={size}"),
        cache,
    )
    .await
}

async fn person_thumbnail(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    if !library::has_person(&app.db, user.user_id, id).await? {
        return Err(not_found());
    }
    let path = format!("people/{id}/thumbnail");
    proxy(&app, user.user_id, &path, "private, max-age=86400").await
}
