mod common;

use common::{
    fake_immich::{ALL, FakeAsset},
    *,
};
use immichgg::{art, sync};
use reqwest::{Client, StatusCode, header};
use serde_json::{Value, json};
use uuid::Uuid;

const KEY: &str = "good-key";

fn id(n: u128) -> Uuid {
    Uuid::from_u128(0x1111_1111_1111_4111_8111_0000_0000_0000 + n)
}

const ADA: u128 = 100;
const GRACE: u128 = 101;
const CLIPS: u128 = 200;
const OTHER: u128 = 201;

/// Five assets in the clips album and one outside it.
fn seed(test: &TestApp) {
    let mut library = test.fake.library.lock().unwrap();
    library.keys.insert(KEY.into(), ALL.to_vec());
    let asset = |n, video, taken, people: &[(u128, Option<&'static str>, bool)]| FakeAsset {
        id: id(n),
        video,
        taken,
        people: people
            .iter()
            .map(|&(p, name, h)| (id(p), name, h))
            .collect(),
        theirs: false,
    };
    library.assets = vec![
        asset(
            1,
            true,
            "2026-03-01T10:00:00.000Z",
            &[(ADA, Some("Ada"), false)],
        ),
        asset(
            2,
            false,
            "2026-02-01T10:00:00.000Z",
            &[(ADA, Some("Ada"), false), (GRACE, Some("Grace"), false)],
        ),
        asset(3, false, "2025-12-31T23:59:59.000Z", &[(102, None, false)]),
        asset(
            4,
            true,
            "2025-06-01T10:00:00.000Z",
            &[(103, Some("Hidden"), true)],
        ),
        asset(5, false, "2024-01-01T00:00:00.000Z", &[]),
        asset(6, false, "2023-01-01T00:00:00.000Z", &[]),
    ];
    library.albums = vec![
        (id(CLIPS), "Game clips", (1..=5).map(id).collect()),
        (id(OTHER), "Holiday", vec![id(6)]),
    ];
    library.tags = vec![
        (id(300), "Video Games/Halo", vec![id(1), id(2), id(6)]),
        (id(301), "Video Games/Halo/Forge", vec![id(2)]),
        (id(302), "Video Games/Portal", vec![id(2), id(4)]),
        (id(303), "People/Ada", vec![id(3)]),
        (id(304), "Video Games", vec![id(5)]),
    ];
}

async fn body(response: reqwest::Response) -> Value {
    response.json().await.unwrap()
}

async fn send(
    test: &TestApp,
    client: &Client,
    method: reqwest::Method,
    path: &str,
    input: Value,
) -> (StatusCode, Value) {
    let response = client
        .request(method, format!("{}{path}", test.url))
        .json(&input)
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// A signed-in browser with the key linked, the clips album chosen and synced.
async fn synced(test: &TestApp) -> Client {
    seed(test);
    let (browser, _) = test.sign_in(Person::new("ada", Some("user"))).await;
    let (status, saved) = send(
        test,
        &browser,
        reqwest::Method::PUT,
        "/api/immich/key",
        json!({ "api_key": KEY }),
    )
    .await;
    assert_eq!(
        (status, &saved["saved"]),
        (StatusCode::OK, &json!(true)),
        "{saved}"
    );
    let (status, _) = send(
        test,
        &browser,
        reqwest::Method::PUT,
        "/api/immich/albums",
        json!({ "album_ids": [id(CLIPS)] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(sync::sync_next(&test.app).await.unwrap());
    browser
}

async fn ids(test: &TestApp, browser: &Client, query: &str) -> Vec<Uuid> {
    let page = body(
        test.get(browser, &format!("/api/library/assets?{query}"))
            .await,
    )
    .await;
    page["items"]
        .as_array()
        .unwrap_or_else(|| panic!("{page}"))
        .iter()
        .map(|i| i["id"].as_str().unwrap().parse().unwrap())
        .collect()
}

#[tokio::test]
async fn key_permissions_are_checked_one_by_one() {
    let test = TestApp::configured().await;
    seed(&test);
    test.fake.library.lock().unwrap().keys.insert(
        "weak-key".into(),
        vec!["asset.read", "album.read", "person.read"],
    );
    let (browser, _) = test.sign_in(Person::new("ada", Some("user"))).await;

    let (_, result) = send(
        &test,
        &browser,
        reqwest::Method::POST,
        "/api/immich/key/test",
        json!({ "api_key": "weak-key" }),
    )
    .await;
    assert_eq!(result["ok"], false);
    let granted: Vec<(&str, bool)> = result["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["name"].as_str().unwrap(), p["granted"].as_bool().unwrap()))
        .collect();
    assert_eq!(
        granted,
        [
            ("asset.read", true),
            ("asset.view", false),
            ("asset.download", false),
            ("album.read", true),
            ("tag.read", false),
            ("person.read", true),
            ("user.read", false),
        ]
    );

    // A key lacking something required is not stored.
    let (_, refused) = send(
        &test,
        &browser,
        reqwest::Method::PUT,
        "/api/immich/key",
        json!({ "api_key": "weak-key" }),
    )
    .await;
    assert_eq!(refused["saved"], false);
    let account = body(test.get(&browser, "/api/immich/account").await).await;
    assert_eq!(account["account"], Value::Null);

    let (status, wrong) = send(
        &test,
        &browser,
        reqwest::Method::PUT,
        "/api/immich/key",
        json!({ "api_key": "no-such-key" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(wrong["error"], "Immich rejected the API key");
    test.stop().await;
}

#[tokio::test]
async fn the_key_is_sealed_and_never_returned() {
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    let account = test
        .get(&browser, "/api/immich/account")
        .await
        .text()
        .await
        .unwrap();
    assert!(!account.contains(KEY), "{account}");
    assert!(account.contains("Fake Immich User"));
    let (stored,): (String,) = sqlx::query_as("SELECT api_key FROM immich_accounts")
        .fetch_one(&test.app.db)
        .await
        .unwrap();
    assert!(stored.starts_with("enc:v1:") && !stored.contains(KEY));

    // The stored key can be tested again without typing it.
    let (_, result) = send(
        &test,
        &browser,
        reqwest::Method::POST,
        "/api/immich/key/test",
        json!({}),
    )
    .await;
    assert_eq!(result["ok"], true);
    test.stop().await;
}

#[tokio::test]
async fn sync_builds_games_and_people_from_the_chosen_albums() {
    let test = TestApp::configured().await;
    let browser = synced(&test).await;

    let account = body(test.get(&browser, "/api/immich/account").await).await;
    assert_eq!(account["account"]["sync"]["assets"], 5);
    assert_eq!(account["account"]["sync"]["error"], Value::Null);
    assert!(account["account"]["sync"]["synced_at"].is_string());

    let facets = body(test.get(&browser, "/api/library/facets").await).await;
    assert_eq!(
        (&facets["videos"], &facets["images"]),
        (&json!(2), &json!(3))
    );
    // Assets 3 and 5 carry tags, but none that names a game.
    assert_eq!(facets["untagged"], 2);
    let games: Vec<(&str, i64, i64)> = facets["games"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            (
                g["name"].as_str().unwrap(),
                g["count"].as_i64().unwrap(),
                g["videos"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(games, [("Halo", 2, 1), ("Portal", 2, 1)]);
    assert_eq!(facets["games"][0]["cover_id"], json!(id(1)));
    // Unnamed and hidden faces are left out.
    let people: Vec<&str> = facets["people"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(people, ["Ada", "Grace"]);
    assert_eq!(facets["years"], json!([2026, 2025, 2024]));

    let detail = body(
        test.get(&browser, &format!("/api/library/assets/{}", id(2)))
            .await,
    )
    .await;
    assert_eq!(detail["games"], json!(["Halo", "Portal"]));
    assert_eq!(detail["people"].as_array().unwrap().len(), 2);
    assert_eq!(detail["size_bytes"], 1234);
    test.stop().await;
}

#[tokio::test]
async fn other_peoples_clips_in_an_album_sync_without_games() {
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    test.fake.library.lock().unwrap().assets[0].theirs = true;
    sqlx::query("UPDATE immich_accounts SET sync_requested_at = now()")
        .execute(&test.app.db)
        .await
        .unwrap();
    assert!(sync::sync_next(&test.app).await.unwrap());

    let account = body(test.get(&browser, "/api/immich/account").await).await;
    assert_eq!(account["account"]["sync"]["error"], Value::Null);
    assert_eq!(account["account"]["sync"]["assets"], 5);
    assert_eq!(ids(&test, &browser, "game=Halo").await, [id(2)]);
    assert!(ids(&test, &browser, "untagged=true").await.contains(&id(1)));
    test.stop().await;
}

#[tokio::test]
async fn browsing_filters_orders_and_pages() {
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    let all: Vec<Uuid> = (1..=5).map(id).collect();

    assert_eq!(ids(&test, &browser, "").await, all);
    let mut oldest = all.clone();
    oldest.reverse();
    assert_eq!(ids(&test, &browser, "order=asc").await, oldest);
    assert_eq!(ids(&test, &browser, "game=Portal").await, [id(2), id(4)]);
    assert_eq!(ids(&test, &browser, "untagged=true").await, [id(3), id(5)]);
    assert_eq!(ids(&test, &browser, "type=video").await, [id(1), id(4)]);
    assert_eq!(ids(&test, &browser, "year=2025").await, [id(3), id(4)]);
    assert_eq!(
        ids(&test, &browser, &format!("person={}&type=image", id(ADA))).await,
        [id(2)]
    );
    assert!(
        ids(&test, &browser, "game=Halo'%20OR%201=1--")
            .await
            .is_empty()
    );

    for order in ["desc", "asc"] {
        let mut seen = Vec::new();
        let mut cursor = String::new();
        loop {
            let path = format!("/api/library/assets?limit=2&order={order}&cursor={cursor}");
            let page = body(test.get(&browser, &path).await).await;
            seen.extend(
                page["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|i| i["id"].as_str().unwrap().parse::<Uuid>().unwrap()),
            );
            match page["next_cursor"].as_str() {
                Some(next) => cursor = next.to_owned(),
                None => break,
            }
        }
        let expected = if order == "desc" { &all } else { &oldest };
        assert_eq!(&seen, expected, "{order}");
    }
    test.stop().await;
}

#[tokio::test]
async fn resync_follows_immich_and_failures_keep_the_library() {
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    // Nothing is due straight after a sync.
    assert!(!sync::sync_next(&test.app).await.unwrap());

    {
        let mut library = test.fake.library.lock().unwrap();
        library.albums[0].2.retain(|a| *a != id(1));
        library.tags[2].2 = vec![id(5)];
    }
    let resync = async || {
        let (status, _) = send(
            &test,
            &browser,
            reqwest::Method::POST,
            "/api/immich/sync",
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert!(sync::sync_next(&test.app).await.unwrap());
    };
    resync().await;
    assert_eq!(ids(&test, &browser, "").await, [id(2), id(3), id(4), id(5)]);
    assert_eq!(ids(&test, &browser, "game=Portal").await, [id(5)]);

    test.fake.library.lock().unwrap().broken = true;
    resync().await;
    let account = body(test.get(&browser, "/api/immich/account").await).await;
    let error = account["account"]["sync"]["error"].as_str().unwrap();
    assert!(error.contains("search is broken"), "{error}");
    assert_eq!(ids(&test, &browser, "").await.len(), 4);

    // Trashed in Immich, though still in the album.
    {
        let mut library = test.fake.library.lock().unwrap();
        library.broken = false;
        library.trashed = vec![id(3)];
    }
    resync().await;
    assert_eq!(ids(&test, &browser, "").await, [id(2), id(4), id(5)]);

    // An album that is no longer shared empties the library rather than failing.
    {
        let mut library = test.fake.library.lock().unwrap();
        library.albums.remove(0);
    }
    resync().await;
    assert!(ids(&test, &browser, "").await.is_empty());
    test.stop().await;
}

#[tokio::test]
async fn only_one_worker_syncs_an_account() {
    let test = TestApp::configured().await;
    let _browser = synced(&test).await;
    sqlx::query("UPDATE immich_accounts SET sync_requested_at = now()")
        .execute(&test.app.db)
        .await
        .unwrap();
    let results = tokio::join!(
        sync::sync_next(&test.app),
        sync::sync_next(&test.app),
        sync::sync_next(&test.app),
    );
    let ran = [results.0, results.1, results.2]
        .into_iter()
        .filter(|r| *r.as_ref().unwrap())
        .count();
    assert_eq!(ran, 1);
    test.stop().await;
}

#[tokio::test]
async fn libraries_are_private_to_their_owner() {
    let test = TestApp::configured().await;
    let owner = synced(&test).await;
    let (other, _) = test.sign_in(Person::new("uma", Some("admin"))).await;

    let picture = format!("/api/library/assets/{}/thumbnail?v=1", id(1));
    let response = test.get(&owner, &picture).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/webp");
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, max-age=31536000, immutable"
    );
    assert_eq!(
        response.text().await.unwrap(),
        format!("thumbnail of {}", id(1))
    );
    let face = format!("/api/library/people/{}/thumbnail", id(ADA));
    assert_eq!(test.get(&owner, &face).await.status(), StatusCode::OK);

    // Not in the owner's chosen albums, although the key could fetch it.
    let outside = format!("/api/library/assets/{}/thumbnail", id(6));
    assert_eq!(
        test.get(&owner, &outside).await.status(),
        StatusCode::NOT_FOUND
    );

    for path in [&picture, &face, &format!("/api/library/assets/{}", id(1))] {
        assert_eq!(
            test.get(&other, path).await.status(),
            StatusCode::NOT_FOUND,
            "{path}"
        );
        assert_eq!(
            test.get(&client(), path).await.status(),
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }
    assert!(ids(&test, &other, "").await.is_empty());
    test.stop().await;
}

#[tokio::test]
async fn unlinking_removes_everything_synced() {
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    let (status, _) = send(
        &test,
        &browser,
        reqwest::Method::DELETE,
        "/api/immich/key",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    for table in [
        "immich_accounts",
        "immich_albums",
        "assets",
        "asset_games",
        "people",
    ] {
        let (count,): (i64,) =
            sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(&test.app.db)
                .await
                .unwrap();
        assert_eq!(count, 0, "{table}");
    }
    let (status, _) = send(
        &test,
        &browser,
        reqwest::Method::POST,
        "/api/immich/sync",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    test.stop().await;
}

async fn share(test: &TestApp, browser: &Client, asset: u128, hours: Value) -> (StatusCode, Value) {
    let input = json!({ "asset_id": id(asset), "expires_in_hours": hours });
    send(test, browser, reqwest::Method::POST, "/api/shares", input).await
}

#[tokio::test]
async fn originals_stream_in_ranges_and_download_under_their_name() {
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    let original = format!("{}/api/library/assets/{}/original", test.url, id(1));

    let part = browser
        .get(&original)
        .header(header::RANGE, "bytes=0-7")
        .send()
        .await
        .unwrap();
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert!(
        part.headers()[header::CONTENT_RANGE]
            .to_str()
            .unwrap()
            .starts_with("bytes 0-7/")
    );
    // MOV is served as MP4 so that browsers will try it.
    assert_eq!(part.headers()[header::CONTENT_TYPE], "video/mp4");
    assert_eq!(
        part.headers()[header::CACHE_CONTROL],
        "private, max-age=300"
    );
    assert_eq!(part.text().await.unwrap(), "original");

    let saved = browser
        .get(format!("{original}?download=true"))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.headers()[header::CONTENT_TYPE], "video/quicktime");
    assert_eq!(
        saved.headers()[header::CONTENT_DISPOSITION],
        format!("attachment; filename*=UTF-8''{}.mp4", id(1)).as_str()
    );

    let head = browser.head(&original).send().await.unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(head.headers()[header::ACCEPT_RANGES], "bytes");

    let copy = test
        .get(&browser, &format!("/api/library/assets/{}/video", id(1)))
        .await;
    assert_eq!(copy.text().await.unwrap(), format!("playback of {}", id(1)));
    let outside = format!("/api/library/assets/{}/original", id(6));
    assert_eq!(
        test.get(&browser, &outside).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client().get(&original).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    test.stop().await;
}

#[tokio::test]
async fn a_share_link_opens_one_item_to_anyone() {
    let test = TestApp::configured().await;
    let browser = synced(&test).await;

    let (status, made) = share(&test, &browser, 1, json!(24)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let url = made["url"].as_str().unwrap().to_owned();
    let token = url
        .strip_prefix(&format!("{}/s/", test.url))
        .unwrap()
        .to_owned();
    assert!(made["expires_at"].is_string());
    let (digest, sealed): (String, String) =
        sqlx::query_as("SELECT token_digest, token FROM shares")
            .fetch_one(&test.app.db)
            .await
            .unwrap();
    assert!(!digest.contains(&token) && sealed.starts_with("enc:v1:"));

    let anyone = client();
    let page = anyone.get(&url).send().await.unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
    let html = page.text().await.unwrap();
    assert!(html.contains("<title>Halo clip</title>"), "{html}");
    assert!(html.contains(&format!(r#"property="og:video" content="{url}/video.mp4""#)));

    let info = test
        .get(&anyone, &format!("/api/share/{token}"))
        .await
        .text()
        .await
        .unwrap();
    // Names of people and files are not published.
    for private in ["Ada", &id(1).to_string(), "Fake Immich User"] {
        assert!(!info.contains(private), "{private} in {info}");
    }
    for (suffix, body) in [
        ("original", format!("original of {}", id(1))),
        ("video.mp4", format!("playback of {}", id(1))),
        ("image.jpg", format!("thumbnail of {}", id(1))),
    ] {
        let response = anyone.get(format!("{url}/{suffix}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{suffix}");
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        assert_eq!(response.text().await.unwrap(), body);
    }
    let saved = anyone
        .get(format!("{url}/original?download=true"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        saved.headers()[header::CONTENT_DISPOSITION],
        "attachment; filename*=UTF-8''Halo%20clip%202026-03-01.mp4"
    );

    // Nobody else can see or revoke the owner's links.
    let (other, _) = test.sign_in(Person::new("uma", Some("admin"))).await;
    assert_eq!(
        body(test.get(&other, "/api/shares").await).await["shares"],
        json!([])
    );
    let path = format!("/api/shares/{}", made["id"].as_str().unwrap());
    let (status, _) = send(&test, &other, reqwest::Method::DELETE, &path, json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        anyone.get(&url).send().await.unwrap().status(),
        StatusCode::OK
    );

    let (status, _) = send(&test, &browser, reqwest::Method::DELETE, &path, json!({})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    for suffix in ["", "/original", "/video.mp4", "/image.jpg"] {
        let response = anyone.get(format!("{url}{suffix}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{suffix}");
    }
    test.stop().await;
}

#[tokio::test]
async fn links_stop_when_they_expire_or_the_item_leaves() {
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    let status_of = async |url: &str| client().get(url).send().await.unwrap().status();

    assert_eq!(
        share(&test, &browser, 6, Value::Null).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        share(&test, &browser, 1, json!(0)).await.0,
        StatusCode::BAD_REQUEST
    );
    let (status, _) = send(
        &test,
        &browser,
        reqwest::Method::POST,
        "/api/shares",
        json!({ "asset_id": id(1) }),
    )
    .await;
    assert!(status.is_client_error(), "an expiry has to be chosen");

    let (_, forever) = share(&test, &browser, 2, Value::Null).await;
    assert_eq!(forever["expires_at"], Value::Null);
    let (_, brief) = share(&test, &browser, 1, json!(1)).await;
    let brief = brief["url"].as_str().unwrap();
    sqlx::query(
        "UPDATE shares SET expires_at = now() - interval '1 second' WHERE expires_at IS NOT NULL",
    )
    .execute(&test.app.db)
    .await
    .unwrap();
    assert_eq!(status_of(brief).await, StatusCode::NOT_FOUND);

    // Taken out of the album: the link goes quiet, and returns if the item does.
    let forever = forever["url"].as_str().unwrap();
    let resync = async |members: Vec<Uuid>| {
        test.fake.library.lock().unwrap().albums[0].2 = members;
        sqlx::query("UPDATE immich_accounts SET sync_requested_at = now()")
            .execute(&test.app.db)
            .await
            .unwrap();
        assert!(sync::sync_next(&test.app).await.unwrap());
    };
    resync(vec![id(1)]).await;
    assert_eq!(status_of(forever).await, StatusCode::NOT_FOUND);
    let listed = body(test.get(&browser, "/api/shares").await).await;
    let states: Vec<(bool, bool)> = listed["shares"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["expired"].as_bool().unwrap(),
                s["unavailable"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(states, [(true, false), (false, true)]);
    resync(vec![id(1), id(2)]).await;
    assert_eq!(status_of(forever).await, StatusCode::OK);

    // A public URL set by the administrator is used in links.
    test.app
        .tunables
        .apply(
            &[("PUBLIC_URL", Some("https://clips.example.com".into()))],
            "test",
        )
        .await
        .unwrap();
    let (_, public) = share(&test, &browser, 1, Value::Null).await;
    assert!(
        public["url"]
            .as_str()
            .unwrap()
            .starts_with("https://clips.example.com/s/")
    );

    send(
        &test,
        &browser,
        reqwest::Method::DELETE,
        "/api/immich/key",
        json!({}),
    )
    .await;
    assert_eq!(status_of(forever).await, StatusCode::NOT_FOUND);
    test.stop().await;
}

#[tokio::test]
async fn discord_gets_the_original_only_when_it_can_play_it() {
    const H264: &[u8] = include_bytes!("../web/e2e/fixtures/clip.mp4");
    const HEVC: &[u8] = include_bytes!("../web/e2e/fixtures/clip-hevc.mp4");
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    test.fake.library.lock().unwrap().files = [
        (id(1), (H264.to_vec(), b"copy".to_vec())),
        (id(4), (HEVC.to_vec(), H264.to_vec())),
    ]
    .into();

    let embedded = async |asset: u128| {
        let (_, made) = share(&test, &browser, asset, Value::Null).await;
        let url = made["url"].as_str().unwrap().to_owned();
        let html = client()
            .get(&url)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let tag = r#"<meta property="og:video" content=""#;
        let video = html.split(tag).nth(1).unwrap().split('"').next().unwrap();
        video.strip_prefix(&url).unwrap().to_owned()
    };
    assert_eq!(embedded(1).await, "/original.mp4");
    assert_eq!(embedded(4).await, "/video.mp4");
    let stored: Vec<(bool, i64)> =
        sqlx::query_as("SELECT h264, copy_bytes FROM assets WHERE h264 IS NOT NULL ORDER BY h264")
            .fetch_all(&test.app.db)
            .await
            .unwrap();
    assert_eq!(stored, [(false, H264.len() as i64), (true, 4)]);

    // Not an MP4 at all: its first bytes read as a box far larger than the file.
    let avi = b"RIFF   AVI LIST and more".to_vec();
    test.fake
        .library
        .lock()
        .unwrap()
        .files
        .insert(id(1), (avi, b"copy".to_vec()));
    sqlx::query("UPDATE assets SET h264 = NULL")
        .execute(&test.app.db)
        .await
        .unwrap();
    assert_eq!(embedded(1).await, "/video.mp4");
    let (known,): (Option<bool>,) = sqlx::query_as("SELECT h264 FROM assets WHERE asset_id = $1")
        .bind(id(1))
        .fetch_one(&test.app.db)
        .await
        .unwrap();
    assert_eq!(known, Some(false));
    test.fake
        .library
        .lock()
        .unwrap()
        .files
        .insert(id(1), (H264.to_vec(), b"copy".to_vec()));
    sqlx::query("UPDATE assets SET h264 = NULL")
        .execute(&test.app.db)
        .await
        .unwrap();

    test.app
        .tunables
        .apply(&[("EMBED_MAX_ORIGINAL_MB", Some("0".into()))], "test")
        .await
        .unwrap();
    assert_eq!(embedded(1).await, "/video.mp4");
    test.stop().await;
}

async fn call(
    test: &TestApp,
    client: &Client,
    method: reqwest::Method,
    path: &str,
    input: Value,
) -> StatusCode {
    send(test, client, method, path, input).await.0
}

async fn collection(test: &TestApp, browser: &Client, name: &str, assets: &[u128]) -> String {
    use reqwest::Method as M;
    let input = json!({ "name": name });
    let (status, made) = send(test, browser, M::POST, "/api/collections", input).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id_of = made["id"].as_str().unwrap().to_owned();
    for &asset in assets {
        let path = format!("/api/collections/{id_of}/items/{}", id(asset));
        assert_eq!(
            call(test, browser, M::PUT, &path, json!({})).await,
            StatusCode::NO_CONTENT
        );
    }
    id_of
}

#[tokio::test]
async fn titles_are_the_owners_and_show_on_links() {
    use reqwest::Method as M;
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    let (other, _) = test.sign_in(Person::new("uma", Some("admin"))).await;
    let path = format!("/api/library/assets/{}/title", id(1));
    let words = json!({ "title": "  Ace  ", "description": "Last round" });

    let denied = call(&test, &other, M::PUT, &path, words.clone()).await;
    assert_eq!(denied, StatusCode::NOT_FOUND);
    let long = json!({ "title": "x".repeat(101) });
    let refused = call(&test, &browser, M::PUT, &path, long).await;
    assert_eq!(refused, StatusCode::BAD_REQUEST);
    let saved = call(&test, &browser, M::PUT, &path, words).await;
    assert_eq!(saved, StatusCode::NO_CONTENT);

    let detail = format!("/api/library/assets/{}", id(1));
    let shown = body(test.get(&browser, &detail).await).await;
    assert_eq!(
        (&shown["title"], &shown["description"]),
        (&json!("Ace"), &json!("Last round"))
    );
    let (_, made) = share(&test, &browser, 1, Value::Null).await;
    assert_eq!(made["name"], "Ace");
    let url = made["url"].as_str().unwrap();
    let html = client()
        .get(url)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains("<title>Ace</title>"), "{html}");
    assert!(html.contains("content=\"Last round\n0:31"), "{html}");

    // Cleared, it goes back to the game's name.
    let cleared = call(&test, &browser, M::PUT, &path, json!({})).await;
    assert_eq!(cleared, StatusCode::NO_CONTENT);
    let shown = body(test.get(&browser, &detail).await).await;
    assert_eq!(shown["title"], Value::Null);
    test.stop().await;
}

#[tokio::test]
async fn collections_gather_items_across_games() {
    use reqwest::Method as M;
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    let (other, _) = test.sign_in(Person::new("uma", Some("admin"))).await;
    let best = collection(&test, &browser, "Best of 2026", &[1, 4, 4]).await;
    let query = format!("collection={best}");

    assert_eq!(ids(&test, &browser, &query).await, [id(1), id(4)]);
    assert!(ids(&test, &other, &query).await.is_empty());
    let facets = body(test.get(&browser, "/api/library/facets").await).await;
    assert_eq!(facets["collections"][0]["count"], 2);
    let detail = body(
        test.get(&browser, &format!("/api/library/assets/{}", id(1)))
            .await,
    )
    .await;
    assert_eq!(detail["collections"], json!([best]));

    let path = format!("/api/collections/{best}");
    let outside = format!("{path}/items/{}", id(6));
    let inside = format!("{path}/items/{}", id(1));
    let name = json!({ "name": "best OF 2026" });
    for (who, method, path) in [
        (&browser, M::PUT, &outside),
        (&other, M::PUT, &inside),
        (&other, M::DELETE, &inside),
        (&other, M::PATCH, &path),
        (&other, M::DELETE, &path),
    ] {
        let status = call(&test, who, method, path, name.clone()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    let taken = call(&test, &browser, M::POST, "/api/collections", name).await;
    assert_eq!(taken, StatusCode::CONFLICT);
    let second = collection(&test, &browser, "Funny", &[]).await;
    let clash = json!({ "name": "Best of 2026" });
    let renamed = call(
        &test,
        &browser,
        M::PATCH,
        &format!("/api/collections/{second}"),
        clash,
    )
    .await;
    assert_eq!(renamed, StatusCode::CONFLICT);

    // Unlinking removes the synced library, not what the user made.
    call(&test, &browser, M::DELETE, "/api/immich/key", json!({})).await;
    let list = body(test.get(&browser, "/api/collections").await).await;
    assert_eq!(list["collections"].as_array().unwrap().len(), 2);
    assert_eq!(list["collections"][0]["count"], 0);
    let deleted = call(&test, &browser, M::DELETE, &path, json!({})).await;
    assert_eq!(deleted, StatusCode::NO_CONTENT);
    test.stop().await;
}

#[tokio::test]
async fn a_collection_link_shows_what_it_holds_now() {
    use reqwest::Method as M;
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    let best = collection(&test, &browser, "Best of 2026", &[1, 2]).await;
    let input = json!({ "collection_id": best, "expires_in_hours": null });
    let (status, made) = send(&test, &browser, M::POST, "/api/shares", input).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["name"], "Best of 2026");
    let url = made["url"].as_str().unwrap().to_owned();
    let token = url.rsplit('/').next().unwrap().to_owned();
    let anyone = client();
    let get = async |path: String| anyone.get(path).send().await.unwrap();

    let html = get(url.clone()).await.text().await.unwrap();
    assert!(html.contains("<title>Best of 2026</title>"), "{html}");
    assert!(html.contains("1 clip · 1 screenshot"), "{html}");
    let cover = get(format!("{url}/image.jpg")).await;
    assert_eq!(
        cover.text().await.unwrap(),
        format!("thumbnail of {}", id(1))
    );

    let info_url = format!("{}/api/share/{token}", test.url);
    let text = get(info_url.clone()).await.text().await.unwrap();
    for private in ["Ada", "Grace", &id(1).to_string(), &id(2).to_string()] {
        assert!(!text.contains(private), "{private} in {text}");
    }
    let info: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(info["kind"], "collection");
    let item = info["items"][0]["id"].as_str().unwrap().to_owned();
    for (suffix, expected) in [
        ("original", "original of"),
        ("video.mp4", "playback of"),
        ("image.jpg", "thumbnail of"),
        ("thumb.jpg", "thumbnail of"),
    ] {
        let response = get(format!("{url}/{item}/{suffix}")).await;
        assert_eq!(response.status(), StatusCode::OK, "{suffix}");
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let sent = response.text().await.unwrap();
        assert_eq!(sent, format!("{expected} {}", id(1)));
    }
    // The link alone is not an item, and Immich's IDs do not work as item names.
    for path in ["original".into(), format!("{}/original", id(1))] {
        let response = get(format!("{url}/{path}")).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    // Nor does an item's name work with another item's link.
    let (_, single) = share(&test, &browser, 4, Value::Null).await;
    let single = single["url"].as_str().unwrap();
    let response = get(format!("{single}/{item}/original")).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // Changes to the collection show at once.
    let member = |asset| format!("/api/collections/{best}/items/{}", id(asset));
    call(&test, &browser, M::DELETE, &member(1), json!({})).await;
    call(&test, &browser, M::PUT, &member(4), json!({})).await;
    let info = body(get(info_url.clone()).await).await;
    assert_eq!(info["items"].as_array().unwrap().len(), 2);
    let response = get(format!("{url}/{item}/original")).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let path = format!("/api/collections/{best}");
    call(&test, &browser, M::DELETE, &path, json!({})).await;
    assert_eq!(get(url).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(get(info_url).await.status(), StatusCode::NOT_FOUND);
    let other = collection(&test, &browser, "Other", &[1]).await;
    let input = json!({ "collection_id": other, "expires_in_hours": 1 });
    let (_, made) = send(&test, &browser, M::POST, "/api/shares", input).await;
    let url = made["url"].as_str().unwrap().to_owned();
    assert_eq!(get(url.clone()).await.status(), StatusCode::OK);
    call(&test, &browser, M::DELETE, "/api/immich/key", json!({})).await;
    assert_eq!(get(url).await.status(), StatusCode::NOT_FOUND);
    test.stop().await;
}

/// Just enough of both art services: SteamGridDB knows Halo, IGDB knows Portal.
async fn fake_art() -> String {
    use axum::{
        Json, Router,
        extract::Path,
        http::HeaderMap,
        routing::{get, post},
    };
    fn bearer(headers: &HeaderMap, token: &str) -> bool {
        headers
            .get("authorization")
            .is_some_and(|v| v.as_bytes() == format!("Bearer {token}").as_bytes())
    }
    let router = Router::new()
        .route(
            "/sgdb/search/autocomplete/{term}",
            get(|headers: HeaderMap, Path(term): Path<String>| async move {
                if !bearer(&headers, "sgdb-key") {
                    return Err(axum::http::StatusCode::UNAUTHORIZED);
                }
                let found = if term == "halo" {
                    json!([{ "id": 7, "name": "Halo" }])
                } else {
                    json!([])
                };
                Ok(Json(json!({ "success": true, "data": found })))
            }),
        )
        .route(
            "/sgdb/grids/game/7",
            get(|| async {
                Json(json!({ "success": true, "data": [
                { "url": "https://art.test/full.png", "thumb": "https://art.test/halo.png" }
            ] }))
            }),
        )
        .route(
            "/token",
            post(|body: String| async move {
                if body.contains("client_secret=igdb-secret") {
                    Ok(Json(
                        json!({ "access_token": "igdb-token", "expires_in": 3600 }),
                    ))
                } else {
                    Err(axum::http::StatusCode::FORBIDDEN)
                }
            }),
        )
        .route(
            "/igdb/games",
            post(|headers: HeaderMap, body: String| async move {
                if !bearer(&headers, "igdb-token") || headers["client-id"] != "igdb-id" {
                    return Err(axum::http::StatusCode::UNAUTHORIZED);
                }
                Ok(Json(if body.starts_with("search \"portal\"") {
                    json!([{ "name": "Portal", "cover": { "image_id": "co1" } }])
                } else {
                    json!([])
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

#[tokio::test]
async fn game_art_comes_from_the_sources_that_are_set_up() {
    use reqwest::Method as M;
    let test = TestApp::configured().await;
    let browser = synced(&test).await;
    let fake = fake_art().await;
    let addresses = [
        ("STEAMGRIDDB_API_URL", Some(format!("{fake}/sgdb"))),
        ("IGDB_API_URL", Some(format!("{fake}/igdb"))),
        ("IGDB_TOKEN_URL", Some(format!("{fake}/token"))),
    ];
    test.app.tunables.apply(&addresses, "test").await.unwrap();
    // Nothing is looked up until credentials are given.
    assert!(!art::fetch_next(&test.app).await.unwrap());

    let (admin, _) = test.sign_in(Person::new("root", Some("admin"))).await;
    let save = async |values: Value| {
        let input = json!({ "values": values });
        send(&test, &admin, M::PUT, "/api/admin/settings", input)
            .await
            .1
    };
    let refused = save(json!({ "STEAMGRIDDB_API_KEY": "wrong" })).await;
    assert_eq!(refused["saved"], false, "{refused}");
    let saved = save(json!({
        "STEAMGRIDDB_API_KEY": "sgdb-key",
        "IGDB_CLIENT_ID": "igdb-id",
        "IGDB_CLIENT_SECRET": "igdb-secret",
    }))
    .await;
    assert_eq!(saved["saved"], true, "{saved}");

    // Two games, one lookup at each source a time.
    for _ in 0..2 {
        assert!(art::fetch_next(&test.app).await.unwrap());
    }
    assert!(!art::fetch_next(&test.app).await.unwrap());
    let facets = body(test.get(&browser, "/api/library/facets").await).await;
    assert_eq!(facets["art_sources"], json!(["steamgriddb", "igdb"]));
    let art: Vec<(&Value, &Value)> = facets["games"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| (&g["steamgriddb"], &g["igdb"]))
        .collect();
    let cover = "https://images.igdb.com/igdb/image/upload/t_cover_big_2x/co1.jpg";
    assert_eq!(
        art,
        [
            (&json!("https://art.test/halo.png"), &Value::Null),
            (&Value::Null, &json!(cover)),
        ]
    );

    // A source that fails is given its game back, and does not hold up the other.
    sqlx::query("DELETE FROM game_art")
        .execute(&test.app.db)
        .await
        .unwrap();
    let broken = [("STEAMGRIDDB_API_URL", Some("http://127.0.0.1:1".into()))];
    test.app.tunables.apply(&broken, "test").await.unwrap();
    assert!(art::fetch_next(&test.app).await.unwrap());
    let left: Vec<(String,)> = sqlx::query_as("SELECT source FROM game_art")
        .fetch_all(&test.app.db)
        .await
        .unwrap();
    assert_eq!(left, [("igdb".to_owned(),)]);
    test.stop().await;
}
