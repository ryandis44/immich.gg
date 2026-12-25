//! OpenID Connect against Keycloak: discovery, code and refresh grants, token validation.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use url::Url;

use crate::tunables::{Snapshot, keys};

const PROVIDER_TTL: Duration = Duration::from_secs(600);
/// Minimum gap between refetches triggered by an unknown signing key.
const PROVIDER_MIN_AGE: Duration = Duration::from_secs(10);
const BACKCHANNEL_EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";
const ALGORITHMS: &[Algorithm] = &[
    Algorithm::RS256,
    Algorithm::RS384,
    Algorithm::RS512,
    Algorithm::PS256,
    Algorithm::PS384,
    Algorithm::PS512,
    Algorithm::ES256,
    Algorithm::ES384,
    Algorithm::EdDSA,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Admin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Admin => "admin",
        }
    }

    /// Reads the role claim. Accepts a string or an array (Keycloak role mappers emit arrays), and
    /// a claim that Keycloak nested because the dot in its name was not escaped.
    pub fn from_claims(claims: &Map<String, Value>, claim: &str) -> Option<Role> {
        let value = claims.get(claim).or_else(|| {
            let mut parts = claim.split('.');
            let first = claims.get(parts.next()?)?;
            parts.try_fold(first, |value, part| value.get(part))
        })?;
        let parse = |v: &Value| match v.as_str()? {
            "admin" => Some(Role::Admin),
            "user" => Some(Role::User),
            _ => None,
        };
        match value {
            Value::Array(values) => values
                .iter()
                .filter_map(parse)
                .max_by_key(|role| *role as u8),
            value => parse(value),
        }
    }
}

#[derive(Clone)]
pub struct Settings {
    public_base: String,
    internal_base: String,
    pub client_id: String,
    client_secret: String,
    pub role_claim: String,
}

impl Settings {
    pub fn from_tunables(t: &Snapshot) -> Result<Self> {
        let required = |key| {
            t.get(key)
                .with_context(|| format!("Keycloak is not configured: {key} is missing"))
        };
        let realm = required(keys::KEYCLOAK_REALM)?;
        let public = required(keys::KEYCLOAK_URL)?;
        let internal = t.get(keys::KEYCLOAK_INTERNAL_URL).unwrap_or(public);
        let base = |url: &str| -> Result<String> {
            let mut url = Url::parse(url)?;
            url.path_segments_mut()
                .map_err(|_| anyhow!("invalid Keycloak URL"))?
                .pop_if_empty()
                .extend(["realms", realm]);
            Ok(url.to_string())
        };
        Ok(Self {
            public_base: base(public)?,
            internal_base: base(internal)?,
            client_id: required(keys::KEYCLOAK_CLIENT_ID)?.to_owned(),
            client_secret: required(keys::KEYCLOAK_CLIENT_SECRET)?.to_owned(),
            role_claim: required(keys::KEYCLOAK_ROLE_CLAIM)?.to_owned(),
        })
    }

    pub fn issuer(&self) -> &str {
        &self.public_base
    }
}

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    end_session_endpoint: String,
}

pub struct Provider {
    pub authorization_endpoint: String,
    pub end_session_endpoint: String,
    token_endpoint: String,
    jwks: JwkSet,
}

#[derive(Deserialize)]
pub struct Tokens {
    pub id_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: u64,
    #[serde(default)]
    pub refresh_expires_in: u64,
}

pub struct Identity {
    pub subject: String,
    pub session_id: Option<String>,
    pub username: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub role: Option<Role>,
}

pub enum RefreshError {
    /// Keycloak refused: the session is over.
    Rejected,
    /// Keycloak could not be asked; the session may still be good.
    Unavailable(anyhow::Error),
}

#[derive(Deserialize)]
struct OAuthError {
    error: String,
    #[serde(default)]
    error_description: String,
}

type CachedProvider = Option<(String, Instant, Arc<Provider>)>;

pub struct Oidc {
    http: reqwest::Client,
    cache: Mutex<CachedProvider>,
}

