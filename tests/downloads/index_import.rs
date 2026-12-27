use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::Arc;

use app::domain::downloads::{Download, index_import};
use app::domain::sources::runs::{ImportRun, RunStatus, SourceFile};
use flate2::Compression;
use flate2::write::GzEncoder;
use laravel::console::Signal;
use laravel::db;
use laravel::task;
use laravel::testing::prelude::*;
use laravel::testing::{TestCommand, TestCommandResult};
use tempfile::TempDir;
use tokio::sync::Notify;

const FILE: &str = "downloads.csv.gz";
const HEADER: &str = "download_source_id,_download_source_name,_download_source_filename,_download_source_category,\
    _download_source_subcategory,_download_source_size_bytes,_download_source_availability,_download_source_demand,\
    _download_source_completed,_download_source_free,_download_source_uploader,_download_source_published_at\n";

/// A gzipped file of the header followed by `rows`.
fn fixture(rows: &str) -> TempDir {
    fixture_of(format!("{HEADER}{rows}"))
}

fn fixture_of(text: impl AsRef<[u8]>) -> TempDir {
    let dir = TempDir::new().unwrap();
    let mut encoder = GzEncoder::new(File::create(dir.path().join(FILE)).unwrap(), Compression::default());
    encoder.write_all(text.as_ref()).unwrap();
    encoder.finish().unwrap();

    dir
}

/// Valid lines for downloads numbered from 1.
fn rows(count: u32) -> String {
    (1..=count).map(row).collect()
}

fn row(id: u32) -> String {
    format!(
        "{id},Example Movie {id},Example.Movie.{id},72,Movie/BluRay,4700000000,12,3,45,true,someone,2026-12-25T22:14:32Z\n"
    )
}

fn import(app: &Application, dir: &TempDir) -> TestCommand {
    app.command_args([
        OsString::from("downloads:import"),
        OsString::from("--from"),
        dir.path().join(FILE).into(),
    ])
}

/// Check that the import failed and saved nothing, returning the error its run recorded.
async fn assert_nothing_saved(command: TestCommandResult) -> laravel::Result<String> {
    command.assert_failed();
    assert_eq!(Download::query().count().await?, 0);
    let run = latest_run().await?;
    assert_eq!(run.status, RunStatus::Failed);

    Ok(run.error.expect("a failed run should record its error"))
}

async fn latest_run() -> laravel::Result<ImportRun> {
    Ok(ImportRun::query()
        .latest(ImportRun::id)
        .first()
        .await?
        .expect("a run should be recorded"))
}

#[laravel::test]
async fn a_run_loads_every_column_and_records_its_counts(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture(
        "1234567,Example Movie 1999 720p BluRay,Example.Movie.1999.720p.BluRay,72,Movie/BluRay,\
         3123456789013,12,3,45,true,someone,2026-12-25T22:14:32Z\n\
         1234568,Example Show S01E02,Example.Show.S01E02,73,TV/Web-DL,1500000000,0,1,0,false,other,2020-01-02T03:04:05Z\n",
    );
    let bytes = std::fs::metadata(dir.path().join(FILE))?.len();

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_successful();
    let downloads = Download::query().order_by(Download::download_source_id).get().await?;
    let [movie, show] = &downloads[..] else {
        panic!("expected two downloads, got {downloads:?}");
    };
    assert_eq!(movie.download_source_id, 1_234_567);
    assert_eq!(movie._download_source_name, "Example Movie 1999 720p BluRay");
    assert_eq!(movie._download_source_filename, "Example.Movie.1999.720p.BluRay");
    assert_eq!(movie._download_source_category, 72);
    assert_eq!(movie._download_source_subcategory, "Movie/BluRay");
    assert_eq!(movie._download_source_size_bytes, 3_123_456_789_013);
    assert_eq!(movie._download_source_availability, 12);
    assert_eq!(movie._download_source_demand, 3);
    assert_eq!(movie._download_source_completed, Some(45));
    assert_eq!(movie._download_source_free, Some(true));
    assert_eq!(movie._download_source_uploader.as_deref(), Some("someone"));
    assert_eq!(
        movie._download_source_published_at,
        Some("2026-12-25T22:14:32Z".parse()?)
    );
    assert_eq!(show._download_source_category, 73);
    assert_eq!(show._download_source_free, Some(false));

    let run = latest_run().await?;
    assert_eq!(
        (run.source.as_str(), run.status),
        ("download_source", RunStatus::Succeeded)
    );
    assert_eq!((run.rows_read, run.rows_kept, run.rows_changed), (2, 2, 2));
    assert_eq!((run.rows_removed, run.rows_malformed), (0, 0));
    assert_eq!(
        *run.files,
        BTreeMap::from([(FILE.to_owned(), SourceFile { etag: None, bytes })])
    );

    Ok(())
}

