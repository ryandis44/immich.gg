mod auth;
mod error;
mod extras;
mod library;
mod media;
mod setup;
mod share;

use std::{net::SocketAddr, time::Instant};

use axum::{
    Json, Router,
    extract::{ConnectInfo, FromRequestParts, MatchedPath, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, get, post},
};
use redis::AsyncCommands;
use serde_json::json;
use tower_http::{
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};

use crate::{AppState, telemetry};
pub use auth::{AdminUser, CurrentUser};
pub use error::ApiError;

const BACKCHANNEL_PATH: &str = "/api/auth/backchannel-logout";

pub fn router(app: AppState) -> Router {
    telemetry::recorder();
    let api = Router::new()
        .route("/api/auth/login", get(auth::login))
        .route("/api/auth/callback", get(auth::callback))
        .route("/api/auth/me", get(auth::me))
        .route("/api/auth/logout", post(auth::logout))
        .route(BACKCHANNEL_PATH, post(auth::backchannel_logout))
        .route("/api/setup", post(setup::save))
        .route("/api/setup/status", get(setup::status))
        .route("/api/setup/fields", get(setup::fields))
        .route("/api/setup/test", post(setup::test))
        .route(
            "/api/admin/settings",
            get(setup::admin_fields).put(setup::admin_save),
        )
        .route("/api/admin/settings/test", post(setup::admin_test))
        .merge(library::api())
        .merge(extras::api())
        .merge(share::api())
        .route(
            "/api/{*path}",
            any(|| async { ApiError::new(StatusCode::NOT_FOUND, "not found") }),
        )
        .layer(middleware::from_fn(no_store));

    let index = app.config.static_dir.join("index.html");
    let spa = ServeDir::new(&app.config.static_dir)
        .precompressed_br()
        .precompressed_gzip()
        .fallback(
            ServeFile::new(index)
                .precompressed_br()
                .precompressed_gzip(),
        );

    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(ready))
        .merge(api)
        .merge(library::media())
        .merge(share::public())
        .fallback_service(spa)
        .layer(middleware::from_fn_with_state(app.clone(), same_origin))
        .layer(middleware::from_fn(response_headers))
        .layer(middleware::from_fn(measure))
        .layer(TraceLayer::new_for_http().make_span_with(|request: &Request| {
            // The query string is left out: it carries authorization codes.
            tracing::info_span!("request", method = %request.method(), path = %redact(request.uri().path()))
        }))
        .with_state(app)
}

/// Share tokens are credentials, so they are left out of logs.
fn redact(path: &str) -> std::borrow::Cow<'_, str> {
    for prefix in ["/s/", "/api/share/"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            let tail = rest.find('/').map_or("", |at| &rest[at..]);
            return format!("{prefix}…{tail}").into();
        }
    }
    path.into()
}

/// Served on its own port so that it is never exposed through the reverse proxy.
pub fn metrics_router(app: AppState) -> Router {
    Router::new()
        .route(
            "/metrics",
            get(|State(app): State<AppState>| async move { telemetry::render(&app) }),
        )
        .with_state(app)
}

async fn ready(State(app): State<AppState>) -> Response {
    let database = sqlx::query("SELECT 1").execute(&app.db).await.is_ok();
    let tunables = app.tunables.snapshot();
    let configured = tunables.is_configured();
    // Unconfigured instances are ready: they need traffic to be set up.
    let valkey = !configured
        || match app.valkey.get(&tunables).await {
            Ok((mut connection, _)) => connection.ping::<String>().await.is_ok(),
            Err(_) => false,
        };
    let status = if database && valkey {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let body = json!({ "database": database, "valkey": valkey, "configured": configured });
    (status, Json(body)).into_response()
}

/// Where the browser believes it is talking to, honouring `X-Forwarded-*` from trusted proxies.
#[derive(Debug, PartialEq)]
pub struct Origin {
    pub secure: bool,
    pub host: String,
}

impl Origin {
    pub fn url(&self) -> String {
        let scheme = if self.secure { "https" } else { "http" };
        format!("{scheme}://{}", self.host)
    }

    fn from_headers(headers: &HeaderMap, trusted: bool) -> Option<Origin> {
        let first = |name: &str| {
            let value = headers.get(name)?.to_str().ok()?;
            Some(value.split(',').next()?.trim()).filter(|v| !v.is_empty())
        };
        let forwarded = |name| trusted.then(|| first(name)).flatten();
        let host = forwarded("x-forwarded-host").or_else(|| first("host"))?;
        let valid = host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c));
        valid.then(|| Origin {
            secure: forwarded("x-forwarded-proto") == Some("https"),
            host: host.to_owned(),
        })
    }
}

