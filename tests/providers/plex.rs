use app::domain::providers::services::plex::{Episode, ExternalIds, Movie, PlexClient, PlexError};
use laravel::http::Method;
use laravel::http::client::{self, FakeHandler, HttpFake, Response};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

fn owned_server(relay_uri: &str) -> serde_json::Value {
    json!([{ "provides": "server", "owned": true, "connections": [{ "uri": relay_uri, "relay": true }] }])
}

pub fn fake_server(answer: impl Into<FakeHandler>) -> HttpFake {
    client::fake()
        .with("clients.plex.tv/*", owned_server("https://plex.test:32400"))
        .with("plex.test*", answer)
        .prevent_stray_requests()
}

async fn get_sections(app: &Application) -> Result<Response, PlexError> {
    let plex = app.resolve::<PlexClient>().await;

    plex.get("/library/sections", &[], &[]).await
}

#[laravel::test]
async fn requests_identify_lundflix_and_carry_the_token(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_server(json!({ "MediaContainer": { "size": 1 } }));
    let plex = app.resolve::<PlexClient>().await;

    // Act
    let response = plex
        .get(
            "/library/sections/1/all",
            &[("type", "2")],
            &[("X-Plex-Container-Size", "50")],
        )
        .await?;

    // Assert
    assert_eq!(response.json::<serde_json::Value>()?["MediaContainer"]["size"], 1);
    http.assert_sent(|request| {
        request.method() == Method::GET
            && request.url() == "https://plex.test:32400/library/sections/1/all?type=2"
            && request.has_header("accept", "application/json")
            && request.has_header("x-plex-client-identifier", "lundflix-testing")
            && request.has_header("x-plex-product", "lundflix")
            && request.has_header("x-plex-version", "1.0.0")
            && request.has_header("x-plex-platform", std::env::consts::OS)
            && request.has_header("x-plex-device-name", "lundflix")
            && request.has_header("x-plex-token", "testing-token")
            && request.has_header("x-plex-container-size", "50")
    });

    Ok(())
}

#[laravel::test]
async fn a_rejected_token_is_an_authentication_failure(app: Application) {
    // Arrange
    let _http = fake_server(401);

    // Act
    let result = get_sections(&app).await;

    // Assert
    assert!(matches!(result, Err(PlexError::AuthenticationFailed)));
}

#[laravel::test]
async fn other_unsuccessful_statuses_are_request_failures(app: Application) {
    for status in [403, 404, 500] {
        // Arrange
        let _http = fake_server(status);

        // Act
        let result = get_sections(&app).await;

        // Assert
        let Err(PlexError::RequestFailed { url, source }) = result else {
            panic!("a {status} should be a request failure");
        };

        assert_eq!(url, "https://plex.test:32400/library/sections");
        assert_eq!(source.response().unwrap().status(), status);
    }
}

#[laravel::test]
async fn an_unreachable_server_is_a_request_failure(app: Application) {
    // Arrange
    let _http = fake_server(client::failed_connection());

    // Act
    let result = get_sections(&app).await;

    // Assert
    assert!(matches!(
        result,
        Err(PlexError::RequestFailed {
            source: client::Error::Connection(_),
            ..
        })
    ));
}

#[laravel::test]
async fn temporary_failures_are_retried(app: Application) {
    // Arrange
    let http = client::fake()
        .with(
            "clients.plex.tv/*",
            client::sequence()
                .push(503)
                .push(owned_server("https://plex.test:32400")),
        )
        .with(
            "plex.test*",
            client::sequence().push(client::failed_connection()).push(429).push(200),
        )
        .prevent_stray_requests();

    // Act
    let result = get_sections(&app).await;

    // Assert
    assert!(result.is_ok());
    http.assert_sent_count(5);
}

#[laravel::test]
async fn a_request_is_given_up_after_three_attempts(app: Application) {
    // Arrange
    let http = fake_server(500);

    // Act
    let result = get_sections(&app).await;

    // Assert
    assert!(matches!(result, Err(PlexError::RequestFailed { .. })));
    http.assert_sent_count(4);
}

#[laravel::test]
async fn permanent_failures_are_not_retried(_app: Application) {
    for status in [401, 403, 404] {
        // Arrange
        let http = fake_server(status);
        let plex = PlexClient::new("lundflix-testing", "testing-token");

        // Act
        let result = plex.get("/library/sections", &[], &[]).await;

        // Assert
        assert!(result.is_err());
        http.assert_sent_count(2);
    }
}

#[laravel::test]
async fn the_relay_of_the_owned_server_is_found(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = client::fake()
        .with(
            "clients.plex.tv/*",
            json!([
                { "provides": "client,player", "owned": true, "connections": [
                    { "uri": "https://player-relay.test", "relay": true },
                ] },
                { "provides": "server", "owned": false, "connections": [
                    { "uri": "https://shared-relay.test", "relay": true },
                ] },
                { "provides": "server", "owned": true, "connections": [
                    { "uri": "https://direct.test", "relay": false },
                    { "uri": "https://relay.test", "relay": true },
                ] },
            ]),
        )
        .with("relay.test/*", 200)
        .prevent_stray_requests();

    // Act
    get_sections(&app).await?;

    // Assert
    http.assert_sent(|request| request.url() == "https://relay.test/library/sections");
    http.assert_sent(|request| {
        request.url() == "https://clients.plex.tv/api/v2/resources?includeHttps=1&includeRelay=1&includeIPv6=1"
            && request.has_header("x-plex-token", "testing-token")
    });

    Ok(())
}

