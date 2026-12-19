use app::domain::providers::services::plex::{PlexClient, PlexError};
use laravel::http::Method;
use laravel::http::client::{self, FakeHandler, HttpFake, Response};
use laravel::testing::prelude::*;

fn owned_server(relay_uri: &str) -> serde_json::Value {
    json!([{ "provides": "server", "owned": true, "connections": [{ "uri": relay_uri, "relay": true }] }])
}

fn fake_server(answer: impl Into<FakeHandler>) -> HttpFake {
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
