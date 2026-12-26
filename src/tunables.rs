//! Tunables: persistent settings stored in the `tunables` table and held in memory, changeable
//! without a restart. Every instance reloads on `NOTIFY tunables_changed` (fired by a trigger, so
//! edits made with psql apply too).
//!
//! Effective value: `IGG_<KEY>` environment override, else database row, else built-in default.
//! Keys that have no definition here are still loaded and readable.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Duration,
};

use anyhow::Result;
use sqlx::{PgPool, postgres::PgListener};
use tracing::{error, info, warn};
use url::Url;

use crate::crypto::SecretBox;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Secret,
    Url,
    Int,
    Bool,
}

pub struct Definition {
    pub key: &'static str,
    pub kind: Kind,
    pub required: bool,
    pub default: Option<&'static str>,
    pub group: &'static str,
    pub label: &'static str,
    pub help: &'static str,
}

impl Definition {
    pub fn is_secret(&self) -> bool {
        self.kind == Kind::Secret
    }

    /// Validates a non-empty value and returns the form that gets stored.
    pub fn normalize(&self, value: &str) -> Result<String, String> {
        match self.kind {
            Kind::Secret => Ok(value.to_owned()),
            Kind::Text => Ok(value.trim().to_owned()),
            Kind::Url => {
                let value = value.trim().trim_end_matches('/');
                match Url::parse(value) {
                    Ok(url)
                        if matches!(url.scheme(), "http" | "https")
                            && url.host().is_some()
                            && url.query().is_none()
                            && url.fragment().is_none()
                            && url.username().is_empty()
                            && url.password().is_none() =>
                    {
                        Ok(value.to_owned())
                    }
                    _ => Err("must be an http(s) URL without query or credentials".into()),
                }
            }
            Kind::Int => parse_int(value.trim())
                .filter(|n| *n >= 0)
                .map(|n| n.to_string())
                .ok_or_else(|| "must be a non-negative whole number".into()),
            Kind::Bool => match value.trim().to_ascii_uppercase().as_str() {
                v @ ("TRUE" | "FALSE") => Ok(v.to_owned()),
                _ => Err("must be TRUE or FALSE".into()),
            },
        }
    }
}

macro_rules! definitions {
    ($($key:ident: $kind:ident, $required:literal, $default:expr, $group:literal, $label:literal, $help:literal;)*) => {
        pub mod keys {
            $(pub const $key: &str = stringify!($key);)*
        }
        pub const DEFINITIONS: &[Definition] = &[$(Definition {
            key: keys::$key,
            kind: Kind::$kind,
            required: $required,
            default: $default,
            group: $group,
            label: $label,
            help: $help,
        },)*];
    };
}

definitions! {
    KEYCLOAK_URL: Url, true, None, "Keycloak", "Keycloak URL",
        "Public base URL your browser uses, e.g. https://sso.example.com";
    KEYCLOAK_REALM: Text, true, None, "Keycloak", "Realm",
        "Name of the realm";
    KEYCLOAK_CLIENT_ID: Text, true, None, "Keycloak", "Client ID",
        "Confidential OpenID Connect client with the standard flow enabled";
    KEYCLOAK_CLIENT_SECRET: Secret, true, None, "Keycloak", "Client secret",
        "From the client's Credentials tab";
    KEYCLOAK_INTERNAL_URL: Url, false, None, "Keycloak", "Internal URL",
        "Optional URL the server uses to reach Keycloak, if it differs from the public one";
    KEYCLOAK_ROLE_CLAIM: Text, true, Some("immichgg_role"), "Keycloak", "Role claim",
        "ID token claim whose value is admin or user";
    VALKEY_HOST: Text, true, None, "Valkey", "Host",
        "Hostname of Valkey (or Redis)";
    VALKEY_PORT: Int, true, Some("6379"), "Valkey", "Port",
        "";
    VALKEY_USERNAME: Text, false, None, "Valkey", "Username",
        "Optional ACL user";
    VALKEY_PASSWORD: Secret, false, None, "Valkey", "Password",
        "Optional";
    VALKEY_TLS: Bool, true, Some("FALSE"), "Valkey", "Use TLS",
        "";
    VALKEY_DATABASE: Int, true, Some("0"), "Valkey", "Database number",
        "";
    VALKEY_KEY_PREFIX: Text, true, Some("igg:"), "Valkey", "Key prefix",
        "Namespace for every key this application writes";
    IMMICH_URL: Url, true, None, "Immich", "Immich URL",
        "URL the server uses to reach Immich, without /api";
    GAME_TAG_ROOT: Text, true, Some("Video Games"), "Library", "Game tag",
        "Immich tag whose children are game names, e.g. Video Games/Rocket League";
    SYNC_INTERVAL_MINUTES: Int, true, Some("15"), "Library", "Sync every (minutes)",
        "How often libraries are refreshed from Immich";
    PUBLIC_URL: Url, false, None, "Sharing", "Public URL",
        "Address used in share links, e.g. https://gg.example.com; empty uses the one you are on";
    EMBED_MAX_ORIGINAL_MB: Int, true, Some("500"), "Sharing", "Largest original to embed (MiB)",
        "Discord embeds bigger videos, and ones that are not H.264, using Immich's copy; 0 always uses the copy";
    STEAMGRIDDB_API_KEY: Secret, false, None, "SteamGridDB", "API key",
        "Cover art on the Games page; create a key in your preferences on steamgriddb.com";
    IGDB_CLIENT_ID: Text, false, None, "IGDB", "Client ID",
        "Cover art from IGDB, using an application registered at dev.twitch.tv";
    IGDB_CLIENT_SECRET: Secret, false, None, "IGDB", "Client secret",
        "From the same application";
    SESSION_MAX_HOURS: Int, true, Some("720"), "Sessions", "Maximum session length (hours)",
        "Sessions also end when Keycloak stops refreshing them";
}

