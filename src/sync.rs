//! Copies each linked account's library metadata from Immich into PostgreSQL.
//!
//! Every instance runs a worker. An account is claimed with a time-limited lease
//! (`FOR UPDATE SKIP LOCKED`), so only one instance syncs it, and a crashed one is taken over.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::{
    App, AppState,
    immich::{Asset, Immich, Tag, TaggedAssets},
    tunables::keys,
};

const LEASE_SECONDS: i32 = 120;
const HEARTBEAT: Duration = Duration::from_secs(30);
const IDLE: Duration = Duration::from_secs(5);

struct Claim {
    user: Uuid,
    sealed_key: String,
    generation: i64,
}

/// Runs until the process exits.
pub async fn run(app: AppState) {
    loop {
        match sync_next(&app).await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(e) => error!("sync worker: {e:#}"),
        }
        tokio::select! {
            () = app.sync_wake.notified() => {}
            () = tokio::time::sleep(IDLE) => {}
        }
    }
}

/// Syncs one account that is due. Returns whether there was one.
pub async fn sync_next(app: &App) -> Result<bool> {
    let tunables = app.tunables.snapshot();
    if !tunables.is_configured() {
        return Ok(false);
    }
    let interval = tunables
        .integer(keys::SYNC_INTERVAL_MINUTES)
        .unwrap_or(15)
        .clamp(1, 60 * 24 * 7);
    let row: Option<(Uuid, String, i64)> = sqlx::query_as(
        "UPDATE immich_accounts SET
             sync_lease_until = now() + make_interval(secs => $2),
             sync_started_at = now(),
             sync_requested_at = NULL
         WHERE user_id = (
             SELECT user_id FROM immich_accounts
             WHERE (sync_lease_until IS NULL OR sync_lease_until < now())
               AND (sync_requested_at IS NOT NULL
                    OR sync_started_at IS NULL
                    OR sync_started_at < now() - make_interval(mins => $1))
             ORDER BY sync_requested_at NULLS LAST, sync_started_at NULLS FIRST
             LIMIT 1
             FOR UPDATE SKIP LOCKED)
         RETURNING user_id, api_key, generation",
    )
    .bind(interval as i32)
    .bind(f64::from(LEASE_SECONDS))
    .fetch_optional(&app.db)
    .await?;
    let Some((user, sealed_key, generation)) = row else {
        return Ok(false);
    };
    let claim = Claim {
        user,
        sealed_key,
        generation,
    };

    let started = Instant::now();
    let result = tokio::select! {
        result = sync_account(app, &claim) => result,
        never = keep_lease(app, claim.user) => never,
    };
    metrics::histogram!("igg_sync_duration_seconds").record(started.elapsed().as_secs_f64());
    let failure = match result {
        Ok(assets) => {
            metrics::counter!("igg_sync_runs_total", "result" => "ok").increment(1);
            info!(
                "synced {assets} assets for user {} in {:.1?}",
                claim.user,
                started.elapsed()
            );
            None
        }
        Err(e) => {
            metrics::counter!("igg_sync_runs_total", "result" => "error").increment(1);
            warn!("sync failed for user {}: {e:#}", claim.user);
            // Shown to the user; the previous library stays.
            Some(format!("{e:#}"))
        }
    };
    sqlx::query(
        "UPDATE immich_accounts SET
             sync_lease_until = NULL,
             sync_error = $2,
             synced_at = CASE WHEN $2 IS NULL THEN now() ELSE synced_at END
         WHERE user_id = $1",
    )
    .bind(claim.user)
    .bind(failure)
    .execute(&app.db)
    .await?;
    Ok(true)
}

/// Never returns; dropped when the sync finishes.
async fn keep_lease(app: &App, user: Uuid) -> ! {
    loop {
        tokio::time::sleep(HEARTBEAT).await;
        let renewed = sqlx::query(
            "UPDATE immich_accounts SET sync_lease_until = now() + make_interval(secs => $2)
             WHERE user_id = $1",
        )
        .bind(user)
        .bind(f64::from(LEASE_SECONDS))
        .execute(&app.db)
        .await;
        if let Err(e) = renewed {
            warn!("could not renew the sync lease: {e}");
        }
    }
}

