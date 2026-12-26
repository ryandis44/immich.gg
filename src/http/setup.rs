//! First-run setup (authorized by the setup token) and the admin settings page.

use std::collections::HashMap;

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::info;

use super::{AdminUser, ApiError};
use crate::{
    AppState, oidc,
    settings::{self, Check},
};

const TOKEN_HEADER: &str = "x-setup-token";

#[derive(Deserialize)]
pub struct Submission {
    values: HashMap<String, String>,
}

async fn authorize_setup(app: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    if app.tunables.snapshot().is_configured() {
        return Err(ApiError::new(StatusCode::CONFLICT, "already configured"));
    }
    let given = headers
        .get(TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    // Comparing digests keeps timing independent of how much of the token matches.
    if oidc::digest(given) != oidc::digest(&app.setup_token().await?) {
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "wrong setup token"));
    }
    Ok(())
}

pub async fn status(State(app): State<AppState>) -> Result<Json<Value>, ApiError> {
    let required = !app.tunables.snapshot().is_configured();
    if required {
        app.setup_token().await?;
    }
    Ok(Json(json!({ "required": required })))
}

pub async fn fields(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    authorize_setup(&app, &headers).await?;
    Ok(Json(json!({ "fields": settings::fields(&app) })))
}

pub async fn test(
    State(app): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Submission>,
) -> Result<Json<Value>, ApiError> {
    authorize_setup(&app, &headers).await?;
    Ok(Json(json!({ "checks": run_test(&app, &input).await })))
}

pub async fn save(
    State(app): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Submission>,
) -> Result<Json<Value>, ApiError> {
    authorize_setup(&app, &headers).await?;
    let (changes, checks) = match settings::plan(&app, &input.values) {
        Ok((changes, candidate)) => (changes, settings::test(&app, &candidate).await),
        Err(errors) => (Vec::new(), errors),
    };
    let saved = checks.iter().all(|c| c.ok);
    if saved {
        app.tunables.apply(&changes, "setup").await?;
        app.discard_setup_token().await?;
        info!("setup completed");
    }
    Ok(Json(json!({ "checks": checks, "saved": saved })))
}

async fn run_test(app: &AppState, input: &Submission) -> Vec<Check> {
    match settings::plan(app, &input.values) {
        Ok((_, candidate)) => settings::test(app, &candidate).await,
        Err(errors) => errors,
    }
}

pub async fn admin_fields(State(app): State<AppState>, _: AdminUser) -> Json<Value> {
    Json(json!({ "fields": settings::fields(&app) }))
}

pub async fn admin_test(
    State(app): State<AppState>,
    _: AdminUser,
    Json(input): Json<Submission>,
) -> Json<Value> {
    Json(json!({ "checks": run_test(&app, &input).await }))
}

pub async fn admin_save(
    State(app): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(input): Json<Submission>,
) -> Result<Json<Value>, ApiError> {
    let (changes, candidate) = match settings::plan(&app, &input.values) {
        Ok(plan) => plan,
        Err(errors) => return Ok(Json(json!({ "checks": errors, "saved": false }))),
    };
    let checks = settings::test(&app, &candidate).await;
    // An unrelated service being down does not block a change.
    let saved = !checks
        .iter()
        .any(|c| !c.ok && settings::affects(&changes, c));
    if saved {
        app.tunables.apply(&changes, &admin.username).await?;
        let keys: Vec<&str> = changes.iter().map(|(key, _)| *key).collect();
        info!("{} changed settings: {}", admin.username, keys.join(", "));
    }
    Ok(Json(json!({ "checks": checks, "saved": saved })))
}
