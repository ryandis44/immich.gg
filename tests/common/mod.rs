//! Test harness: a throwaway database, the real application on a random port, and a fake
//! Keycloak and Immich. Needs PostgreSQL 18+ (a role that may create databases) and Valkey, located
//! by `TEST_DB_*` and `TEST_VALKEY_*`.

// Each test binary uses its own share of these helpers.
#![allow(dead_code)]

pub mod fake_immich;

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use aws_lc_rs::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use axum::{
    Form, Json, Router,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use immichgg::{
    App, AppState,
    config::Config,
    http,
    oidc::{digest, random_token},
    unix_time,
};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::{Client, header, redirect};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use tokio::net::TcpListener;

pub const CLIENT_ID: &str = "immich.gg";
pub const CLIENT_SECRET: &str = "test-client-secret";
pub const SECRET_KEY: &str = "integration-test-secret-key-0123456789";
pub const SETUP_TOKEN: &str = "integration-setup-token";

fn env(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

/// Who the fake Keycloak signs in next, and how it behaves.
#[derive(Clone)]
pub struct Person {
    pub subject: String,
    pub username: String,
    pub roles: Option<Value>,
}

impl Person {
    pub fn new(username: &str, role: Option<&str>) -> Self {
        Self {
            subject: format!("subject-{username}"),
            username: username.to_owned(),
            roles: role.map(|r| json!([r])),
        }
    }
}

struct Grant {
    person: Person,
    nonce: String,
    challenge: String,
    redirect_uri: String,
}

#[derive(Default)]
pub struct KeycloakState {
    pub next: Option<Person>,
    /// Access token lifetime; 0 makes every request refresh.
    pub expires_in: u64,
    /// Refresh tokens stop working, as when a session is ended in Keycloak.
    pub revoked: bool,
    /// Role returned on refresh, when it differs from the one at sign-in.
    pub refreshed_roles: Option<Value>,
    pub refreshes: u32,
    codes: HashMap<String, Grant>,
    sessions: HashMap<String, Person>,
}

#[derive(Clone)]
pub struct Fake {
    pub url: String,
    pub state: Arc<Mutex<KeycloakState>>,
    pub library: fake_immich::Shared,
    signing_key: Arc<EncodingKey>,
    public_key: Arc<String>,
}

impl Fake {
    pub async fn start() -> Self {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fake = Fake {
            url: format!("http://{}", listener.local_addr().unwrap()),
            state: Arc::new(Mutex::new(KeycloakState {
                expires_in: 300,
                ..Default::default()
            })),
            library: Default::default(),
            signing_key: Arc::new(EncodingKey::from_ed_der(pkcs8.as_ref())),
            public_key: Arc::new(URL_SAFE_NO_PAD.encode(pair.public_key().as_ref())),
        };
        let router = Router::new()
            .route(
                "/realms/test/.well-known/openid-configuration",
                get(discovery),
            )
            .route("/realms/test/certs", get(certs))
            .route("/realms/test/auth", get(authorize))
            .route("/realms/test/token", post(token))
            .route(
                "/api/server/ping",
                get(|| async { Json(json!({"res": "pong"})) }),
            )
            .route(
                "/api/server/version",
                get(|| async { Json(json!({"major": 4, "minor": 0, "patch": 1})) }),
            )
            .with_state(fake.clone())
            .merge(fake_immich::router(fake.library.clone()));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        fake
    }

    pub fn issuer(&self) -> String {
        format!("{}/realms/test", self.url)
    }

    pub fn sign(&self, mut claims: Value) -> String {
        let defaults = json!({
            "iss": self.issuer(),
            "aud": CLIENT_ID,
            "iat": unix_time(),
            "exp": unix_time() + 300,
        });
        for (key, value) in defaults.as_object().unwrap() {
            claims
                .as_object_mut()
                .unwrap()
                .entry(key)
                .or_insert(value.clone());
        }
        let mut header = Header::new(Algorithm::EdDSA);
        header.kid = Some("test-key".into());
        jsonwebtoken::encode(&header, &claims, &self.signing_key).unwrap()
    }

    fn tokens(&self, person: &Person, nonce: Option<&str>) -> Value {
        let mut state = self.state.lock().unwrap();
        let mut claims = json!({
            "sub": person.subject,
            "sid": format!("sid-{}", person.username),
            "preferred_username": person.username,
            "name": format!("{} Person", person.username),
            "email": format!("{}@example.com", person.username),
        });
        if let Some(roles) = &person.roles {
            claims["immichgg_role"] = roles.clone();
        }
        if let Some(nonce) = nonce {
            claims["nonce"] = nonce.into();
        }
        let refresh_token = random_token();
        state.sessions.insert(refresh_token.clone(), person.clone());
        let expires_in = state.expires_in;
        drop(state);
        json!({
            "id_token": self.sign(claims),
            "refresh_token": refresh_token,
            "expires_in": expires_in,
            "refresh_expires_in": 1800,
        })
    }
}

async fn discovery(State(fake): State<Fake>) -> Json<Value> {
    let issuer = fake.issuer();
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/auth"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/certs"),
        "end_session_endpoint": format!("{issuer}/logout"),
    }))
}