pub fn definition(key: &str) -> Option<&'static Definition> {
    DEFINITIONS.iter().find(|d| d.key == key)
}

/// Accepts decimal and `0x` hexadecimal.
fn parse_int(value: &str) -> Option<i64> {
    match value.strip_prefix("0x") {
        Some(hex) => i64::from_str_radix(hex, 16).ok(),
        None => value.parse().ok(),
    }
}

/// An immutable view of the effective values.
#[derive(Default, Clone)]
pub struct Snapshot(HashMap<String, String>);

impl Snapshot {
    pub fn build(stored: HashMap<String, String>, overrides: &HashMap<String, String>) -> Snapshot {
        let mut values: HashMap<String, String> = DEFINITIONS
            .iter()
            .filter_map(|d| Some((d.key.to_owned(), d.default?.to_owned())))
            .collect();
        values.extend(stored.into_iter().filter(|(_, v)| !v.is_empty()));
        values.extend(overrides.clone());
        Snapshot(values)
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    pub fn string(&self, key: &str) -> String {
        self.get(key).unwrap_or_default().to_owned()
    }

    pub fn boolean(&self, key: &str) -> bool {
        self.get(key)
            .is_some_and(|v| v.eq_ignore_ascii_case("TRUE"))
    }

    pub fn integer(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(parse_int)
    }

    pub fn missing_required(&self) -> Vec<&'static str> {
        DEFINITIONS
            .iter()
            .filter(|d| d.required && self.get(d.key).is_none())
            .map(|d| d.key)
            .collect()
    }

    pub fn is_configured(&self) -> bool {
        self.missing_required().is_empty()
    }
}

pub struct Tunables {
    db: PgPool,
    secrets: SecretBox,
    overrides: HashMap<String, String>,
    current: RwLock<Arc<Snapshot>>,
    reload: tokio::sync::Mutex<()>,
}

impl Tunables {
    pub async fn load(
        db: PgPool,
        secrets: SecretBox,
        overrides: HashMap<String, String>,
    ) -> Result<Self> {
        let tunables = Self {
            db,
            secrets,
            overrides,
            current: RwLock::default(),
            reload: tokio::sync::Mutex::new(()),
        };
        tunables.refresh().await?;
        Ok(tunables)
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.current.read().expect("tunables lock poisoned").clone()
    }

    pub fn is_locked(&self, key: &str) -> bool {
        self.overrides.contains_key(key)
    }

    pub fn overrides(&self) -> &HashMap<String, String> {
        &self.overrides
    }

    /// Reloads from the database. On failure the previous values stay in place.
    pub async fn refresh(&self) -> Result<()> {
        let _serialized = self.reload.lock().await;
        let rows: Vec<(String, String)> = sqlx::query_as("SELECT variable, value FROM tunables")
            .fetch_all(&self.db)
            .await?;
        let mut stored = HashMap::with_capacity(rows.len());
        for (key, value) in rows {
            // An overridden row is never used, so a stale secret there must not block startup.
            if self.is_locked(&key) {
                continue;
            }
            let value = self.secrets.open(&key, &value)?;
            stored.insert(key, value);
        }
        let snapshot = Arc::new(Snapshot::build(stored, &self.overrides));
        *self.current.write().expect("tunables lock poisoned") = snapshot;
        Ok(())
    }