/// The game a tag stands for: the first level below the root tag.
fn game_of<'a>(tag: &'a str, root: &str) -> Option<&'a str> {
    let rest = tag
        .strip_prefix(root.trim_matches('/'))?
        .strip_prefix('/')?;
    rest.split('/').next().filter(|name| !name.is_empty())
}

/// `(asset, game)` pairs, without duplicates.
fn games(tags: &[Tag], tagged: &[TaggedAssets], root: &str) -> Vec<(Uuid, String)> {
    let names: HashMap<Uuid, &str> = tags
        .iter()
        .filter_map(|t| Some((t.id, game_of(&t.value, root)?)))
        .collect();
    let pairs: HashSet<(Uuid, &str)> = tagged
        .iter()
        .filter_map(|t| Some((names.get(&t.tag_id)?, &t.asset_ids)))
        .flat_map(|(name, assets)| assets.iter().map(move |asset| (*asset, *name)))
        .collect();
    pairs
        .into_iter()
        .map(|(asset, name)| (asset, name.to_owned()))
        .collect()
}

async fn sync_account(app: &App, claim: &Claim) -> Result<usize> {
    let tunables = app.tunables.snapshot();
    let base = tunables.string(keys::IMMICH_URL);
    let key = app
        .secrets
        .open(&format!("immich_api_key:{}", claim.user), &claim.sealed_key)?;
    let immich = Immich::new(&app.http, &base, &key);

    let selected: Vec<(Uuid,)> =
        sqlx::query_as("SELECT album_id FROM immich_albums WHERE user_id = $1")
            .bind(claim.user)
            .fetch_all(&app.db)
            .await?;
    // An album that was deleted or unshared would make the search fail.
    let visible: HashSet<Uuid> = immich.albums().await?.iter().map(|a| a.id).collect();
    let albums: Vec<Uuid> = selected
        .into_iter()
        .map(|(id,)| id)
        .filter(|id| visible.contains(id))
        .collect();

    let assets = immich.album_assets(&albums).await?;
    let ids: Vec<Uuid> = assets.iter().map(|a| a.id).collect();
    let games = if ids.is_empty() {
        Vec::new()
    } else {
        games(
            &immich.tags().await?,
            &immich.tags_for(&ids).await?,
            &tunables.string(keys::GAME_TAG_ROOT),
        )
    };
    store(app, claim, &assets, &games).await?;
    Ok(assets.len())
}