async fn certs(State(fake): State<Fake>) -> Json<Value> {
    Json(json!({ "keys": [{
        "kty": "OKP", "crv": "Ed25519", "alg": "EdDSA", "use": "sig",
        "kid": "test-key", "x": *fake.public_key,
    }]}))
}

async fn authorize(
    State(fake): State<Fake>,
    Query(query): Query<HashMap<String, String>>,
) -> Redirect {
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["code_challenge_method"], "S256");
    let code = random_token();
    let mut state = fake.state.lock().unwrap();
    let person = state.next.clone().expect("choose who signs in first");
    state.codes.insert(
        code.clone(),
        Grant {
            person,
            nonce: query["nonce"].clone(),
            challenge: query["code_challenge"].clone(),
            redirect_uri: query["redirect_uri"].clone(),
        },
    );
    Redirect::to(&format!(
        "{}?code={code}&state={}",
        query["redirect_uri"], query["state"]
    ))
}

fn oauth_error(status: StatusCode, error: &str) -> Response {
    (status, Json(json!({ "error": error }))).into_response()
}

async fn token(State(fake): State<Fake>, Form(form): Form<HashMap<String, String>>) -> Response {
    if form["client_id"] != CLIENT_ID || form["client_secret"] != CLIENT_SECRET {
        return oauth_error(StatusCode::UNAUTHORIZED, "unauthorized_client");
    }
    let invalid_grant = || oauth_error(StatusCode::BAD_REQUEST, "invalid_grant");
    match form["grant_type"].as_str() {
        "authorization_code" => {
            let grant = fake.state.lock().unwrap().codes.remove(&form["code"]);
            match grant {
                Some(grant)
                    if grant.redirect_uri == form["redirect_uri"]
                        && grant.challenge == digest(&form["code_verifier"]) =>
                {
                    Json(fake.tokens(&grant.person, Some(&grant.nonce))).into_response()
                }
                _ => invalid_grant(),
            }
        }
        "refresh_token" => {
            let person = {
                let mut state = fake.state.lock().unwrap();
                state.refreshes += 1;
                let person = state.sessions.remove(&form["refresh_token"]);
                let roles = state.refreshed_roles.clone();
                person.filter(|_| !state.revoked).map(|mut p| {
                    if roles.is_some() {
                        p.roles = roles;
                    }
                    p
                })
            };
            match person {
                Some(person) => Json(fake.tokens(&person, None)).into_response(),
                None => invalid_grant(),
            }
        }
        _ => oauth_error(StatusCode::BAD_REQUEST, "unsupported_grant_type"),
    }
}

pub struct TestDatabase {
    pub name: String,
}

impl TestDatabase {
    async fn admin() -> PgConnection {
        let url = format!(
            "postgres://{}:{}@{}:{}/postgres",
            env("TEST_DB_USER", "postgres"),
            env("TEST_DB_PASSWORD", "postgres"),
            env("TEST_DB_HOST", "127.0.0.1"),
            env("TEST_DB_PORT", "5432"),
        );
        PgConnection::connect(&url)
            .await
            .expect("integration tests need PostgreSQL (see TEST_DB_* in the README)")
    }

    pub async fn create() -> Self {
        let name = format!("igg_test_{:016x}", rand::random::<u64>());
        sqlx::query(AssertSqlSafe(format!("CREATE DATABASE {name}")))
            .execute(&mut Self::admin().await)
            .await
            .unwrap();
        Self { name }
    }

