use app::domain::downloads::Download;
use app::domain::downloads::services::download_source::{DownloadSourceClient, SOURCE_URL};
use app::domain::downloads::sync::{PageLimits, SyncError, sync};
use laravel::http::client::{self, HttpFake};
use laravel::model::create;
use laravel::testing::prelude::*;

use crate::pages::{SIGNED_OUT_PAGE, page_with, row};

/// An index page with a row for each of these IDs, an hour old and uploaded by Wren.
fn page(ids: impl IntoIterator<Item = u32>) -> String {
    let rows: String = ids
        .into_iter()
        .map(|id| row(id, "2014 | 1.0 hours ago by Wren"))
        .collect();

    page_with(&rows)
}

/// The source serving these pages in order, from page 1. Reading any other page fails.
fn fake_source(pages: impl IntoIterator<Item = String>) -> HttpFake {
    pages
        .into_iter()
        .zip(1..)
        .fold(client::fake(), |http, (page, number)| {
            http.with(&format!("{SOURCE_URL}/t?72;73;p={number}"), page)
        })
        .prevent_stray_requests()
}

async fn saved(id: u32) -> laravel::Result<Download> {
    Download::query()
        .filter(Download::download_source_id.eq(id))
        .first_or_fail()
        .await
}

/// Assert the download has everything its row on a faked page gives, except when it was published.
#[track_caller]
fn assert_matches_page(download: &Download) {
    let id = download.download_source_id;
    assert_eq!(download._download_source_name, format!("Movie {id}"));
    assert_eq!(download._download_source_filename, format!("Movie.{id}"));
    assert_eq!(download._download_source_category, 72);
    assert_eq!(download._download_source_subcategory, "Movie/4K");
    assert_eq!(download._download_source_size_bytes, 1_610_612_736);
    assert_eq!(download._download_source_completed, Some(1_234));
    assert_eq!(download._download_source_availability, 5_678);
    assert_eq!(download._download_source_demand, 9);
    assert_eq!(download._download_source_free, Some(false));
    assert_eq!(download._download_source_uploader.as_deref(), Some("Wren"));
}

async fn saved_ids() -> laravel::Result<Vec<u32>> {
    Download::query()
        .order_by(Download::download_source_id.desc())
        .pluck(Download::download_source_id)
        .await
}

#[laravel::test]
async fn new_rows_on_page_1_are_saved_after_page_2_has_none(app: Application) -> laravel::Result<()> {
    // Arrange
    for id in [1u32, 2] {
        create!(Download::factory() { download_source_id: id }).await?;
    }
    let http = fake_source([page([4, 3, 2]), page([1])]);

    // Act
    let command = app.command("downloads:sync").await;

    // Assert
    command.assert_successful();
    assert_eq!(saved_ids().await?, [4, 3, 2, 1]);
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test]
async fn a_new_row_is_saved_as_the_source_gives_it(app: Application) -> laravel::Result<()> {
    // Arrange
    app.freeze_second();
    let now = laravel::now().timestamp();
    create!(Download::factory() { download_source_id: 1u32 }).await?;
    let _http = fake_source([page([2]), page([1])]);

    // Act
    let command = app.command("downloads:sync").await;

    // Assert
    command.assert_successful();
    let download = saved(2).await?;
    assert_matches_page(&download);
    assert_eq!(download._download_source_published_at, Some(now - 1.hour()));
    assert_eq!(download.created_at, now);
    assert_eq!(download.updated_at, now);

    Ok(())
}

#[laravel::test]
async fn an_existing_row_is_replaced_except_when_it_was_published_and_created(app: Application) -> laravel::Result<()> {
    // Arrange
    app.freeze_second();
    let before = create!(Download::factory() { download_source_id: 1u32 }).await?;
    app.travel(24.hours());
    let _http = fake_source([page([1])]);

    // Act
    let command = app.command("downloads:sync").await;

    // Assert
    command.assert_successful();
    let after = saved(1).await?;
    assert_eq!(after.id, before.id);
    assert_matches_page(&after);
    assert_eq!(
        after._download_source_published_at,
        before._download_source_published_at
    );
    assert_eq!(after.created_at, before.created_at);
    assert_eq!(after.updated_at, before.updated_at + 24.hours());

    Ok(())
}

#[laravel::test]
async fn a_missing_uploader_never_replaces_a_saved_one(app: Application) -> laravel::Result<()> {
    // Arrange
    create!(Download::factory() {
        download_source_id: 1u32,
        _download_source_uploader: "Marlowe",
    })
    .await?;
    let _http = fake_source([page_with(&row(1, "2014 | 1.0 hours ago"))]);

    // Act
    let command = app.command("downloads:sync").await;

    // Assert
    command.assert_successful();
    assert_eq!(saved(1).await?._download_source_uploader.as_deref(), Some("Marlowe"));

    Ok(())
}

#[laravel::test]
async fn a_missing_published_time_is_filled_in(app: Application) -> laravel::Result<()> {
    // Arrange
    app.freeze_second();
    let now = laravel::now().timestamp();
    create!(Download::factory() {
        download_source_id: 1u32,
        _download_source_published_at: None,
    })
    .await?;
    let _http = fake_source([page([1])]);

    // Act
    let command = app.command("downloads:sync").await;

    // Assert
    command.assert_successful();
    assert_eq!(saved(1).await?._download_source_published_at, Some(now - 1.hour()));

    Ok(())
}

