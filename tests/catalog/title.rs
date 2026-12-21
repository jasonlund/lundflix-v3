use app::domain::catalog::{Title, Titleable, TvShow};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_title_can_be_a_movie(_app: Application) -> laravel::Result<()> {
    // Arrange
    let title = Title::factory().create().await?;

    // Act
    let title = Title::query().with(Title::titleable).find_or_fail(title.id).await?;

    // Assert
    let Titleable::Movie(movie) = &*title.titleable else {
        panic!("expected a movie, got {:?}", title.titleable);
    };
    assert_eq!(movie.id, title.titleable_id);

    Ok(())
}

#[laravel::test]
async fn a_title_can_be_a_tv_show(_app: Application) -> laravel::Result<()> {
    // Arrange
    let show = TvShow::factory().has(TvShow::title, Title::factory()).create().await?;

    // Act
    let title = Title::query()
        .with(Title::titleable)
        .find_or_fail(show.title.id)
        .await?;

    // Assert
    let Titleable::TvShow(titleable) = &*title.titleable else {
        panic!("expected a TV show, got {:?}", title.titleable);
    };
    assert_eq!(titleable.id, show.id);

    Ok(())
}

#[laravel::test]
async fn imdb_ids_are_unique(_app: Application) -> laravel::Result<()> {
    // Arrange
    create!(Title::factory() { imdb_id: 111161u32 }).await?;

    // Act
    let duplicate = create!(Title::factory() { imdb_id: 111161u32 }).await;

    // Assert
    let error = duplicate.expect_err("a second title with the same IMDb id was created");
    assert!(db::is_unique_violation(&error), "{error}");

    Ok(())
}
