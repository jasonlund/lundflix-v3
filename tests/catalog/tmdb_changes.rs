use app::domain::catalog::services::tmdb::TmdbClient;
use app::domain::catalog::{Movie, Title, TmdbCountryReleases, TvShow, tmdb_changes};
use app::domain::sources::runs::{ImportRun, RunCounts, RunStatus};
use laravel::http::client::{self, FakeHandler, FakeResponse, HttpFake, Request};
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;

use crate::imdb_import::{self, fixture, movies};
use crate::tmdb::{fake_tmdb, with_token};
use crate::tmdb_import::{
    asked, asked_id, assert_no_tmdb_data, create_movie, details, give_old_tmdb_data, has_every_movie, has_no_movies,
    latest_run, release, run, runs,
};

/// TMDB listing the same movies as changed on every day, and answering other requests with `answer`.
fn fake_changes(changed: impl IntoIterator<Item = u32>, answer: impl Into<FakeHandler>) -> HttpFake {
    let changed = changed.into_iter().collect::<Vec<_>>();

    client::fake()
        .with("api.themoviedb.org/3/movie/changes*", move |_: &Request| {
            client::response().json(change_list(&changed))
        })
        .with("api.themoviedb.org/3/*", answer)
        .prevent_stray_requests()
}

fn change_list(ids: &[u32]) -> serde_json::Value {
    let results = ids
        .iter()
        .map(|id| json!({ "id": id, "adult": false }))
        .collect::<Vec<_>>();

    json!({ "results": results, "page": 1, "total_pages": 1 })
}

/// TMDB having every movie, but answering the ones after `last` with an error.
fn fails_after(last: u32, status: u16) -> impl Fn(&Request) -> FakeResponse {
    move |request| {
        if asked_id(request).parse::<u32>().unwrap() > last {
            client::response().status(status)
        } else {
            has_every_movie(request)
        }
    }
}

/// The days whose change lists TMDB was asked for, in order.
fn days_read(http: &HttpFake) -> Vec<String> {
    let days = http.sent();

    days.iter()
        .filter_map(|request| request.url().split_once("changes?start_date="))
        .map(|(_, query)| query[..10].to_owned())
        .collect()
}

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

async fn earlier_run(source: &'static str, status: RunStatus, started_at: &str) -> laravel::Result<()> {
    let started_at = at(started_at);
    ImportRun::factory()
        .state(move |run, _| run.source(source).status(status).started_at(started_at))
        .create()
        .await?;

    Ok(())
}

/// Make it 14:00 on Dec 27 with yesterday's run succeeded, so only the change list for Dec 26 is left to read.
async fn one_day_to_read(app: &Application) -> laravel::Result<()> {
    app.travel_to(at("2026-12-27T14:00:00Z"));

    earlier_run("tmdb_changes", RunStatus::Succeeded, "2026-12-26T14:00:00Z").await
}

/// Run the step by itself, as `imdb:import` would after fetching the due movies.
async fn import(app: &Application) -> laravel::Result<RunCounts> {
    let tmdb = app.resolve::<TmdbClient>().await;
    let mut run = ImportRun::start("tmdb_changes").await?;

    tmdb_changes::import(&mut run, &tmdb).await
}