#[laravel::test]
async fn the_relay_is_looked_up_once(app: Application) {
    // Arrange
    let http = fake_server(client::sequence().push(200).push(404).push(200));

    // Act
    let first = get_sections(&app).await;
    let missing = get_sections(&app).await;
    let last = get_sections(&app).await;

    // Assert
    assert!(first.is_ok());
    assert!(missing.is_err());
    assert!(last.is_ok());
    http.assert_sent_count(4);
}

#[laravel::test]
async fn the_relay_is_looked_up_again_after_a_failed_connection(app: Application) {
    // Arrange
    let http = client::fake()
        .with(
            "clients.plex.tv/*",
            client::sequence()
                .push(owned_server("https://old-relay.test"))
                .push(owned_server("https://new-relay.test")),
        )
        .with("old-relay.test/*", client::failed_connection())
        .with("new-relay.test/*", 200)
        .prevent_stray_requests();

    // Act
    let unreachable = get_sections(&app).await;
    let reconnected = get_sections(&app).await;

    // Assert
    assert!(unreachable.is_err());
    assert!(reconnected.is_ok());
    http.assert_sent(|request| request.url() == "https://new-relay.test/library/sections");
}

#[laravel::test]
async fn a_server_without_a_relay_is_never_reached_directly(app: Application) {
    // Arrange
    let http = client::fake().with(
        "clients.plex.tv/*",
        json!([{ "provides": "server", "owned": true, "connections": [
            { "uri": "https://direct.test", "relay": false },
        ] }]),
    );

    // Act
    let result = get_sections(&app).await;

    // Assert
    assert!(matches!(result, Err(PlexError::RelayUnavailable)));
    http.assert_sent_count(1);
}

#[laravel::test]
async fn unreadable_server_details_dont_leak_tokens(app: Application) {
    // Arrange
    let _http = client::fake().with("clients.plex.tv/*", json!([{ "accessToken": "server-secret" }]));

    // Act
    let error = get_sections(&app).await.unwrap_err();

    // Assert
    assert!(matches!(error, PlexError::UnreadableResources(_)));
    assert!(!format!("{error} {error:?}").contains("server-secret"));
}

#[laravel::test]
async fn the_server_name_is_the_one_its_owner_chose(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_server(json!({ "MediaContainer": { "friendlyName": "Black Lodge" } }));
    let plex = app.resolve::<PlexClient>().await;

    // Act
    let name = plex.server_name().await?;

    // Assert
    assert_eq!(name, "Black Lodge");
    http.assert_sent(|request| request.url() == "https://plex.test:32400/");

    Ok(())
}

fn libraries(libraries: &[(&str, &str)]) -> serde_json::Value {
    let directory: Vec<_> = libraries
        .iter()
        .map(|(key, kind)| json!({ "key": key, "type": kind }))
        .collect();

    json!({ "MediaContainer": { "Directory": directory } })
}

fn items(metadata: serde_json::Value) -> serde_json::Value {
    json!({ "MediaContainer": { "Metadata": metadata } })
}

fn movie(id: &str) -> serde_json::Value {
    json!({ "ratingKey": id, "title": "The Guest", "addedAt": 1_700_000_000 })
}

fn episode(id: &str) -> serde_json::Value {
    json!({
        "ratingKey": id,
        "title": "Pilot",
        "addedAt": 1_700_000_000,
        "grandparentRatingKey": "20",
        "grandparentTitle": "Twin Peaks",
    })
}

fn fake_libraries() -> HttpFake {
    client::fake()
        .with("clients.plex.tv/*", owned_server("https://plex.test:32400"))
        .prevent_stray_requests()
}

