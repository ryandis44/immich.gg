//! Enough of the Immich 4 API to link a key and sync a small library, enforcing permissions.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use uuid::Uuid;

pub const ALL: &[&str] = &[
    "asset.read",
    "asset.view",
    "asset.download",
    "album.read",
    "tag.read",
    "person.read",
    "user.read",
];

#[derive(Clone)]
pub struct FakeAsset {
    pub id: Uuid,
    pub video: bool,
    pub taken: &'static str,
    /// `(id, name, hidden)`
    pub people: Vec<(Uuid, Option<&'static str>, bool)>,
    /// Someone else's upload, seen through a shared album.
    pub theirs: bool,
}

#[derive(Default)]
pub struct Library {
    /// API key to its permissions.
    pub keys: HashMap<String, Vec<&'static str>>,
    pub albums: Vec<(Uuid, &'static str, Vec<Uuid>)>,
    pub assets: Vec<FakeAsset>,
    /// `(tag id, full path, tagged assets)`
    pub tags: Vec<(Uuid, &'static str, Vec<Uuid>)>,
    pub broken: bool,
    /// Trashed assets; like Immich's filtered search, the fake still returns them.
    pub trashed: Vec<Uuid>,
    /// `(original, compatible copy)` bytes, for assets that need to be real files.
    pub files: HashMap<Uuid, (Vec<u8>, Vec<u8>)>,
}

pub type Shared = Arc<Mutex<Library>>;

type Reply = Result<Response, Response>;

fn refuse(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "message": message }))).into_response()
}

fn allow(library: &Library, headers: &HeaderMap, permission: &str) -> Result<(), Response> {
    let key = headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let granted = library
        .keys
        .get(key)
        .ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, "Invalid API key"))?;
    if granted.contains(&permission) {
        Ok(())
    } else {
        Err(refuse(
            StatusCode::FORBIDDEN,
            &format!("Missing required permission: {permission}"),
        ))
    }
}

async fn api_key(State(library): State<Shared>, headers: HeaderMap) -> Reply {
    let library = library.lock().unwrap();
    let key = headers["x-api-key"].to_str().unwrap();
    let permissions = library
        .keys
        .get(key)
        .ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, "Invalid API key"))?;
    Ok(Json(json!({ "name": "fake key", "permissions": permissions })).into_response())
}

async fn me(State(library): State<Shared>, headers: HeaderMap) -> Reply {
    allow(&library.lock().unwrap(), &headers, "user.read")?;
    Ok(Json(json!({ "name": "Fake Immich User" })).into_response())
}

async fn albums(State(library): State<Shared>, headers: HeaderMap) -> Reply {
    let library = library.lock().unwrap();
    allow(&library, &headers, "album.read")?;
    let albums: Vec<Value> = library
        .albums
        .iter()
        .map(|(id, name, assets)| {
            json!({ "id": id, "albumName": name, "assetCount": assets.len(), "shared": false })
        })
        .collect();
    Ok(Json(albums).into_response())
}

/// Returns two assets a page, whatever is asked, so that paging is exercised.
async fn search(
    State(library): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Reply {
    let library = library.lock().unwrap();
    allow(&library, &headers, "asset.read")?;
    if library.broken {
        return Err(refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "search is broken",
        ));
    }
    let wanted: Option<Vec<Uuid>> = body["filter"]["albumIds"]["any"].as_array().map(|ids| {
        ids.iter()
            .map(|v| v.as_str().unwrap().parse().unwrap())
            .collect()
    });
    let matching: Vec<&FakeAsset> = library
        .assets
        .iter()
        .filter(|asset| {
            wanted.as_ref().is_none_or(|albums| {
                library
                    .albums
                    .iter()
                    .any(|(id, _, members)| albums.contains(id) && members.contains(&asset.id))
            })
        })
        .collect();
    let start: usize = body["cursor"].as_str().map_or(0, |c| c.parse().unwrap());
    let items: Vec<Value> = matching
        .iter()
        .skip(start)
        .take(2)
        .map(|a| {
            let people: Vec<Value> = a
                .people
                .iter()
                .map(|(id, name, hidden)| json!({ "id": id, "name": name, "isHidden": hidden }))
                .collect();
            json!({
                "id": a.id,
                "ownerId": Uuid::from_u128(u128::from(a.theirs)),
                "type": if a.video { "VIDEO" } else { "IMAGE" },
                "originalFileName": format!("{}.{}", a.id, if a.video { "mp4" } else { "png" }),
                "originalMimeType": if a.video { "video/mp4" } else { "image/png" },
                "width": 1920,
                "height": 1080,
                "duration": if a.video { json!(31_000) } else { Value::Null },
                "localDateTime": a.taken,
                "updatedAt": a.taken,
                "thumbhash": null,
                "exifInfo": { "fileSizeInByte": 1234 },
                "people": people,
                "isTrashed": library.trashed.contains(&a.id),
                "visibility": "timeline",
            })
        })
        .collect();
    let next = (start + 2 < matching.len()).then(|| (start + 2).to_string());
    Ok(Json(json!({ "assets": { "items": items, "nextCursor": next } })).into_response())
}

