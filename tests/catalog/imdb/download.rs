use app::domain::catalog::services::imdb::{Download, ImdbError, download};
use laravel::http::client;
use laravel::testing::prelude::*;

const URL: &str = "https://datasets.imdbws.com/title.ratings.tsv.gz";

#[laravel::test]
async fn an_unchanged_dataset_is_not_downloaded_again(_app: Application) -> laravel::Result<()> {
    // Arrange
    let http = client::fake()
        .with("datasets.imdbws.com/*", 304)
        .prevent_stray_requests();

    // Act
    let result = download(URL, Some("\"abc123\"")).await?;

    // Assert
    assert!(matches!(result, Download::NotModified));
    http.assert_sent(|request| request.url() == URL && request.has_header("if-none-match", "\"abc123\""));

    Ok(())
}

#[laravel::test]
async fn a_changed_dataset_is_saved_with_its_etag(_app: Application) -> laravel::Result<()> {
    // Arrange
    let body = "tconst\taverageRating\tnumVotes\ntt0000001\t7.3\t10\ntt0000002\t8.1\t20\n";
    let http = client::fake()
        .with(
            "datasets.imdbws.com/*",
            client::response().header("etag", "\"def456\"").body(body),
        )
        .prevent_stray_requests();

    // Act
    let result = download(URL, None).await?;

    // Assert
    let Download::Fetched { path, etag } = result else {
        panic!("the dataset should be downloaded");
    };
    assert_eq!(std::fs::read_to_string(&path)?, body);
    assert!(path.starts_with(laravel::config().app.storage_path("app/imdb")));
    assert_eq!(etag.as_deref(), Some("\"def456\""));
    http.assert_sent(|request| request.header("if-none-match").is_none());

    Ok(())
}

#[laravel::test]
async fn a_download_is_deleted_when_dropped(_app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = client::fake()
        .with("datasets.imdbws.com/*", "tconst\n")
        .prevent_stray_requests();
    let Download::Fetched { path, .. } = download(URL, None).await? else {
        panic!("the dataset should be downloaded");
    };
    let saved = path.to_path_buf();

    // Act
    drop(path);

    // Assert
    assert!(!saved.exists());

    Ok(())
}

#[laravel::test]
async fn a_missing_dataset_is_a_request_failure(_app: Application) {
    // Arrange
    let _http = client::fake()
        .with("datasets.imdbws.com/*", 404)
        .prevent_stray_requests();

    // Act
    let result = download(URL, None).await;

    // Assert
    let Err(ImdbError::RequestFailed { url, source }) = result else {
        panic!("a 404 should be a request failure");
    };
    assert_eq!(url, URL);
    assert_eq!(source.response().unwrap().status(), 404);
}