impl Oidc {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            cache: Mutex::new(None),
        }
    }

    /// Endpoints and signing keys. `max_age` bounds how old a cached copy may be.
    async fn provider_no_older_than(
        &self,
        settings: &Settings,
        max_age: Duration,
    ) -> Result<Arc<Provider>> {
        let cache_key = format!("{}|{}", settings.public_base, settings.internal_base);
        let mut cache = self.cache.lock().await;
        if let Some((key, fetched, provider)) = cache.as_ref()
            && *key == cache_key
            && fetched.elapsed() < max_age
        {
            return Ok(provider.clone());
        }
        let provider = Arc::new(self.discover(settings).await?);
        *cache = Some((cache_key, Instant::now(), provider.clone()));
        Ok(provider)
    }

    pub async fn provider(&self, settings: &Settings) -> Result<Arc<Provider>> {
        self.provider_no_older_than(settings, PROVIDER_TTL).await
    }

    pub async fn discover(&self, settings: &Settings) -> Result<Provider> {
        let url = format!(
            "{}/.well-known/openid-configuration",
            settings.internal_base
        );
        let discovery: Discovery = self.fetch_json(&url).await?;
        if discovery.issuer != settings.public_base {
            bail!(
                "Keycloak reports issuer {} but {} was expected; check the Keycloak URL, realm and Keycloak's hostname setting",
                discovery.issuer,
                settings.public_base
            );
        }
        // The browser must get public URLs and the server internal ones, however Keycloak is set up.
        let rebase = |url: String, to: &str| {
            [&settings.public_base, &settings.internal_base]
                .iter()
                .find_map(|from| url.strip_prefix(from.as_str()))
                .map(|rest| format!("{to}{rest}"))
                .unwrap_or(url)
        };
        let jwks_uri = rebase(discovery.jwks_uri, &settings.internal_base);
        Ok(Provider {
            authorization_endpoint: rebase(discovery.authorization_endpoint, &settings.public_base),
            end_session_endpoint: rebase(discovery.end_session_endpoint, &settings.public_base),
            token_endpoint: rebase(discovery.token_endpoint, &settings.internal_base),
            jwks: self.fetch_json(&jwks_uri).await?,
        })
    }

    async fn fetch_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        let response = self
            .http
            .get(url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .with_context(|| format!("cannot reach Keycloak at {url}"))?;
        response
            .json()
            .await
            .with_context(|| format!("unexpected response from {url}"))
    }

    async fn token_request(
        &self,
        settings: &Settings,
        params: &[(&str, &str)],
    ) -> Result<Tokens, RefreshError> {
        let provider = self
            .provider(settings)
            .await
            .map_err(RefreshError::Unavailable)?;
        let mut form = vec![
            ("client_id", settings.client_id.as_str()),
            ("client_secret", settings.client_secret.as_str()),
        ];
        form.extend_from_slice(params);
        let unavailable = |e: reqwest::Error| RefreshError::Unavailable(e.into());
        let response = self
            .http
            .post(&provider.token_endpoint)
            .form(&form)
            .send()
            .await
            .map_err(unavailable)?;
        if response.status().is_success() {
            return response.json().await.map_err(unavailable);
        }
        let status = response.status();
        match response.json::<OAuthError>().await {
            Ok(e) if e.error == "invalid_grant" => Err(RefreshError::Rejected),
            Ok(e) => Err(RefreshError::Unavailable(anyhow!(
                "Keycloak token request failed ({status}): {} {}",
                e.error,
                e.error_description
            ))),
            Err(_) => Err(RefreshError::Unavailable(anyhow!(
                "Keycloak token request failed ({status})"
            ))),
        }
    }

    pub async fn exchange_code(
        &self,
        settings: &Settings,
        code: &str,
        redirect_uri: &str,
        verifier: &str,
    ) -> Result<Tokens> {
        let params = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
        ];
        self.token_request(settings, &params)
            .await
            .map_err(|e| match e {
                RefreshError::Rejected => anyhow!("Keycloak rejected the authorization code"),
                RefreshError::Unavailable(e) => e,
            })
    }

    pub async fn refresh(
        &self,
        settings: &Settings,
        refresh_token: &str,
    ) -> Result<Tokens, RefreshError> {
        let params = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ];
        self.token_request(settings, &params).await
    }

    /// Proves the client credentials without a user: a made-up code is rejected as `invalid_grant`
    /// only after the client has authenticated.
    pub async fn check_credentials(&self, settings: &Settings) -> Result<()> {
        // Discovery is repeated so that a test never passes on cached endpoints.
        self.provider_no_older_than(settings, Duration::ZERO)
            .await?;
        let params = [
            ("grant_type", "authorization_code"),
            ("code", "immichgg-connection-test"),
            ("redirect_uri", "http://localhost/api/auth/callback"),
        ];
        match self.token_request(settings, &params).await {
            Err(RefreshError::Rejected) => Ok(()),
            Err(RefreshError::Unavailable(e)) => Err(e),
            Ok(_) => bail!("Keycloak accepted a made-up authorization code"),
        }
    }

    /// Verifies signature, issuer, audience and expiry, returning the claims.
    async fn verify(&self, settings: &Settings, token: &str) -> Result<Map<String, Value>> {
        let header = decode_header(token).context("malformed token")?;
        if !ALGORITHMS.contains(&header.alg) {
            bail!("token signed with a disallowed algorithm");
        }
        let kid = header.kid.context("token has no key id")?;
        let mut provider = self.provider(settings).await?;
        if provider.jwks.find(&kid).is_none() {
            // Keycloak rotated its keys.
            provider = self
                .provider_no_older_than(settings, PROVIDER_MIN_AGE)
                .await?;
        }
        let jwk = provider
            .jwks
            .find(&kid)
            .context("token signed with an unknown key")?;
        let mut validation = Validation::new(header.alg);
        validation.set_issuer(&[&settings.public_base]);
        validation.set_audience(&[&settings.client_id]);
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);
        let token = decode::<Map<String, Value>>(token, &DecodingKey::from_jwk(jwk)?, &validation)
            .context("token validation failed")?;
        Ok(token.claims)
    }

    pub async fn identity(
        &self,
        settings: &Settings,
        id_token: &str,
        nonce: Option<&str>,
    ) -> Result<Identity> {
        let claims = self.verify(settings, id_token).await?;
        let text = |name: &str| claims.get(name).and_then(Value::as_str).map(str::to_owned);
        if nonce.is_some() && text("nonce").as_deref() != nonce {
            bail!("ID token nonce mismatch");
        }
        let subject = text("sub").context("ID token has no subject")?;
        Ok(Identity {
            session_id: text("sid"),
            username: text("preferred_username").unwrap_or_else(|| subject.clone()),
            display_name: text("name"),
            email: text("email"),
            role: Role::from_claims(&claims, &settings.role_claim),
            subject,
        })
    }

    /// Validates a back-channel logout token, returning its `(sid, sub)`.
    pub async fn logout_token(
        &self,
        settings: &Settings,
        token: &str,
    ) -> Result<(Option<String>, Option<String>)> {
        let claims = self.verify(settings, token).await?;
        let is_logout = claims
            .get("events")
            .and_then(|e| e.get(BACKCHANNEL_EVENT))
            .is_some();
        if !is_logout || claims.contains_key("nonce") {
            bail!("not a logout token");
        }
        let text = |name: &str| claims.get(name).and_then(Value::as_str).map(str::to_owned);
        let (sid, sub) = (text("sid"), text("sub"));
        if sid.is_none() && sub.is_none() {
            bail!("logout token names no session or user");
        }
        Ok((sid, sub))
    }
}