async fn tags(State(library): State<Shared>, headers: HeaderMap) -> Reply {
    let library = library.lock().unwrap();
    allow(&library, &headers, "tag.read")?;
    let tags: Vec<Value> = library
        .tags
        .iter()
        .map(|(id, value, _)| json!({ "id": id, "value": value }))
        .collect();
    Ok(Json(tags).into_response())
}

async fn tags_for_assets(
    State(library): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Reply {
    let library = library.lock().unwrap();
    allow(&library, &headers, "tag.read")?;
    let wanted: Vec<Uuid> = serde_json::from_value(body["assetIds"].clone()).unwrap();
    // As Immich does: tags can only be read for your own assets.
    if library
        .assets
        .iter()
        .any(|a| a.theirs && wanted.contains(&a.id))
    {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            "Not found or no asset.update access",
        ));
    }
    let tagged: Vec<Value> = library
        .tags
        .iter()
        .map(|(id, _, assets)| {
            let assets: Vec<&Uuid> = assets.iter().filter(|a| wanted.contains(a)).collect();
            json!({ "tagId": id, "assetIds": assets })
        })
        .collect();
    Ok(Json(tagged).into_response())
}

/// A file that honours a single `bytes=a-b` range.
fn file(
    library: &Shared,
    headers: &HeaderMap,
    permission: &str,
    kind: &'static str,
    body: Vec<u8>,
) -> Reply {
    allow(&library.lock().unwrap(), headers, permission)?;
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok()?.strip_prefix("bytes=")?.split_once('-'))
        .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)));
    let base = [
        (header::CONTENT_TYPE, kind),
        (header::ACCEPT_RANGES, "bytes"),
    ];
    Ok(match range {
        // As Immich does.
        Some((from, _)) if from >= body.len() => refuse(StatusCode::NOT_FOUND, "Not Found"),
        Some((from, to)) => {
            let total = body.len();
            let to = to.min(total - 1);
            let range = [(header::CONTENT_RANGE, format!("bytes {from}-{to}/{total}"))];
            let part = body[from..=to].to_vec();
            (StatusCode::PARTIAL_CONTENT, base, range, part).into_response()
        }
        None => (base, body).into_response(),
    })
}

fn picture(library: &Shared, headers: &HeaderMap, permission: &str, body: String) -> Reply {
    allow(&library.lock().unwrap(), headers, permission)?;
    Ok(([(header::CONTENT_TYPE, "image/webp")], body).into_response())
}

pub fn router(library: Shared) -> Router {
    Router::new()
        .route("/api/api-keys/me", get(api_key))
        .route("/api/users/me", get(me))
        .route("/api/albums", get(albums))
        .route("/api/search/metadata", post(search))
        .route("/api/tags", get(tags))
        .route("/api/tags/assets/search", post(tags_for_assets))
        .route(
            "/api/people",
            get(|State(library): State<Shared>, headers: HeaderMap| async move {
                picture(&library, &headers, "person.read", "{}".into())
            }),
        )
        .route(
            "/api/assets/{id}/thumbnail",
            get(
                |State(library): State<Shared>, headers: HeaderMap, Path(id): Path<Uuid>| async move {
                    picture(&library, &headers, "asset.view", format!("thumbnail of {id}"))
                },
            ),
        )
        .route(
            "/api/assets/{id}/original",
            get(
                |State(library): State<Shared>, headers: HeaderMap, Path(id): Path<Uuid>| async move {
                    let body = match library.lock().unwrap().files.get(&id) {
                        Some(files) => files.0.clone(),
                        None => format!("original of {id}").into_bytes(),
                    };
                    file(&library, &headers, "asset.download", "video/quicktime", body)
                },
            ),
        )
        .route(
            "/api/assets/{id}/video/playback",
            get(
                |State(library): State<Shared>, headers: HeaderMap, Path(id): Path<Uuid>| async move {
                    let body = match library.lock().unwrap().files.get(&id) {
                        Some(files) => files.1.clone(),
                        None => format!("playback of {id}").into_bytes(),
                    };
                    file(&library, &headers, "asset.view", "video/mp4", body)
                },
            ),
        )
        .route(
            "/api/people/{id}/thumbnail",
            get(|State(library): State<Shared>, headers: HeaderMap| async move {
                picture(&library, &headers, "person.read", "a face".into())
            }),
        )
        .with_state(library)
}
