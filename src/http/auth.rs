//! Sign-in through Keycloak (backend-for-frontend): tokens stay on the server, the browser gets an
//! `HttpOnly` session cookie.

use std::time::Duration;

use axum::{
    Form, Json,
    extract::{FromRequestParts, Query, State},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Redirect, Response},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::{info, warn};
use url::Url;
use uuid::Uuid;

use super::{ApiError, Origin};
use crate::{
    App, AppState,
    oidc::{self, Identity, RefreshError, Role},
    session::{Login, Session, Sessions},
    tunables::keys,
    unix_time,
};

const SESSION_COOKIE: &str = "igg_session";
const LOGIN_COOKIE: &str = "igg_login";
const SCOPES: &str = "openid profile email";
const REFRESH_WAIT: Duration = Duration::from_millis(100);
const REFRESH_ATTEMPTS: u32 = 150;

/// `__Host-` pins the cookie to this exact origin; browsers only allow it over HTTPS.
fn cookie_name(name: &str, origin: &Origin) -> String {
    if origin.secure {
        format!("__Host-{name}")
    } else {
        name.to_owned()
    }
}

fn cookie(name: &str, value: String, origin: &Origin, max_age: u64) -> Cookie<'static> {
    let mut cookie = Cookie::new(cookie_name(name, origin), value);
    cookie.set_path("/");
    cookie.set_http_only(true);
    cookie.set_secure(origin.secure);
    cookie.set_same_site(SameSite::Lax);
    cookie.set_max_age(Some(
        std::time::Duration::from_secs(max_age)
            .try_into()
            .unwrap_or_default(),
    ));
    cookie
}

fn removal(name: &str, origin: &Origin) -> Cookie<'static> {
    cookie(name, String::new(), origin, 0)
}

async fn sessions(app: &App) -> Result<Sessions, ApiError> {
    let (connection, prefix) = app
        .valkey
        .get(&app.tunables.snapshot())
        .await
        .map_err(ApiError::unavailable)?;
    Ok(Sessions::new(connection, prefix))
}

fn oidc_settings(app: &App) -> Result<oidc::Settings, ApiError> {
    oidc::Settings::from_tunables(&app.tunables.snapshot()).map_err(ApiError::unavailable)
}

/// Records who has signed in; the row is what later features attach data to.
async fn save_user(
    app: &App,
    issuer: &str,
    identity: &Identity,
    role: Role,
    signing_in: bool,
) -> Result<Uuid, sqlx::Error> {
    let (id,): (Uuid,) = sqlx::query_as(
        "INSERT INTO users (oidc_issuer, oidc_subject, username, display_name, email, role)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (oidc_issuer, oidc_subject) DO UPDATE SET
             username = excluded.username,
             display_name = excluded.display_name,
             email = excluded.email,
             role = excluded.role,
             last_login_at = CASE WHEN $7 THEN now() ELSE users.last_login_at END
         RETURNING id",
    )
    .bind(issuer)
    .bind(&identity.subject)
    .bind(&identity.username)
    .bind(&identity.display_name)
    .bind(&identity.email)
    .bind(role.as_str())
    .bind(signing_in)
    .fetch_one(&app.db)
    .await?;
    Ok(id)
}

/// Only same-site paths, so sign-in cannot be used to bounce elsewhere.
fn safe_return_to(value: Option<String>) -> String {
    value
        .filter(|v| {
            v.starts_with('/')
                && !v.starts_with("//")
                && !v.contains('\\')
                && !v.chars().any(char::is_control)
        })
        .unwrap_or_else(|| "/".to_owned())
}

fn denied(reason: &str) -> Response {
    Redirect::to(&format!("/denied?reason={reason}")).into_response()
}

#[derive(Deserialize)]
pub struct LoginQuery {
    return_to: Option<String>,
}

pub async fn login(
    State(app): State<AppState>,
    origin: Origin,
    jar: CookieJar,
    Query(query): Query<LoginQuery>,
) -> Response {
    if !app.tunables.snapshot().is_configured() {
        return Redirect::to("/setup").into_response();
    }
    match start_login(&app, &origin, query.return_to).await {
        Ok((url, state)) => (
            jar.add(cookie(LOGIN_COOKIE, state, &origin, 600)),
            Redirect::to(&url),
        )
            .into_response(),
        Err(_) => denied("unavailable"),
    }
}

async fn start_login(
    app: &App,
    origin: &Origin,
    return_to: Option<String>,
) -> Result<(String, String), ApiError> {
    let settings = oidc_settings(app)?;
    let provider = app
        .oidc
        .provider(&settings)
        .await
        .map_err(ApiError::unavailable)?;
    let state = oidc::random_token();
    let login = Login {
        nonce: oidc::random_token(),
        verifier: oidc::random_token(),
        redirect_uri: format!("{}/api/auth/callback", origin.url()),
        return_to: safe_return_to(return_to),
    };
    let mut url = Url::parse(&provider.authorization_endpoint)?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &settings.client_id)
        .append_pair("redirect_uri", &login.redirect_uri)
        .append_pair("scope", SCOPES)
        .append_pair("state", &state)
        .append_pair("nonce", &login.nonce)
        .append_pair("code_challenge", &oidc::digest(&login.verifier))
        .append_pair("code_challenge_method", "S256");
    sessions(app).await?.save_login(&state, &login).await?;
    Ok((url.into(), state))
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

