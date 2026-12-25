mod common;

use std::time::Duration;

use common::*;
use immichgg::{App, http, unix_time};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};

async fn body(response: reqwest::Response) -> Value {
    response.json().await.unwrap()
}

fn check<'a>(result: &'a Value, name: &str) -> &'a Value {
    result["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no {name} check in {result}"))
}

#[tokio::test]
async fn setup_requires_the_token_and_working_services() {
    let test = TestApp::start(&[]).await;
    let browser = client();

    let status = body(test.get(&browser, "/api/setup/status").await).await;
    assert_eq!(status, json!({ "required": true }));
    assert_eq!(
        test.get(&browser, "/api/setup/fields").await.status(),
        StatusCode::UNAUTHORIZED
    );
    let fields_url = format!("{}/api/setup/fields", test.url);
    let wrong = browser
        .get(&fields_url)
        .header("x-setup-token", "wrong")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    let missing = test.setup(Default::default()).await;
    assert_eq!(missing["saved"], false);
    assert_eq!(check(&missing, "IMMICH_URL")["ok"], false);

    let mut values = test.values();
    values.insert("KEYCLOAK_CLIENT_SECRET", "nope".into());
    let refused = test.setup(values).await;
    assert_eq!(refused["saved"], false);
    assert_eq!(check(&refused, "Keycloak")["ok"], false);
    assert_eq!(check(&refused, "Valkey")["ok"], true, "{refused}");
    assert_eq!(check(&refused, "Immich")["detail"], "Immich 4.0.1");

    let done = test.setup(test.values()).await;
    assert_eq!(done["saved"], true, "{done}");

    let status = body(test.get(&browser, "/api/setup/status").await).await;
    assert_eq!(status, json!({ "required": false }));
    let again = browser
        .get(&fields_url)
        .header("x-setup-token", SETUP_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(again.status(), StatusCode::CONFLICT);

    let (stored,): (String,) =
        sqlx::query_as("SELECT value FROM tunables WHERE variable = 'KEYCLOAK_CLIENT_SECRET'")
            .fetch_one(&test.app.db)
            .await
            .unwrap();
    assert!(stored.starts_with("enc:v1:"), "secret stored in clear");
    test.stop().await;
}

#[tokio::test]
async fn generated_setup_token_is_shared_between_instances() {
    let test = TestApp::start(&[("SETUP_TOKEN", "")]).await;
    let first = test.app.setup_token().await.unwrap();
    let second = App::start(test.app.config.clone()).await.unwrap();
    assert_eq!(second.setup_token().await.unwrap(), first);
    assert!(first.len() >= 40);
    second.db.close().await;
    test.stop().await;
}

#[tokio::test]
async fn roles_decide_who_gets_in() {
    let test = TestApp::configured().await;

    let (admin, landed) = test.sign_in(Person::new("ada", Some("admin"))).await;
    assert_eq!(landed, "/settings");
    let me = body(test.get(&admin, "/api/auth/me").await).await;
    assert_eq!(me["username"], "ada");
    assert_eq!(me["role"], "admin");
    let settings = test.get(&admin, "/api/admin/settings").await;
    assert_eq!(settings.headers()[header::CACHE_CONTROL], "no-store");
    let settings = body(settings).await;
    let secret = settings["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "KEYCLOAK_CLIENT_SECRET")
        .unwrap();
    assert_eq!(secret["value"], "", "secrets are write-only");
    assert_eq!(secret["is_set"], true);

    let (user, _) = test.sign_in(Person::new("uma", Some("user"))).await;
    assert_eq!(
        body(test.get(&user, "/api/auth/me").await).await["role"],
        "user"
    );
    assert_eq!(
        test.get(&user, "/api/admin/settings").await.status(),
        StatusCode::FORBIDDEN
    );

    let (stranger, landed) = test.sign_in(Person::new("sam", None)).await;
    assert_eq!(landed, "/denied?reason=no_role");
    assert_eq!(
        test.get(&stranger, "/api/auth/me").await.status(),
        StatusCode::UNAUTHORIZED
    );

    let users: Vec<(String, String)> =
        sqlx::query_as("SELECT username, role FROM users ORDER BY username")
            .fetch_all(&test.app.db)
            .await
            .unwrap();
    assert_eq!(
        users,
        [
            ("ada".into(), "admin".into()),
            ("uma".into(), "user".into())
        ]
    );
    test.stop().await;
}

#[tokio::test]
async fn callback_is_bound_to_the_browser_and_single_use() {
    let test = TestApp::configured().await;
    test.fake.state.lock().unwrap().next = Some(Person::new("ada", Some("admin")));

    let victim = client();
    let login = test.get(&victim, "/api/auth/login").await;
    let at_keycloak = victim.get(location(&login)).send().await.unwrap();
    let callback = location(&at_keycloak);

    // Another browser cannot complete the sign-in (login CSRF).
    let other = client().get(&callback).send().await.unwrap();
    assert_eq!(location(&other), "/denied?reason=expired");

    let first = victim.get(&callback).send().await.unwrap();
    assert_eq!(location(&first), "/");
    let replay = victim.get(&callback).send().await.unwrap();
    assert_eq!(location(&replay), "/denied?reason=expired");
    test.stop().await;
}

#[tokio::test]
async fn sessions_follow_keycloak() {
    let test = TestApp::configured().await;
    test.fake.state.lock().unwrap().expires_in = 0;
    let (browser, _) = test.sign_in(Person::new("ada", Some("admin"))).await;

    let me = body(test.get(&browser, "/api/auth/me").await).await;
    assert_eq!(me["role"], "admin");
    assert_eq!(test.fake.state.lock().unwrap().refreshes, 1);

    // A role change applies at the next refresh.
    test.fake.state.lock().unwrap().refreshed_roles = Some(json!(["user"]));
    assert_eq!(
        body(test.get(&browser, "/api/auth/me").await).await["role"],
        "user"
    );

    test.fake.state.lock().unwrap().revoked = true;
    assert_eq!(
        test.get(&browser, "/api/auth/me").await.status(),
        StatusCode::UNAUTHORIZED
    );
    test.stop().await;
}

#[tokio::test]
async fn parallel_requests_refresh_once() {
    let test = TestApp::configured().await;
    test.fake.state.lock().unwrap().expires_in = 0;
    let (browser, _) = test.sign_in(Person::new("ada", Some("admin"))).await;
    // The refreshed tokens stay fresh, so only one refresh is due.
    test.fake.state.lock().unwrap().expires_in = 300;

    let requests = (0..12).map(|_| {
        let browser = browser.clone();
        let url = format!("{}/api/auth/me", test.url);
        tokio::spawn(async move { browser.get(url).send().await.unwrap().status() })
    });
    for request in requests.collect::<Vec<_>>() {
        assert_eq!(request.await.unwrap(), StatusCode::OK);
    }
    assert_eq!(test.fake.state.lock().unwrap().refreshes, 1);
    test.stop().await;
}

#[tokio::test]
async fn logout_ends_the_session_and_refuses_other_sites() {
    let test = TestApp::configured().await;
    let (browser, _) = test.sign_in(Person::new("ada", Some("admin"))).await;
    let logout = format!("{}/api/auth/logout", test.url);

    for (name, value) in [
        ("sec-fetch-site", "cross-site"),
        ("origin", "https://evil.com"),
    ] {
        let forged = browser
            .post(&logout)
            .header(name, value)
            .send()
            .await
            .unwrap();
        assert_eq!(forged.status(), StatusCode::FORBIDDEN, "{name}");
    }
    assert_eq!(
        test.get(&browser, "/api/auth/me").await.status(),
        StatusCode::OK
    );

    let response = browser
        .post(&logout)
        .header("sec-fetch-site", "same-origin")
        .send()
        .await
        .unwrap();
    let redirect = body(response).await["redirect"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(redirect.starts_with(&format!("{}/logout?", test.fake.issuer())));
    assert!(redirect.contains("id_token_hint="), "{redirect}");
    assert_eq!(
        test.get(&browser, "/api/auth/me").await.status(),
        StatusCode::UNAUTHORIZED
    );
    test.stop().await;
}

#[tokio::test]
async fn keycloak_can_end_sessions_over_the_back_channel() {
    let test = TestApp::configured().await;
    let (browser, _) = test.sign_in(Person::new("ada", Some("admin"))).await;
    let (bystander, _) = test.sign_in(Person::new("uma", Some("user"))).await;
    let url = format!("{}/api/auth/backchannel-logout", test.url);
    let send = |token: String| client().post(&url).form(&[("logout_token", token)]).send();
    let event = json!({ "http://schemas.openid.net/event/backchannel-logout": {} });

    // An ID token is not a logout token.
    let id_token = test
        .fake
        .sign(json!({ "sub": "subject-ada", "sid": "sid-ada" }));
    assert_eq!(
        send(id_token).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    let expired = test
        .fake
        .sign(json!({ "sid": "sid-ada", "events": event, "exp": unix_time() - 600 }));
    assert_eq!(
        send(expired).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );

    let token = test.fake.sign(json!({ "sid": "sid-ada", "events": event }));
    assert_eq!(send(token).await.unwrap().status(), StatusCode::OK);
    assert_eq!(
        test.get(&browser, "/api/auth/me").await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        test.get(&bystander, "/api/auth/me").await.status(),
        StatusCode::OK
    );
    test.stop().await;
}

#[tokio::test]
async fn changes_reach_other_instances() {
    let test = TestApp::configured().await;
    let other = App::start(test.app.config.clone()).await.unwrap();
    let watcher = other.clone();
    let watching = tokio::spawn(async move { watcher.tunables.watch().await });
    tokio::time::sleep(Duration::from_millis(500)).await;

    // A change made outside the application, as with psql.
    sqlx::query("INSERT INTO tunables (variable, value) VALUES ('CUSTOM', '0x2a')")
        .execute(&test.app.db)
        .await
        .unwrap();
    let mut seen = None;
    for _ in 0..50 {
        seen = other.tunables.snapshot().integer("CUSTOM");
        if seen.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(seen, Some(42));
    watching.abort();
    let _ = watching.await;
    other.db.close().await;
    test.stop().await;
}

#[tokio::test]
async fn a_different_secret_key_is_reported() {
    let test = TestApp::configured().await;
    let mut config = test.app.config.clone();
    config.secret_key = "a-completely-different-secret-key-000".into();
    let error = App::start(config).await.err().expect("must not start");
    assert!(error.to_string().contains("APP_SECRET_KEY"), "{error}");
    test.stop().await;
}

#[tokio::test]
async fn environment_overrides_are_locked() {
    let test = TestApp::start(&[("IGG_IMMICH_URL", "http://127.0.0.1:1")]).await;
    let response = client()
        .get(format!("{}/api/setup/fields", test.url))
        .header("x-setup-token", SETUP_TOKEN)
        .send()
        .await
        .unwrap();
    let fields = body(response).await;
    let immich = fields["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "IMMICH_URL")
        .unwrap();
    assert_eq!(immich["locked"], true);
    assert_eq!(immich["value"], "http://127.0.0.1:1");

    // The submitted value is ignored in favour of the (unreachable) override.
    let result = test.setup(test.values()).await;
    assert_eq!(result["saved"], false);
    assert_eq!(check(&result, "Immich")["ok"], false);
    test.stop().await;
}

#[tokio::test]
async fn admins_change_settings_and_only_related_failures_block() {
    let test = TestApp::configured().await;
    let (admin, _) = test.sign_in(Person::new("ada", Some("admin"))).await;
    let url = format!("{}/api/admin/settings", test.url);
    let save = |values: Value| admin.put(&url).json(&json!({ "values": values })).send();

    let broken = body(
        save(json!({ "IMMICH_URL": "http://127.0.0.1:1" }))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(broken["saved"], false, "{broken}");

    // Immich going down does not stop an unrelated change.
    sqlx::query("UPDATE tunables SET value = 'http://127.0.0.1:1' WHERE variable = 'IMMICH_URL'")
        .execute(&test.app.db)
        .await
        .unwrap();
    test.app.tunables.refresh().await.unwrap();
    let unrelated = body(save(json!({ "SESSION_MAX_HOURS": "24" })).await.unwrap()).await;
    assert_eq!(unrelated["saved"], true, "{unrelated}");
    assert_eq!(
        test.app.tunables.snapshot().integer("SESSION_MAX_HOURS"),
        Some(24)
    );
    let (by,): (String,) =
        sqlx::query_as("SELECT updated_by FROM tunables WHERE variable = 'SESSION_MAX_HOURS'")
            .fetch_one(&test.app.db)
            .await
            .unwrap();
    assert_eq!(by, "ada");
    test.stop().await;
}

#[tokio::test]
async fn health_metrics_and_static_files() {
    let test = TestApp::configured().await;
    let browser = client();

    assert_eq!(
        test.get(&browser, "/healthz").await.status(),
        StatusCode::OK
    );
    let ready = body(test.get(&browser, "/readyz").await).await;
    assert_eq!(
        ready,
        json!({ "database": true, "valkey": true, "configured": true })
    );

    // Client-side routes get the app shell, never cached for good.
    let shell = test.get(&browser, "/settings").await;
    assert_eq!(shell.status(), StatusCode::OK);
    assert_eq!(shell.headers()[header::CACHE_CONTROL], "no-cache");
    assert_eq!(shell.headers()["x-frame-options"], "DENY");
    assert!(shell.text().await.unwrap().contains("app shell"));

    let asset = test.get(&browser, "/_app/immutable/a.js").await;
    assert!(
        asset.headers()[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    let gone = test.get(&browser, "/_app/immutable/missing.js").await;
    assert_eq!(gone.headers()[header::CACHE_CONTROL], "no-cache");

    let unknown = test.get(&browser, "/api/nope").await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    // Metrics are not served on the public port.
    let public = test.get(&browser, "/metrics").await.text().await.unwrap();
    assert!(public.contains("app shell"));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let metrics_url = format!("http://{}/metrics", listener.local_addr().unwrap());
    let router = http::metrics_router(test.app.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let metrics = browser
        .get(metrics_url)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    for name in [
        "igg_http_requests_total",
        "igg_build_info",
        "igg_db_connections",
        "igg_configured 1",
    ] {
        assert!(metrics.contains(name), "{name} missing from\n{metrics}");
    }
    test.stop().await;
}
