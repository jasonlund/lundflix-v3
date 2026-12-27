use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use app::domain::catalog::services::tmdb::{Collection, MovieDetails, MovieId, ReleaseDate, TmdbClient, TmdbError};
use laravel::http::Method;
use laravel::http::client::{self, FakeHandler, HttpFake};
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::civil::date;

const MOVIE: MovieId = MovieId::Tmdb(278);

/// The application with the TMDB token that other tests leave blank, so they can't reach the real TMDB.
pub fn with_token() -> Application {
    app::testing::configure()
        .with_env("TMDB_TOKEN", "testing-token")
        .create()
}

pub fn fake_tmdb(answer: impl Into<FakeHandler>) -> HttpFake {
    client::fake()
        .with("api.themoviedb.org/3/*", answer)
        .prevent_stray_requests()
}

fn bare_movie() -> serde_json::Value {
    json!({ "id": 278, "release_dates": { "results": [] } })
}

#[laravel::test(app = with_token)]
async fn a_movie_has_its_details_and_every_release_date(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_tmdb(json!({
        "id": 241254,
        "imdb_id": "tt2980592",
        "title": "The Guest",
        "overview": "A soldier introduces himself to the Peterson family.",
        "tagline": "Be careful who you let in.",
        "status": "Released",
        "original_language": "en",
        "origin_country": ["US", "GB"],
        "poster_path": "/poster.jpg",
        "backdrop_path": "/backdrop.jpg",
        "belongs_to_collection": {
            "id": 10,
            "name": "The Guest Collection",
            "poster_path": "/collection-poster.jpg",
            "backdrop_path": null,
        },
        "release_dates": { "results": [
            { "iso_3166_1": "GB", "release_dates": [
                {
                    "certification": "15",
                    "descriptors": [],
                    "iso_639_1": "en",
                    "note": "London",
                    "release_date": "2014-09-05T00:00:00.000Z",
                    "type": 3,
                },
            ] },
            { "iso_3166_1": "US", "release_dates": [
                {
                    "certification": "R",
                    "iso_639_1": "",
                    "note": "",
                    "release_date": "2014-12-23T00:00:00.000Z",
                    "type": 4,
                },
                {
                    "certification": "",
                    "iso_639_1": null,
                    "release_date": "2015-01-06T00:00:00.000Z",
                    "type": 4,
                },
            ] },
        ] },
    }));
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let movie = tmdb.movie(MovieId::Imdb(2_980_592)).await?;

    // Assert
    assert_eq!(
        movie,
        Some(MovieDetails {
            id: 241_254,
            imdb_id: Some(2_980_592),
            overview: Some("A soldier introduces himself to the Peterson family.".to_owned()),
            tagline: Some("Be careful who you let in.".to_owned()),
            status: Some("Released".to_owned()),
            original_language: Some("en".to_owned()),
            origin_country: vec!["US".to_owned(), "GB".to_owned()],
            poster_path: Some("/poster.jpg".to_owned()),
            backdrop_path: Some("/backdrop.jpg".to_owned()),
            belongs_to_collection: Some(Collection {
                id: 10,
                name: "The Guest Collection".to_owned(),
                poster_path: Some("/collection-poster.jpg".to_owned()),
                backdrop_path: None,
            }),
            release_dates: vec![
                ReleaseDate {
                    country: "GB".to_owned(),
                    kind: 3,
                    date: date(2014, 9, 5),
                    certification: Some("15".to_owned()),
                    note: Some("London".to_owned()),
                    language: Some("en".to_owned()),
                },
                ReleaseDate {
                    country: "US".to_owned(),
                    kind: 4,
                    date: date(2014, 12, 23),
                    certification: Some("R".to_owned()),
                    note: Some(String::new()),
                    language: Some(String::new()),
                },
                ReleaseDate {
                    country: "US".to_owned(),
                    kind: 4,
                    date: date(2015, 1, 6),
                    certification: Some(String::new()),
                    note: None,
                    language: None,
                },
            ],
        })
    );

    Ok(())
}

