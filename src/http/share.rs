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
    shares::{self, Share, Shared},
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
}

async fn list(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    origin: Origin,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    let shares: Vec<Linked> = shares::list(&app, user.user_id, query.asset_id)
        .await?
        .into_iter()
        .map(|share| linked(&app, &origin, share))
        .collect();
    Ok(Json(json!({ "shares": shares })))
}

#[derive(Deserialize)]
struct NewShare {
    asset_id: Uuid,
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
    let share = shares::create(&app, user.user_id, input.asset_id, input.expires_in_hours)
        .await?
        .ok_or_else(media::not_found)?;
    // Found out now, so that whoever unfurls the link does not have to wait.
    video::format(&app, user.user_id, input.asset_id).await?;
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

async fn resolve(app: &AppState, token: &str) -> Result<Shared, ApiError> {
    shares::resolve(app, token)
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "this link does not work any more"))
}

async fn info(
    State(app): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let shared = resolve(&app, &token).await?;
    Ok(Json(json!({
        "kind": shared.kind,
        "title": embed::title(&shared),
        "width": shared.width,
        "height": shared.height,
        "duration_ms": shared.duration_ms,
        "size_bytes": shared.size_bytes,
        "mime_type": shared.mime_type,
        "taken_at": shared.taken_at,
        "expires_at": shared.expires_at,
        "games": shared.games,
    })))
}

/// The app shell with embed tags; a dead link still gets the shell, which says so.
async fn page(
    State(app): State<AppState>,
    origin: Origin,
    Path(token): Path<String>,
) -> Result<Response, ApiError> {
    let shell = tokio::fs::read_to_string(app.config.static_dir.join("index.html")).await?;
    let (status, html) = match shares::resolve(&app, &token).await? {
        // Embeds must point at the address the visitor (or Discord) actually used.
        Some(shared) => {
            let url = format!("{}/s/{token}", origin.url());
            let format = video::format(&app, shared.owner, shared.asset_id).await?;
            let limit = app
                .tunables
                .snapshot()
                .integer(keys::EMBED_MAX_ORIGINAL_MB)
                .unwrap_or_default();
            let source = embed::source(&shared, format, limit);
            (StatusCode::OK, embed::page(&shell, &shared, &url, source))
        }
        None => (StatusCode::NOT_FOUND, shell),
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
    Path(token): Path<String>,
    Query(query): Query<Download>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let shared = resolve(&app, &token).await?;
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
    Path(token): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let shared = resolve(&app, &token).await?;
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

async fn image(
    State(app): State<AppState>,
    Path(token): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let shared = resolve(&app, &token).await?;
    send(&app, &shared, media::File::Preview, &method, &headers, None).await
}