impl FromRequestParts<AppState> for Origin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &AppState) -> Result<Self, ApiError> {
        let trusted = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .is_some_and(|peer| {
                let ip = peer.0.ip().to_canonical();
                app.config
                    .trusted_proxies
                    .iter()
                    .any(|net| net.contains(&ip))
            });
        Origin::from_headers(&parts.headers, trusted)
            .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "invalid host header"))
    }
}

/// CSRF protection: state-changing requests must come from our own pages.
async fn same_origin(State(app): State<AppState>, request: Request, next: Next) -> Response {
    let safe = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if safe || request.uri().path() == BACKCHANNEL_PATH {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let header = |name: &str| parts.headers.get(name).and_then(|v| v.to_str().ok());
    let allowed = if let Some(site) = header("sec-fetch-site") {
        matches!(site, "same-origin" | "none")
    } else if let Some(origin) = header("origin").map(str::to_owned) {
        Origin::from_request_parts(&mut parts, &app)
            .await
            .is_ok_and(|ours| {
                origin
                    .split_once("://")
                    .is_some_and(|(_, authority)| authority == ours.host)
            })
    } else {
        // Not a browser, so no ambient cookies to abuse.
        true
    };
    if !allowed {
        return ApiError::new(StatusCode::FORBIDDEN, "cross-site request refused").into_response();
    }
    next.run(Request::from_parts(parts, body)).await
}

async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn response_headers(request: Request, next: Next) -> Response {
    let immutable = request.uri().path().starts_with("/_app/immutable/");
    let mut response = next.run(request).await;
    let is_asset = response.status().is_success()
        && response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_none_or(|v| !v.as_bytes().starts_with(b"text/html"));
    let headers = response.headers_mut();
    if !headers.contains_key(header::CACHE_CONTROL) {
        let value = if immutable && is_asset {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    }
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("content-security-policy", "frame-ancestors 'none'"),
        ("referrer-policy", "strict-origin-when-cross-origin"),
        (
            "permissions-policy",
            "camera=(), microphone=(), geolocation=()",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

async fn measure(request: Request, next: Next) -> Response {
    let start = Instant::now();
    let method = request.method().to_string();
    // The route template keeps label cardinality bounded.
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or("static", MatchedPath::as_str)
        .to_owned();
    let response = next.run(request).await;
    let status = response.status().as_u16().to_string();
    let labels = [("method", method), ("route", route), ("status", status)];
    metrics::counter!("igg_http_requests_total", &labels).increment(1);
    metrics::histogram!("igg_http_request_duration_seconds", &labels)
        .record(start.elapsed().as_secs_f64());
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(k, v)| (header::HeaderName::from_static(k), v.parse().unwrap()))
            .collect()
    }

    #[test]
    fn forwarded_headers_need_a_trusted_proxy() {
        let h = headers(&[
            ("host", "immichgg:8080"),
            ("x-forwarded-host", "gg.example.com"),
            ("x-forwarded-proto", "https"),
        ]);
        assert_eq!(
            Origin::from_headers(&h, true).unwrap().url(),
            "https://gg.example.com"
        );
        assert_eq!(
            Origin::from_headers(&h, false).unwrap().url(),
            "http://immichgg:8080"
        );
    }

    #[test]
    fn share_tokens_are_not_logged() {
        assert_eq!(redact("/s/secret"), "/s/…");
        assert_eq!(redact("/s/secret/video.mp4"), "/s/…/video.mp4");
        assert_eq!(redact("/api/share/secret"), "/api/share/…");
        assert_eq!(redact("/settings"), "/settings");
    }

    #[test]
    fn rejects_hosts_that_could_alter_a_url() {
        for bad in ["evil.com/path", "a@b", "a b", "a?x"] {
            assert_eq!(
                Origin::from_headers(&headers(&[("host", bad)]), false),
                None
            );
        }
        assert!(Origin::from_headers(&headers(&[("host", "[::1]:8080")]), false).is_some());
    }
}