    pub async fn drop_database(self) {
        sqlx::query(AssertSqlSafe(format!(
            "DROP DATABASE {} WITH (FORCE)",
            self.name
        )))
        .execute(&mut Self::admin().await)
        .await
        .unwrap();
    }
}

pub fn config(database: &str, extra: &[(&str, &str)]) -> Config {
    let static_dir = std::env::temp_dir().join("igg-test-static");
    std::fs::create_dir_all(static_dir.join("_app/immutable")).unwrap();
    let shell = "<!doctype html><head></head><body>app shell</body>";
    std::fs::write(static_dir.join("index.html"), shell).unwrap();
    std::fs::write(static_dir.join("_app/immutable/a.js"), "export {}").unwrap();

    let mut vars: HashMap<String, String> = [
        ("DB_HOST", env("TEST_DB_HOST", "127.0.0.1")),
        ("DB_PORT", env("TEST_DB_PORT", "5432")),
        ("DB_USER", env("TEST_DB_USER", "postgres")),
        ("DB_PASSWORD", env("TEST_DB_PASSWORD", "postgres")),
        ("DB_NAME", database.to_owned()),
        ("APP_SECRET_KEY", SECRET_KEY.to_owned()),
        ("SETUP_TOKEN", SETUP_TOKEN.to_owned()),
        ("STATIC_DIR", static_dir.display().to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    vars.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    Config::from_lookup(|name| vars.get(name).cloned()).unwrap()
}

pub struct TestApp {
    pub app: AppState,
    pub url: String,
    pub fake: Fake,
    pub prefix: String,
    database: TestDatabase,
}

impl TestApp {
    /// An application with a fresh database that still needs setup.
    pub async fn start(extra: &[(&str, &str)]) -> Self {
        let database = TestDatabase::create().await;
        let app = App::start(config(&database.name, extra)).await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let service = http::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
        Self {
            app,
            url,
            fake: Fake::start().await,
            prefix: format!("igg-test-{:016x}:", rand::random::<u64>()),
            database,
        }
    }

    /// An application that has been through setup.
    pub async fn configured() -> Self {
        let test = Self::start(&[]).await;
        let result = test.setup(test.values()).await;
        assert_eq!(result["saved"], true, "{result}");
        test
    }

    pub fn values(&self) -> HashMap<&'static str, String> {
        HashMap::from([
            ("KEYCLOAK_URL", self.fake.url.clone()),
            ("KEYCLOAK_REALM", "test".into()),
            ("KEYCLOAK_CLIENT_ID", CLIENT_ID.into()),
            ("KEYCLOAK_CLIENT_SECRET", CLIENT_SECRET.into()),
            ("VALKEY_HOST", env("TEST_VALKEY_HOST", "127.0.0.1")),
            ("VALKEY_PORT", env("TEST_VALKEY_PORT", "6379")),
            ("VALKEY_KEY_PREFIX", self.prefix.clone()),
            ("IMMICH_URL", self.fake.url.clone()),
        ])
    }

    pub async fn setup(&self, values: HashMap<&'static str, String>) -> Value {
        client()
            .post(format!("{}/api/setup", self.url))
            .header("x-setup-token", SETUP_TOKEN)
            .json(&json!({ "values": values }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    pub async fn get(&self, client: &Client, path: &str) -> reqwest::Response {
        client
            .get(format!("{}{path}", self.url))
            .send()
            .await
            .unwrap()
    }

    /// Goes through the whole redirect dance, returning the browser and where it ended up.
    pub async fn sign_in(&self, person: Person) -> (Client, String) {
        self.fake.state.lock().unwrap().next = Some(person);
        let browser = client();
        let login = self
            .get(&browser, "/api/auth/login?return_to=/settings")
            .await;
        let at_keycloak = browser.get(location(&login)).send().await.unwrap();
        let callback = browser.get(location(&at_keycloak)).send().await.unwrap();
        let landed = location(&callback);
        (browser, landed)
    }

    pub async fn stop(self) {
        self.app.db.close().await;
        self.database.drop_database().await;
    }
}

/// A browser-like client that keeps cookies and lets tests follow redirects one at a time.
pub fn client() -> Client {
    Client::builder()
        .cookie_store(true)
        .redirect(redirect::Policy::none())
        .build()
        .unwrap()
}

pub fn location(response: &reqwest::Response) -> String {
    assert!(
        response.status().is_redirection(),
        "expected a redirect, got {}",
        response.status()
    );
    response.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned()
}