pub async fn callback(
    State(app): State<AppState>,
    origin: Origin,
    jar: CookieJar,
    Query(query): Query<CallbackQuery>,
) -> Response {
    let expected = jar
        .get(&cookie_name(LOGIN_COOKIE, &origin))
        .map(|c| c.value().to_owned());
    let jar = jar.add(removal(LOGIN_COOKIE, &origin));
    match finish_login(&app, query, expected).await {
        Ok(Ok((token, max_age, return_to))) => (
            jar.add(cookie(SESSION_COOKIE, token, &origin, max_age)),
            Redirect::to(&return_to),
        )
            .into_response(),
        Ok(Err(reason)) => (jar, denied(reason)).into_response(),
        Err(_) => (jar, denied("failed")).into_response(),
    }
}

/// `Ok(Err(reason))` is a refusal to show the user; `Err` is something that went wrong.
async fn finish_login(
    app: &App,
    query: CallbackQuery,
    expected_state: Option<String>,
) -> Result<Result<(String, u64, String), &'static str>, ApiError> {
    // The cookie ties the callback to the browser that started signing in.
    let Some(state) = query
        .state
        .filter(|state| expected_state.as_ref() == Some(state))
    else {
        return Ok(Err("expired"));
    };
    let mut sessions = sessions(app).await?;
    let Some(login) = sessions.take_login(&state).await? else {
        return Ok(Err("expired"));
    };
    let Some(code) = query.code else {
        warn!(
            "Keycloak returned no code: {}",
            query.error.unwrap_or_default()
        );
        return Ok(Err("failed"));
    };
    let settings = oidc_settings(app)?;
    let tokens = app
        .oidc
        .exchange_code(&settings, &code, &login.redirect_uri, &login.verifier)
        .await
        .map_err(ApiError::unavailable)?;
    let identity = app
        .oidc
        .identity(&settings, &tokens.id_token, Some(&login.nonce))
        .await
        .map_err(ApiError::unavailable)?;
    let Some(role) = identity.role else {
        info!(
            "sign-in refused for {}: no `{}` claim",
            identity.username, settings.role_claim
        );
        return Ok(Err("no_role"));
    };
    let user_id = save_user(app, settings.issuer(), &identity, role, true).await?;

    let hours = app
        .tunables
        .snapshot()
        .integer(keys::SESSION_MAX_HOURS)
        .unwrap_or(720)
        .max(1);
    let max_age = (hours as u64).saturating_mul(3600);
    let now = unix_time();
    let session = Session {
        user_id,
        subject: identity.subject,
        session_id: identity.session_id,
        username: identity.username,
        display_name: identity.display_name,
        email: identity.email,
        role,
        id_token: tokens.id_token,
        refresh_token: tokens
            .refresh_token
            .map(|t| app.secrets.seal("session", &t)),
        check_after: now + tokens.expires_in,
        expires_at: now.saturating_add(max_age),
    };
    let ttl = session.ttl(tokens.refresh_expires_in);
    let token = sessions.create(&session, ttl).await?;
    info!("{} signed in as {}", session.username, role.as_str());
    Ok(Ok((token, max_age, login.return_to)))
}

/// Returns the session, first asking Keycloak again if the access window has passed, so that
/// disabled users, removed roles and ended sessions take effect.
async fn current_session(app: &App, token: &str) -> Result<Session, ApiError> {
    let mut sessions = sessions(app).await?;
    for _ in 0..REFRESH_ATTEMPTS {
        let session = sessions
            .load(token)
            .await
            .map_err(ApiError::unavailable)?
            .ok_or_else(ApiError::unauthorized)?;
        if session.check_after > unix_time() {
            return Ok(session);
        }
        // One refresh at a time: rotating refresh tokens would otherwise invalidate each other.
        if sessions.lock(token).await? {
            let result = refresh(app, &mut sessions, token).await;
            sessions.unlock(token).await?;
            return result;
        }
        tokio::time::sleep(REFRESH_WAIT).await;
    }
    Err(ApiError::unavailable(
        "timed out waiting for a session refresh",
    ))
}

