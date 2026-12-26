//! Titles and collections.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, patch, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ApiError, CurrentUser, media};
use crate::{
    AppState,
    extras::{self, MAX_DESCRIPTION, MAX_TITLE},
};

pub fn api() -> Router<AppState> {
    Router::new()
        .route("/api/library/assets/{id}/title", put(set_title))
        .route("/api/collections", get(list).post(create))
        .route("/api/collections/{id}", patch(rename).delete(delete))
        .route(
            "/api/collections/{id}/items/{asset}",
            put(add).delete(remove),
        )
}

/// Trimmed text, `None` when empty.
fn text(value: &str, max: usize) -> Result<Option<String>, ApiError> {
    let value = value.trim();
    if value.chars().count() > max {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "that is too long"));
    }
    Ok((!value.is_empty()).then(|| value.to_owned()))
}

fn done(found: bool) -> Result<StatusCode, ApiError> {
    found
        .then_some(StatusCode::NO_CONTENT)
        .ok_or_else(media::not_found)
}

#[derive(Deserialize)]
struct Title {
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
}

async fn set_title(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Json(input): Json<Title>,
) -> Result<StatusCode, ApiError> {
    let title = text(&input.title, MAX_TITLE)?;
    let description = text(&input.description, MAX_DESCRIPTION)?;
    let (title, description) = (title.as_deref(), description.as_deref());
    done(extras::set_title(&app.db, user.user_id, id, title, description).await?)
}

async fn list(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let collections = extras::collections(&app.db, user.user_id).await?;
    Ok(Json(json!({ "collections": collections })))
}

#[derive(Deserialize)]
struct Name {
    name: String,
}

impl Name {
    fn checked(&self) -> Result<String, ApiError> {
        text(&self.name, MAX_TITLE)?
            .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "a name is needed"))
    }
}

fn taken() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "you already have a collection with that name",
    )
}

async fn create(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(input): Json<Name>,
) -> Result<Response, ApiError> {
    let name = input.checked()?;
    let id = extras::create(&app.db, user.user_id, &name)
        .await?
        .ok_or_else(taken)?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "name": name }))).into_response())
}

async fn rename(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Json(input): Json<Name>,
) -> Result<StatusCode, ApiError> {
    match extras::rename(&app.db, user.user_id, id, &input.checked()?).await {
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(taken()),
        found => done(found?),
    }
}

async fn delete(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    done(extras::delete(&app.db, user.user_id, id).await?)
}

async fn add(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((id, asset)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    done(extras::add(&app.db, user.user_id, id, asset).await?)
}

async fn remove(
    State(app): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((id, asset)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    done(extras::remove(&app.db, user.user_id, id, asset).await?)
}
