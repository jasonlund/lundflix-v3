use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs::File;
use std::io::Write;

use app::domain::catalog::imdb_import::{BASICS, RATINGS};
use app::domain::catalog::{Movie, MovieKind, Title, Titleable, TvShow, TvShowKind, score};
use app::domain::sources::runs::{ImportRun, RunStatus, SourceFile};
use flate2::Compression;
use flate2::write::GzEncoder;
use laravel::console::Signal;
use laravel::http::client::{self, HttpFake, Request};
use laravel::model::update;
use laravel::numeric::Decimal;
use laravel::testing::TestCommand;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use tempfile::TempDir;

const BASICS_HEADER: &str =
    "tconst\ttitleType\tprimaryTitle\toriginalTitle\tisAdult\tstartYear\tendYear\truntimeMinutes\tgenres\n";
const RATINGS_HEADER: &str = "tconst\taverageRating\tnumVotes\n";

/// One title in the fixture files.
#[derive(Clone)]
pub struct Fixture {
    tconst: u32,
    title_type: &'static str,
    name: String,
    start_year: Option<i16>,
    end_year: Option<i16>,
    rating: Option<(&'static str, u32)>,
}

impl Fixture {
    fn new(tconst: u32, title_type: &'static str) -> Self {
        Self {
            tconst,
            title_type,
            name: format!("Title {tconst}"),
            start_year: Some(2025),
            end_year: None,
            rating: Some(("7.3", 1_000)),
        }
    }

    fn named(mut self, name: &str) -> Self {
        self.name = name.to_owned();
        self
    }

    fn years(mut self, start_year: Option<i16>, end_year: Option<i16>) -> Self {
        self.start_year = start_year;
        self.end_year = end_year;
        self
    }

    fn rated(mut self, rating: Option<(&'static str, u32)>) -> Self {
        self.rating = rating;
        self
    }

    fn basics_line(&self) -> String {
        format!(
            "tt{:07}\t{}\t{}\t{}\t0\t{}\t{}\t100\tDrama,Thriller\n",
            self.tconst,
            self.title_type,
            self.name,
            self.name,
            year(self.start_year),
            year(self.end_year),
        )
    }

    fn ratings_line(&self) -> Option<String> {
        let (rating, votes) = self.rating?;

        Some(format!("tt{:07}\t{rating}\t{votes}\n", self.tconst))
    }
}

fn year(year: Option<i16>) -> String {
    year.map_or_else(|| String::from("\\N"), |year| year.to_string())
}

/// Rated movies numbered from 1, so with 100 of them each title is 1% of the catalog.
pub fn movies(count: u32) -> Vec<Fixture> {
    (1..=count).map(|tconst| Fixture::new(tconst, "movie")).collect()
}

pub fn fixture(titles: &[Fixture]) -> TempDir {
    fixture_with(titles, "", "")
}

/// Both dataset files for the titles, followed by extra raw lines.
fn fixture_with(titles: &[Fixture], extra_basics: &str, extra_ratings: &str) -> TempDir {
    let dir = TempDir::new().unwrap();
    let basics = titles.iter().map(Fixture::basics_line).collect::<String>();
    let ratings = titles.iter().filter_map(Fixture::ratings_line).collect::<String>();
    gzip(&dir, BASICS, &format!("{BASICS_HEADER}{basics}{extra_basics}"));
    gzip(&dir, RATINGS, &format!("{RATINGS_HEADER}{ratings}{extra_ratings}"));

    dir
}

fn gzip(dir: &TempDir, name: &str, text: &str) {
    let mut encoder = GzEncoder::new(File::create(dir.path().join(name)).unwrap(), Compression::default());
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap();
}

pub fn import(app: &Application, dir: &TempDir) -> TestCommand {
    app.command_args([
        OsString::from("imdb:import"),
        OsString::from("--from"),
        dir.path().into(),
    ])
}

/// IMDb serving the files in `dir`, answering 304 to a request that sends a file's current ETag.
pub fn fake_imdb(dir: &TempDir, basics_etag: &'static str, ratings_etag: &'static str) -> HttpFake {
    let serve = |name: &str, etag: &'static str| {
        let body = std::fs::read(dir.path().join(name)).unwrap();

        move |request: &Request| {
            if request.has_header("if-none-match", etag) {
                client::response().status(304)
            } else {
                client::response().header("etag", etag).body(body.clone())
            }
        }
    };

