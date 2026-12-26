//! Linking an Immich account, browsing the synced library and proxying its pictures.

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, Method, StatusCode},
    response::Response,
    routing::{get, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ApiError, CurrentUser, media};
use crate::{
    AppState, accounts, art,
    library::{self, Filter},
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
        .route("/api/library/assets/{id}/original", get(original))
        .route("/api/library/assets/{id}/video", get(video))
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
    let mut facets = library::facets(&app.db, user.user_id).await?;
    facets.art_sources = art::sources(&app.tunables.snapshot());
    Ok(Json(facets))
}

async fn assets(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Query(filter): Query<Filter>,
) -> Result<Json<library::Page>, ApiError> {
    Ok(Json(library::assets(&app.db, user.user_id, &filter).await?))
}

async fn asset(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<library::Detail>, ApiError> {
    let detail = library::asset(&app.db, user.user_id, id).await?;
    detail.map(Json).ok_or_else(media::not_found)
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

/// `private`: shared caches such as Cloudflare must never keep someone's pictures.
const PRIVATE: &str = "private, max-age=300";

async fn thumbnail(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Query(query): Query<ThumbnailQuery>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if !library::contains(&app.db, user.user_id, id).await? {
        return Err(media::not_found());
    }
    let file = match query.size {
        Size::Thumbnail => media::File::Thumbnail,
        Size::Preview => media::File::Preview,
    };
    let request = media::Request {
        method: &method,
        headers: &headers,
        cache: if query.v.is_some() {
            "private, max-age=31536000, immutable"
        } else {
            PRIVATE
        },
        download: None,
    };
    media::stream(&app, user.user_id, &file.path(id), request).await
}

async fn person_thumbnail(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if !library::has_person(&app.db, user.user_id, id).await? {
        return Err(media::not_found());
    }
    let request = media::Request {
        method: &method,
        headers: &headers,
        cache: "private, max-age=86400",
        download: None,
    };
    let path = format!("people/{id}/thumbnail");
    media::stream(&app, user.user_id, &path, request).await
}

#[derive(Deserialize)]
struct Download {
    #[serde(default)]
    download: bool,
}

async fn original(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Query(query): Query<Download>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let detail = library::asset(&app.db, user.user_id, id)
        .await?
        .ok_or_else(media::not_found)?;
    let request = media::Request {
        method: &method,
        headers: &headers,
        cache: PRIVATE,
        download: query.download.then_some(detail.file_name.as_str()),
    };
    media::stream(&app, user.user_id, &media::File::Original.path(id), request).await
}

/// H.264, for when the browser cannot show the original.
async fn video(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if !library::contains(&app.db, user.user_id, id).await? {
        return Err(media::not_found());
    }
    let request = media::Request {
        method: &method,
        headers: &headers,
        cache: PRIVATE,
        download: None,
    };
    media::stream(
        &app,
        user.user_id,
        &media::File::Compatible.path(id),
        request,
    )
    .await
}
