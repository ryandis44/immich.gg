//! What embeds need to know about a video's files. Learnt once, kept with the asset until it
//! changes in Immich.

use std::time::Duration;

use anyhow::{Result, bail};
use reqwest::{Method, StatusCode, header};
use tracing::warn;
use uuid::Uuid;

use crate::{App, accounts, immich::Immich, mp4, tunables::keys};

/// Discord gives a link about ten seconds in total to build its preview.
const DEADLINE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Default)]
pub struct Format {
    /// The original is H.264 that plays as it is.
    pub h264: Option<bool>,
    /// Size of Immich's compatible copy (the original itself when it made none).
    pub copy_bytes: Option<i64>,
}

/// Reads a file from Immich in ranges.
struct Remote<'a> {
    immich: Immich<'a>,
    path: String,
    /// Learnt from the first answer. Immich answers 404 to a range that starts past the end.
    length: Option<u64>,
}

impl mp4::Source for Remote<'_> {
    async fn read(&mut self, from: u64, length: u64) -> Result<Vec<u8>> {
        if self.length.is_some_and(|total| from >= total) {
            return Ok(Vec::new());
        }
        let mut headers = header::HeaderMap::new();
        let range = format!("bytes={from}-{}", from + length - 1);
        headers.insert(header::RANGE, range.parse()?);
        let response = self.immich.stream(Method::GET, &self.path, headers).await?;
        self.length = response
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok()?.rsplit_once('/')?.1.parse().ok())
            .or(self.length);
        match response.status() {
            StatusCode::PARTIAL_CONTENT => Ok(response.bytes().await?.to_vec()),
            StatusCode::RANGE_NOT_SATISFIABLE => Ok(Vec::new()),
            // Anything else would be the whole file.
            status => bail!("Immich answered {status} to a range request"),
        }
    }
}

async fn read(app: &App, owner: Uuid, asset: Uuid) -> Result<Format> {
    let key = accounts::api_key(app, owner).await?;
    let base = app.tunables.snapshot().string(keys::IMMICH_URL);
    let immich = Immich::new(&app.media, &base, &key);
    let copy = immich
        .stream(
            Method::HEAD,
            &format!("assets/{asset}/video/playback"),
            Default::default(),
        )
        .await?;
    let copy_bytes = copy
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse().ok());
    let mut original = Remote {
        immich,
        path: format!("assets/{asset}/original"),
        length: None,
    };
    Ok(Format {
        h264: Some(mp4::is_h264(&mut original).await?),
        copy_bytes,
    })
}

/// The stored format, reading and storing it first if needed. Failing to find out is not an
/// error: the embed then plays it safe and the next request tries again.
pub async fn format(app: &App, owner: Uuid, asset: Uuid) -> Result<Format, sqlx::Error> {
    let stored: Option<(Option<bool>, Option<i64>)> = sqlx::query_as(
        "SELECT h264, copy_bytes FROM assets
         WHERE user_id = $1 AND asset_id = $2 AND kind = 'video'",
    )
    .bind(owner)
    .bind(asset)
    .fetch_optional(&app.db)
    .await?;
    let Some((h264, copy_bytes)) = stored else {
        return Ok(Format::default());
    };
    if h264.is_some() {
        return Ok(Format { h264, copy_bytes });
    }
    let format = match tokio::time::timeout(DEADLINE, read(app, owner, asset)).await {
        Ok(Ok(format)) => format,
        Ok(Err(e)) => {
            warn!("could not read the video format of {asset}: {e:#}");
            return Ok(Format::default());
        }
        Err(_) => {
            warn!("timed out reading the video format of {asset}");
            return Ok(Format::default());
        }
    };
    sqlx::query(
        "UPDATE assets SET h264 = $3, copy_bytes = $4 WHERE user_id = $1 AND asset_id = $2",
    )
    .bind(owner)
    .bind(asset)
    .bind(format.h264)
    .bind(format.copy_bytes)
    .execute(&app.db)
    .await?;
    Ok(format)
}
