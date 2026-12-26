//! Managing share links, and what anyone holding one can see.

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{delete, get},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ApiError, CurrentUser, Origin, media};
use crate::{
    AppState, embed,
    shares::{self, Share, Shared, Target},
    tunables::keys,
    video,
};

/// `private`: nothing shared may linger in Cloudflare after a link is revoked.
const MEDIA_CACHE: &str = "private, no-store";

pub fn api() -> Router<AppState> {
    Router::new()
        .route("/api/shares", get(list).post(create))
        .route("/api/shares/{id}", delete(revoke))
        .route("/api/share/{token}", get(info))
}

/// Unauthenticated: the token is the permission.
pub fn public() -> Router<AppState> {
    Router::new()
        .route("/s/{token}", get(page))
        .route("/s/{token}/original", get(original))
        // The same file under a name that says what it is, for embeds.
        .route("/s/{token}/original.mp4", get(original))
        .route("/s/{token}/video.mp4", get(compatible))
        .route("/s/{token}/image.jpg", get(image))
        // The same for one item of a shared collection.
        .route("/s/{token}/{item}/original", get(original))
        .route("/s/{token}/{item}/original.mp4", get(original))
        .route("/s/{token}/{item}/video.mp4", get(compatible))
        .route("/s/{token}/{item}/image.jpg", get(image))
        .route("/s/{token}/{item}/thumb.jpg", get(thumbnail))
}

/// Links use the public URL if one is set, so that they work when created on a LAN hostname.
fn link(app: &AppState, origin: &Origin, token: &str) -> String {
    let tunables = app.tunables.snapshot();
    let base = tunables
        .get(keys::PUBLIC_URL)
        .map_or_else(|| origin.url(), str::to_owned);
    format!("{base}/s/{token}")
}

#[derive(Serialize)]
struct Linked {
    #[serde(flatten)]
    share: Share,
    url: String,
}

fn linked(app: &AppState, origin: &Origin, share: Share) -> Linked {
    Linked {
        url: link(app, origin, &share.token),
        share,
    }
}

#[derive(Deserialize)]
struct ListQuery {
    asset_id: Option<Uuid>,
    collection_id: Option<Uuid>,
}

fn target(asset: Option<Uuid>, collection: Option<Uuid>) -> Option<Target> {
    match (asset, collection) {
        (Some(id), None) => Some(Target::Asset(id)),
        (None, Some(id)) => Some(Target::Collection(id)),
        _ => None,
    }
}

async fn list(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    origin: Origin,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    let only = target(query.asset_id, query.collection_id);
    let shares: Vec<Linked> = shares::list(&app, user.user_id, only)
        .await?
        .into_iter()
        .map(|share| linked(&app, &origin, share))
        .collect();
    Ok(Json(json!({ "shares": shares })))
}

#[derive(Deserialize)]
struct NewShare {
    asset_id: Option<Uuid>,
    collection_id: Option<Uuid>,
    /// `null` never expires; it has to be said, not left out.
    #[serde(deserialize_with = "Option::deserialize")]
    expires_in_hours: Option<i64>,
}

async fn create(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    origin: Origin,
    Json(input): Json<NewShare>,
) -> Result<Response, ApiError> {
    if input
        .expires_in_hours
        .is_some_and(|h| !(1..=shares::MAX_HOURS).contains(&h))
    {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid expiry"));
    }
    let target = target(input.asset_id, input.collection_id).ok_or_else(|| {
        ApiError::new(StatusCode::BAD_REQUEST, "share one item or one collection")
    })?;
    let share = shares::create(&app, user.user_id, target, input.expires_in_hours)
        .await?
        .ok_or_else(media::not_found)?;
    // Found out now, so that whoever unfurls the link does not have to wait.
    if let Target::Asset(asset) = target {
        video::format(&app, user.user_id, asset).await?;
    }
    Ok((StatusCode::CREATED, Json(linked(&app, &origin, share))).into_response())
}

async fn revoke(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    if shares::revoke(&app, user.user_id, id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(media::not_found())
    }
}

fn gone() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "this link does not work any more")
}

/// The token, and for a shared collection which of its items.
#[derive(Deserialize)]
struct Link {
    token: String,
    item: Option<Uuid>,
}

async fn resolve(app: &AppState, link: &Link) -> Result<Shared, ApiError> {
    shares::resolve(app, &link.token, link.item)
        .await?
        .ok_or_else(gone)
}

