use std::sync::Arc;

use app::domain::catalog::services::tmdb::TmdbClient;
use app::domain::catalog::{Movie, Title, TmdbCollection, TmdbCountryReleases, TmdbRelease, tmdb_import};
use app::domain::sources::runs::{ImportRun, RunCounts, RunStatus};
use laravel::http::client::{self, FakeResponse, HttpFake, Request};
use laravel::model::update;
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use tokio::sync::Notify;

use crate::imdb_import::{self, fake_imdb, fixture, movies};
use crate::tmdb::{fake_tmdb, with_token};

/// The movies the step saves at a time.
const BATCH: u32 = 100;

pub async fn create_movie(imdb_id: u32, votes: impl Into<Option<u32>>) -> laravel::Result<Movie> {
    let votes = votes.into();

    Movie::factory()
        .has(
            Movie::title,
            Title::factory().state(move |title, _| title.imdb_id(imdb_id)._imdb_num_votes(votes)),
        )
        .create()
        .await
}

/// TMDB having every movie, each with a TMDB ID 1,000 above its IMDb ID.
pub fn has_every_movie(request: &Request) -> FakeResponse {
    let id = asked_id(request);
    let tmdb_id = match id.strip_prefix("tt") {
        Some(imdb_id) => imdb_id.parse::<u32>().unwrap() + 1_000,
        None => id.parse().unwrap(),
    };

    client::response().json(details(tmdb_id, tmdb_id - 1_000))
}

pub fn details(tmdb_id: u32, imdb_id: u32) -> serde_json::Value {
    json!({ "id": tmdb_id, "imdb_id": format!("tt{imdb_id:07}"), "release_dates": { "results": [] } })
}

/// TMDB having no movies, by its own ID or by IMDb's.
pub fn has_no_movies(request: &Request) -> FakeResponse {
    if request.url().contains("/find/") {
        client::response().json(json!({ "movie_results": [] }))
    } else {
        client::response().status(404)
    }
}

/// TMDB having every movie, but answering the ones `fails` picks by IMDb ID with an error.
fn fails_for(status: u16, fails: fn(u32) -> bool) -> impl Fn(&Request) -> FakeResponse {
    move |request| {
        let imdb_id = asked_id(request).trim_start_matches("tt").parse().unwrap();

        if fails(imdb_id) {
            client::response().status(status)
        } else {
            has_every_movie(request)
        }
    }
}

/// Movies with IMDb IDs from 1, due in that order.
async fn create_movies(count: u32) -> laravel::Result<()> {
    for imdb_id in 1..=count {
        create_movie(imdb_id, 10_000 - imdb_id).await?;
    }

    Ok(())
}

/// The IMDb IDs of the movies with TMDB data.
async fn fetched() -> laravel::Result<Vec<u32>> {
    let tmdb_ids = Movie::query()
        .filter(Movie::tmdb_fetched_at.is_not_null())
        .oldest(Movie::tmdb_id)
        .get()
        .await?;

    Ok(tmdb_ids.iter().map(|movie| movie.tmdb_id.unwrap() - 1_000).collect())
}

/// Every column the step fills, which are all `None` on a movie TMDB doesn't have.
pub fn assert_no_tmdb_data(movie: &Movie) {
    assert_eq!((movie.tmdb_id, movie.tmdb_fetched_at), (None, None));
    assert_eq!((&movie._tmdb_overview, &movie._tmdb_tagline), (&None, &None));
    assert_eq!((&movie._tmdb_status, &movie._tmdb_original_language), (&None, &None));
    assert_eq!((&movie._tmdb_poster_path, &movie._tmdb_backdrop_path), (&None, &None));
    assert!(movie._tmdb_origin_country.is_none());
    assert!(movie._tmdb_belongs_to_collection.is_none());
    assert!(movie._tmdb_release_dates.is_none());
}