#[laravel::test]
async fn pages_are_read_until_one_has_nothing_new(app: Application) -> laravel::Result<()> {
    // Arrange
    create!(Download::factory() { download_source_id: 1u32 }).await?;
    let http = fake_source([page([5, 4]), page([3, 2]), page([1])]);

    // Act
    let command = app.command("downloads:sync").await;

    // Assert
    command.assert_successful();
    assert_eq!(saved_ids().await?, [5, 4, 3, 2, 1]);
    http.assert_sent_count(3);

    Ok(())
}

#[laravel::test]
async fn a_row_that_moves_to_the_next_page_during_a_run_is_saved_once(app: Application) -> laravel::Result<()> {
    // Arrange
    create!(Download::factory() { download_source_id: 1u32 }).await?;
    let _http = fake_source([page([4, 3]), page([3, 2]), page([1])]);

    // Act
    let command = app.command("downloads:sync").await;

    // Assert
    command.assert_successful();
    assert_eq!(saved_ids().await?, [4, 3, 2, 1]);

    Ok(())
}

#[laravel::test]
async fn nothing_is_requested_while_the_table_is_empty(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_source([page([1])]);

    // Act
    let command = app.command("downloads:sync").await;

    // Assert
    command.assert_successful();
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn a_run_that_fails_on_a_later_page_saves_nothing_and_the_next_gets_everything(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    create!(Download::factory() { download_source_id: 1u32 }).await?;
    let _http = client::fake()
        .with(&format!("{SOURCE_URL}/t?72;73;p=1"), page([4, 3]))
        .with(
            &format!("{SOURCE_URL}/t?72;73;p=2"),
            client::sequence().push(404).push(page([2, 1])),
        )
        .with(&format!("{SOURCE_URL}/t?72;73;p=3"), page([1]))
        .prevent_stray_requests();

    // Act
    let failed = app.command("downloads:sync").await;
    let after_failure = saved_ids().await?;
    let retried = app.command("downloads:sync").await;

    // Assert
    failed.assert_failed();
    assert_eq!(after_failure, [1]);
    retried.assert_successful();
    assert_eq!(saved_ids().await?, [4, 3, 2, 1]);

    Ok(())
}

#[laravel::test]
async fn a_run_can_save_more_rows_than_fit_in_one_statement(app: Application) -> laravel::Result<()> {
    // Arrange
    create!(Download::factory() { download_source_id: 1u32 }).await?;
    let _http = fake_source([page(2..=5_001), page([1])]);

    // Act
    let command = app.command("downloads:sync").await;

    // Assert
    command.assert_successful();
    assert_eq!(saved_ids().await?.len(), 5_001);

    Ok(())
}

#[laravel::test]
async fn a_minimum_number_of_pages_is_read_even_when_nothing_is_new(app: Application) -> laravel::Result<()> {
    // Arrange
    for id in [1u32, 2, 3] {
        create!(Download::factory() { download_source_id: id }).await?;
    }
    let http = fake_source([page([3]), page([2]), page([1])]);

    // Act
    let command = app.command("downloads:sync --pages 2").await;

    // Assert
    command.assert_successful();
    http.assert_sent_count(2);
    assert_eq!(saved(2).await?._download_source_name, "Movie 2");

    Ok(())
}

#[laravel::test]
async fn reading_continues_past_the_minimum_while_pages_have_new_rows(app: Application) -> laravel::Result<()> {
    // Arrange
    for id in [1u32, 4] {
        create!(Download::factory() { download_source_id: id }).await?;
    }
    let http = fake_source([page([4]), page([3]), page([2]), page([1])]);

    // Act
    let command = app.command("downloads:sync --pages 2").await;

    // Assert
    command.assert_successful();
    http.assert_sent_count(4);
    assert_eq!(saved_ids().await?, [4, 3, 2, 1]);

    Ok(())
}

#[laravel::test]
async fn an_expired_login_fails_with_the_settings_to_replace(app: Application) -> laravel::Result<()> {
    // Arrange
    create!(Download::factory() { download_source_id: 1u32 }).await?;
    let _http = fake_source([SIGNED_OUT_PAGE.to_owned()]);

    // Act
    let command = app.command("downloads:sync").await;

    // Assert
    command
        .assert_failed()
        .assert_error_output_contains("login has expired")
        .assert_error_output_contains("DOWNLOADS_UID and DOWNLOADS_PASS")
        .assert_error_output_missing("testing-uid")
        .assert_error_output_missing("testing-pass");

    Ok(())
}

#[laravel::test]
async fn new_rows_on_the_last_page_are_saved_with_an_error(app: Application) -> laravel::Result<()> {
    // Arrange
    create!(Download::factory() { download_source_id: 1u32 }).await?;
    let http = fake_source([page([5, 4]), page([3, 2])]);
    let source = app.resolve::<DownloadSourceClient>().await;

    // Act
    let result = sync(&source, PageLimits { min: 1, max: 2 }).await;

    // Assert
    assert!(matches!(
        result.unwrap_err().downcast_ref(),
        Some(SyncError::ReachedLastPage(2))
    ));
    assert_eq!(saved_ids().await?, [5, 4, 3, 2, 1]);
    http.assert_sent_count(2);

    Ok(())
}
