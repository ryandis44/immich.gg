//! Immich API client (Immich 4.0+), used with each user's own API key.

use std::{collections::HashMap, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use reqwest::{Method, RequestBuilder, Response, StatusCode, header};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use uuid::Uuid;

/// Searches over large libraries take longer than the client's default timeout.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(90);
const PAGE_SIZE: u32 = 1000;
/// Limit of `/tags/assets/search`.
const TAG_BATCH: usize = 10_000;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Immich rejected the API key")]
    Unauthorized,
    #[error("the API key lacks a permission: {0}")]
    Forbidden(String),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

#[derive(Deserialize)]
pub struct ApiKey {
    pub name: String,
    pub permissions: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all(deserialize = "camelCase"))]
pub struct Album {
    pub id: Uuid,
    #[serde(rename(deserialize = "albumName"))]
    pub name: String,
    pub asset_count: u64,
    pub shared: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Exif {
    pub file_size_in_byte: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub id: Uuid,
    pub name: Option<String>,
    #[serde(default)]
    pub is_hidden: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub id: Uuid,
    pub owner_id: Uuid,
    #[serde(rename = "type")]
    pub kind: String,
    pub original_file_name: String,
    pub original_mime_type: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub duration: Option<i64>,
    pub local_date_time: String,
    pub updated_at: String,
    pub thumbhash: Option<String>,
    pub exif_info: Option<Exif>,
    #[serde(default)]
    pub people: Vec<Person>,
    #[serde(default)]
    pub is_trashed: bool,
    #[serde(default)]
    pub visibility: Option<String>,
}

impl Asset {
    /// Search by `filter` also returns what Immich's own views leave out.
    fn is_listed(&self) -> bool {
        !self.is_trashed && !matches!(self.visibility.as_deref(), Some("hidden" | "locked"))
    }
}

#[derive(Deserialize)]
struct Page {
    assets: PageAssets,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageAssets {
    items: Vec<Asset>,
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
pub struct Tag {
    pub id: Uuid,
    /// Full path, e.g. `Video Games/Rocket League`.
    pub value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaggedAssets {
    pub tag_id: Uuid,
    #[serde(default)]
    pub asset_ids: Vec<Uuid>,
}

/// Permissions immich.gg uses: name, whether it is required, and what for.
const PERMISSIONS: &[(&str, bool, &str)] = &[
    ("asset.read", true, "List your clips and screenshots"),
    ("asset.view", true, "Show thumbnails and previews"),
    ("asset.download", true, "Play and share originals"),
    ("album.read", true, "Choose which albums to include"),
    ("tag.read", true, "Sort by game"),
    ("person.read", true, "Sort by who is in it"),
    ("user.read", false, "Show which Immich account is linked"),
];

#[derive(Clone, Serialize, Deserialize)]
pub struct Permission {
    pub name: String,
    pub required: bool,
    pub granted: bool,
    pub purpose: String,
}

pub struct Immich<'a> {
    http: &'a reqwest::Client,
    base: &'a str,
    key: &'a str,
}

impl<'a> Immich<'a> {
    pub fn new(http: &'a reqwest::Client, base: &'a str, key: &'a str) -> Self {
        Self { http, base, key }
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http
            .request(method, format!("{}/api/{path}", self.base))
            .header("x-api-key", self.key)
    }

    async fn send(&self, request: RequestBuilder) -> Result<Response, Error> {
        let response = request.send().await.context("cannot reach Immich")?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        #[derive(Deserialize)]
        struct Body {
            message: Value,
        }
        let message = response
            .json::<Body>()
            .await
            .map(|b| {
                b.message
                    .as_str()
                    .map_or_else(|| b.message.to_string(), str::to_owned)
            })
            .unwrap_or_default();
        Err(match status {
            StatusCode::UNAUTHORIZED => Error::Unauthorized,
            StatusCode::FORBIDDEN => Error::Forbidden(message),
            _ => Error::Other(anyhow!("Immich answered {status}: {message}")),
        })
    }

    async fn json<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, Error> {
        let response = self.send(request).await?;
        Ok(response
            .json()
            .await
            .context("unexpected response from Immich")?)
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
        self.json(self.request(Method::GET, path)).await
    }

    /// Any key may ask about itself.
    pub async fn api_key(&self) -> Result<ApiKey, Error> {
        self.get("api-keys/me").await
    }

    pub async fn user_name(&self) -> Result<String, Error> {
        #[derive(Deserialize)]
        struct User {
            name: String,
        }
        Ok(self.get::<User>("users/me").await?.name)
    }

    pub async fn albums(&self) -> Result<Vec<Album>, Error> {
        self.get("albums").await
    }

    pub async fn tags(&self) -> Result<Vec<Tag>, Error> {
        self.get("tags").await
    }

    /// One page of a metadata search.
    async fn search(&self, body: &Value) -> Result<PageAssets, Error> {
        let request = self
            .request(Method::POST, "search/metadata")
            .timeout(SEARCH_TIMEOUT)
            .json(body);
        Ok(self.json::<Page>(request).await?.assets)
    }

    /// Every asset in any of the albums, with size and recognised people.
    pub async fn album_assets(&self, albums: &[Uuid]) -> Result<Vec<Asset>, Error> {
        let mut assets = Vec::new();
        if albums.is_empty() {
            return Ok(assets);
        }
        let mut body = json!({
            "filter": { "albumIds": { "any": albums } },
            "size": PAGE_SIZE,
            "withExif": true,
            "withPeople": true,
        });
        loop {
            let page = self.search(&body).await?;
            assets.extend(page.items.into_iter().filter(Asset::is_listed));
            match page.next_cursor {
                Some(cursor) => body["cursor"] = cursor.into(),
                None => return Ok(assets),
            }
        }
    }

    /// Immich only reads tags for the key owner's uploads, and refuses a request naming anyone
    /// else's. So each owner is asked about separately, and refusals leave those items untagged.
    pub async fn tags_for(&self, assets: &[Asset]) -> Result<Vec<TaggedAssets>, Error> {
        let mut owners: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for asset in assets {
            owners.entry(asset.owner_id).or_default().push(asset.id);
        }
        let mut tagged = Vec::new();
        for ids in owners.values() {
            for batch in ids.chunks(TAG_BATCH) {
                let request = self
                    .request(Method::POST, "tags/assets/search")
                    .timeout(SEARCH_TIMEOUT)
                    .json(&json!({ "assetIds": batch }));
                match self.json::<Vec<TaggedAssets>>(request).await {
                    Ok(found) => tagged.extend(found),
                    Err(Error::Other(e)) if e.to_string().contains("no asset.update access") => {
                        break;
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(tagged)
    }

    /// The raw response for a file, to be streamed on to the browser. Partial content and
    /// "range not satisfiable" are answers for the browser, not failures.
    pub async fn stream(
        &self,
        method: Method,
        path: &str,
        headers: header::HeaderMap,
    ) -> Result<Response, Error> {
        let request = self.request(method, path).headers(headers);
        let response = request.send().await.context("cannot reach Immich")?;
        match response.status() {
            status if status.is_success() => Ok(response),
            StatusCode::RANGE_NOT_SATISFIABLE => Ok(response),
            StatusCode::UNAUTHORIZED => Err(Error::Unauthorized),
            StatusCode::FORBIDDEN => Err(Error::Forbidden(path.to_owned())),
            status => Err(Error::Other(anyhow!("Immich answered {status} for {path}"))),
        }
    }

    /// Calls something that needs one permission. `Ok(None)` means it could not be tried.
    async fn probe(&self, permission: &str, asset: Option<Uuid>) -> Result<Option<()>, Error> {
        let get = |path: &str| self.request(Method::GET, path);
        let request = match (permission, asset) {
            ("asset.read", _) => self
                .request(Method::POST, "search/metadata")
                .json(&json!({ "size": 1 })),
            ("asset.view", Some(id)) => get(&format!("assets/{id}/thumbnail")),
            ("asset.download", Some(id)) => {
                get(&format!("assets/{id}/original")).header(header::RANGE, "bytes=0-0")
            }
            ("album.read", _) => get("albums"),
            ("tag.read", _) => get("tags"),
            ("person.read", _) => get("people?size=1"),
            ("user.read", _) => get("users/me"),
            _ => return Ok(None),
        };
        self.send(request).await?;
        Ok(Some(()))
    }

    /// Checks every permission immich.gg uses, by trying it and else by the key's own list.
    pub async fn check_permissions(&self) -> Result<(ApiKey, Vec<Permission>), Error> {
        let key = self.api_key().await?;
        // Some permissions can only be tried against an existing asset.
        let asset = self
            .search(&json!({ "size": 1 }))
            .await
            .ok()
            .and_then(|page| page.items.first().map(|a| a.id));
        let mut checks = Vec::new();
        for &(name, required, purpose) in PERMISSIONS {
            let listed = key.permissions.iter().any(|p| p == name || p == "all");
            let granted = match self.probe(name, asset).await {
                Ok(Some(())) => true,
                Err(Error::Forbidden(_)) => false,
                Err(Error::Unauthorized) => return Err(Error::Unauthorized),
                // Not tried, or failed for another reason (no thumbnail yet): trust the list.
                Ok(None) | Err(Error::Other(_)) => listed,
            };
            checks.push(Permission {
                name: name.to_owned(),
                required,
                granted,
                purpose: purpose.to_owned(),
            });
        }
        Ok((key, checks))
    }
}

#[derive(Deserialize)]
struct Ping {
    res: String,
}

#[derive(Deserialize)]
struct Version {
    major: u32,
    minor: u32,
    patch: u32,
}

/// Returns the server version of the Immich instance at `base`.
pub async fn check(http: &reqwest::Client, base: &str) -> Result<String> {
    let get = async |path: &str| {
        let url = format!("{base}/api/{path}");
        http.get(&url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .with_context(|| format!("cannot reach Immich at {url}"))
    };
    let ping: Ping = get("server/ping")
        .await?
        .json()
        .await
        .context("that URL does not look like Immich")?;
    if ping.res != "pong" {
        bail!("that URL does not look like Immich");
    }
    let v: Version = get("server/version")
        .await?
        .json()
        .await
        .context("unexpected version response from Immich")?;
    let version = format!("{}.{}.{}", v.major, v.minor, v.patch);
    if v.major < 4 {
        bail!("Immich {version} is too old; 4.0 or newer is needed");
    }
    Ok(version)
}