/// Fill every column the step fills, as last checked over 150 days ago.
pub async fn give_old_tmdb_data(movie: &mut Movie, tmdb_id: u32) -> laravel::Result<()> {
    let checked_at = laravel::now() - 151.days();

    update!(movie {
        tmdb_id,
        tmdb_checked_at: &checked_at,
        tmdb_fetched_at: &checked_at,
        _tmdb_overview: "An old overview.",
        _tmdb_tagline: "An old tagline.",
        _tmdb_status: "Released",
        _tmdb_original_language: "en",
        _tmdb_origin_country: vec![String::from("US")],
        _tmdb_poster_path: "/old-poster.jpg",
        _tmdb_backdrop_path: "/old-backdrop.jpg",
        _tmdb_belongs_to_collection: TmdbCollection {
            id: 10,
            name: "An Old Collection".into(),
            poster_path: None,
            backdrop_path: None,
        },
        _tmdb_release_dates: vec![TmdbCountryReleases {
            iso_3166_1: "US".into(),
            release_dates: vec![release(3, (2013, 1, 1))],
        }],
    })
    .await
}

/// The IDs TMDB was asked about, in order.
pub fn asked(http: &HttpFake) -> Vec<String> {
    http.sent().iter().map(asked_id).collect()
}

pub fn asked_id(request: &Request) -> String {
    let (path, _) = request.url().split_once('?').unwrap();

    path.rsplit('/').next().unwrap().to_owned()
}

pub async fn latest_run() -> laravel::Result<ImportRun> {
    ImportRun::query().latest(ImportRun::id).first_or_fail().await
}

/// Every run's source and status, in order.
pub async fn runs() -> laravel::Result<Vec<(String, RunStatus)>> {
    let runs = ImportRun::query().oldest(ImportRun::id).get().await?;

    Ok(runs.into_iter().map(|run| (run.source, run.status)).collect())
}

pub fn run(source: &str, status: RunStatus) -> (String, RunStatus) {
    (source.to_owned(), status)
}

/// Run the step by itself, as `imdb:import` would after the IMDb import.
async fn import(app: &Application) -> laravel::Result<RunCounts> {
    let tmdb = app.resolve::<TmdbClient>().await;
    let mut run = ImportRun::start("tmdb").await?;

    tmdb_import::import(&mut run, &tmdb).await
}

pub fn release(release_type: u8, (year, month, day): (i16, i8, i8)) -> TmdbRelease {
    TmdbRelease {
        release_date: date(year, month, day),
        release_type,
        certification: None,
        note: None,
        iso_639_1: None,
    }
}