#[laravel::test(app = with_token)]
async fn a_digital_date_that_moved_is_saved(app: Application) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    let mut movie = create_movie(1, 1_000).await?;
    give_old_tmdb_data(&mut movie, 1_001).await?;
    update!(movie {
        _tmdb_release_dates: vec![TmdbCountryReleases {
            iso_3166_1: "US".into(),
            release_dates: vec![release(4, (2027, 1, 12))],
        }],
    })
    .await?;
    let mut moved = details(1_001, 1);
    moved["release_dates"]["results"] = json!([
        { "iso_3166_1": "US", "release_dates": [{ "release_date": "2027-01-19T00:00:00.000Z", "type": 4 }] },
    ]);
    let _http = fake_changes([1_001], moved);

    // Act
    let counts = import(&app).await?;

    // Assert
    let movie = Movie::find_or_fail(movie.id).await?;
    assert_eq!(movie.digital_release_date(), Some(date(2027, 1, 19)));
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
async fn a_movie_that_was_just_linked_to_imdb_gets_its_data_even_without_votes(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    let mut checked = create_movie(1, 1_000).await?;
    update!(checked {
        tmdb_checked_at: laravel::now()
    })
    .await?;
    let without_votes = create_movie(2, None).await?;
    let _http = fake_changes([1_001, 1_002], has_every_movie);

    // Act
    let counts = import(&app).await?;

    // Assert
    assert_eq!(Movie::find_or_fail(checked.id).await?.tmdb_id, Some(1_001));
    assert_eq!(Movie::find_or_fail(without_votes.id).await?.tmdb_id, Some(1_002));
    assert_eq!((counts.read, counts.kept), (2, 2));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn changed_movies_outside_the_catalog_and_our_tv_shows_are_only_counted_as_read(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    let ours = create_movie(1, 1_000).await?;
    TvShow::factory()
        .has(TvShow::title, Title::factory().state(|title, _| title.imdb_id(2u32)))
        .create()
        .await?;
    let _http = fake_changes([1_002, 1_003], has_every_movie);

    // Act
    let counts = import(&app).await?;

    // Assert
    let ours = Movie::find_or_fail(ours.id).await?;
    assert_eq!((ours.tmdb_id, ours.tmdb_checked_at), (None, None));
    assert_eq!(
        counts,
        RunCounts {
            read: 2,
            ..RunCounts::default()
        }
    );

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_movie_removed_from_tmdb_loses_its_data_and_counts_as_checked(app: Application) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    app.freeze_second();
    let mut movie = create_movie(1, 1_000).await?;
    give_old_tmdb_data(&mut movie, 1_001).await?;
    let _http = fake_changes([1_001], has_no_movies);

    // Act
    let counts = import(&app).await?;

    // Assert
    let movie = Movie::find_or_fail(movie.id).await?;
    assert_no_tmdb_data(&movie);
    assert_eq!(movie.tmdb_checked_at, Some(laravel::now().timestamp()));
    assert_eq!(
        counts,
        RunCounts {
            read: 1,
            removed: 1,
            ..RunCounts::default()
        }
    );

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_movie_that_is_gone_relinked_or_without_an_imdb_id_gets_the_one_its_imdb_id_finds(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    for imdb_id in 1..=3 {
        let mut movie = create_movie(imdb_id, 1_000).await?;
        give_old_tmdb_data(&mut movie, 900 + imdb_id).await?;
    }
    let _http = fake_changes([901, 902, 903], |request: &Request| match asked_id(request).as_str() {
        "901" => client::response().status(404),
        "902" => client::response().json(details(902, 50)),
        "903" => {
            let mut unlinked = details(903, 3);
            unlinked["imdb_id"] = json!(null);
            client::response().json(unlinked)
        }
        _ => has_every_movie(request),
    });

    // Act
    let counts = import(&app).await?;

    // Assert
    let tmdb_ids = Movie::query().oldest(Movie::tmdb_id).pluck(Movie::tmdb_id).await?;
    assert_eq!(tmdb_ids, [Some(1_001), Some(1_002), Some(1_003)]);
    assert_eq!((counts.read, counts.kept, counts.removed), (3, 3, 0));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn the_imdb_lookup_decides_between_two_tmdb_movies_naming_one_imdb_id(app: Application) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    let movie = create_movie(1, 1_000).await?;
    let mut held = create_movie(2, 1_000).await?;
    give_old_tmdb_data(&mut held, 902).await?;
    let _http = fake_changes([901, 1_001, 1_002], |request: &Request| {
        match asked_id(request).as_str() {
            "901" => client::response().json(details(901, 1)),
            "tt0000002" => client::response().json(details(902, 2)),
            _ => has_every_movie(request),
        }
    });

    // Act
    let counts = import(&app).await?;

    // Assert
    assert_eq!(Movie::find_or_fail(movie.id).await?.tmdb_id, Some(1_001));
    assert_eq!(Movie::find_or_fail(held.id).await?.tmdb_id, Some(902));
    assert_eq!((counts.read, counts.kept), (3, 2));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_tmdb_id_that_moves_between_two_of_our_movies_updates_both(app: Application) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    let mut previous = create_movie(1, 1_000).await?;
    give_old_tmdb_data(&mut previous, 1_002).await?;
    let next = create_movie(2, 1_000).await?;
    let _http = fake_changes([1_002], has_every_movie);

    // Act
    let counts = import(&app).await?;

    // Assert
    assert_eq!(Movie::find_or_fail(previous.id).await?.tmdb_id, Some(1_001));
    assert_eq!(Movie::find_or_fail(next.id).await?.tmdb_id, Some(1_002));
    assert_eq!((counts.read, counts.kept, counts.removed), (1, 2, 0));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn every_missed_day_is_read_once_and_a_movie_on_several_is_fetched_once(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(at("2026-12-27T14:00:00Z"));
    earlier_run("tmdb_changes", RunStatus::Succeeded, "2026-12-23T14:00:00Z").await?;
    create_movie(1, 1_000).await?;
    let http = fake_changes([1_001], has_every_movie);

    // Act
    let counts = import(&app).await?;

    // Assert
    assert_eq!(
        days_read(&http),
        ["2026-12-23", "2026-12-24", "2026-12-25", "2026-12-26"]
    );
    http.assert_sent_count(5);
    assert_eq!((counts.read, counts.kept), (1, 1));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn days_start_from_the_last_succeeded_run_of_this_step(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(at("2026-12-27T14:00:00Z"));
    earlier_run("tmdb", RunStatus::Succeeded, "2026-12-20T14:00:00Z").await?;
    earlier_run("tmdb_changes", RunStatus::Succeeded, "2026-12-24T14:00:00Z").await?;
    earlier_run("tmdb_changes", RunStatus::Failed, "2026-12-25T14:00:00Z").await?;
    earlier_run("tmdb", RunStatus::Succeeded, "2026-12-26T14:00:00Z").await?;
    let http = fake_changes([], has_every_movie);

    // Act
    import(&app).await?;

    // Assert
    assert_eq!(days_read(&http), ["2026-12-24", "2026-12-25", "2026-12-26"]);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn without_a_succeeded_run_days_start_from_the_first_tmdb_run_even_if_it_failed(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    app.travel_to(at("2026-12-27T14:00:00Z"));
    earlier_run("imdb", RunStatus::Succeeded, "2026-12-20T14:00:00Z").await?;
    earlier_run("tmdb", RunStatus::Failed, "2026-12-25T14:00:00Z").await?;
    earlier_run("tmdb", RunStatus::Succeeded, "2026-12-26T14:00:00Z").await?;
    earlier_run("tmdb_changes", RunStatus::Failed, "2026-12-26T14:00:00Z").await?;
    let http = fake_changes([], has_every_movie);

    // Act
    import(&app).await?;

    // Assert
    assert_eq!(days_read(&http), ["2026-12-25", "2026-12-26"]);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_day_is_read_once_it_ended_12_hours_ago(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(at("2026-12-27T11:59:59Z"));
    earlier_run("tmdb_changes", RunStatus::Succeeded, "2026-12-26T12:00:00Z").await?;
    let http = fake_changes([], has_every_movie);

    // Act
    import(&app).await?;
    let before = days_read(&http);
    app.travel_to(at("2026-12-27T12:00:00Z"));
    import(&app).await?;
    let after = days_read(&http);

    // Assert
    assert!(before.is_empty(), "{before:?} shouldn't be read yet");
    assert_eq!(after, ["2026-12-26"]);

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_second_run_on_the_same_day_sends_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(at("2026-12-27T20:00:00Z"));
    earlier_run("tmdb_changes", RunStatus::Succeeded, "2026-12-27T14:00:00Z").await?;
    let http = fake_changes([1_001], has_every_movie);

    // Act
    let counts = import(&app).await?;

    // Assert
    http.assert_nothing_sent();
    assert_eq!(counts, RunCounts::default());

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_movie_that_cant_be_fetched_keeps_its_data_and_becomes_due(app: Application) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    let mut movie = create_movie(1, None).await?;
    give_old_tmdb_data(&mut movie, 1_001).await?;
    update!(movie {
        tmdb_checked_at: laravel::now()
    })
    .await?;
    // The changed movie 1,050 isn't one of ours...
    let _http = fake_changes([1_001, 1_050], 500);

    // Act
    let counts = import(&app).await?;

    // Assert
    let movie = Movie::find_or_fail(movie.id).await?;
    assert_eq!(movie.tmdb_checked_at, None);
    assert_eq!(movie.tmdb_id, Some(1_001));
    assert_eq!(movie._tmdb_overview.as_deref(), Some("An old overview."));
    assert_eq!(
        counts,
        RunCounts {
            read: 2,
            failed: 2,
            ..RunCounts::default()
        }
    );

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_movie_whose_imdb_lookup_fails_keeps_its_data_and_becomes_due(app: Application) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    let mut movie = create_movie(1, None).await?;
    give_old_tmdb_data(&mut movie, 901).await?;
    let _http = fake_changes([901], |request: &Request| {
        client::response().status(if asked_id(request) == "901" { 404 } else { 500 })
    });

    // Act
    let counts = import(&app).await?;

    // Assert
    let movie = Movie::find_or_fail(movie.id).await?;
    assert_eq!(movie.tmdb_checked_at, None);
    assert_eq!(movie.tmdb_id, Some(901));
    assert_eq!(movie._tmdb_overview.as_deref(), Some("An old overview."));
    assert_eq!((counts.read, counts.removed, counts.failed), (1, 0, 1));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_failed_change_list_page_fails_the_run_before_any_movie_is_fetched(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(at("2026-12-27T14:00:00Z"));
    earlier_run("tmdb_changes", RunStatus::Succeeded, "2026-12-25T14:00:00Z").await?;
    let http = client::fake()
        .with(
            "api.themoviedb.org/3/movie/changes*",
            client::sequence().push(change_list(&[1_001])).when_empty(500),
        )
        .with("api.themoviedb.org/3/*", has_every_movie)
        .prevent_stray_requests();

    // Act
    let result = import(&app).await;

    // Assert
    assert!(result.is_err());
    http.assert_not_sent(|request| request.url().contains("append_to_response"));

    Ok(())
}

/// Changed movies that fill a batch, then 1,101 and enough others to be stopped by failures partway through.
const BATCH_AND_MORE: std::ops::RangeInclusive<u32> = 1_001..=1_130;

#[laravel::test(app = with_token)]
async fn ten_failures_in_a_row_stop_the_run_with_earlier_batches_saved(app: Application) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    let saved = create_movie(1, 1_000).await?;
    let unsaved = create_movie(101, 1_000).await?;
    let _http = fake_changes(BATCH_AND_MORE, fails_after(1_101, 500));

    // Act
    let result = import(&app).await;

    // Assert
    assert_eq!(result.unwrap_err().to_string(), "TMDB failed for 10 movies in a row");
    assert_eq!(Movie::find_or_fail(saved.id).await?.tmdb_id, Some(1_001));
    assert_eq!(Movie::find_or_fail(unsaved.id).await?.tmdb_id, None);
    let run = latest_run().await?;
    assert_eq!((run.rows_read, run.rows_kept, run.rows_failed), (111, 1, 10));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_rejected_token_stops_the_run_at_once_with_earlier_batches_saved(app: Application) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    let saved = create_movie(1, 1_000).await?;
    let http = fake_changes(BATCH_AND_MORE, fails_after(1_101, 401));

    // Act
    let result = import(&app).await;

    // Assert
    assert_eq!(result.unwrap_err().to_string(), "TMDB rejected the access token");
    assert_eq!(Movie::find_or_fail(saved.id).await?.tmdb_id, Some(1_001));
    assert!(asked(&http).len() < 130);
    let run = latest_run().await?;
    assert_eq!((run.rows_read, run.rows_kept, run.rows_failed), (102, 1, 1));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn failed_imdb_lookups_in_a_row_stop_the_run_too(app: Application) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    for imdb_id in 1..=12 {
        let mut movie = create_movie(imdb_id, 1_000).await?;
        give_old_tmdb_data(&mut movie, 900 + imdb_id).await?;
    }
    let _http = fake_changes(901..=912, |request: &Request| {
        client::response().status(if asked_id(request).starts_with("tt") { 500 } else { 404 })
    });

    // Act
    let result = import(&app).await;

    // Assert
    assert_eq!(result.unwrap_err().to_string(), "TMDB failed for 10 movies in a row");
    let run = latest_run().await?;
    assert_eq!((run.rows_read, run.rows_removed, run.rows_failed), (12, 0, 10));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn the_command_reads_the_change_lists_after_fetching_the_due_movies(app: Application) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    let http = fake_changes([1_001], has_every_movie);

    // Act
    let command = imdb_import::import(&app, &fixture(&movies(1))).await;

    // Assert
    command.assert_successful();
    assert_eq!(asked(&http), ["tt0000001", "changes", "1001"]);
    assert_eq!(
        runs().await?[1..],
        [
            run("imdb", RunStatus::Succeeded),
            run("tmdb", RunStatus::Succeeded),
            run("tmdb_changes", RunStatus::Succeeded)
        ]
    );
    let run = latest_run().await?;
    assert!(run.finished_at.is_some());
    assert_eq!((run.rows_read, run.rows_kept, run.rows_changed), (1, 1, 0));

    Ok(())
}

#[laravel::test(app = with_token)]
async fn a_failure_leaves_the_command_successful_and_its_days_to_the_next_run(app: Application) -> laravel::Result<()> {
    // Arrange
    one_day_to_read(&app).await?;
    let http = fake_tmdb(500);

    // Act
    let command = imdb_import::import(&app, &fixture(&[])).await;
    drop(http);
    let failed = latest_run().await?;
    let http = fake_changes([], has_every_movie);
    imdb_import::import(&app, &fixture(&[])).await.assert_successful();

    // Assert
    command.assert_successful();
    assert_eq!(
        (failed.source.as_str(), failed.status),
        ("tmdb_changes", RunStatus::Failed)
    );
    assert_eq!(days_read(&http), ["2026-12-26"]);

    Ok(())
}