/// Replaces the user's library in one transaction, so readers never see half of it.
async fn store(app: &App, claim: &Claim, assets: &[Asset], games: &[(Uuid, String)]) -> Result<()> {
    let mut tx = app.db.begin().await?;
    let current: Option<(i64,)> =
        sqlx::query_as("SELECT generation FROM immich_accounts WHERE user_id = $1 FOR UPDATE")
            .bind(claim.user)
            .fetch_optional(&mut *tx)
            .await?;
    if current != Some((claim.generation,)) {
        // Unlinked or changed meanwhile; a newer request is already queued.
        return Ok(());
    }

    let media: Vec<&Asset> = assets
        .iter()
        .filter(|a| matches!(a.kind.as_str(), "IMAGE" | "VIDEO"))
        .collect();
    let ids: Vec<Uuid> = media.iter().map(|a| a.id).collect();

    for table in ["asset_games", "asset_people", "people"] {
        let statement = match table {
            "asset_games" => "DELETE FROM asset_games WHERE user_id = $1",
            "asset_people" => "DELETE FROM asset_people WHERE user_id = $1",
            _ => "DELETE FROM people WHERE user_id = $1",
        };
        sqlx::query(statement)
            .bind(claim.user)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("DELETE FROM assets WHERE user_id = $1 AND NOT (asset_id = ANY($2))")
        .bind(claim.user)
        .bind(&ids)
        .execute(&mut *tx)
        .await?;

    sqlx::query(
        "INSERT INTO assets (user_id, asset_id, kind, file_name, mime_type, width, height,
                             duration_ms, size_bytes, taken_at, thumbhash, version)
         SELECT $1, * FROM UNNEST(
             $2::uuid[], $3::text[], $4::text[], $5::text[], $6::int[], $7::int[],
             $8::bigint[], $9::bigint[], $10::timestamptz[], $11::text[], $12::text[])
         ON CONFLICT (user_id, asset_id) DO UPDATE SET
             kind = excluded.kind, file_name = excluded.file_name,
             mime_type = excluded.mime_type, width = excluded.width, height = excluded.height,
             duration_ms = excluded.duration_ms, size_bytes = excluded.size_bytes,
             taken_at = excluded.taken_at, thumbhash = excluded.thumbhash,
             version = excluded.version, h264 = NULL, copy_bytes = NULL
         WHERE assets.version <> excluded.version",
    )
    .bind(claim.user)
    .bind(&ids)
    .bind(
        media
            .iter()
            .map(|a| a.kind.to_lowercase())
            .collect::<Vec<_>>(),
    )
    .bind(
        media
            .iter()
            .map(|a| a.original_file_name.as_str())
            .collect::<Vec<_>>(),
    )
    .bind(
        media
            .iter()
            .map(|a| a.original_mime_type.as_deref())
            .collect::<Vec<_>>(),
    )
    .bind(media.iter().map(|a| a.width).collect::<Vec<_>>())
    .bind(media.iter().map(|a| a.height).collect::<Vec<_>>())
    .bind(media.iter().map(|a| a.duration).collect::<Vec<_>>())
    .bind(
        media
            .iter()
            .map(|a| a.exif_info.as_ref().and_then(|e| e.file_size_in_byte))
            .collect::<Vec<_>>(),
    )
    .bind(
        media
            .iter()
            .map(|a| a.local_date_time.as_str())
            .collect::<Vec<_>>(),
    )
    .bind(
        media
            .iter()
            .map(|a| a.thumbhash.as_deref())
            .collect::<Vec<_>>(),
    )
    .bind(
        media
            .iter()
            .map(|a| a.updated_at.as_str())
            .collect::<Vec<_>>(),
    )
    .execute(&mut *tx)
    .await
    .context("storing assets")?;

    let known: HashSet<Uuid> = ids.iter().copied().collect();
    let (game_assets, game_names): (Vec<Uuid>, Vec<&str>) = games
        .iter()
        .filter(|(asset, _)| known.contains(asset))
        .map(|(asset, name)| (*asset, name.as_str()))
        .unzip();
    sqlx::query(
        "INSERT INTO asset_games (user_id, asset_id, game)
         SELECT $1, * FROM UNNEST($2::uuid[], $3::text[])",
    )
    .bind(claim.user)
    .bind(game_assets)
    .bind(game_names)
    .execute(&mut *tx)
    .await?;

    // Unnamed and hidden faces are not people anyone would filter by.
    let mut names: HashMap<Uuid, &str> = HashMap::new();
    let mut appearances: HashSet<(Uuid, Uuid)> = HashSet::new();
    for asset in &media {
        for person in asset.people.iter().filter(|p| !p.is_hidden) {
            if let Some(name) = person.name.as_deref().filter(|n| !n.is_empty()) {
                names.insert(person.id, name);
                appearances.insert((asset.id, person.id));
            }
        }
    }
    let (people_ids, people_names): (Vec<Uuid>, Vec<&str>) = names.into_iter().unzip();
    sqlx::query(
        "INSERT INTO people (user_id, person_id, name)
         SELECT $1, * FROM UNNEST($2::uuid[], $3::text[])",
    )
    .bind(claim.user)
    .bind(people_ids)
    .bind(people_names)
    .execute(&mut *tx)
    .await?;
    let (in_assets, who): (Vec<Uuid>, Vec<Uuid>) = appearances.into_iter().unzip();
    sqlx::query(
        "INSERT INTO asset_people (user_id, asset_id, person_id)
         SELECT $1, * FROM UNNEST($2::uuid[], $3::uuid[])",
    )
    .bind(claim.user)
    .bind(in_assets)
    .bind(who)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_are_the_children_of_the_root_tag() {
        let root = "Video Games";
        assert_eq!(game_of("Video Games/Halo 3", root), Some("Halo 3"));
        assert_eq!(game_of("Video Games/Halo 3/Forge", root), Some("Halo 3"));
        assert_eq!(
            game_of("Video Games/Halo 3", "/Video Games/"),
            Some("Halo 3")
        );
        for other in [
            "Video Games",
            "Video Gamesx/Halo",
            "People/Ada",
            "Video Games/",
        ] {
            assert_eq!(game_of(other, root), None, "{other}");
        }
    }
}