#[laravel::test(app = with_token)]
async fn a_found_movie_gets_every_column_and_its_old_release_dates_are_replaced(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    app.freeze_second();
    let mut movie = create_movie(2_980_592, 1_000).await?;
    update!(movie {
        _tmdb_release_dates: vec![TmdbCountryReleases {
            iso_3166_1: "FR".into(),
            release_dates: vec![release(3, (2013, 1, 1))],
        }],
    })
    .await?;
    let _http = fake_tmdb(json!({
        "id": 241254,
        "imdb_id": "tt2980592",
        "overview": "A soldier introduces himself to the Peterson family.",
        "tagline": "",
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
                    "iso_639_1": "en",
                    "note": "London",
                    "release_date": "2014-09-05T00:00:00.000Z",
                    "type": 3,
                },
            ] },
            { "iso_3166_1": "US", "release_dates": [
                { "release_date": "2014-09-17T00:00:00.000Z", "type": 2 },
                { "release_date": "2014-12-23T00:00:00.000Z", "type": 4 },
            ] },
        ] },
    }));

    // Act
    let counts = import(&app).await?;

    // Assert
    let movie = Movie::find_or_fail(movie.id).await?;
    let now = laravel::now().timestamp();
    assert_eq!(movie.tmdb_id, Some(241_254));
    assert_eq!(movie.tmdb_checked_at, Some(now));
    assert_eq!(movie.tmdb_fetched_at, Some(now));
    assert_eq!(
        movie._tmdb_overview.as_deref(),
        Some("A soldier introduces himself to the Peterson family.")
    );
    assert_eq!(movie._tmdb_tagline.as_deref(), Some(""));
    assert_eq!(movie._tmdb_status.as_deref(), Some("Released"));
    assert_eq!(movie._tmdb_original_language.as_deref(), Some("en"));
    assert_eq!(
        movie._tmdb_origin_country.as_deref(),
        Some(&vec![String::from("US"), String::from("GB")])
    );
    assert_eq!(movie._tmdb_poster_path.as_deref(), Some("/poster.jpg"));
    assert_eq!(movie._tmdb_backdrop_path.as_deref(), Some("/backdrop.jpg"));
    assert_eq!(
        movie._tmdb_belongs_to_collection,
        Some(TmdbCollection {
            id: 10,
            name: "The Guest Collection".into(),
            poster_path: Some("/collection-poster.jpg".into()),
            backdrop_path: None,
        })
    );
    assert_eq!(
        movie._tmdb_release_dates.as_deref(),
        Some(&vec![
            TmdbCountryReleases {
                iso_3166_1: "GB".into(),
                release_dates: vec![TmdbRelease {
                    certification: Some("15".into()),
                    note: Some("London".into()),
                    iso_639_1: Some("en".into()),
                    ..release(3, (2014, 9, 5))
                }],
            },
            TmdbCountryReleases {
                iso_3166_1: "US".into(),
                release_dates: vec![release(2, (2014, 9, 17)), release(4, (2014, 12, 23))],
            },
        ])
    );
    assert_eq!(
        counts,
        RunCounts {
            read: 1,
            kept: 1,
            changed: 1,
            ..RunCounts::default()
        }
    );

    Ok(())
}

