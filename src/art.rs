//! Cover art for game names from SteamGridDB and IGDB, looked up in the background and kept in
//! the database.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use reqwest::StatusCode;
use serde::Deserialize;
use tracing::warn;
use url::Url;

use crate::{
    App, AppState,
    oidc::digest,
    tunables::{Snapshot, keys},
};

pub const STEAMGRIDDB: &str = "steamgriddb";
pub const IGDB: &str = "igdb";

/// Both allow about four requests a second.
const PACE: Duration = Duration::from_millis(600);
const IDLE: Duration = Duration::from_secs(10);
const BACKOFF: Duration = Duration::from_secs(60);

/// The IGDB access token, reused until it expires or the credentials change.
#[derive(Default)]
pub struct Tokens(tokio::sync::Mutex<Option<Token>>);

struct Token {
    credentials: String,
    value: String,
    expires: Instant,
}

/// The sources whose credentials are set.
pub fn sources(tunables: &Snapshot) -> Vec<&'static str> {
    let set = |key| tunables.get(key).is_some();
    let mut sources = Vec::new();
    if set(keys::STEAMGRIDDB_API_KEY) {
        sources.push(STEAMGRIDDB);
    }
    if set(keys::IGDB_CLIENT_ID) && set(keys::IGDB_CLIENT_SECRET) {
        sources.push(IGDB);
    }
    sources
}

/// Addresses are not settings anyone needs; tests replace them through the `tunables` table.
/// Read from the live settings, as candidates being tested hold only the declared ones.
fn endpoint(app: &App, key: &str, default: &str) -> String {
    app.tunables
        .snapshot()
        .get(key)
        .unwrap_or(default)
        .to_owned()
}

struct Candidate {
    names: Vec<String>,
    year: Option<i64>,
    popularity: i64,
}

fn year_of(timestamp: Option<i64>) -> Option<i64> {
    timestamp.map(|seconds| 1970 + seconds / 31_556_952)
}

fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The candidate a tag means: one with that name (the best known, if several), else the first
/// whose name has every word of it. Nothing is better than the wrong game's picture.
fn pick(wanted: &str, candidates: &[Candidate]) -> Option<usize> {
    let squash = |name: &str| words(name).concat();
    let exact = squash(wanted);
    let same = |c: &Candidate| {
        c.names.iter().any(|name| {
            let name = squash(name);
            name == exact || c.year.is_some_and(|year| format!("{name}{year}") == exact)
        })
    };
    let wanted = words(wanted);
    (0..candidates.len())
        .rev()
        .filter(|&i| same(&candidates[i]))
        .max_by_key(|&i| candidates[i].popularity)
        .or_else(|| {
            candidates.iter().position(|c| {
                c.names.iter().any(|name| {
                    let name = words(name);
                    wanted.iter().all(|word| name.contains(word))
                })
            })
        })
}

/// What to search for: without a trailing note such as `(NTE)`, then also without a year.
fn terms(game: &str) -> (String, Option<String>) {
    let name = match game.trim().rsplit_once(" (") {
        Some((name, note))
            if note.ends_with(')') && !note.starts_with(|c: char| c.is_ascii_digit()) =>
        {
            name
        }
        _ => game.trim(),
    };
    let shorter = name.rsplit_once(' ').and_then(|(rest, last)| {
        let year: i32 = last.trim_matches(['(', ')']).parse().ok()?;
        (1970..=2035).contains(&year).then(|| rest.to_owned())
    });
    (name.to_owned(), shorter)
}

#[derive(Deserialize)]
struct Reply<T> {
    data: T,
}

#[derive(Deserialize)]
struct GridGame {
    id: u64,
    name: String,
    release_date: Option<i64>,
}

#[derive(Deserialize)]
struct Grid {
    url: String,
    thumb: Option<String>,
}

/// `None` when SteamGridDB has no such thing.
async fn grid_get<T: serde::de::DeserializeOwned>(
    app: &App,
    tunables: &Snapshot,
    path: &[&str],
    query: &[(&str, &str)],
) -> Result<Option<T>> {
    let base = endpoint(
        app,
        "STEAMGRIDDB_API_URL",
        "https://www.steamgriddb.com/api/v2",
    );
    let mut url = Url::parse(&base)?;
    url.path_segments_mut()
        .map_err(|()| anyhow!("invalid SteamGridDB URL"))?
        .extend(path);
    let response = app
        .http
        .get(url)
        .query(query)
        .bearer_auth(tunables.string(keys::STEAMGRIDDB_API_KEY))
        .send()
        .await?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let reply: Reply<T> = response.error_for_status()?.json().await?;
    Ok(Some(reply.data))
}

