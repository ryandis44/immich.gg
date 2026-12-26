use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
use tracing::error;

use crate::{accounts, immich};

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: &'static str,
}

impl ApiError {
    pub fn new(status: StatusCode, message: &'static str) -> Self {
        Self { status, message }
    }

    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "sign in required")
    }

    pub fn forbidden() -> Self {
        Self::new(StatusCode::FORBIDDEN, "not allowed")
    }

    /// A dependency is down; details go to the log, not to the client.
    pub fn unavailable(cause: impl std::fmt::Display) -> Self {
        error!("dependency unavailable: {cause:#}");
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "a required service is unavailable",
        )
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(cause: E) -> Self {
        let cause = cause.into();
        // Failures the user can act on say what to do.
        if let Some(e) = cause.downcast_ref::<accounts::Error>() {
            match e {
                accounts::Error::NotLinked => {
                    return Self::new(StatusCode::CONFLICT, "link an Immich API key first");
                }
                accounts::Error::UnknownAlbum => {
                    return Self::new(StatusCode::BAD_REQUEST, "unknown album");
                }
                accounts::Error::Immich(e) => return Self::from_immich(e),
                accounts::Error::Database(_) | accounts::Error::Other(_) => {}
            }
        }
        if let Some(e) = cause.downcast_ref::<immich::Error>() {
            return Self::from_immich(e);
        }
        error!("request failed: {cause:#}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
    }
}

impl ApiError {
    fn from_immich(cause: &immich::Error) -> Self {
        match cause {
            immich::Error::Unauthorized => {
                Self::new(StatusCode::BAD_REQUEST, "Immich rejected the API key")
            }
            immich::Error::Forbidden(_) => Self::new(
                StatusCode::BAD_REQUEST,
                "the API key is missing a permission; test it on the account page",
            ),
            immich::Error::Other(e) => Self::unavailable(e),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}