    client::fake()
        .with(&url(BASICS), serve(BASICS, basics_etag))
        .with(&url(RATINGS), serve(RATINGS, ratings_etag))
        .prevent_stray_requests()
}

fn url(name: &str) -> String {
    format!("https://datasets.imdbws.com/{name}")
}

/// The ETag sent with each request for the file, in order.
fn sent_etags(http: &HttpFake, name: &str) -> Vec<Option<String>> {
    http.sent()
        .iter()
        .filter(|request| request.url() == url(name))
        .map(|request| request.header("if-none-match").map(str::to_owned))
        .collect()
}

async fn latest_run() -> laravel::Result<ImportRun> {
    Ok(ImportRun::query()
        .latest(ImportRun::id)
        .first()
        .await?
        .expect("a run should be recorded"))
}

/// What a run should record for the files in `dir`.
fn source_files(
    dir: &TempDir,
    basics_etag: Option<&str>,
    ratings_etag: Option<&str>,
) -> std::io::Result<BTreeMap<String, SourceFile>> {
    [(BASICS, basics_etag), (RATINGS, ratings_etag)]
        .into_iter()
        .map(|(name, etag)| {
            let file = SourceFile {
                etag: etag.map(str::to_owned),
                bytes: std::fs::metadata(dir.path().join(name))?.len(),
            };

            Ok((name.to_owned(), file))
        })
        .collect()
}

async fn titles() -> laravel::Result<HashMap<u32, Title>> {
    Ok(Title::query()
        .with(Title::titleable)
        .get()
        .await?
        .into_iter()
        .map(|title| (title.imdb_id.unwrap(), title))
        .collect())
}

/// A show that TVmaze's part of the score ignores.
async fn create_show(imdb_id: u32) -> laravel::Result<TvShow> {
    TvShow::factory()
        .state(|show, _| show._tvmaze_weight(0u32))
        .has(
            TvShow::title,
            Title::factory().state(move |title, _| title.imdb_id(imdb_id)),
        )
        .create()
        .await
}

/// A show with a TVmaze weight of 95 that ended in 2025, which is worth 9.5 + 2.0 in 2026.
async fn create_popular_show(imdb_id: u32) -> laravel::Result<TvShow> {
    let mut show = create_show(imdb_id).await?;
    update!(show {
        _tvmaze_weight: 95u32,
        _tvmaze_premiered: date(2020, 1, 1),
        _tvmaze_ended: date(2025, 1, 1),
    })
    .await?;

    Ok(show)
}

fn show_kind(title: &Title) -> Option<TvShowKind> {
    let Titleable::TvShow(show) = &*title.titleable else {
        panic!("expected a TV show, got {:?}", title.titleable);
    };

    show.kind
}

fn assert_cleared(title: &Title) {
    assert_eq!(show_kind(title), None);
    assert_eq!(
        (title._imdb_average_rating.as_ref(), title._imdb_num_votes),
        (None, None)
    );
    assert_eq!((title._imdb_start_year, title._imdb_end_year), (None, None));
    assert_eq!(title.score, 0.0);
}

fn mid_year(year: i16) -> Timestamp {
    format!("{year}-06-15T12:00:00Z").parse().unwrap()
}

#[laravel::test]
async fn a_run_fills_the_catalog_and_records_its_counts(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture(&[
        Fixture::new(1, "movie").named("The Guest").years(Some(2014), None),
        Fixture::new(2, "tvMovie").rated(None),
        Fixture::new(3, "tvSeries").years(Some(1990), Some(1991)),
        Fixture::new(4, "tvMiniSeries"),
        Fixture::new(5, "short"),
    ]);

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_successful();
    let titles = titles().await?;
    assert_eq!(titles.len(), 2);
    assert_eq!(TvShow::query().count().await?, 0);

    let guest = &titles[&1];
    let Titleable::Movie(movie) = &*guest.titleable else {
        panic!("expected a movie, got {:?}", guest.titleable);
    };
    assert_eq!(movie.kind, MovieKind::Movie);
    assert_eq!(movie._imdb_primary_title, "The Guest");
    assert_eq!(*movie._imdb_genres, ["Drama", "Thriller"]);
    assert_eq!(movie._imdb_runtime_minutes, Some(100));
    assert_eq!(guest._imdb_average_rating, Some("7.3".parse::<Decimal>()?));
    assert_eq!(guest._imdb_num_votes, Some(1_000));
    assert_eq!((guest._imdb_start_year, guest._imdb_end_year), (Some(2014), None));
    assert!(guest.score > 0.0);

    let tv_movie = &titles[&2];
    assert!(matches!(&*tv_movie.titleable, Titleable::Movie(movie) if movie.kind == MovieKind::TvMovie));
    assert_eq!(
        (tv_movie._imdb_average_rating.as_ref(), tv_movie._imdb_num_votes),
        (None, None)
    );

    let run = latest_run().await?;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(
        (
            run.rows_read,
            run.rows_kept,
            run.rows_changed,
            run.rows_removed,
            run.rows_malformed
        ),
        (5, 2, 2, 0, 0)
    );
    assert_eq!(*run.files, source_files(&dir, None, None)?);

    Ok(())
}

#[laravel::test]
async fn a_second_identical_run_changes_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture(&movies(100));
    app.travel_to(mid_year(2026));
    import(&app, &dir).await.assert_successful();
    let before = titles().await?;
    app.travel(1.day());

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_successful();
    assert_eq!(latest_run().await?.rows_changed, 0);
    let after = titles().await?;
    for (imdb_id, title) in &after {
        assert_eq!(title.updated_at, before[imdb_id].updated_at);
    }

