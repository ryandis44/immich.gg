//! A shared Valkey connection that follows the `VALKEY_*` tunables.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use redis::{
    Client, ConnectionAddr, IntoConnectionInfo, RedisConnectionInfo,
    aio::{ConnectionManager, ConnectionManagerConfig},
};
use tokio::sync::RwLock;

use crate::tunables::{Snapshot, keys};

const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, PartialEq, Eq)]
pub struct Settings {
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
    tls: bool,
    database: i64,
    pub prefix: String,
}

impl Settings {
    pub fn from_tunables(t: &Snapshot) -> Result<Self> {
        let Some(host) = t.get(keys::VALKEY_HOST) else {
            bail!("Valkey is not configured");
        };
        Ok(Self {
            host: host.to_owned(),
            port: t
                .integer(keys::VALKEY_PORT)
                .and_then(|p| u16::try_from(p).ok())
                .context("VALKEY_PORT is not a port number")?,
            username: t.get(keys::VALKEY_USERNAME).map(str::to_owned),
            password: t.get(keys::VALKEY_PASSWORD).map(str::to_owned),
            tls: t.boolean(keys::VALKEY_TLS),
            database: t.integer(keys::VALKEY_DATABASE).unwrap_or(0),
            prefix: t.string(keys::VALKEY_KEY_PREFIX),
        })
    }

    pub async fn connect(&self) -> Result<ConnectionManager> {
        let address = if self.tls {
            ConnectionAddr::TcpTls {
                host: self.host.clone(),
                port: self.port,
                insecure: false,
                tls_params: None,
            }
        } else {
            ConnectionAddr::Tcp(self.host.clone(), self.port)
        };
        let mut redis = RedisConnectionInfo::default().set_db(self.database);
        if let Some(username) = &self.username {
            redis = redis.set_username(username);
        }
        if let Some(password) = &self.password {
            redis = redis.set_password(password);
        }
        let client = Client::open(address.into_connection_info()?.set_redis_settings(redis))?;
        let config = ConnectionManagerConfig::new()
            .set_connection_timeout(Some(TIMEOUT))
            .set_response_timeout(Some(TIMEOUT))
            .set_number_of_retries(1);
        Ok(client.get_connection_manager_with_config(config).await?)
    }
}

#[derive(Default)]
pub struct Valkey(RwLock<Option<(Settings, ConnectionManager)>>);

impl Valkey {
    /// The connection and key prefix, reconnecting if the settings changed.
    pub async fn get(&self, tunables: &Snapshot) -> Result<(ConnectionManager, String)> {
        let settings = Settings::from_tunables(tunables)?;
        if let Some((current, connection)) = self.0.read().await.as_ref()
            && *current == settings
        {
            return Ok((connection.clone(), settings.prefix));
        }
        let mut slot = self.0.write().await;
        if let Some((current, connection)) = slot.as_ref()
            && *current == settings
        {
            return Ok((connection.clone(), settings.prefix));
        }
        let connection = settings.connect().await?;
        let prefix = settings.prefix.clone();
        *slot = Some((settings, connection.clone()));
        Ok((connection, prefix))
    }
}
