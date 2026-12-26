//! Reading the synced library. Every query is scoped to one user.

use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, QueryBuilder};
use uuid::Uuid;

use crate::extras::{self, Collection};

pub const MAX_PAGE: i64 = 200;
const DEFAULT_PAGE: i64 = 60;

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub game: Option<String>,
    pub untagged: bool,
    pub person: Option<Uuid>,
    #[serde(rename = "type")]
    pub kind: Option<Kind>,
    pub year: Option<i32>,
    pub collection: Option<Uuid>,
    pub order: Order,
    pub cursor: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Video,
}

#[derive(Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    #[default]
    Desc,
    Asc,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Item {
    pub id: Uuid,
    pub kind: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub duration_ms: Option<i64>,
    /// ISO 8601 wall-clock time of capture; format it in UTC.
    pub taken_at: String,
    pub thumbhash: Option<String>,
    pub version: String,
    pub games: Vec<String>,
    /// The owner's own name for it.
    pub title: Option<String>,
}

#[derive(Serialize)]
pub struct Page {
    pub items: Vec<Item>,
    pub next_cursor: Option<String>,
}

const ITEM_COLUMNS: &str = r#"a.asset_id AS id, a.kind, a.width, a.height, a.duration_ms,
    to_char(a.taken_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS taken_at,
    a.thumbhash, a.version,
    ARRAY(SELECT game FROM asset_games g
          WHERE g.user_id = a.user_id AND g.asset_id = a.asset_id ORDER BY game) AS games,
    (SELECT title FROM asset_titles t
     WHERE t.user_id = a.user_id AND t.asset_id = a.asset_id) AS title"#;

/// A cursor names the last item seen: `<taken_at>_<id>`.
fn parse_cursor(cursor: &str) -> Option<(&str, Uuid)> {
    let (time, id) = cursor.split_once('_')?;
    let valid_time = time.len() == 27
        && time
            .bytes()
            .all(|b| b.is_ascii_digit() || b"-:.TZ".contains(&b));
    Some((valid_time.then_some(time)?, id.parse().ok()?))
}

pub async fn assets(db: &PgPool, user: Uuid, filter: &Filter) -> Result<Page, sqlx::Error> {
    let limit = filter.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    let mut query: QueryBuilder<Postgres> = QueryBuilder::new("SELECT ");
    query.push(ITEM_COLUMNS);
    query
        .push(" FROM assets a WHERE a.user_id = ")
        .push_bind(user);
    if let Some(game) = &filter.game {
        query
            .push(
                " AND EXISTS (SELECT 1 FROM asset_games g WHERE g.user_id = a.user_id
                  AND g.asset_id = a.asset_id AND g.game = ",
            )
            .push_bind(game)
            .push(")");
    }
    if filter.untagged {
        query.push(
            " AND NOT EXISTS (SELECT 1 FROM asset_games g WHERE g.user_id = a.user_id
              AND g.asset_id = a.asset_id)",
        );
    }
    if let Some(person) = filter.person {
        query
            .push(
                " AND EXISTS (SELECT 1 FROM asset_people p WHERE p.user_id = a.user_id
                  AND p.asset_id = a.asset_id AND p.person_id = ",
            )
            .push_bind(person)
            .push(")");
    }
    if let Some(kind) = filter.kind {
        query.push(" AND a.kind = ").push_bind(match kind {
            Kind::Image => "image",
            Kind::Video => "video",
        });
    }
    if let Some(year) = filter.year.filter(|y| (1..=9999).contains(y)) {
        query
            .push(" AND a.taken_at >= make_timestamptz(")
            .push_bind(year)
            .push(", 1, 1, 0, 0, 0, 'UTC') AND a.taken_at < make_timestamptz(")
            .push_bind(year)
            .push(", 1, 1, 0, 0, 0, 'UTC') + interval '1 year'");
    }
    if let Some(collection) = filter.collection {
        query
            .push(
                " AND EXISTS (SELECT 1 FROM collection_items ci
                  JOIN collections c ON c.id = ci.collection_id
                  WHERE c.user_id = a.user_id AND ci.asset_id = a.asset_id AND c.id = ",
            )
            .push_bind(collection)
            .push(")");
    }
    let (after, direction) = match filter.order {
        Order::Desc => ("<", "DESC"),
        Order::Asc => (">", "ASC"),
    };
    if let Some((time, id)) = filter.cursor.as_deref().and_then(parse_cursor) {
        query
            .push(" AND (a.taken_at, a.asset_id) ")
            .push(after)
            .push(" (")
            .push_bind(time)
            .push("::timestamptz, ")
            .push_bind(id)
            .push(")");
    }
    query
        .push(" ORDER BY a.taken_at ")
        .push(direction)
        .push(", a.asset_id ")
        .push(direction)
        .push(" LIMIT ")
        .push_bind(limit + 1);

    let mut items: Vec<Item> = query.build_query_as().fetch_all(db).await?;
    let more = items.len() as i64 > limit;
    items.truncate(limit as usize);
    let next_cursor = more
        .then(|| items.last().map(|i| format!("{}_{}", i.taken_at, i.id)))
        .flatten();
    Ok(Page { items, next_cursor })
}