    Ok(())
}

#[laravel::test]
async fn changed_titles_and_ratings_are_updated(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut fixtures = movies(100);
    import(&app, &fixture(&fixtures)).await.assert_successful();
    fixtures[0] = fixtures[0].clone().named("Renamed");
    fixtures[1] = fixtures[1].clone().rated(Some(("8.1", 2_000)));

    // Act
    let command = import(&app, &fixture(&fixtures)).await;

    // Assert
    command.assert_successful();
    let titles = titles().await?;
    let Titleable::Movie(renamed) = &*titles[&1].titleable else {
        panic!("expected a movie");
    };
    assert_eq!(renamed._imdb_primary_title, "Renamed");
    assert_eq!(titles[&2]._imdb_average_rating, Some("8.1".parse::<Decimal>()?));
    assert_eq!(titles[&2]._imdb_num_votes, Some(2_000));
    assert_eq!(latest_run().await?.rows_changed, 2);

    Ok(())
}

#[laravel::test]
async fn a_changed_movie_keeps_its_tmdb_data(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut fixtures = movies(100);
    import(&app, &fixture(&fixtures)).await.assert_successful();
    let mut movie = Movie::find_or_fail(titles().await?[&1].titleable_id).await?;
    update!(movie {
        tmdb_id: 603u32,
        _tmdb_overview: "A hacker learns the truth.",
    })
    .await?;
    fixtures[0] = fixtures[0].clone().named("Renamed");

    // Act
    let command = import(&app, &fixture(&fixtures)).await;

    // Assert
    command.assert_successful();
    let movie = Movie::find_or_fail(movie.id).await?;
    assert_eq!(movie._imdb_primary_title, "Renamed");
    assert_eq!(movie.tmdb_id, Some(603));
    assert_eq!(movie._tmdb_overview.as_deref(), Some("A hacker learns the truth."));

    Ok(())
}

#[laravel::test]
async fn a_new_year_rescores_unchanged_titles(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture(&movies(100));
    app.travel_to(mid_year(2026));
    import(&app, &dir).await.assert_successful();
    let before = titles().await?;
    app.travel_to(mid_year(2027));

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_successful();
    let after = titles().await?;
    assert!(after[&1].score < before[&1].score);
    assert_eq!(latest_run().await?.rows_changed, 100);

    Ok(())
}

#[laravel::test]
async fn a_title_missing_from_the_files_is_deleted(app: Application) -> laravel::Result<()> {
    // Arrange
    let fixtures = movies(100);
    import(&app, &fixture(&fixtures)).await.assert_successful();
    let movie_id = titles().await?[&1].titleable_id;

    // Act
    let command = import(&app, &fixture(&fixtures[1..])).await;

    // Assert
    command.assert_successful();
    assert!(!titles().await?.contains_key(&1));
    assert!(Movie::find(movie_id).await?.is_none());
    assert_eq!(Movie::query().count().await?, 99);
    assert_eq!(latest_run().await?.rows_removed, 1);

    Ok(())
}

