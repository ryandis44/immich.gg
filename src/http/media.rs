//! Streaming pictures and video from Immich to the browser, with the owner's key.

use axum::{
    body::Body,
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use uuid::Uuid;

use super::ApiError;
use crate::{App, accounts, immich::Immich, tunables::keys};

/// Request headers passed on to Immich.
const FORWARDED: [HeaderName; 2] = [header::RANGE, header::IF_RANGE];
/// Response headers passed back to the browser.
const RETURNED: [HeaderName; 6] = [
    header::CONTENT_TYPE,
    header::CONTENT_LENGTH,
    header::CONTENT_RANGE,
    header::ACCEPT_RANGES,
    header::ETAG,
    header::LAST_MODIFIED,
];

/// Which file of an asset to send.
#[derive(Clone, Copy)]
pub enum File {
    Thumbnail,
    Preview,
    /// The file exactly as captured.
    Original,
    /// H.264 for players that cannot show the original: Immich's transcode where it made one.
    Compatible,
}

impl File {
    pub fn path(self, asset: Uuid) -> String {
        let rest = match self {
            File::Thumbnail => "thumbnail?size=thumbnail",
            File::Preview => "thumbnail?size=preview",
            File::Original => "original",
            File::Compatible => "video/playback",
        };
        format!("assets/{asset}/{rest}")
    }
}

/// What the browser asked for.
pub struct Request<'a> {
    pub method: &'a Method,
    pub headers: &'a HeaderMap,
    pub cache: &'static str,
    /// Offer the file for saving under this name.
    pub download: Option<&'a str>,
}

/// MOV and M4V are the same container family as MP4, but some browsers refuse them by name.
fn playable_type(value: &HeaderValue) -> HeaderValue {
    match value.as_bytes() {
        b"video/quicktime" | b"video/x-m4v" => HeaderValue::from_static("video/mp4"),
        _ => value.clone(),
    }
}

/// `Content-Disposition` that survives any file name.
fn attachment(name: &str) -> Option<HeaderValue> {
    let encoded: String = name
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    HeaderValue::from_str(&format!("attachment; filename*=UTF-8''{encoded}")).ok()
}

/// Streams `path` from Immich using `owner`'s key.
pub async fn stream(
    app: &App,
    owner: Uuid,
    path: &str,
    request: Request<'_>,
) -> Result<Response, ApiError> {
    let key = accounts::api_key(app, owner).await?;
    let base = app.tunables.snapshot().string(keys::IMMICH_URL);
    let mut forwarded = HeaderMap::new();
    for name in FORWARDED {
        if let Some(value) = request.headers.get(&name) {
            forwarded.insert(name, value.clone());
        }
    }
    let upstream = Immich::new(&app.media, &base, &key)
        .stream(request.method.clone(), path, forwarded)
        .await?;

    let status = upstream.status();
    let mut headers = HeaderMap::new();
    for name in RETURNED {
        if let Some(value) = upstream.headers().get(&name) {
            headers.insert(name, value.clone());
        }
    }
    match (
        request.download.and_then(attachment),
        headers.get(header::CONTENT_TYPE),
    ) {
        (Some(disposition), _) => {
            headers.insert(header::CONTENT_DISPOSITION, disposition);
        }
        (None, Some(kind)) => {
            let kind = playable_type(kind);
            headers.insert(header::CONTENT_TYPE, kind);
        }
        (None, None) => {}
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(request.cache),
    );
    let body = Body::from_stream(upstream.bytes_stream());
    let mut response = (status, body).into_response();
    *response.headers_mut() = headers;
    Ok(response)
}

pub fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not found")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_in_headers() {
        let value = attachment("clip \"1\"\r\n é.mp4").unwrap();
        assert_eq!(
            value.to_str().unwrap(),
            "attachment; filename*=UTF-8''clip%20%221%22%0D%0A%20%C3%A9.mp4"
        );
    }
}
