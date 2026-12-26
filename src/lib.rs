pub mod accounts;
pub mod art;
pub mod config;
pub mod crypto;
pub mod embed;
pub mod extras;
pub mod http;
pub mod immich;
pub mod library;
pub mod mp4;
pub mod oidc;
pub mod session;
pub mod settings;
pub mod shares;
pub mod sync;
pub mod telemetry;
pub mod tunables;
pub mod valkey;
pub mod video;

use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tracing::{info, warn};

use crate::{config::Config, crypto::SecretBox, tunables::Tunables};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const SETUP_TOKEN_KEY: &str = "SETUP_TOKEN";

/// Everything a request handler needs. Holds no state that another instance would need to see.
pub struct App {
    pub config: Config,
    pub db: PgPool,
    pub secrets: SecretBox,
    pub tunables: Tunables,
    pub valkey: valkey::Valkey,
    pub oidc: oidc::Oidc,
    pub http: reqwest::Client,
    /// For streaming video: no overall deadline, only one on silence.
    pub media: reqwest::Client,
    /// Wakes the sync worker when something was requested on this instance.
    pub sync_wake: tokio::sync::Notify,
    pub art_tokens: art::Tokens,
}

pub type AppState = Arc<App>;

pub fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl App {
    /// Connects to the database, migrates it and loads tunables.
    pub async fn start(config: Config) -> Result<AppState> {
        let db = connect_database(&config).await?;
        sqlx::migrate!()
            .run(&db)
            .await
            .context("database migration failed")?;

        let secrets = SecretBox::new(&config.secret_key);
        discard_unreadable_setup_token(&db, &secrets).await?;
        let tunables =
            Tunables::load(db.clone(), secrets.clone(), config.overrides.clone()).await?;
        let http = reqwest::Client::builder()
            .user_agent(concat!("immich.gg/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()?;

        let media = reqwest::Client::builder()
            .user_agent(concat!("immich.gg/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(5))
            .read_timeout(Duration::from_secs(60))
            .build()?;

        Ok(Arc::new(Self {
            media,
            oidc: oidc::Oidc::new(http.clone()),
            valkey: valkey::Valkey::default(),
            config,
            db,
            secrets,
            tunables,
            http,
            sync_wake: Default::default(),
            art_tokens: Default::default(),
        }))
    }

    /// The token that authorizes first-run setup, creating it if there is none yet.
    pub async fn setup_token(&self) -> Result<String> {
        if let Some(token) = &self.config.setup_token {
            return Ok(token.clone());
        }
        let inserted = sqlx::query(
            "INSERT INTO tunables (variable, value, updated_by) VALUES ($1, $2, 'system')
             ON CONFLICT (variable) DO NOTHING",
        )
        .bind(SETUP_TOKEN_KEY)
        .bind(self.secrets.seal(SETUP_TOKEN_KEY, &oidc::random_token()))
        .execute(&self.db)
        .await?
        .rows_affected();
        let (stored,): (String,) = sqlx::query_as("SELECT value FROM tunables WHERE variable = $1")
            .bind(SETUP_TOKEN_KEY)
            .fetch_one(&self.db)
            .await?;
        let token = self.secrets.open(SETUP_TOKEN_KEY, &stored)?;
        if inserted == 1 {
            warn!("generated a new setup token: {token}");
        }
        Ok(token)
    }

    pub async fn discard_setup_token(&self) -> Result<()> {
        self.tunables
            .apply(&[(SETUP_TOKEN_KEY, None)], "system")
            .await
    }

    pub async fn announce_setup(&self) -> Result<()> {
        if self.tunables.snapshot().is_configured() {
            return Ok(());
        }
        let token = self.setup_token().await?;
        if self.config.setup_token.is_some() {
            warn!("setup required: open the web UI and enter the SETUP_TOKEN you configured");
        } else {
            warn!("setup required: open the web UI and enter this setup token: {token}");
        }
        Ok(())
    }
}

/// The setup token is disposable: after an `APP_SECRET_KEY` change a new one is generated rather
/// than failing to start.
async fn discard_unreadable_setup_token(db: &PgPool, secrets: &SecretBox) -> Result<()> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM tunables WHERE variable = $1")
        .bind(SETUP_TOKEN_KEY)
        .fetch_optional(db)
        .await?;
    if let Some((value,)) = row
        && secrets.open(SETUP_TOKEN_KEY, &value).is_err()
    {
        sqlx::query("DELETE FROM tunables WHERE variable = $1")
            .bind(SETUP_TOKEN_KEY)
            .execute(db)
            .await?;
    }
    Ok(())
}

/// Waits for the database, which may still be starting (compose, Kubernetes).
async fn connect_database(config: &Config) -> Result<PgPool> {
    let database = &config.database;
    let options = PgConnectOptions::new()
        .host(&database.host)
        .port(database.port)
        .database(&database.name)
        .username(&database.user)
        .password(&database.password)
        .ssl_mode(database.ssl_mode.parse().context("invalid DB_SSLMODE")?)
        .application_name("immich.gg");
    let mut attempt = 0;
    loop {
        attempt += 1;
        let result = PgPoolOptions::new()
            .max_connections(database.max_connections.max(2))
            .acquire_timeout(Duration::from_secs(5))
            .connect_with(options.clone())
            .await;
        match result {
            Ok(pool) => {
                info!(
                    "connected to PostgreSQL at {}:{}",
                    database.host, database.port
                );
                return Ok(pool);
            }
            Err(e) if attempt < 30 => {
                warn!("PostgreSQL not ready (attempt {attempt}): {e}");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            Err(e) => return Err(e).context("cannot connect to PostgreSQL"),
        }
    }
}
