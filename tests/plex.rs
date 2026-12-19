use app::domain::providers::services::plex::{PlexClient, PlexError};
use laravel::http::Method;
use laravel::http::client::{self, Response};
use laravel::testing::prelude::*;

const SERVER: &str = "https://plex.test:32400";

async fn get_sections(app: &Application) -> Result<Response, PlexError> {
    let plex = app.resolve::<PlexClient>().await;

    plex.get(SERVER, "/library/sections", &[], &[]).await
}

#[laravel::test]
async fn requests_identify_lundflix_and_carry_the_token(app: Application) -> laravel::Result<()> {
    let http = client::fake()
        .with("plex.test*", json!({ "MediaContainer": { "size": 1 } }))
        .prevent_stray_requests();
    let plex = app.resolve::<PlexClient>().await;

    let response = plex
        .get(
            SERVER,
            "/library/sections/1/all",
            &[("type", "2")],
            &[("X-Plex-Container-Size", "50")],
        )
        .await?;

    assert_eq!(response.json::<serde_json::Value>()?["MediaContainer"]["size"], 1);
    http.assert_sent_count(1);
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
    let _http = client::fake().with("plex.test*", 401);

    let result = get_sections(&app).await;

    assert!(matches!(result, Err(PlexError::AuthenticationFailed)));
}

#[laravel::test]
async fn other_unsuccessful_statuses_are_request_failures(app: Application) {
    for status in [403, 404, 500] {
        let _http = client::fake().with("plex.test*", status);

        let Err(PlexError::RequestFailed { url, source }) = get_sections(&app).await else {
            panic!("a {status} should be a request failure");
        };

        assert_eq!(url, "https://plex.test:32400/library/sections");
        assert_eq!(source.response().unwrap().status(), status);
    }
}

#[laravel::test]
async fn an_unreachable_server_is_a_request_failure(app: Application) {
    let _http = client::fake().with("plex.test*", client::failed_connection());

    let result = get_sections(&app).await;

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
        .prevent_stray_requests();
    let plex = app.resolve::<PlexClient>().await;

    assert_eq!(plex.relay_uri().await?, "https://relay.test");
    http.assert_sent(|request| {
        request.url() == "https://clients.plex.tv/api/v2/resources?includeHttps=1&includeRelay=1&includeIPv6=1"
            && request.has_header("x-plex-token", "testing-token")
    });

    Ok(())
}

#[laravel::test]
async fn a_server_without_a_relay_is_never_reached_directly(app: Application) {
    let _http = client::fake().with(
        "clients.plex.tv/*",
        json!([{ "provides": "server", "owned": true, "connections": [
            { "uri": "https://direct.test", "relay": false },
        ] }]),
    );
    let plex = app.resolve::<PlexClient>().await;

    assert!(matches!(plex.relay_uri().await, Err(PlexError::RelayUnavailable)));
}

#[laravel::test]
async fn unreadable_server_details_dont_leak_tokens(app: Application) {
    let _http = client::fake().with("clients.plex.tv/*", json!([{ "accessToken": "server-secret" }]));
    let plex = app.resolve::<PlexClient>().await;

    let error = plex.relay_uri().await.unwrap_err();

    assert!(matches!(error, PlexError::UnreadableResources(_)));
    assert!(!format!("{error} {error:?}").contains("server-secret"));
}
