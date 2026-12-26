//! Editing tunables, shared by first-run setup and the admin settings page.

use std::collections::HashMap;

use redis::AsyncCommands;
use serde::Serialize;

use crate::{
    App, art, immich, oidc,
    tunables::{DEFINITIONS, Kind, Snapshot, definition, keys},
    valkey,
};

#[derive(Serialize)]
pub struct Field {
    key: &'static str,
    kind: Kind,
    required: bool,
    group: &'static str,
    label: &'static str,
    help: &'static str,
    /// Empty for secrets: they are write-only.
    value: String,
    is_set: bool,
    /// Pinned by an environment variable.
    locked: bool,
}

#[derive(Serialize, Debug)]
pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

pub fn fields(app: &App) -> Vec<Field> {
    let current = app.tunables.snapshot();
    DEFINITIONS
        .iter()
        .map(|d| Field {
            key: d.key,
            kind: d.kind,
            required: d.required,
            group: d.group,
            label: d.label,
            help: d.help,
            value: match d.kind {
                Kind::Secret => String::new(),
                _ => current.string(d.key),
            },
            is_set: current.get(d.key).is_some(),
            locked: app.tunables.is_locked(d.key),
        })
        .collect()
}

pub type Changes = Vec<(&'static str, Option<String>)>;

/// Turns submitted values into row changes plus the configuration they would produce.
///
/// An empty secret keeps the stored one; any other empty value removes the row.
pub fn plan(app: &App, input: &HashMap<String, String>) -> Result<(Changes, Snapshot), Vec<Check>> {
    let current = app.tunables.snapshot();
    let mut values: HashMap<String, String> = DEFINITIONS
        .iter()
        .filter_map(|d| Some((d.key.to_owned(), current.get(d.key)?.to_owned())))
        .collect();
    let mut changes = Changes::new();
    let mut errors = Vec::new();

    for (key, raw) in input {
        let Some(def) = definition(key) else {
            continue;
        };
        if app.tunables.is_locked(def.key) {
            continue;
        }
        if raw.trim().is_empty() {
            if !def.is_secret() && current.get(def.key) != def.default {
                values.remove(def.key);
                changes.push((def.key, None));
            }
            continue;
        }
        match def.normalize(raw) {
            Ok(value) => {
                if current.get(def.key) != Some(value.as_str()) {
                    values.insert(def.key.to_owned(), value.clone());
                    changes.push((def.key, Some(value)));
                }
            }
            Err(e) => errors.push(Check {
                name: def.key,
                ok: false,
                detail: format!("{} {e}", def.label),
            }),
        }
    }

    let candidate = Snapshot::build(values, app.tunables.overrides());
    errors.extend(candidate.missing_required().into_iter().map(|key| Check {
        name: key,
        ok: false,
        detail: format!("{} is required", definition(key).map_or(key, |d| d.label)),
    }));
    if errors.is_empty() {
        Ok((changes, candidate))
    } else {
        Err(errors)
    }
}

/// Whether a failed check concerns something these changes touch.
pub fn affects(changes: &Changes, check: &Check) -> bool {
    changes
        .iter()
        .any(|(key, _)| definition(key).is_some_and(|d| d.group == check.name))
}

/// Tries every dependency with the candidate configuration.
pub async fn test(app: &App, candidate: &Snapshot) -> Vec<Check> {
    let outcome = |name, result: anyhow::Result<String>| match result {
        Ok(detail) => Check {
            name,
            ok: true,
            detail,
        },
        Err(e) => Check {
            name,
            ok: false,
            detail: format!("{e:#}"),
        },
    };
    let valkey = async {
        let settings = valkey::Settings::from_tunables(candidate)?;
        let mut connection = settings.connect().await?;
        // Writing proves the ACL grants what sessions need.
        let key = format!(
            "{}connection-test:{}",
            settings.prefix,
            oidc::random_token()
        );
        let _: () = connection.set_ex(&key, 1, 10).await?;
        let _: () = connection.del(&key).await?;
        Ok("Connected, read and write allowed".to_owned())
    };
    let keycloak = async {
        let settings = oidc::Settings::from_tunables(candidate)?;
        app.oidc.check_credentials(&settings).await?;
        Ok("Realm found and client credentials accepted".to_owned())
    };
    let immich = async {
        let version = immich::check(&app.http, &candidate.string(keys::IMMICH_URL)).await?;
        Ok(format!("Immich {version}"))
    };
    let (valkey, keycloak, immich) = tokio::join!(valkey, keycloak, immich);
    let mut checks = vec![
        outcome("Valkey", valkey),
        outcome("Keycloak", keycloak),
        outcome("Immich", immich),
    ];
    // Optional, so only tried when set. Named after their settings group, see `affects`.
    for source in art::sources(candidate) {
        let name = if source == art::IGDB {
            "IGDB"
        } else {
            "SteamGridDB"
        };
        checks.push(outcome(name, art::check(app, candidate, source).await));
    }
    checks
}