#[laravel::test]
async fn empty_nullable_columns_load_as_null(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture("1234567,Example Movie,Example.Movie,72,Movie/BluRay,4700000000,12,3,,,,\n");

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_successful();
    let download = Download::query().first_or_fail().await?;
    assert_eq!(download._download_source_completed, None);
    assert_eq!(download._download_source_free, None);
    assert_eq!(download._download_source_uploader, None);
    assert_eq!(download._download_source_published_at, None);

    Ok(())
}

#[laravel::test]
async fn odd_names_load_unchanged(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture(
        "1,\"Lock, Stock and \"\"Two\"\" Barrels\",one,72,Movie/BluRay,1,0,0,,,,\n\
         2,Amélie & Léon 映画,two,72,Movie/BluRay,1,0,0,,,,\n\
         3,\"\nTwo\nLines\",three,72,Movie/BluRay,1,0,0,,,,\n\
         4,Tom &amp; Jerry,four.ext,73,TV/Web-DL,1,0,0,,,,\n",
    );

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_successful();
    let names = Download::query()
        .order_by(Download::download_source_id)
        .get()
        .await?
        .into_iter()
        .map(|download| (download._download_source_name, download._download_source_filename))
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            ("Lock, Stock and \"Two\" Barrels", "one"),
            ("Amélie & Léon 映画", "two"),
            ("\nTwo\nLines", "three"),
            ("Tom &amp; Jerry", "four.ext"),
        ]
        .map(|(name, filename)| (name.to_owned(), filename.to_owned()))
    );

    Ok(())
}

#[laravel::test]
async fn more_rows_than_fit_in_one_statement_load(app: Application) -> laravel::Result<()> {
    // Arrange
    // Postgres allows 65,535 values per statement, which is 4,681 rows of 14 columns...
    let dir = fixture(&rows(4_682));

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_successful();
    assert_eq!(Download::query().count().await?, 4_682);
    assert_eq!(latest_run().await?.rows_read, 4_682);

    Ok(())
}

#[laravel::test]
async fn a_table_with_rows_is_refused_and_left_unchanged(app: Application) -> laravel::Result<()> {
    // Arrange
    let existing = Download::factory().create().await?;
    let dir = fixture(&rows(3));

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_failed();
    let downloads = Download::query().get().await?;
    assert_eq!(
        downloads.iter().map(|download| download.id).collect::<Vec<_>>(),
        [existing.id]
    );
    let run = latest_run().await?;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.error.as_deref(), Some("The downloads table already has rows"));

    Ok(())
}

#[laravel::test]
async fn a_bad_row_in_a_later_batch_saves_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let bad = row(4_501).replace("4700000000", "4.7 GB");
    let dir = fixture(&format!("{}{bad}", rows(4_500)));

    // Act
    let command = import(&app, &dir).await;

    // Assert
    assert_eq!(
        assert_nothing_saved(command).await?,
        "Line 4502 can't be read: _download_source_size_bytes: invalid digit found in string"
    );

    Ok(())
}

#[laravel::test]
async fn a_line_number_counts_line_breaks_in_names(app: Application) -> laravel::Result<()> {
    // Arrange
    let two_lines = row(1).replace("Example Movie 1", "\"Example\nMovie\"");
    let bad = row(3).replace("4700000000", "big");
    let dir = fixture(&format!("{two_lines}{}{bad}", row(2)));

    // Act
    let command = import(&app, &dir).await;

    // Assert
    assert_eq!(
        assert_nothing_saved(command).await?,
        "Line 5 can't be read: _download_source_size_bytes: invalid digit found in string"
    );

    Ok(())
}