#[laravel::test]
async fn recently_added_items_come_from_every_movie_and_show_library(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_libraries()
        .with(
            "/library/sections/1/recentlyAdded*",
            items(json!([{
                "ratingKey": "10",
                "title": "The Guest",
                "addedAt": 1_700_000_000,
                "year": 2014,
                "Guid": [{ "id": "imdb://tt2980592" }, { "id": "tmdb://241254" }, { "id": "tvdb://16545" }],
            }])),
        )
        .with(
            "/library/sections/2/recentlyAdded*",
            items(json!([{
                "ratingKey": "22",
                "title": "Pilot",
                "addedAt": 1_700_000_100,
                "grandparentRatingKey": "20",
                "grandparentTitle": "Twin Peaks",
                "parentRatingKey": "21",
                "parentIndex": 1,
                "index": 3,
                "Guid": [{ "id": "imdb://tt0278784" }, { "id": "tmdb://974160" }, { "id": "tvdb://127131" }],
            }])),
        )
        .with("/library/sections/3/recentlyAdded*", items(json!([movie("30")])))
        .with("/library/sections/4/recentlyAdded*", items(json!([episode("40")])))
        .with(
            "/library/sections",
            libraries(&[("1", "movie"), ("2", "show"), ("3", "movie"), ("4", "show")]),
        );
    let plex = app.resolve::<PlexClient>().await;

    // Act
    let recent = plex.recently_added(50).await?;

    // Assert
    assert_eq!(
        recent.movies[0],
        Movie {
            id: "10".to_owned(),
            title: "The Guest".to_owned(),
            added_at: Timestamp::from_second(1_700_000_000)?,
            external_ids: ExternalIds {
                imdb: Some("tt2980592".to_owned()),
                tmdb: Some("241254".to_owned()),
                tvdb: Some("16545".to_owned()),
            },
            year: Some(2014),
        }
    );
    assert_eq!(
        recent.episodes[0],
        Episode {
            id: "22".to_owned(),
            title: "Pilot".to_owned(),
            added_at: Timestamp::from_second(1_700_000_100)?,
            external_ids: ExternalIds {
                imdb: Some("tt0278784".to_owned()),
                tmdb: Some("974160".to_owned()),
                tvdb: Some("127131".to_owned()),
            },
            show_id: "20".to_owned(),
            show_title: "Twin Peaks".to_owned(),
            season_id: Some("21".to_owned()),
            season_number: Some(1),
            episode_number: Some(3),
        }
    );
    assert_eq!(recent.movies.len(), 2);
    assert_eq!(recent.movies[1].id, "30");
    assert_eq!(recent.episodes.len(), 2);
    assert_eq!(recent.episodes[1].id, "40");

    Ok(())
}

#[laravel::test]
async fn recently_added_requests_are_limited_to_movies_and_episodes(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_libraries().with("/recentlyAdded*", items(json!([]))).with(
        "/library/sections",
        libraries(&[("1", "movie"), ("2", "show"), ("3", "artist"), ("4", "photo")]),
    );
    let plex = app.resolve::<PlexClient>().await;

    // Act
    plex.recently_added(25).await?;

    // Assert
    for url in [
        "https://plex.test:32400/library/sections/1/recentlyAdded?includeGuids=1",
        "https://plex.test:32400/library/sections/2/recentlyAdded?includeGuids=1&type=4",
    ] {
        http.assert_sent(|request| {
            request.url() == url
                && request.has_header("x-plex-container-start", "0")
                && request.has_header("x-plex-container-size", "25")
        });
    }
    http.assert_sent_count(4);

    Ok(())
}

#[laravel::test]
async fn recently_added_items_can_lack_optional_details(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut unmatched_movie = movie("10");
    unmatched_movie["Guid"] = json!([{ "id": "local://10" }]);

    let _http = fake_libraries()
        .with("/library/sections/1/recentlyAdded*", items(json!([unmatched_movie])))
        .with("/library/sections/2/recentlyAdded*", items(json!([episode("22")])))
        .with(
            "/library/sections/3/recentlyAdded*",
            json!({ "MediaContainer": { "size": 0 } }),
        )
        .with(
            "/library/sections",
            libraries(&[("1", "movie"), ("2", "show"), ("3", "movie")]),
        );
    let plex = app.resolve::<PlexClient>().await;

    // Act
    let recent = plex.recently_added(50).await?;

    // Assert
    let [movie] = recent.movies.as_slice() else {
        panic!("the empty library should add no movies");
    };
    assert_eq!(movie.external_ids, ExternalIds::default());
    assert_eq!(movie.year, None);

    let [episode] = recent.episodes.as_slice() else {
        panic!("the episode should be returned");
    };
    assert_eq!(episode.external_ids, ExternalIds::default());
    assert_eq!(episode.season_id, None);
    assert_eq!(episode.season_number, None);
    assert_eq!(episode.episode_number, None);

    Ok(())
}

#[laravel::test]
async fn one_failing_library_fails_the_whole_recently_added_call(app: Application) {
    // Arrange
    let http = fake_libraries()
        .with("/library/sections/1/recentlyAdded*", items(json!([movie("10")])))
        .with("/library/sections/2/recentlyAdded*", 500)
        .with("/library/sections", libraries(&[("1", "movie"), ("2", "show")]));
    let plex = app.resolve::<PlexClient>().await;

    // Act
    let result = plex.recently_added(50).await;

    // Assert
    assert!(matches!(
        result,
        Err(PlexError::RequestFailed { url, .. }) if url.ends_with("/library/sections/2/recentlyAdded")
    ));
    http.assert_sent(|request| request.url().contains("/library/sections/1/recentlyAdded"));
}

#[laravel::test]
async fn recently_added_items_that_cant_be_read_are_an_error(app: Application) {
    // Arrange
    let _http = fake_libraries()
        .with("/recentlyAdded*", items(json!([{ "title": "The Guest" }])))
        .with("/library/sections", libraries(&[("1", "movie")]));
    let plex = app.resolve::<PlexClient>().await;

    // Act
    let result = plex.recently_added(50).await;

    // Assert
    assert!(matches!(result, Err(PlexError::UnreadableLibrary(_))));
}