/// What a visitor is told about an item.
fn public_item(shared: &Shared) -> Value {
    json!({
        "id": shared.public_id,
        "kind": shared.kind,
        "title": embed::title(shared),
        "description": shared.description,
        "width": shared.width,
        "height": shared.height,
        "duration_ms": shared.duration_ms,
        "size_bytes": shared.size_bytes,
        "mime_type": shared.mime_type,
        "taken_at": shared.taken_at,
        "expires_at": shared.expires_at,
        "games": shared.games,
    })
}

async fn info(
    State(app): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if let Some(shared) = shares::resolve(&app, &token, None).await? {
        return Ok(Json(public_item(&shared)));
    }
    let (collection, items) = shares::resolve_collection(&app, &token)
        .await?
        .ok_or_else(gone)?;
    Ok(Json(json!({
        "kind": "collection",
        "title": collection.name,
        "expires_at": collection.expires_at,
        "items": items.iter().map(public_item).collect::<Vec<_>>(),
    })))
}

/// The app shell with embed tags; a dead link still gets the shell, which says so.
async fn page(
    State(app): State<AppState>,
    origin: Origin,
    Path(token): Path<String>,
) -> Result<Response, ApiError> {
    let shell = tokio::fs::read_to_string(app.config.static_dir.join("index.html")).await?;
    // Embeds must point at the address the visitor (or Discord) actually used.
    let url = format!("{}/s/{token}", origin.url());
    let (status, html) = match shares::resolve(&app, &token, None).await? {
        Some(shared) => {
            let format = video::format(&app, shared.owner, shared.asset_id).await?;
            let limit = app
                .tunables
                .snapshot()
                .integer(keys::EMBED_MAX_ORIGINAL_MB)
                .unwrap_or_default();
            let source = embed::source(&shared, format, limit);
            (StatusCode::OK, embed::page(&shell, &shared, &url, source))
        }
        None => match shares::resolve_collection(&app, &token).await? {
            Some((collection, items)) => (
                StatusCode::OK,
                embed::collection_page(&shell, &collection.name, &items, &url),
            ),
            None => (StatusCode::NOT_FOUND, shell),
        },
    };
    let mut response = (status, Html(html)).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn send(
    app: &AppState,
    shared: &Shared,
    file: media::File,
    method: &Method,
    headers: &HeaderMap,
    download: Option<&str>,
) -> Result<Response, ApiError> {
    let request = media::Request {
        method,
        headers,
        cache: MEDIA_CACHE,
        download,
    };
    media::stream(app, shared.owner, &file.path(shared.asset_id), request).await
}

#[derive(Deserialize)]
struct Download {
    #[serde(default)]
    download: bool,
}

async fn original(
    State(app): State<AppState>,
    Path(link): Path<Link>,
    Query(query): Query<Download>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let shared = resolve(&app, &link).await?;
    // The camera's file name stays private; the download gets a descriptive one.
    let extension = shared
        .file_name
        .rsplit_once('.')
        .map_or("bin", |(_, extension)| extension);
    let name = format!(
        "{} {}.{extension}",
        embed::title(&shared),
        &shared.taken_at[..10]
    );
    let download = query.download.then_some(name.as_str());
    send(
        &app,
        &shared,
        media::File::Original,
        &method,
        &headers,
        download,
    )
    .await
}

async fn compatible(
    State(app): State<AppState>,
    Path(link): Path<Link>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let shared = resolve(&app, &link).await?;
    if shared.kind != "video" {
        return Err(media::not_found());
    }
    send(
        &app,
        &shared,
        media::File::Compatible,
        &method,
        &headers,
        None,
    )
    .await
}

/// The picture of an item; for a collection link itself, its newest item's.
async fn image(
    State(app): State<AppState>,
    Path(link): Path<Link>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let shared = match shares::resolve(&app, &link.token, link.item).await? {
        Some(shared) => shared,
        None if link.item.is_none() => shares::resolve_collection(&app, &link.token)
            .await?
            .and_then(|(_, items)| items.into_iter().next())
            .ok_or_else(gone)?,
        None => return Err(gone()),
    };
    send(&app, &shared, media::File::Preview, &method, &headers, None).await
}

async fn thumbnail(
    State(app): State<AppState>,
    Path(link): Path<Link>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let shared = resolve(&app, &link).await?;
    send(
        &app,
        &shared,
        media::File::Thumbnail,
        &method,
        &headers,
        None,
    )
    .await
}