/// 256 bits of randomness, URL safe.
pub fn random_token() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

/// SHA-256, URL safe. Used for PKCE and so that live credentials never appear in key names.
pub fn digest(value: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(value.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn role(claims: Value) -> Option<Role> {
        Role::from_claims(claims.as_object().unwrap(), "immich.gg_role")
    }

    #[test]
    fn reads_role_claim() {
        assert_eq!(role(json!({"immich.gg_role": "admin"})), Some(Role::Admin));
        assert_eq!(role(json!({"immich.gg_role": "user"})), Some(Role::User));
        assert_eq!(
            role(json!({"immich.gg_role": ["user", "admin"]})),
            Some(Role::Admin)
        );
        assert_eq!(
            role(json!({"immich": {"gg_role": "user"}})),
            Some(Role::User)
        );
    }

    #[test]
    fn anything_else_grants_nothing() {
        for claims in [
            json!({}),
            json!({"immich.gg_role": "Admin"}),
            json!({"immich.gg_role": "superadmin"}),
            json!({"immich.gg_role": []}),
            json!({"immich.gg_role": true}),
            json!({"immich_role": "admin"}),
        ] {
            assert_eq!(role(claims.clone()), None, "{claims}");
        }
    }

    #[test]
    fn pkce_digest_matches_rfc_7636() {
        assert_eq!(
            digest("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
}