    /// Writes (`Some`) and removes (`None`) rows in one transaction, then reloads.
    pub async fn apply(&self, changes: &[(&str, Option<String>)], updated_by: &str) -> Result<()> {
        let mut tx = self.db.begin().await?;
        for (key, value) in changes {
            match value {
                Some(value) => {
                    let value = if definition(key).is_some_and(Definition::is_secret) {
                        self.secrets.seal(key, value)
                    } else {
                        value.clone()
                    };
                    sqlx::query(
                        "INSERT INTO tunables (variable, value, updated_by) VALUES ($1, $2, $3)
                         ON CONFLICT (variable) DO UPDATE
                         SET value = excluded.value, updated_at = now(), updated_by = excluded.updated_by",
                    )
                    .bind(*key)
                    .bind(value)
                    .bind(updated_by)
                    .execute(&mut *tx)
                    .await?;
                }
                None => {
                    sqlx::query("DELETE FROM tunables WHERE variable = $1")
                        .bind(*key)
                        .execute(&mut *tx)
                        .await?;
                }
            }
        }
        tx.commit().await?;
        self.refresh().await
    }

    /// Keeps this instance in step with changes made anywhere. Runs until the process exits.
    pub async fn watch(&self) {
        const FALLBACK: Duration = Duration::from_secs(60);
        loop {
            match self.listen(FALLBACK).await {
                Ok(()) => {}
                Err(e) => warn!("tunables listener failed, retrying: {e:#}"),
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }

    async fn listen(&self, fallback: Duration) -> Result<()> {
        let mut listener = PgListener::connect_with(&self.db).await?;
        listener.listen("tunables_changed").await?;
        loop {
            // Reload first: covers changes made while not listening.
            if let Err(e) = self.refresh().await {
                error!("tunables reload failed, keeping previous values: {e:#}");
            }
            match tokio::time::timeout(fallback, listener.try_recv()).await {
                Ok(Ok(Some(_))) => info!("tunables changed, reloading"),
                Ok(Ok(None)) | Err(_) => {}
                Ok(Err(e)) => return Err(e.into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn precedence_is_override_then_database_then_default() {
        let snapshot = Snapshot::build(
            map(&[
                ("VALKEY_PORT", "7000"),
                ("VALKEY_HOST", "db-host"),
                ("CUSTOM_FLAG", "TRUE"),
            ]),
            &map(&[("VALKEY_HOST", "env-host")]),
        );
        assert_eq!(snapshot.get("VALKEY_HOST"), Some("env-host"));
        assert_eq!(snapshot.integer("VALKEY_PORT"), Some(7000));
        assert_eq!(snapshot.get("VALKEY_KEY_PREFIX"), Some("igg:"));
        assert!(snapshot.boolean("CUSTOM_FLAG"));
        assert!(!snapshot.boolean("VALKEY_TLS"));
    }

    #[test]
    fn integers_accept_hex() {
        let snapshot = Snapshot::build(map(&[("COLOR", "0xff")]), &HashMap::new());
        assert_eq!(snapshot.integer("COLOR"), Some(255));
        assert_eq!(snapshot.integer("MISSING"), None);
    }

    #[test]
    fn reports_missing_required() {
        let empty = Snapshot::build(map(&[("IMMICH_URL", "")]), &HashMap::new());
        assert!(!empty.is_configured());
        assert!(empty.missing_required().contains(&"IMMICH_URL"));
        assert!(!empty.missing_required().contains(&"VALKEY_PORT"));
    }

    #[test]
    fn normalizes_by_kind() {
        let url = definition("IMMICH_URL").unwrap();
        assert_eq!(
            url.normalize(" http://immich:2283/ ").unwrap(),
            "http://immich:2283"
        );
        for bad in [
            "immich:2283",
            "ftp://x",
            "http://a:b@host",
            "http://host?x=1",
        ] {
            assert!(url.normalize(bad).is_err(), "{bad}");
        }
        let port = definition("VALKEY_PORT").unwrap();
        assert_eq!(port.normalize("0x10").unwrap(), "16");
        assert!(port.normalize("-1").is_err());
        assert!(definition("VALKEY_TLS").unwrap().normalize("yes").is_err());
    }
}
