//! Immich API client. Phase 1 only needs to know that the server is there.

use anyhow::{Context, Result, bail};
use serde::Deserialize;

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
    Ok(format!("{}.{}.{}", v.major, v.minor, v.patch))
}
