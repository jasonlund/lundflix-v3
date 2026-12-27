use app::domain::downloads::Download;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_download_can_be_missing_every_nullable_column(_app: Application) -> laravel::Result<()> {
    // Arrange
    let created = create!(Download {
        download_source_id: 1_234_567u32,
        _download_source_name: "Example Movie 1999 720p BluRay",
        _download_source_filename: "Example.Movie.1999.720p.BluRay",
        _download_source_category: 72i16,
        _download_source_subcategory: "BluRay",
        _download_source_size_bytes: 4_700_000_000u64,
        _download_source_availability: 12u32,
        _download_source_demand: 3u32,
    })
    .await?;

    // Act
    let download = Download::find_or_fail(created.id).await?;

    // Assert
    assert_eq!(download.download_source_id, 1_234_567);
    assert_eq!(download._download_source_name, "Example Movie 1999 720p BluRay");
    assert_eq!(download._download_source_filename, "Example.Movie.1999.720p.BluRay");
    assert_eq!(download._download_source_category, 72);
    assert_eq!(download._download_source_subcategory, "BluRay");
    assert_eq!(download._download_source_size_bytes, 4_700_000_000);
    assert_eq!(download._download_source_availability, 12);
    assert_eq!(download._download_source_demand, 3);
    assert_eq!(download._download_source_completed, None);
    assert_eq!(download._download_source_free, None);
    assert_eq!(download._download_source_uploader, None);
    assert_eq!(download._download_source_published_at, None);

    Ok(())
}

#[laravel::test]
async fn a_size_over_3_tb_is_stored_exactly(_app: Application) -> laravel::Result<()> {
    // Arrange
    let size = 3_123_456_789_013u64;
    let created = create!(Download::factory() { _download_source_size_bytes: size }).await?;

    // Act
    let download = Download::find_or_fail(created.id).await?;

    // Assert
    assert_eq!(download._download_source_size_bytes, size);

    Ok(())
}

#[laravel::test]
async fn download_source_ids_are_unique(_app: Application) -> laravel::Result<()> {
    // Arrange
    create!(Download::factory() { download_source_id: 1_234_567u32 }).await?;

    // Act
    let duplicate = create!(Download::factory() { download_source_id: 1_234_567u32 }).await;

    // Assert
    let error = duplicate.expect_err("a second download with the same source ID was created");
    assert!(db::is_unique_violation(&error), "{error}");

    Ok(())
}