#[laravel::test]
async fn a_line_number_is_right_whatever_ends_the_lines(app: Application) -> laravel::Result<()> {
    // Arrange
    let bad = row(3).replace("4700000000", "big");
    let short = row(3).replace(",someone", "");
    let files = [
        (format!("{HEADER}{}{bad}", rows(2)).replace('\n', "\r\n"), 4),
        (format!("{HEADER}{}{short}", rows(2)).replace('\n', "\r\n"), 4),
        (format!("{HEADER}{}\n\n{bad}", rows(2)), 6),
        (format!("{HEADER}{}\n\n{bad}", rows(2)).replace('\n', "\r\n"), 6),
        (format!("{HEADER}{}{}", rows(2), bad.trim_end()), 4),
    ];

    // Act
    let mut errors = Vec::new();
    for (text, _) in &files {
        errors.push(assert_nothing_saved(import(&app, &fixture_of(text)).await).await?);
    }

    // Assert
    for (error, (text, line)) in errors.iter().zip(&files) {
        assert!(
            error.starts_with(&format!("Line {line} can't be read: ")),
            "{error} in {text:?}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn an_empty_required_value_is_refused(app: Application) -> laravel::Result<()> {
    // Arrange
    let bad = row(2).replace("Example Movie 2", "");
    let dir = fixture(&format!("{}{bad}", row(1)));

    // Act
    let command = import(&app, &dir).await;

    // Assert
    assert_eq!(
        assert_nothing_saved(command).await?,
        "Line 3 can't be read: _download_source_name: a value is required"
    );

    Ok(())
}

#[laravel::test]
async fn an_unknown_category_is_refused(app: Application) -> laravel::Result<()> {
    // Arrange
    let bad = row(2).replace(",72,", ",74,");
    let dir = fixture(&format!("{}{bad}", row(1)));

    // Act
    let command = import(&app, &dir).await;

    // Assert
    assert_eq!(
        assert_nothing_saved(command).await?,
        "Line 3 can't be read: _download_source_category: 74 isn't a known category"
    );

    Ok(())
}

#[laravel::test]
async fn a_value_too_big_for_its_column_is_refused(app: Application) -> laravel::Result<()> {
    // Arrange
    let long = "x".repeat(256);
    let too_big = [
        (
            "2,Example",
            "2147483648,Example",
            "download_source_id: 2147483648 is too large",
        ),
        (
            "4700000000",
            "9223372036854775808",
            "_download_source_size_bytes: 9223372036854775808 is too large",
        ),
        (
            ",12,",
            ",2147483648,",
            "_download_source_availability: 2147483648 is too large",
        ),
        (
            ",3,",
            ",2147483648,",
            "_download_source_demand: 2147483648 is too large",
        ),
        (
            ",45,",
            ",2147483648,",
            "_download_source_completed: 2147483648 is too large",
        ),
        (
            "Movie/BluRay",
            &long,
            "_download_source_subcategory: longer than 255 characters",
        ),
        (
            "someone",
            &long,
            "_download_source_uploader: longer than 255 characters",
        ),
        (
            "Example Movie",
            "Example\0Movie",
            "_download_source_name: the text has a NUL, which Postgres can't store",
        ),
    ];

    // Act
    let mut errors = Vec::new();
    for (value, replacement, _) in too_big {
        let bad = row(2).replacen(value, replacement, 1);
        let command = import(&app, &fixture(&format!("{}{bad}", row(1)))).await;
        errors.push(assert_nothing_saved(command).await?);
    }

    // Assert
    assert_eq!(
        errors,
        too_big.map(|(_, _, reason)| format!("Line 3 can't be read: {reason}"))
    );

    Ok(())
}

#[laravel::test]
async fn the_biggest_values_a_column_holds_load(app: Application) -> laravel::Result<()> {
    // Arrange
    // Postgres counts characters, not bytes...
    let text = "é".repeat(255);
    let dir = fixture(&format!(
        "2147483647,Example,Example,72,{text},9223372036854775807,2147483647,2147483647,2147483647,true,{text},\n"
    ));

    // Act
    let command = import(&app, &dir).await;

    // Assert
    command.assert_successful();
    let download = Download::query().first_or_fail().await?;
    assert_eq!(download.download_source_id, 2_147_483_647);
    assert_eq!(download._download_source_size_bytes, 9_223_372_036_854_775_807);
    assert_eq!(download._download_source_subcategory, text);

    Ok(())
}

#[laravel::test]
async fn a_time_without_a_zone_is_refused(app: Application) -> laravel::Result<()> {
    // Arrange
    let bad = row(2).replace("22:14:32Z", "22:14:32");
    let dir = fixture(&format!("{}{bad}", row(1)));

    // Act
    let command = import(&app, &dir).await;

    // Assert
    let error = assert_nothing_saved(command).await?;
    assert!(
        error.starts_with("Line 3 can't be read: _download_source_published_at: "),
        "{error}"
    );

    Ok(())
}

#[laravel::test]
async fn a_row_with_a_missing_column_is_refused(app: Application) -> laravel::Result<()> {
    // Arrange
    let bad = row(2).replace(",someone", "");
    let dir = fixture(&format!("{}{bad}", row(1)));

    // Act
    let command = import(&app, &dir).await;

    // Assert
    assert_eq!(
        assert_nothing_saved(command).await?,
        "Line 3 can't be read: it has 11 values, not 12"
    );

    Ok(())
}

#[laravel::test]
async fn text_that_isnt_utf_8_is_refused(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut text = format!("{HEADER}{}", rows(2)).into_bytes();
    let last = text.len() - "someone,2026-12-25T22:14:32Z\n".len();
    text[last] = 0xff;
    let dir = fixture_of(text);

    // Act
    let command = import(&app, &dir).await;

    // Assert
    let error = assert_nothing_saved(command).await?;
    assert!(error.starts_with("Line 3 can't be read: invalid utf-8"), "{error}");

    Ok(())
}

#[laravel::test]
async fn a_wrong_header_is_refused(app: Application) -> laravel::Result<()> {
    // Arrange
    let header = HEADER.replace("_download_source_demand", "demand");
    let dir = fixture_of(format!("{header}{}", row(1)));

    // Act
    let command = import(&app, &dir).await;

    // Assert
    let error = format!("The file's header isn't the expected columns: {}", header.trim_end());
    assert_eq!(assert_nothing_saved(command).await?, error);

    Ok(())
}

#[laravel::test]
async fn a_file_with_no_rows_is_refused(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture("");

    // Act
    let command = import(&app, &dir).await;

    // Assert
    assert_eq!(assert_nothing_saved(command).await?, "The file has no rows");

    Ok(())
}

#[laravel::test]
async fn a_file_cut_short_saves_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture(&rows(4_500));
    let file = File::options().write(true).open(dir.path().join(FILE))?;
    file.set_len(file.metadata()?.len() - 100)?;

    // Act
    let command = import(&app, &dir).await;

    // Assert
    assert_nothing_saved(command).await?;

    Ok(())
}

#[laravel::test]
async fn an_interrupted_run_is_recorded_as_failed(app: Application) -> laravel::Result<()> {
    // Arrange
    let dir = fixture(&rows(3));

    // Act
    let command = import(&app, &dir).sends_signal(Signal::Terminate).await;

    // Assert
    assert_eq!(assert_nothing_saved(command).await?, "The import was interrupted");

    Ok(())
}

#[laravel::test]
async fn an_import_stopped_partway_saves_nothing(_app: Application) -> laravel::Result<()> {
    // Arrange
    // The pipe stays open, so the import saves its first batch and then waits for more rows. Stopping it during a
    // query would prove nothing, because that also loses the test's own transaction...
    let (reader, writer) = std::io::pipe()?;
    let mut encoder = GzEncoder::new(writer, Compression::default());
    encoder.write_all(format!("{HEADER}{}", rows(4_500)).as_bytes())?;
    encoder.flush()?;
    let path = PathBuf::from(format!("/dev/fd/{}", reader.as_raw_fd()));
    let first_batch_saved = Arc::new(Notify::new());
    let saved = Arc::clone(&first_batch_saved);
    db::listen(move |query| {
        if query.sql.starts_with("insert into \"downloads\"") {
            saved.notify_one();
        }
    });

    // Act
    // The command drops the import like this on Ctrl+C, but a test's signal always arrives before the first row...
    let finished = task::select! {
        biased;
        () = first_batch_saved.notified() => false,
        result = index_import::import(&path) => {
            result?;
            true
        }
    };

    // Assert
    assert!(!finished, "the import should be stopped after its first batch");
    assert_eq!(Download::query().count().await?, 0);

    Ok(())
}