#[derive(Serialize)]
pub struct Named {
    pub id: Uuid,
    pub name: String,
}

#[derive(Serialize)]
pub struct Detail {
    #[serde(flatten)]
    pub item: Item,
    pub file_name: String,
    pub mime_type: Option<String>,
    pub size_bytes: Option<i64>,
    pub people: Vec<Named>,
    pub description: Option<String>,
    /// The collections that hold it.
    pub collections: Vec<Uuid>,
}

pub async fn asset(db: &PgPool, user: Uuid, id: Uuid) -> Result<Option<Detail>, sqlx::Error> {
    let mut query: QueryBuilder<Postgres> = QueryBuilder::new("SELECT ");
    query
        .push(ITEM_COLUMNS)
        .push(" FROM assets a WHERE a.user_id = ")
        .push_bind(user)
        .push(" AND a.asset_id = ")
        .push_bind(id);
    let Some(item) = query.build_query_as::<Item>().fetch_optional(db).await? else {
        return Ok(None);
    };
    let (file_name, mime_type, size_bytes): (String, Option<String>, Option<i64>) = sqlx::query_as(
        "SELECT file_name, mime_type, size_bytes FROM assets
             WHERE user_id = $1 AND asset_id = $2",
    )
    .bind(user)
    .bind(id)
    .fetch_one(db)
    .await?;
    let people: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT p.person_id, p.name FROM asset_people ap
         JOIN people p USING (user_id, person_id)
         WHERE ap.user_id = $1 AND ap.asset_id = $2 ORDER BY lower(p.name)",
    )
    .bind(user)
    .bind(id)
    .fetch_all(db)
    .await?;
    let (description, collections): (Option<String>, Vec<Uuid>) = sqlx::query_as(
        "SELECT (SELECT description FROM asset_titles WHERE user_id = $1 AND asset_id = $2),
                ARRAY(SELECT c.id FROM collection_items ci
                      JOIN collections c ON c.id = ci.collection_id
                      WHERE c.user_id = $1 AND ci.asset_id = $2)",
    )
    .bind(user)
    .bind(id)
    .fetch_one(db)
    .await?;
    Ok(Some(Detail {
        description,
        collections,
        item,
        file_name,
        mime_type,
        size_bytes,
        people: people
            .into_iter()
            .map(|(id, name)| Named { id, name })
            .collect(),
    }))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Game {
    pub name: String,
    pub count: i64,
    pub videos: i64,
    /// The newest item, used as the tile picture.
    pub cover_id: Uuid,
    pub cover_version: String,
    /// Cover art, where the source has it.
    pub steamgriddb: Option<String>,
    pub igdb: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct PersonCount {
    pub id: Uuid,
    pub name: String,
    pub count: i64,
}

#[derive(Serialize)]
pub struct Facets {
    pub images: i64,
    pub videos: i64,
    pub untagged: i64,
    pub games: Vec<Game>,
    pub people: Vec<PersonCount>,
    pub years: Vec<i32>,
    pub collections: Vec<Collection>,
    /// The cover art sources that are set up.
    pub art_sources: Vec<&'static str>,
}

pub async fn facets(db: &PgPool, user: Uuid) -> Result<Facets, sqlx::Error> {
    let (images, videos, untagged): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE kind = 'image'),
                count(*) FILTER (WHERE kind = 'video'),
                count(*) FILTER (WHERE NOT EXISTS (
                    SELECT 1 FROM asset_games g
                    WHERE g.user_id = a.user_id AND g.asset_id = a.asset_id))
         FROM assets a WHERE user_id = $1",
    )
    .bind(user)
    .fetch_one(db)
    .await?;
    let games = sqlx::query_as(
        "SELECT g.game AS name,
                count(*) AS count,
                count(*) FILTER (WHERE a.kind = 'video') AS videos,
                (array_agg(a.asset_id ORDER BY a.taken_at DESC, a.asset_id DESC))[1] AS cover_id,
                (array_agg(a.version ORDER BY a.taken_at DESC, a.asset_id DESC))[1] AS cover_version,
                (SELECT url FROM game_art
                 WHERE source = 'steamgriddb' AND game = lower(g.game)) AS steamgriddb,
                (SELECT url FROM game_art
                 WHERE source = 'igdb' AND game = lower(g.game)) AS igdb
         FROM asset_games g JOIN assets a USING (user_id, asset_id)
         WHERE g.user_id = $1
         GROUP BY g.game ORDER BY count(*) DESC, lower(g.game)",
    )
    .bind(user)
    .fetch_all(db)
    .await?;
    let people = sqlx::query_as(
        "SELECT p.person_id AS id, p.name, count(*) AS count
         FROM asset_people ap JOIN people p USING (user_id, person_id)
         WHERE ap.user_id = $1
         GROUP BY p.person_id, p.name ORDER BY count(*) DESC, lower(p.name)",
    )
    .bind(user)
    .fetch_all(db)
    .await?;
    let years: Vec<(i32,)> = sqlx::query_as(
        "SELECT DISTINCT extract(year FROM taken_at AT TIME ZONE 'UTC')::int AS year
         FROM assets WHERE user_id = $1 ORDER BY year DESC",
    )
    .bind(user)
    .fetch_all(db)
    .await?;
    Ok(Facets {
        images,
        videos,
        untagged,
        games,
        people,
        years: years.into_iter().map(|(y,)| y).collect(),
        collections: extras::collections(db, user).await?,
        art_sources: Vec::new(),
    })
}

/// Whether the user's library holds the asset (and so they may see its pictures).
pub async fn contains(db: &PgPool, user: Uuid, asset: Uuid) -> Result<bool, sqlx::Error> {
    let (found,): (bool,) =
        sqlx::query_as("SELECT EXISTS (SELECT 1 FROM assets WHERE user_id = $1 AND asset_id = $2)")
            .bind(user)
            .bind(asset)
            .fetch_one(db)
            .await?;
    Ok(found)
}

pub async fn has_person(db: &PgPool, user: Uuid, person: Uuid) -> Result<bool, sqlx::Error> {
    let (found,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM people WHERE user_id = $1 AND person_id = $2)",
    )
    .bind(user)
    .bind(person)
    .fetch_one(db)
    .await?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_are_validated() {
        let id = Uuid::nil();
        let good = format!("2026-12-22T00:28:36.000000Z_{id}");
        assert!(parse_cursor(&good).is_some());
        for bad in ["", "x_y", "2026-12-22_00000000-0000-0000-0000-000000000000"] {
            assert!(parse_cursor(bad).is_none(), "{bad}");
        }
    }
}