async fn steamgriddb(app: &App, tunables: &Snapshot, game: &str) -> Result<Option<String>> {
    let (name, shorter) = terms(game);
    for term in [Some(&name), shorter.as_ref()].into_iter().flatten() {
        let found: Vec<GridGame> = grid_get(app, tunables, &["search", "autocomplete", term], &[])
            .await?
            .unwrap_or_default();
        let candidates: Vec<Candidate> = found
            .iter()
            .map(|g| Candidate {
                names: vec![g.name.clone()],
                year: year_of(g.release_date),
                popularity: 0,
            })
            .collect();
        let Some(best) = pick(&name, &candidates) else {
            continue;
        };
        let id = found[best].id.to_string();
        // Upright covers, the still and harmless ones; the best rated comes first.
        let filter = [
            ("dimensions", "600x900"),
            ("types", "static"),
            ("nsfw", "false"),
            ("humor", "false"),
        ];
        let grids: Option<Vec<Grid>> =
            grid_get(app, tunables, &["grids", "game", &id], &filter).await?;
        return Ok(grids
            .and_then(|grids| grids.into_iter().next())
            .map(|grid| grid.thumb.unwrap_or(grid.url)));
    }
    Ok(None)
}

async fn igdb_token(app: &App, tunables: &Snapshot) -> Result<String> {
    let id = tunables.string(keys::IGDB_CLIENT_ID);
    let secret = tunables.string(keys::IGDB_CLIENT_SECRET);
    let credentials = digest(&format!("{id}\n{secret}"));
    let mut held = app.art_tokens.0.lock().await;
    if let Some(token) = held.as_ref()
        && token.credentials == credentials
        && token.expires > Instant::now()
    {
        return Ok(token.value.clone());
    }
    #[derive(Deserialize)]
    struct Granted {
        access_token: String,
        expires_in: u64,
    }
    let url = endpoint(app, "IGDB_TOKEN_URL", "https://id.twitch.tv/oauth2/token");
    // In the body, so that the secret is never part of an address that could be logged.
    let granted: Granted = app
        .http
        .post(url)
        .form(&[
            ("client_id", id.as_str()),
            ("client_secret", secret.as_str()),
            ("grant_type", "client_credentials"),
        ])
        .send()
        .await?
        .error_for_status()
        .context("Twitch refused the client ID and secret")?
        .json()
        .await?;
    *held = Some(Token {
        credentials,
        value: granted.access_token.clone(),
        expires: Instant::now() + Duration::from_secs(granted.expires_in.saturating_sub(60)),
    });
    Ok(granted.access_token)
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct Cover {
    image_id: String,
}

#[derive(Deserialize)]
struct IgdbGame {
    name: String,
    #[serde(default)]
    alternative_names: Vec<Named>,
    cover: Cover,
    #[serde(default)]
    total_rating_count: i64,
    first_release_date: Option<i64>,
}

async fn igdb(app: &App, tunables: &Snapshot, game: &str) -> Result<Option<String>> {
    let token = igdb_token(app, tunables).await?;
    let base = endpoint(app, "IGDB_API_URL", "https://api.igdb.com/v4");
    let (name, shorter) = terms(game);
    for term in [Some(&name), shorter.as_ref()].into_iter().flatten() {
        let query = format!(
            "search \"{}\"; fields name,alternative_names.name,cover.image_id,total_rating_count,\
             first_release_date; where cover != null & version_parent = null; limit 25;",
            term.replace(['"', '\\'], " ")
        );
        let found: Vec<IgdbGame> = app
            .http
            .post(format!("{base}/games"))
            .header("client-id", tunables.string(keys::IGDB_CLIENT_ID))
            .bearer_auth(&token)
            .body(query)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let candidates: Vec<Candidate> = found
            .iter()
            .map(|g| Candidate {
                names: std::iter::once(&g.name)
                    .chain(g.alternative_names.iter().map(|a| &a.name))
                    .cloned()
                    .collect(),
                year: year_of(g.first_release_date),
                popularity: g.total_rating_count,
            })
            .collect();
        if let Some(best) = pick(&name, &candidates) {
            return Ok(Some(format!(
                "https://images.igdb.com/igdb/image/upload/t_cover_big_2x/{}.jpg",
                found[best].cover.image_id
            )));
        }
    }
    Ok(None)
}

/// Whether the credentials for `source` work.
pub async fn check(app: &App, tunables: &Snapshot, source: &str) -> Result<String> {
    if source == IGDB {
        igdb_token(app, tunables).await?;
    } else {
        grid_get::<Vec<GridGame>>(app, tunables, &["search", "autocomplete", "halo"], &[]).await?;
    }
    Ok("Credentials accepted".to_owned())
}

/// Takes a game that has not been looked up, or not for a while, so that one instance does it.
async fn claim(app: &App, source: &str) -> Result<Option<String>, sqlx::Error> {
    let row: Option<(String,)> = sqlx::query_as(
        "INSERT INTO game_art (source, game)
         SELECT $1, lower(g.game) FROM asset_games g
         LEFT JOIN game_art art ON art.source = $1 AND art.game = lower(g.game)
         WHERE art.game IS NULL OR art.checked_at < now() - CASE
             WHEN art.url IS NULL THEN interval '1 day' ELSE interval '30 days' END
         ORDER BY random() LIMIT 1
         ON CONFLICT (source, game) DO UPDATE SET checked_at = now()
             WHERE game_art.checked_at < now() - interval '1 minute'
         RETURNING game",
    )
    .bind(source)
    .fetch_optional(&app.db)
    .await?;
    Ok(row.map(|(game,)| game))
}

/// Looks up one game at each source. Returns whether there was anything to do.
pub async fn fetch_next(app: &App) -> Result<bool> {
    let tunables = app.tunables.snapshot();
    let mut found_any = false;
    let mut failure = None;
    for source in sources(&tunables) {
        let Some(game) = claim(app, source).await? else {
            continue;
        };
        let found = match source {
            IGDB => igdb(app, &tunables, &game).await,
            _ => steamgriddb(app, &tunables, &game).await,
        };
        match found {
            Ok(url) => {
                sqlx::query(
                    "UPDATE game_art SET url = $3, checked_at = now()
                     WHERE source = $1 AND game = $2",
                )
                .bind(source)
                .bind(&game)
                .bind(url)
                .execute(&app.db)
                .await?;
                found_any = true;
            }
            Err(e) => {
                // Given back, to be tried again.
                sqlx::query("DELETE FROM game_art WHERE source = $1 AND game = $2 AND url IS NULL")
                    .bind(source)
                    .bind(&game)
                    .execute(&app.db)
                    .await?;
                failure = Some(e.context(format!("{source} lookup of {game:?} failed")));
            }
        }
    }
    match failure {
        // The other source still works, so carry on at the usual pace.
        Some(e) if found_any => warn!("game art: {e:#}"),
        Some(e) => return Err(e),
        None => {}
    }
    Ok(found_any)
}

/// Runs until the process exits.
pub async fn run(app: AppState) {
    loop {
        let wait = match fetch_next(&app).await {
            Ok(true) => PACE,
            Ok(false) => IDLE,
            Err(e) => {
                warn!("game art: {e:#}");
                BACKOFF
            }
        };
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(name: &str, year: i64, popularity: i64) -> Candidate {
        Candidate {
            names: vec![name.into()],
            year: Some(year),
            popularity,
        }
    }

    #[test]
    fn tags_are_matched_by_name() {
        let found = [
            game("Call of Duty: Modern Warfare", 2007, 900),
            game("Call of Duty: Modern Warfare", 2019, 500),
            game("Halo: Reach - Remix", 2012, 5),
            game("Halo: Reach", 2010, 800),
        ];
        assert_eq!(pick("Call of Duty: Modern Warfare", &found), Some(0));
        assert_eq!(pick("call of duty: modern warfare 2019", &found), Some(1));
        assert_eq!(pick("Halo Reach", &found), Some(3));
        // Every word present, but not an exact name.
        assert_eq!(pick("Modern Warfare", &found), Some(0));
        assert_eq!(pick("Desktop", &found), None);
    }

    #[test]
    fn the_pages_may_load_the_covers() {
        let policy = include_str!("../web/vite.config.ts");
        for host in ["cdn2.steamgriddb.com", "images.igdb.com"] {
            assert!(policy.contains(&format!("'https://{host}'")), "{host}");
        }
    }

    #[test]
    fn searches_drop_notes_and_years() {
        assert_eq!(
            terms("Neverness to Everness (NTE)"),
            ("Neverness to Everness".into(), None)
        );
        assert_eq!(
            terms("Modern Warfare 2019"),
            ("Modern Warfare 2019".into(), Some("Modern Warfare".into()))
        );
        assert_eq!(terms("Cyberpunk 2077"), ("Cyberpunk 2077".into(), None));
    }
}