#[laravel::test]
async fn a_movie_that_becomes_a_tv_title_is_removed(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut fixtures = movies(100);
    import(&app, &fixture(&fixtures)).await.assert_successful();
    let movie_id = titles().await?[&1].titleable_id;
    fixtures[0] = Fixture::new(1, "tvSeries");

    // Act
    let command = import(&app, &fixture(&fixtures)).await;

    // Assert
    command.assert_successful();
    assert!(!titles().await?.contains_key(&1));
    assert!(Movie::find(movie_id).await?.is_none());
    assert_eq!(TvShow::query().count().await?, 0);
    let run = latest_run().await?;
    assert_eq!((run.rows_kept, run.rows_changed, run.rows_removed), (99, 0, 1));

    Ok(())
}

#[laravel::test]
async fn a_matching_show_gets_its_imdb_values_once(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(mid_year(2026));
    create_show(1).await?;
    create_show(2).await?;
    let dir = fixture(&[
        Fixture::new(1, "tvSeries").years(Some(1990), Some(2025)),
        Fixture::new(2, "tvMiniSeries").rated(None),
    ]);

    // Act
    let first = import(&app, &dir).await;
    let first_run = latest_run().await?;
    let second = import(&app, &dir).await;
    let second_run = latest_run().await?;

    // Assert
    first.assert_successful();
    second.assert_successful();
    let titles = titles().await?;
    assert_eq!(titles.len(), 2);
    let series = &titles[&1];
    assert_eq!(show_kind(series), Some(TvShowKind::TvSeries));
    let rating = "7.3".parse::<Decimal>()?;
    assert_eq!(series._imdb_average_rating, Some(rating.clone()));
    assert_eq!(series._imdb_num_votes, Some(1_000));
    assert_eq!(
        (series._imdb_start_year, series._imdb_end_year),
        (Some(1990), Some(2025))
    );
    assert_eq!(
        series.score,
        score(Some(1_000), Some(&rating), Some(1990), Some(2025), 2026)
    );
    assert_eq!(show_kind(&titles[&2]), Some(TvShowKind::TvMiniSeries));
    assert_eq!((first_run.rows_kept, first_run.rows_changed), (2, 2));
    assert_eq!((second_run.rows_kept, second_run.rows_changed), (2, 0));

    Ok(())
}

#[laravel::test]
async fn a_show_scored_from_its_weight_keeps_that_score(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(mid_year(2026));
    create_popular_show(1).await?;
    let dir = fixture(&[Fixture::new(1, "tvSeries").years(None, None).rated(None)]);

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_successful();
    assert_eq!(titles().await?[&1].score, 11.5);

    Ok(())
}

#[laravel::test]
async fn a_cleared_show_is_scored_from_its_weight_and_years(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(mid_year(2026));
    create_popular_show(1).await?;
    let dir = fixture(&[Fixture::new(1, "tvSeries").rated(Some(("7.3", 1_000_000)))]);
    import(&app, &dir).await.assert_successful();

    // Act
    let command = import(&app, &fixture(&[])).await;

    // Assert
    command.assert_successful();
    let titles = titles().await?;
    assert_eq!(titles[&1]._imdb_num_votes, None);
    assert_eq!(titles[&1].score, 11.5);

    Ok(())
}

#[laravel::test]
async fn a_show_missing_from_the_files_is_kept_and_cleared_once(app: Application) -> laravel::Result<()> {
    // Arrange
    let show = create_show(1).await?;
    import(&app, &fixture(&[Fixture::new(1, "tvSeries")]))
        .await
        .assert_successful();
    let dir = fixture(&[]);

    // Act
    let first = import(&app, &dir).await;
    let first_run = latest_run().await?;
    let second = import(&app, &dir).await;
    let second_run = latest_run().await?;

    // Assert
    first.assert_successful();
    second.assert_successful();
    let titles = titles().await?;
    assert_eq!(titles[&1].titleable_id, show.id);
    assert_cleared(&titles[&1]);
    assert_eq!((first_run.rows_changed, first_run.rows_removed), (1, 0));
    assert_eq!((second_run.rows_changed, second_run.rows_removed), (0, 0));

    Ok(())
}

