use std::collections::BTreeMap;

use app::domain::sources::runs::{ImportRun, RunStatus, SourceFile};
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_run_records_its_files_and_counts(_app: Application) -> laravel::Result<()> {
    // Arrange
    let files = BTreeMap::from([
        (
            String::from("title.basics.tsv.gz"),
            SourceFile {
                etag: Some(String::from("\"abc123\"")),
                bytes: 5_000_000_000,
            },
        ),
        (
            String::from("title.ratings.tsv.gz"),
            SourceFile {
                etag: None,
                bytes: 8_000_000,
            },
        ),
    ]);

    // Act
    let run = create!(ImportRun {
        source: "imdb",
        status: RunStatus::Failed,
        started_at: laravel::now(),
        files: &files,
        rows_read: 12_000_000u32,
        rows_kept: 900_000u32,
        rows_changed: 1_200u32,
        rows_removed: 3u32,
        rows_malformed: 7u32,
        error: "The ratings file was truncated.",
    })
    .await?;
    let run = ImportRun::find_or_fail(run.id).await?;

    // Assert
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(*run.files, files);
    assert_eq!(
        (
            run.rows_read,
            run.rows_kept,
            run.rows_changed,
            run.rows_removed,
            run.rows_malformed
        ),
        (12_000_000, 900_000, 1_200, 3, 7)
    );
    assert_eq!(run.error.as_deref(), Some("The ratings file was truncated."));

    Ok(())
}