async fn refresh(app: &App, sessions: &mut Sessions, token: &str) -> Result<Session, ApiError> {
    let mut session = sessions
        .load(token)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    if session.check_after > unix_time() {
        return Ok(session);
    }
    let refresh_token = session
        .refresh_token
        .as_deref()
        .and_then(|sealed| app.secrets.open("session", sealed).ok());
    let Some(refresh_token) = refresh_token else {
        sessions.destroy(token).await?;
        return Err(ApiError::unauthorized());
    };
    let settings = oidc_settings(app)?;
    let tokens = match app.oidc.refresh(&settings, &refresh_token).await {
        Ok(tokens) => tokens,
        Err(RefreshError::Rejected) => {
            sessions.destroy(token).await?;
            return Err(ApiError::unauthorized());
        }
        Err(RefreshError::Unavailable(e)) => return Err(ApiError::unavailable(e)),
    };
    let identity = app
        .oidc
        .identity(&settings, &tokens.id_token, None)
        .await
        .map_err(ApiError::unavailable)?;
    let Some(role) = identity
        .role
        .filter(|_| identity.subject == session.subject)
    else {
        sessions.destroy(token).await?;
        return Err(ApiError::unauthorized());
    };
    save_user(app, settings.issuer(), &identity, role, false).await?;

    session.role = role;
    session.username = identity.username;
    session.display_name = identity.display_name;
    session.email = identity.email;
    session.id_token = tokens.id_token;
    if let Some(new) = tokens.refresh_token {
        session.refresh_token = Some(app.secrets.seal("session", &new));
    }
    session.check_after = unix_time() + tokens.expires_in;
    let ttl = session.ttl(tokens.refresh_expires_in);
    if !sessions.update(token, &session, ttl).await? {
        return Err(ApiError::unauthorized());
    }
    Ok(session)
}

/// Extractor for any signed-in user.
pub struct CurrentUser(pub Session);

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &AppState) -> Result<Self, ApiError> {
        let origin = Origin::from_request_parts(parts, app).await?;
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar
            .get(&cookie_name(SESSION_COOKIE, &origin))
            .ok_or_else(ApiError::unauthorized)?;
        current_session(app, token.value()).await.map(CurrentUser)
    }
}

/// Extractor for administrators.
pub struct AdminUser(pub Session);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &AppState) -> Result<Self, ApiError> {
        let CurrentUser(session) = CurrentUser::from_request_parts(parts, app).await?;
        match session.role {
            Role::Admin => Ok(AdminUser(session)),
            Role::User => Err(ApiError::forbidden()),
        }
    }
}

pub async fn me(CurrentUser(session): CurrentUser) -> Json<Value> {
    Json(json!({
        "id": session.user_id,
        "username": session.username,
        "display_name": session.display_name,
        "email": session.email,
        "role": session.role,
    }))
}

/// Ends the local session and tells the browser where to go to end the Keycloak one.
pub async fn logout(
    State(app): State<AppState>,
    origin: Origin,
    jar: CookieJar,
) -> Result<Response, ApiError> {
    let mut id_token = None;
    if let Some(token) = jar.get(&cookie_name(SESSION_COOKIE, &origin)) {
        let mut sessions = sessions(&app).await?;
        id_token = sessions.load(token.value()).await?.map(|s| s.id_token);
        sessions.destroy(token.value()).await?;
    }
    let redirect = end_session_url(&app, &origin, id_token)
        .await
        .unwrap_or_else(|_| "/".to_owned());
    let jar = jar.add(removal(SESSION_COOKIE, &origin));
    Ok((jar, Json(json!({ "redirect": redirect }))).into_response())
}

async fn end_session_url(
    app: &App,
    origin: &Origin,
    id_token: Option<String>,
) -> anyhow::Result<String> {
    let settings = oidc::Settings::from_tunables(&app.tunables.snapshot())?;
    let provider = app.oidc.provider(&settings).await?;
    let mut url = Url::parse(&provider.end_session_endpoint)?;
    url.query_pairs_mut()
        .append_pair("client_id", &settings.client_id)
        .append_pair("post_logout_redirect_uri", &format!("{}/", origin.url()));
    if let Some(id_token) = id_token {
        url.query_pairs_mut()
            .append_pair("id_token_hint", &id_token);
    }
    Ok(url.into())
}

#[derive(Deserialize)]
pub struct LogoutForm {
    logout_token: String,
}

/// Keycloak calls this when a session ends there (sign-out elsewhere, admin action).
pub async fn backchannel_logout(
    State(app): State<AppState>,
    Form(form): Form<LogoutForm>,
) -> Result<StatusCode, ApiError> {
    let settings = oidc_settings(&app)?;
    let (session_id, subject) = app
        .oidc
        .logout_token(&settings, &form.logout_token)
        .await
        .map_err(|e| {
            warn!("rejected back-channel logout: {e:#}");
            ApiError::new(StatusCode::BAD_REQUEST, "invalid logout token")
        })?;
    let mut sessions = sessions(&app).await?;
    match (session_id, subject) {
        (Some(sid), _) => sessions.destroy_indexed("sid", &sid).await?,
        (None, Some(subject)) => sessions.destroy_indexed("subject", &subject).await?,
        (None, None) => {}
    }
    Ok(StatusCode::OK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_to_stays_on_this_site() {
        assert_eq!(
            safe_return_to(Some("/settings?a=1".into())),
            "/settings?a=1"
        );
        for bad in [
            "//evil.com",
            "https://evil.com",
            "/\\evil.com",
            "/a\r\nb",
            "",
        ] {
            assert_eq!(safe_return_to(Some(bad.into())), "/", "{bad:?}");
        }
        assert_eq!(safe_return_to(None), "/");
    }
}
