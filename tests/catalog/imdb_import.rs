use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::Write;

use app::domain::catalog::imdb_import::{BASICS, RATINGS};
use app::domain::catalog::{Movie, MovieKind, Title, Titleable, TvShow, TvShowKind};
use app::domain::sources::runs::{ImportRun, RunStatus};
use flate2::Compression;
use flate2::write::GzEncoder;
use laravel::numeric::Decimal;
use laravel::testing::TestCommand;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use tempfile::TempDir;

const BASICS_HEADER: &str =
    "tconst\ttitleType\tprimaryTitle\toriginalTitle\tisAdult\tstartYear\tendYear\truntimeMinutes\tgenres\n";
const RATINGS_HEADER: &str = "tconst\taverageRating\tnumVotes\n";

/// One title in the fixture files.
#[derive(Clone)]
struct Fixture {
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
fn movies(count: u32) -> Vec<Fixture> {
    (1..=count).map(|tconst| Fixture::new(tconst, "movie")).collect()
}

fn fixture(titles: &[Fixture]) -> TempDir {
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

fn import(app: &Application, dir: &TempDir) -> TestCommand {
    app.command_args([
        OsString::from("imdb:import"),
        OsString::from("--from"),
        dir.path().into(),
    ])
}

async fn latest_run() -> laravel::Result<ImportRun> {
    Ok(ImportRun::query()
        .latest(ImportRun::id)
        .first()
        .await?
        .expect("a run should be recorded"))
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
    assert_eq!(titles.len(), 4);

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

    let series = &titles[&3];
    assert!(matches!(&*series.titleable, Titleable::TvShow(show) if show.kind == TvShowKind::TvSeries));
    assert_eq!(
        (series._imdb_start_year, series._imdb_end_year),
        (Some(1990), Some(1991))
    );
    assert!(matches!(&*titles[&4].titleable, Titleable::TvShow(show) if show.kind == TvShowKind::TvMiniSeries));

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
        (5, 4, 4, 0, 0)
    );
    assert_eq!(
        run.files[BASICS].bytes,
        std::fs::metadata(dir.path().join(BASICS))?.len()
    );
    assert_eq!(
        run.files[RATINGS].bytes,
        std::fs::metadata(dir.path().join(RATINGS))?.len()
    );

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
async fn a_type_change_moves_the_title(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut fixtures = movies(100);
    import(&app, &fixture(&fixtures)).await.assert_successful();
    let movie_id = titles().await?[&1].titleable_id;
    fixtures[0] = Fixture::new(1, "tvSeries");

    // Act
    let command = import(&app, &fixture(&fixtures)).await;

    // Assert
    command.assert_successful();
    assert!(Movie::find(movie_id).await?.is_none());
    let titles = titles().await?;
    assert!(matches!(&*titles[&1].titleable, Titleable::TvShow(show) if show.kind == TvShowKind::TvSeries));
    assert_eq!(TvShow::query().count().await?, 1);
    assert_eq!(latest_run().await?.rows_changed, 1);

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
