//! Bootstrap configuration from the environment: only what is needed before the database is
//! reachable, plus process-level settings. Everything else is a tunable.

use std::{collections::HashMap, fs, net::SocketAddr, path::PathBuf};

use anyhow::{Context, Result, bail};
use ipnet::IpNet;

use crate::tunables::DEFINITIONS;

pub const OVERRIDE_PREFIX: &str = "IGG_";

const DEFAULT_TRUSTED_PROXIES: &str =
    "127.0.0.0/8,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,::1/128,fc00::/7";

#[derive(Clone)]
pub struct Database {
    pub host: String,
    pub port: u16,
    pub name: String,
    pub user: String,
    pub password: String,
    pub ssl_mode: String,
    pub max_connections: u32,
}

#[derive(Clone)]
pub struct Config {
    pub database: Database,
    pub secret_key: String,
    pub setup_token: Option<String>,
    pub listen_addr: SocketAddr,
    pub metrics_addr: Option<SocketAddr>,
    pub static_dir: PathBuf,
    pub trusted_proxies: Vec<IpNet>,
    pub log_level: String,
    pub log_json: bool,
    /// Tunables pinned by the environment (`IGG_<KEY>`); they win over the database.
    pub overrides: HashMap<String, String>,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let get = |name: &str| lookup(name).filter(|v| !v.is_empty());
        // `<NAME>_FILE` reads the value from a mounted secret file.
        let secret = |name: &str| -> Result<Option<String>> {
            match (get(name), get(&format!("{name}_FILE"))) {
                (Some(value), _) => Ok(Some(value)),
                (None, Some(path)) => {
                    let value = fs::read_to_string(&path)
                        .with_context(|| format!("cannot read {name}_FILE ({path})"))?;
                    Ok(Some(value.trim_end_matches(['\r', '\n']).to_owned()))
                }
                (None, None) => Ok(None),
            }
        };
        let parsed = |name: &str, default: &str| get(name).unwrap_or_else(|| default.to_owned());

        let password = secret("DB_PASSWORD")?;
        let secret_key = secret("APP_SECRET_KEY")?;
        let missing: Vec<&str> = [
            ("DB_HOST", get("DB_HOST").is_none()),
            ("DB_NAME", get("DB_NAME").is_none()),
            ("DB_USER", get("DB_USER").is_none()),
            ("DB_PASSWORD", password.is_none()),
            ("APP_SECRET_KEY", secret_key.is_none()),
        ]
        .into_iter()
        .filter_map(|(name, absent)| absent.then_some(name))
        .collect();
        if !missing.is_empty() {
            bail!(
                "missing required environment variables: {}",
                missing.join(", ")
            );
        }
        let secret_key = secret_key.unwrap_or_default();
        if secret_key.len() < 32 {
            bail!("APP_SECRET_KEY must be at least 32 characters (try `openssl rand -base64 32`)");
        }
        let setup_token = secret("SETUP_TOKEN")?;
        if setup_token.as_ref().is_some_and(|t| t.len() < 16) {
            bail!("SETUP_TOKEN must be at least 16 characters");
        }

        let mut overrides = HashMap::new();
        for def in DEFINITIONS {
            let name = format!("{OVERRIDE_PREFIX}{}", def.key);
            let value = if def.is_secret() {
                secret(&name)?
            } else {
                get(&name)
            };
            if let Some(value) = value {
                let value = def
                    .normalize(&value)
                    .map_err(|e| anyhow::anyhow!("{name}: {e}"))?;
                overrides.insert(def.key.to_owned(), value);
            }
        }

        Ok(Self {
            database: Database {
                host: get("DB_HOST").unwrap_or_default(),
                port: parsed("DB_PORT", "5432")
                    .parse()
                    .context("DB_PORT is not a port number")?,
                name: get("DB_NAME").unwrap_or_default(),
                user: get("DB_USER").unwrap_or_default(),
                password: password.unwrap_or_default(),
                ssl_mode: parsed("DB_SSLMODE", "prefer"),
                max_connections: parsed("DB_MAX_CONNECTIONS", "10")
                    .parse()
                    .context("DB_MAX_CONNECTIONS is not a number")?,
            },
            secret_key,
            setup_token,
            listen_addr: parsed("LISTEN_ADDR", "0.0.0.0:8080")
                .parse()
                .context("LISTEN_ADDR is not an address")?,
            metrics_addr: match parsed("METRICS_ADDR", "0.0.0.0:9090").as_str() {
                "off" => None,
                addr => Some(addr.parse().context("METRICS_ADDR is not an address")?),
            },
            static_dir: parsed("STATIC_DIR", "web/build").into(),
            trusted_proxies: parsed("TRUSTED_PROXIES", DEFAULT_TRUSTED_PROXIES)
                .split(',')
                .map(|net| net.trim().parse::<IpNet>())
                .collect::<Result<_, _>>()
                .context("TRUSTED_PROXIES must be a comma separated list of CIDR ranges")?,
            log_level: parsed("LOG_LEVEL", "info"),
            log_json: parsed("LOG_FORMAT", "text") == "json",
            overrides,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(extra: &[(&str, &str)]) -> Result<Config> {
        let mut vars: HashMap<String, String> = [
            ("DB_HOST", "db"),
            ("DB_NAME", "igg"),
            ("DB_USER", "igg"),
            ("DB_PASSWORD", "pw"),
            ("APP_SECRET_KEY", "0123456789abcdef0123456789abcdef"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        vars.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        Config::from_lookup(|name| vars.get(name).cloned())
    }

    #[test]
    fn defaults() {
        let c = config(&[]).unwrap();
        assert_eq!(c.database.port, 5432);
        assert_eq!(c.listen_addr.port(), 8080);
        assert_eq!(c.metrics_addr.unwrap().port(), 9090);
        assert!(c.overrides.is_empty());
    }

    #[test]
    fn lists_every_missing_variable() {
        let error = Config::from_lookup(|_| None).err().unwrap().to_string();
        for name in [
            "DB_HOST",
            "DB_NAME",
            "DB_USER",
            "DB_PASSWORD",
            "APP_SECRET_KEY",
        ] {
            assert!(error.contains(name), "{error}");
        }
    }

    #[test]
    fn rejects_short_secrets() {
        assert!(config(&[("APP_SECRET_KEY", "short")]).is_err());
        assert!(config(&[("SETUP_TOKEN", "short")]).is_err());
    }

    #[test]
    fn overrides_are_validated_and_normalized() {
        let c = config(&[
            ("IGG_IMMICH_URL", "https://immich.example.com/"),
            ("IGG_VALKEY_TLS", "true"),
            ("IGG_VALKEY_HOST", ""),
        ])
        .unwrap();
        assert_eq!(c.overrides["IMMICH_URL"], "https://immich.example.com");
        assert_eq!(c.overrides["VALKEY_TLS"], "TRUE");
        assert!(!c.overrides.contains_key("VALKEY_HOST"));
        assert!(config(&[("IGG_VALKEY_PORT", "abc")]).is_err());
    }

    #[test]
    fn reads_secret_files() {
        let path = std::env::temp_dir().join(format!("igg-secret-{}", std::process::id()));
        fs::write(&path, "from-file\n").unwrap();
        let c = config(&[
            ("DB_PASSWORD", ""),
            ("DB_PASSWORD_FILE", path.to_str().unwrap()),
        ])
        .unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(c.database.password, "from-file");
    }
}