#[laravel::test(app = with_token)]
async fn an_unchecked_movie_without_votes_isnt_fetched(app: Application) -> laravel::Result<()> {
    // Arrange
    create_movie(1, None).await?;
    create_movie(2, 0).await?;
    create_movie(3, 1).await?;
    let http = fake_tmdb(has_every_movie);

    // Act
    let counts = import(&app).await?;

    // Assert
    assert_eq!(asked(&http), ["tt0000003"]);
    assert_eq!(counts.read, 1);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn an_unchecked_movie_with_a_tmdb_id_is_fetched_even_without_votes(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut movie = create_movie(1, None).await?;
    update!(movie { tmdb_id: 1_001u32 }).await?;
    let http = fake_tmdb(has_every_movie);

    // Act
    import(&app).await?;

    // Assert
    assert_eq!(asked(&http), ["1001"]);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_movie_is_fetched_again_after_150_days_even_without_votes(app: Application) -> laravel::Result<()> {
    // Arrange
    create_movie(1, 5).await?;
    let _http = fake_tmdb(has_every_movie);
    import(&app).await?;
    let mut title = Title::query().first_or_fail().await?;
    update!(title {
        _imdb_num_votes: None::<u32>
    })
    .await?;

    // Act
    app.travel(149.days());
    let early = import(&app).await?;
    app.travel(2.days());
    let late = import(&app).await?;

    // Assert
    assert_eq!((early.read, late.read), (0, 1));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn movies_are_fetched_by_most_votes_with_unrated_ones_last(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut unrated = create_movie(1, None).await?;
    update!(unrated {
        tmdb_checked_at: laravel::now() - 151.days()
    })
    .await?;
    create_movie(2, 10).await?;
    create_movie(3, 3_000).await?;
    create_movie(4, 200).await?;
    let http = fake_tmdb(has_every_movie);

    // Act
    import(&app).await?;

    // Assert
    assert_eq!(asked(&http), ["tt0000003", "tt0000004", "tt0000002", "tt0000001"]);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_movie_tmdb_doesnt_have_loses_its_old_data_and_isnt_asked_about_the_next_day(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    app.freeze_second();
    let mut movie = create_movie(1, 1_000).await?;
    give_old_tmdb_data(&mut movie, 1_001).await?;
    create_movie(2, 500).await?;
    let _http = fake_tmdb(has_no_movies);

    // Act
    let first = import(&app).await?;
    let checked_at = laravel::now().timestamp();
    app.travel(1.day());
    let second = import(&app).await?;

    // Assert
    let movie = Movie::find_or_fail(movie.id).await?;
    assert_eq!(movie.tmdb_checked_at, Some(checked_at));
    assert_no_tmdb_data(&movie);
    assert_eq!(
        first,
        RunCounts {
            read: 2,
            removed: 1,
            ..RunCounts::default()
        }
    );
    assert_eq!(second, RunCounts::default());

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_known_tmdb_id_is_asked_about_directly(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut movie = create_movie(1, 1_000).await?;
    give_old_tmdb_data(&mut movie, 1_001).await?;
    let http = fake_tmdb(has_every_movie);

    // Act
    import(&app).await?;

    // Assert
    assert_eq!(asked(&http), ["1001"]);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_tmdb_id_that_is_gone_falls_back_to_the_imdb_id(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut movie = create_movie(1, 1_000).await?;
    give_old_tmdb_data(&mut movie, 999).await?;
    let http = fake_tmdb(|request: &Request| {
        if asked_id(request) == "999" {
            client::response().status(404)
        } else {
            has_every_movie(request)
        }
    });

    // Act
    import(&app).await?;

    // Assert
    assert_eq!(asked(&http), ["999", "tt0000001"]);
    assert_eq!(Movie::find_or_fail(movie.id).await?.tmdb_id, Some(1_001));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_tmdb_id_linked_to_another_imdb_id_falls_back_to_the_imdb_id(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut movie = create_movie(1, 1_000).await?;
    give_old_tmdb_data(&mut movie, 1_002).await?;
    let http = fake_tmdb(has_every_movie);

    // Act
    import(&app).await?;

    // Assert
    assert_eq!(asked(&http), ["1002", "tt0000001"]);
    assert_eq!(Movie::find_or_fail(movie.id).await?.tmdb_id, Some(1_001));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_tmdb_id_without_an_imdb_id_falls_back_to_the_imdb_id(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut movie = create_movie(1, 1_000).await?;
    give_old_tmdb_data(&mut movie, 999).await?;
    let http = fake_tmdb(|request: &Request| {
        if asked_id(request) == "999" {
            client::response().json(json!({ "id": 999, "imdb_id": null, "release_dates": { "results": [] } }))
        } else {
            has_every_movie(request)
        }
    });

    // Act
    import(&app).await?;

    // Assert
    assert_eq!(asked(&http), ["999", "tt0000001"]);
    assert_eq!(Movie::find_or_fail(movie.id).await?.tmdb_id, Some(1_001));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn an_imdb_lookup_that_returns_another_movie_counts_as_not_found(app: Application) -> laravel::Result<()> {
    // Arrange
    let movie = create_movie(1, 1_000).await?;
    let _http = fake_tmdb(details(1_002, 2));

    // Act
    let counts = import(&app).await?;

    // Assert
    let movie = Movie::find_or_fail(movie.id).await?;
    assert_no_tmdb_data(&movie);
    assert!(movie.tmdb_checked_at.is_some());
    assert_eq!((counts.read, counts.kept, counts.failed), (1, 0, 0));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_tmdb_id_held_by_another_movie_moves_to_the_new_one(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut holder = create_movie(2, 500).await?;
    give_old_tmdb_data(&mut holder, 1_001).await?;
    update!(holder {
        tmdb_checked_at: laravel::now()
    })
    .await?;
    let movie = create_movie(1, 1_000).await?;
    let _http = fake_tmdb(has_every_movie);

    // Act
    let counts = import(&app).await?;

    // Assert
    let holder = Movie::find_or_fail(holder.id).await?;
    assert_no_tmdb_data(&holder);
    assert_eq!(holder.tmdb_checked_at, None);
    assert_eq!(Movie::find_or_fail(movie.id).await?.tmdb_id, Some(1_001));
    assert_eq!((counts.read, counts.kept), (1, 1));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn only_movies_whose_data_differs_count_as_changed(app: Application) -> laravel::Result<()> {
    // Arrange
    create_movie(1, 1_000).await?;
    create_movie(2, 500).await?;
    let http = fake_tmdb(has_every_movie);
    import(&app).await?;
    drop(http);
    app.travel(151.days());
    let _http = fake_tmdb(|request: &Request| {
        if asked_id(request) == "1002" {
            let mut details = details(1_002, 2);
            details["status"] = json!("Released");
            client::response().json(details)
        } else {
            has_every_movie(request)
        }
    });

    // Act
    let counts = import(&app).await?;

    // Assert
    assert_eq!((counts.kept, counts.changed), (2, 1));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn an_interrupted_run_keeps_its_saved_batch_and_the_next_one_asks_for_the_rest(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    create_movies(BATCH + 12).await?;
    let tmdb = app.resolve::<TmdbClient>().await;
    let mut run = ImportRun::start("tmdb").await?;
    let batch_saved = Arc::new(Notify::new());
    let notifier = Arc::clone(&batch_saved);
    // Eight requests run at once, so this one can't start until the first batch is saved...
    let http = fake_tmdb(move |request: &Request| {
        if asked_id(request) == "tt0000109" {
            notifier.notify_one();
        }
        has_every_movie(request)
    });

    // Act
    task::select! {
        _ = tmdb_import::import(&mut run, &tmdb) => panic!("the step should be interrupted"),
        _ = batch_saved.notified() => {}
    }
    drop(http);
    let http = fake_tmdb(has_every_movie);
    let rest = import(&app).await?;

    // Assert
    let run = ImportRun::find_or_fail(run.id).await?;
    assert_eq!((run.rows_read, run.rows_kept, run.rows_changed), (BATCH, BATCH, BATCH));
    assert_eq!(rest.read, 12);
    assert_eq!(asked(&http).first().map(String::as_str), Some("tt0000101"));
    assert_eq!(Movie::query().filter(Movie::tmdb_id.is_not_null()).count().await?, 112);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_failed_movie_is_counted_and_stays_due_without_stopping_the_run(app: Application) -> laravel::Result<()> {
    // Arrange
    create_movies(3).await?;
    let http = fake_tmdb(fails_for(500, |imdb_id| imdb_id == 2));

    // Act
    let counts = import(&app).await?;
    drop(http);
    let http = fake_tmdb(has_every_movie);
    import(&app).await?;

    // Assert
    assert_eq!((counts.read, counts.kept, counts.failed), (3, 2, 1));
    assert_eq!(asked(&http), ["tt0000002"]);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn ten_failures_in_a_row_stop_the_run_with_earlier_movies_saved(app: Application) -> laravel::Result<()> {
    // Arrange
    create_movies(30).await?;
    let _http = fake_tmdb(fails_for(500, |imdb_id| imdb_id > 2));

    // Act
    let result = import(&app).await;

    // Assert
    let error = result.unwrap_err();
    assert_eq!(error.to_string(), "TMDB failed for 10 movies in a row");
    assert_eq!(fetched().await?, [1, 2]);
    let run = latest_run().await?;
    assert_eq!((run.rows_read, run.rows_kept, run.rows_failed), (12, 2, 10));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn failures_that_arent_in_a_row_dont_stop_the_run(app: Application) -> laravel::Result<()> {
    // Arrange
    create_movies(19).await?;
    let _http = fake_tmdb(fails_for(500, |imdb_id| imdb_id != 10));

    // Act
    let counts = import(&app).await?;

    // Assert
    assert_eq!((counts.read, counts.kept, counts.failed), (19, 1, 18));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_rejected_token_stops_the_run_at_once_with_earlier_movies_saved(app: Application) -> laravel::Result<()> {
    // Arrange
    create_movies(30).await?;
    let http = fake_tmdb(fails_for(401, |imdb_id| imdb_id > 2));

    // Act
    let result = import(&app).await;

    // Assert
    let error = result.unwrap_err();
    assert_eq!(error.to_string(), "TMDB rejected the access token");
    assert_eq!(fetched().await?, [1, 2]);
    assert!(asked(&http).len() < 30);
    let run = latest_run().await?;
    assert_eq!((run.rows_read, run.rows_kept, run.rows_failed), (3, 2, 1));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn the_command_fetches_the_movies_it_imported(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_tmdb(has_every_movie);

    // Act
    let command = imdb_import::import(&app, &fixture(&movies(3))).await;

    // Assert
    command.assert_successful();
    assert_eq!(fetched().await?, [1, 2, 3]);
    assert_eq!(
        runs().await?,
        [
            run("imdb", RunStatus::Succeeded),
            run("tmdb", RunStatus::Succeeded),
            run("tmdb_changes", RunStatus::Succeeded)
        ]
    );
    let run = ImportRun::first("tmdb").await?.unwrap();
    assert!(run.finished_at.is_some());
    assert_eq!((run.rows_read, run.rows_kept, run.rows_changed), (3, 3, 3));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_tmdb_failure_leaves_the_imdb_import_successful(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_tmdb(401);

    // Act
    let command = imdb_import::import(&app, &fixture(&movies(3))).await;

    // Assert
    command.assert_successful();
    assert_eq!(Movie::query().count().await?, 3);
    assert_eq!(
        runs().await?,
        [run("imdb", RunStatus::Succeeded), run("tmdb", RunStatus::Failed)]
    );
    assert_eq!(
        latest_run().await?.error.as_deref(),
        Some("TMDB rejected the access token")
    );

    Ok(())
}

#[laravel::test(app = with_token)]
async fn unchanged_imdb_files_still_have_due_movies_fetched(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_imdb(&fixture(&movies(3)), "\"basics-1\"", "\"ratings-1\"")
        .with(
            "api.themoviedb.org/3/movie/changes*",
            json!({ "results": [], "total_pages": 1 }),
        )
        .with("api.themoviedb.org/3/*", has_every_movie);
    app.command("imdb:import").await.assert_successful();
    app.travel(151.days());

    // Act
    let command = app.command("imdb:import").await;

    // Assert
    command.assert_successful();
    assert_eq!(
        runs().await?[3..],
        [
            run("imdb", RunStatus::Skipped),
            run("tmdb", RunStatus::Succeeded),
            run("tmdb_changes", RunStatus::Succeeded)
        ]
    );
    assert_eq!(ImportRun::last_succeeded("tmdb").await?.unwrap().rows_read, 3);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_failed_imdb_import_fetches_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    create_movies(3).await?;
    let http = fake_tmdb(has_every_movie);

    // Act
    let command = app.command("imdb:import --from /nowhere").await;

    // Assert
    command.assert_failed();
    http.assert_nothing_sent();
    assert_eq!(runs().await?, [run("imdb", RunStatus::Failed)]);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_run_with_nothing_due_succeeds(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_tmdb(has_every_movie);

    // Act
    let command = imdb_import::import(&app, &fixture(&[])).await;

    // Assert
    command.assert_successful();
    http.assert_nothing_sent();
    assert_eq!(
        runs().await?,
        [
            run("imdb", RunStatus::Succeeded),
            run("tmdb", RunStatus::Succeeded),
            run("tmdb_changes", RunStatus::Succeeded)
        ]
    );

    Ok(())
}

#[laravel::test]
async fn nothing_is_fetched_or_recorded_without_a_token(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_tmdb(has_every_movie);

    // Act
    let command = imdb_import::import(&app, &fixture(&movies(3))).await;

    // Assert
    command.assert_successful();
    http.assert_nothing_sent();
    assert_eq!(runs().await?, [run("imdb", RunStatus::Succeeded)]);

    Ok(())
}