#[laravel::test]
async fn a_show_that_becomes_a_movie_is_kept_and_cleared(app: Application) -> laravel::Result<()> {
    // Arrange
    let show = create_show(1).await?;
    import(&app, &fixture(&[Fixture::new(1, "tvSeries")]))
        .await
        .assert_successful();

    // Act
    let command = import(&app, &fixture(&[Fixture::new(1, "movie")])).await;

    // Assert
    command.assert_successful();
    let titles = titles().await?;
    assert_eq!(titles[&1].titleable_id, show.id);
    assert_cleared(&titles[&1]);
    assert_eq!(Movie::query().count().await?, 0);
    let run = latest_run().await?;
    assert_eq!((run.rows_kept, run.rows_changed, run.rows_removed), (0, 1, 0));

    Ok(())
}

#[laravel::test]
async fn removing_over_two_percent_fails_and_leaves_the_catalog_untouched(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut fixtures = movies(100);
    import(&app, &fixture(&fixtures)).await.assert_successful();
    fixtures[3] = fixtures[3].clone().named("Renamed");

    // Act
    let command = import(&app, &fixture(&fixtures[3..])).await;

    // Assert
    command.assert_failed();
    let titles = titles().await?;
    assert_eq!(titles.len(), 100);
    let Titleable::Movie(movie) = &*titles[&4].titleable else {
        panic!("expected a movie");
    };
    assert_eq!(movie._imdb_primary_title, "Title 4");
    let run = latest_run().await?;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(
        run.error
            .as_deref()
            .is_some_and(|error| error.contains("over the 2% limit")),
        "{:?}",
        run.error
    );

    Ok(())
}

#[laravel::test]
async fn shows_dont_raise_the_movie_removal_limit(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut fixtures = movies(100);
    for imdb_id in 101..=160 {
        create_show(imdb_id).await?;
        fixtures.push(Fixture::new(imdb_id, "tvSeries"));
    }
    import(&app, &fixture(&fixtures)).await.assert_successful();

    // Act
    let command = import(&app, &fixture(&fixtures[3..])).await;

    // Assert
    command.assert_failed();
    assert_eq!(Movie::query().count().await?, 100);
    let run = latest_run().await?;
    assert_eq!(
        run.error.as_deref(),
        Some("The import would remove 3 of 100 IMDb movies, over the 2% limit")
    );

    Ok(())
}

#[laravel::test]
async fn losing_every_show_doesnt_fail_the_run(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut fixtures = movies(10);
    for imdb_id in 11..=15 {
        create_show(imdb_id).await?;
        fixtures.push(Fixture::new(imdb_id, "tvSeries"));
    }
    import(&app, &fixture(&fixtures)).await.assert_successful();

    // Act
    let command = import(&app, &fixture(&fixtures[..10])).await;

    // Assert
    command.assert_successful();
    assert_eq!(TvShow::query().count().await?, 5);
    let run = latest_run().await?;
    assert_eq!((run.rows_changed, run.rows_removed), (5, 0));

    Ok(())
}

#[laravel::test]
async fn too_many_malformed_titles_fail_the_run(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture_with(&movies(100), "tt9999999\tmovie\tToo Few Fields\n", "");

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_failed();
    assert_eq!(Title::query().count().await?, 0);
    let run = latest_run().await?;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(
        run.error.as_deref().is_some_and(|error| error.contains(BASICS)),
        "{:?}",
        run.error
    );

    Ok(())
}

#[laravel::test]
async fn too_many_malformed_ratings_fail_the_run(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture_with(&movies(100), "", "tt9999999\tgood\t10\n");

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_failed();
    assert_eq!(Title::query().count().await?, 0);
    let run = latest_run().await?;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(
        run.error.as_deref().is_some_and(|error| error.contains(RATINGS)),
        "{:?}",
        run.error
    );

    Ok(())
}

#[laravel::test]
async fn a_live_run_downloads_the_files_and_records_their_etags(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture(&movies(3));
    let _http = fake_imdb(&dir, "\"basics-1\"", "\"ratings-1\"");

    // Act
    let command = app.command("imdb:import").await;

    // Assert
    command.assert_successful();
    assert_eq!(titles().await?.len(), 3);
    let run = latest_run().await?;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.rows_changed, 3);
    assert_eq!(
        *run.files,
        source_files(&dir, Some("\"basics-1\""), Some("\"ratings-1\""))?
    );

    Ok(())
}