#[laravel::test(app = with_token)]
async fn movies_are_requested_by_imdb_or_tmdb_id_with_the_token(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_tmdb(bare_movie());
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    tmdb.movie(MovieId::Imdb(111_161)).await?;
    tmdb.movie(MovieId::Tmdb(278)).await?;

    // Assert
    for url in [
        "https://api.themoviedb.org/3/movie/tt0111161?append_to_response=release_dates",
        "https://api.themoviedb.org/3/movie/278?append_to_response=release_dates",
    ] {
        http.assert_sent(|request| {
            request.method() == Method::GET
                && request.url() == url
                && request.has_header("authorization", "Bearer testing-token")
                && request.has_header("accept", "application/json")
        });
    }
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_movie_can_lack_release_dates_and_optional_details(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_tmdb(json!({
        "id": 278,
        "imdb_id": "",
        "overview": "",
        "tagline": null,
        "origin_country": [],
        "poster_path": null,
        "belongs_to_collection": null,
        "release_dates": { "results": [] },
    }));
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let movie = tmdb.movie(MOVIE).await?;

    // Assert
    assert_eq!(
        movie,
        Some(MovieDetails {
            id: 278,
            imdb_id: None,
            overview: Some(String::new()),
            tagline: None,
            status: None,
            original_language: None,
            origin_country: vec![],
            poster_path: None,
            backdrop_path: None,
            belongs_to_collection: None,
            release_dates: vec![],
        })
    );

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_missing_or_malformed_imdb_id_is_none(app: Application) -> laravel::Result<()> {
    for imdb_id in [json!(null), json!("nm0000151")] {
        // Arrange
        let mut details = bare_movie();
        details["imdb_id"] = imdb_id;
        let _http = fake_tmdb(details);
        let tmdb = app.resolve::<TmdbClient>().await;

        // Act
        let movie = tmdb.movie(MOVIE).await?;

        // Assert
        assert_eq!(movie.unwrap().imdb_id, None);
    }

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_response_without_release_dates_is_unreadable(app: Application) {
    // Arrange
    let _http = fake_tmdb(json!({ "id": 278 }));
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let result = tmdb.movie(MOVIE).await;

    // Assert
    let Err(TmdbError::UnreadableResponse { url, .. }) = result else {
        panic!("missing release dates should make the response unreadable");
    };
    assert_eq!(url, "https://api.themoviedb.org/3/movie/278");
}

#[laravel::test(app = with_token)]
async fn a_movie_tmdb_doesnt_have_is_none(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_tmdb(404);
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let movie = tmdb.movie(MOVIE).await?;

    // Assert
    assert_eq!(movie, None);
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn an_imdb_id_tmdb_doesnt_have_is_none(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_tmdb(client::sequence().push(404).push(json!({ "movie_results": [] })));
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let movie = tmdb.movie(MovieId::Imdb(111_161)).await?;

    // Assert
    assert_eq!(movie, None);
    http.assert_sent(|request| request.url() == "https://api.themoviedb.org/3/find/tt0111161?external_source=imdb_id");
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_broken_imdb_lookup_isnt_mistaken_for_a_missing_movie(app: Application) {
    // Arrange
    let _http = fake_tmdb(
        client::sequence()
            .push(404)
            .push(json!({ "movie_results": [{ "id": 278 }] })),
    );
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let error = tmdb.movie(MovieId::Imdb(111_161)).await.unwrap_err();

    // Assert
    assert!(matches!(
        error,
        TmdbError::ImdbLookupBroken {
            id: MovieId::Imdb(111_161)
        }
    ));
}

#[laravel::test(app = with_token)]
async fn a_missing_imdb_id_that_cant_be_checked_is_an_error(app: Application) {
    // Arrange
    let _http = fake_tmdb(client::sequence().push(404).when_empty(500));
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let result = tmdb.movie(MovieId::Imdb(111_161)).await;

    // Assert
    assert!(matches!(result, Err(TmdbError::RequestFailed { .. })));
}

#[laravel::test(app = with_token)]
async fn a_rate_limited_request_is_retried(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_tmdb(client::sequence().push(429).push(bare_movie()));
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let movie = tmdb.movie(MOVIE).await?;

    // Assert
    assert_eq!(movie.unwrap().id, 278);
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn failed_connections_and_server_errors_are_retried(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_tmdb(
        client::sequence()
            .push(client::failed_connection())
            .push(503)
            .push(bare_movie()),
    );
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let movie = tmdb.movie(MOVIE).await?;

    // Assert
    assert_eq!(movie.unwrap().id, 278);
    http.assert_sent_count(3);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_request_is_given_up_after_three_attempts(app: Application) {
    // Arrange
    let http = fake_tmdb(500);
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let error = tmdb.movie(MOVIE).await.unwrap_err();

    // Assert
    assert!(!format!("{error} {error:?}").contains("testing-token"));
    let TmdbError::RequestFailed { url, source } = error else {
        panic!("a lasting 500 should be a request failure");
    };
    assert_eq!(url, "https://api.themoviedb.org/3/movie/278");
    assert_eq!(source.response().unwrap().status(), 500);
    http.assert_sent_count(3);
}

#[laravel::test(app = with_token)]
async fn a_rejected_token_is_an_authentication_failure(app: Application) {
    // Arrange
    let http = fake_tmdb(401);
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let error = tmdb.movie(MOVIE).await.unwrap_err();

    // Assert
    assert!(matches!(error, TmdbError::AuthenticationFailed));
    assert!(!format!("{error} {error:?}").contains("testing-token"));
    http.assert_sent_count(1);
}

#[laravel::test]
async fn nothing_is_requested_without_a_token(_app: Application) {
    // Arrange
    let http = fake_tmdb(200);
    let tmdb = TmdbClient::new(None);

    // Act
    let movie = tmdb.movie(MOVIE).await;
    let changes = tmdb.changed_movies(date(2026, 12, 24)).await;

    // Assert
    assert!(matches!(movie, Err(TmdbError::MissingToken)));
    assert!(matches!(changes, Err(TmdbError::MissingToken)));
    http.assert_nothing_sent();
}

#[laravel::test(app = with_token)]
async fn changed_movies_come_from_every_page_without_adult_ones(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_tmdb(
        client::sequence()
            .push(json!({
                "results": [{ "id": 30, "adult": false }, { "id": 10, "adult": null }, { "id": 66, "adult": true }],
                "page": 1,
                "total_pages": 2,
                "total_results": 5,
            }))
            .push(json!({
                "results": [{ "id": 30, "adult": false }, { "id": 20, "adult": false }],
                "page": 2,
                "total_pages": 2,
                "total_results": 5,
            })),
    );
    let tmdb = app.resolve::<TmdbClient>().await;

    // Act
    let ids = tmdb.changed_movies(date(2026, 12, 4)).await?;

    // Assert
    assert_eq!(ids, BTreeSet::from([10, 20, 30]));
    for page in [1, 2] {
        let url =
            format!("https://api.themoviedb.org/3/movie/changes?start_date=2026-12-04&end_date=2026-12-04&page={page}");
        http.assert_sent(|request| request.url() == url);
    }
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_failed_page_fails_the_whole_change_list(app: Application) {
    for status in [404, 500] {
        // Arrange
        let _http = fake_tmdb(
            client::sequence()
                .push(json!({ "results": [{ "id": 10, "adult": false }], "page": 1, "total_pages": 2 }))
                .when_empty(status),
        );
        let tmdb = app.resolve::<TmdbClient>().await;

        // Act
        let result = tmdb.changed_movies(date(2026, 12, 4)).await;

        // Assert
        let Err(TmdbError::RequestFailed { source, .. }) = result else {
            panic!("a {status} on the second page should be a request failure");
        };
        assert_eq!(source.response().unwrap().status(), status);
    }
}

#[laravel::test]
async fn requests_made_together_start_at_most_25_a_second(_app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_tmdb(bare_movie());
    let tmdb = TmdbClient::new(Some("testing-token"));
    let started = Instant::now();

    // Act
    task::try_join!(
        tmdb.movie(MOVIE),
        tmdb.movie(MOVIE),
        tmdb.movie(MOVIE),
        tmdb.movie(MOVIE)
    )?;

    // Assert
    http.assert_sent_count(4);
    assert!(started.elapsed() >= Duration::from_millis(120));

    Ok(())
}
