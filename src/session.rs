//! Server-side sessions in Valkey. The browser holds only a random token; keys are its digest.

use anyhow::Result;
use redis::{AsyncCommands, ExistenceCheck, SetExpiry, SetOptions, aio::ConnectionManager};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    oidc::{Role, digest, random_token},
    unix_time,
};

const LOGIN_TTL: u64 = 600;
const LOCK_TTL: u64 = 30;

#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    pub user_id: Uuid,
    pub subject: String,
    pub session_id: Option<String>,
    pub username: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub role: Role,
    pub id_token: String,
    /// Sealed with the application key.
    pub refresh_token: Option<String>,
    /// When Keycloak must be asked again.
    pub check_after: u64,
    /// Hard end of the session.
    pub expires_at: u64,
}

impl Session {
    /// Seconds Valkey should keep the session, given Keycloak's refresh lifetime (0 = unlimited).
    pub fn ttl(&self, refresh_expires_in: u64) -> u64 {
        let remaining = self.expires_at.saturating_sub(unix_time());
        match refresh_expires_in {
            0 => remaining,
            seconds => seconds.min(remaining),
        }
    }
}

/// State kept between the redirect to Keycloak and the callback.
#[derive(Serialize, Deserialize)]
pub struct Login {
    pub nonce: String,
    pub verifier: String,
    pub redirect_uri: String,
    pub return_to: String,
}

pub struct Sessions {
    connection: ConnectionManager,
    prefix: String,
}

impl Sessions {
    pub fn new(connection: ConnectionManager, prefix: String) -> Self {
        Self { connection, prefix }
    }

    fn key(&self, kind: &str, id: &str) -> String {
        format!("{}{kind}:{id}", self.prefix)
    }

    pub async fn save_login(&mut self, state: &str, login: &Login) -> Result<()> {
        let key = self.key("login", &digest(state));
        let _: () = self
            .connection
            .set_ex(key, serde_json::to_string(login)?, LOGIN_TTL)
            .await?;
        Ok(())
    }

    /// Single use: the state is removed as it is read.
    pub async fn take_login(&mut self, state: &str) -> Result<Option<Login>> {
        let key = self.key("login", &digest(state));
        let value: Option<String> = self.connection.get_del(key).await?;
        Ok(value.map(|v| serde_json::from_str(&v)).transpose()?)
    }

    pub async fn create(&mut self, session: &Session, ttl: u64) -> Result<String> {
        let token = random_token();
        let id = digest(&token);
        let index_ttl = session.expires_at.saturating_sub(unix_time()).max(1);
        let mut pipe = redis::pipe();
        pipe.set_ex(
            self.key("session", &id),
            serde_json::to_string(session)?,
            ttl.max(1),
        )
        .ignore();
        let indexes = [
            Some(("subject", session.subject.as_str())),
            session.session_id.as_deref().map(|sid| ("sid", sid)),
        ];
        for (kind, value) in indexes.into_iter().flatten() {
            let key = self.key(kind, value);
            pipe.sadd(&key, &id)
                .ignore()
                .expire(&key, index_ttl as i64)
                .ignore();
        }
        let _: () = pipe.query_async(&mut self.connection).await?;
        Ok(token)
    }

    pub async fn load(&mut self, token: &str) -> Result<Option<Session>> {
        let key = self.key("session", &digest(token));
        let value: Option<String> = self.connection.get(key).await?;
        Ok(value.and_then(|v| serde_json::from_str(&v).ok()))
    }

    /// Only updates an existing session, so one ended meanwhile (logout) is not brought back.
    pub async fn update(&mut self, token: &str, session: &Session, ttl: u64) -> Result<bool> {
        let options = SetOptions::default()
            .conditional_set(ExistenceCheck::XX)
            .with_expiration(SetExpiry::EX(ttl.max(1)));
        let written: Option<String> = self
            .connection
            .set_options(
                self.key("session", &digest(token)),
                serde_json::to_string(session)?,
                options,
            )
            .await?;
        Ok(written.is_some())
    }

    pub async fn destroy(&mut self, token: &str) -> Result<()> {
        let _: () = self
            .connection
            .del(self.key("session", &digest(token)))
            .await?;
        Ok(())
    }

    /// Ends every session indexed under a Keycloak session id (`sid`) or user (`subject`).
    pub async fn destroy_indexed(&mut self, kind: &str, value: &str) -> Result<()> {
        let index = self.key(kind, value);
        let ids: Vec<String> = self.connection.smembers(&index).await?;
        let mut keys: Vec<String> = ids.iter().map(|id| self.key("session", id)).collect();
        keys.push(index);
        let _: () = self.connection.del(keys).await?;
        Ok(())
    }

    /// Lets one request at a time refresh a session, across instances.
    pub async fn lock(&mut self, token: &str) -> Result<bool> {
        let options = SetOptions::default()
            .conditional_set(ExistenceCheck::NX)
            .with_expiration(SetExpiry::EX(LOCK_TTL));
        let written: Option<String> = self
            .connection
            .set_options(self.key("lock", &digest(token)), 1, options)
            .await?;
        Ok(written.is_some())
    }

    pub async fn unlock(&mut self, token: &str) -> Result<()> {
        let _: () = self
            .connection
            .del(self.key("lock", &digest(token)))
            .await?;
        Ok(())
    }
}