#[laravel::test]
async fn a_live_run_is_skipped_when_neither_file_changed(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture(&movies(3));
    let http = fake_imdb(&dir, "\"basics-1\"", "\"ratings-1\"");
    app.command("imdb:import").await.assert_successful();
    let before = titles().await?;
    let failed_files = source_files(&dir, Some("\"basics-0\""), Some("\"ratings-0\""))?;
    ImportRun::factory()
        .state(move |run, _| run.status(RunStatus::Failed).files(&failed_files))
        .create()
        .await?;
    app.travel(1.day());

    // Act
    let command = app.command("imdb:import").await;

    // Assert
    command.assert_successful();
    assert_eq!(sent_etags(&http, BASICS), [None, Some(String::from("\"basics-1\""))]);
    assert_eq!(sent_etags(&http, RATINGS), [None, Some(String::from("\"ratings-1\""))]);
    let run = latest_run().await?;
    assert_eq!(run.status, RunStatus::Skipped);
    assert!(run.finished_at.is_some());
    assert!(run.files.is_empty());
    assert_eq!(run.rows_read, 0);
    let after = titles().await?;
    assert_eq!(after.len(), 3);
    for (imdb_id, title) in &after {
        assert_eq!(title.updated_at, before[imdb_id].updated_at);
    }

    Ok(())
}

#[laravel::test]
async fn an_unchanged_file_is_downloaded_again_when_the_other_changed(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut fixtures = movies(3);
    let http = fake_imdb(&fixture(&fixtures), "\"basics-1\"", "\"ratings-1\"");
    app.command("imdb:import").await.assert_successful();
    drop(http);
    fixtures[0] = fixtures[0].clone().named("Renamed");
    let http = fake_imdb(&fixture(&fixtures), "\"basics-2\"", "\"ratings-1\"");

    // Act
    let command = app.command("imdb:import").await;

    // Assert
    command.assert_successful();
    assert_eq!(sent_etags(&http, BASICS), [Some(String::from("\"basics-1\""))]);
    assert_eq!(sent_etags(&http, RATINGS), [Some(String::from("\"ratings-1\"")), None]);
    let titles = titles().await?;
    let Titleable::Movie(renamed) = &*titles[&1].titleable else {
        panic!("expected a movie");
    };
    assert_eq!(renamed._imdb_primary_title, "Renamed");
    let run = latest_run().await?;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.rows_changed, 1);
    assert_eq!(run.files[BASICS].etag.as_deref(), Some("\"basics-2\""));
    assert_eq!(run.files[RATINGS].etag.as_deref(), Some("\"ratings-1\""));

    Ok(())
}

#[laravel::test]
async fn a_forced_run_downloads_unchanged_files(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_imdb(&fixture(&movies(3)), "\"basics-1\"", "\"ratings-1\"");
    app.command("imdb:import").await.assert_successful();

    // Act
    let command = app.command("imdb:import --force").await;

    // Assert
    command.assert_successful();
    assert_eq!(sent_etags(&http, BASICS), [None, None]);
    assert_eq!(sent_etags(&http, RATINGS), [None, None]);
    assert_eq!(latest_run().await?.status, RunStatus::Succeeded);

    Ok(())
}

#[laravel::test]
async fn a_failed_download_fails_the_run_and_leaves_the_catalog_untouched(app: Application) -> laravel::Result<()> {
    // Arrange
    let fixtures = movies(3);
    import(&app, &fixture(&fixtures)).await.assert_successful();
    let basics = std::fs::read(fixture(&fixtures[1..]).path().join(BASICS))?;
    let _http = client::fake()
        .with(&url(BASICS), client::response().body(basics))
        .with(&url(RATINGS), 500)
        .prevent_stray_requests();

    // Act
    let command = app.command("imdb:import").await;

    // Assert
    command.assert_failed();
    assert_eq!(titles().await?.len(), 3);
    let run = latest_run().await?;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.files.is_empty());
    assert!(
        run.error.as_deref().is_some_and(|error| error.contains(&url(RATINGS))),
        "{:?}",
        run.error
    );

    Ok(())
}

#[laravel::test]
async fn an_interrupted_run_is_recorded_as_failed(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_imdb(&fixture(&movies(3)), "\"basics-1\"", "\"ratings-1\"");

    // Act
    let command = app.command("imdb:import").sends_signal(Signal::Terminate).await;

    // Assert
    command.assert_failed();
    assert_eq!(Title::query().count().await?, 0);
    let run = latest_run().await?;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.finished_at.is_some());
    assert_eq!(run.error.as_deref(), Some("The import was interrupted"));

    Ok(())
}
