use app::domain::catalog::{Title, Titleable, TvShow, TvmazeStats, score, show_score};
use laravel::db;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::civil::date;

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

fn assert_close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-9, "expected {expected}, got {actual}");
}

fn rating(text: &str) -> Decimal {
    text.parse().unwrap()
}

fn weighing(weight: u32) -> TvmazeStats {
    TvmazeStats {
        weight,
        premiered: None,
        ended: None,
    }
}

#[laravel::test]
fn a_rated_title_scores_its_votes_recency_and_rating() {
    // Arrange
    let rating = rating("7.3");

    // Act
    let score = score(Some(1_000), Some(&rating), Some(2024), None, 2026);

    // Assert
    assert_close(score, 1_001f64.ln() + 1.0 + 0.16);
}

#[laravel::test]
fn an_unrated_title_has_no_rating_term() {
    // Arrange
    let rating = None;

    // Act
    let score = score(Some(1_000), rating, Some(2024), None, 2026);

    // Assert
    assert_close(score, 1_001f64.ln() + 1.0);
}

#[laravel::test]
fn an_ended_series_ages_from_its_end_year() {
    // Arrange
    let (start_year, end_year) = (Some(1990), Some(2025));

    // Act
    let score = score(None, None, start_year, end_year, 2026);

    // Assert
    assert_close(score, 2.0);
}

#[laravel::test]
fn an_upcoming_title_gets_every_recency_point() {
    // Arrange
    let start_year = Some(2028);

    // Act
    let score = score(None, None, start_year, None, 2026);

    // Assert
    assert_eq!(score, 3.0);
}

#[laravel::test]
fn a_title_without_years_gets_no_recency_points() {
    // Arrange
    let (start_year, end_year) = (None, None);

    // Act
    let score = score(None, None, start_year, end_year, 2026);

    // Assert
    assert_eq!(score, 0.0);
}

#[laravel::test]
fn a_title_scores_lower_the_next_year() {
    // Arrange
    let rating = rating("8.1");
    let this_year = score(Some(500), Some(&rating), Some(2025), None, 2026);

    // Act
    let next_year = score(Some(500), Some(&rating), Some(2025), None, 2027);

    // Assert
    assert!(next_year < this_year, "{next_year} should be below {this_year}");
}

#[laravel::test]
fn a_show_with_few_votes_scores_from_its_weight() {
    // Arrange
    let tvmaze = weighing(95);

    // Act
    let score = show_score(Some(20), None, None, None, tvmaze, 2026);

    // Assert
    assert_close(score, 9.5);
}

#[laravel::test]
fn a_show_with_many_votes_scores_from_its_votes() {
    // Arrange
    let rating = rating("7.3");
    let tvmaze = weighing(95);

    // Act
    let score = show_score(Some(1_000_000), Some(&rating), Some(2024), None, tvmaze, 2026);

    // Assert
    assert_close(score, 1_000_001f64.ln() + 1.0 + 0.16);
}

#[laravel::test]
fn a_show_uses_tvmazes_years_only_when_imdb_has_neither() {
    // Arrange
    let tvmaze = TvmazeStats {
        weight: 0,
        premiered: Some(date(2020, 1, 1)),
        ended: Some(date(2025, 1, 1)),
    };
    let years = [(None, None), (Some(2024), None), (None, Some(2024))];

    // Act
    let scores = years.map(|(start_year, end_year)| show_score(None, None, start_year, end_year, tvmaze, 2026));

    // Assert
    assert_close(scores[0], 2.0);
    assert_close(scores[1], 1.0);
    assert_close(scores[2], 1.0);
}
