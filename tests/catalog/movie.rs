use app::domain::catalog::{Movie, TmdbCollection, TmdbCountryReleases, TmdbRelease};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::date;

const THEATRICAL: u8 = 3;

fn release(release_type: u8, (year, month, day): (i16, i8, i8)) -> TmdbRelease {
    TmdbRelease {
        release_date: date(year, month, day),
        release_type,
        certification: None,
        note: None,
        iso_639_1: None,
    }
}

fn country(iso_3166_1: &str, release_dates: impl Into<Vec<TmdbRelease>>) -> TmdbCountryReleases {
    TmdbCountryReleases {
        iso_3166_1: iso_3166_1.into(),
        release_dates: release_dates.into(),
    }
}

#[laravel::test]
async fn the_digital_release_date_is_the_earliest_us_digital_date(_app: Application) -> laravel::Result<()> {
    // Arrange
    let releases = vec![
        country("GB", [release(TmdbRelease::DIGITAL, (1999, 11, 1))]),
        country(
            "US",
            [
                release(THEATRICAL, (1999, 10, 15)),
                release(TmdbRelease::DIGITAL, (2010, 3, 2)),
                release(TmdbRelease::DIGITAL, (2008, 6, 24)),
            ],
        ),
    ];
    let movie = create!(Movie::factory() { _tmdb_release_dates: releases }).await?;

    // Act
    let digital = Movie::find_or_fail(movie.id).await?.digital_release_date();

    // Assert
    assert_eq!(digital, Some(date(2008, 6, 24)));

    Ok(())
}

#[laravel::test]
async fn a_foreign_digital_date_is_not_the_digital_release_date(_app: Application) -> laravel::Result<()> {
    // Arrange
    let releases = vec![
        country("GB", [release(TmdbRelease::DIGITAL, (2008, 6, 24))]),
        country("US", [release(THEATRICAL, (1999, 10, 15))]),
    ];
    let movie = create!(Movie::factory() { _tmdb_release_dates: releases }).await?;

    // Act
    let digital = Movie::find_or_fail(movie.id).await?.digital_release_date();

    // Assert
    assert_eq!(digital, None);

    Ok(())
}

#[laravel::test]
async fn a_movie_without_release_dates_has_no_digital_release_date(_app: Application) -> laravel::Result<()> {
    // Arrange
    let unfetched = Movie::factory().create().await?;
    let empty = create!(Movie::factory() { _tmdb_release_dates: Vec::<TmdbCountryReleases>::new() }).await?;

    // Act
    let unfetched = Movie::find_or_fail(unfetched.id).await?;
    let empty = Movie::find_or_fail(empty.id).await?;

    // Assert
    assert!(unfetched._tmdb_release_dates.is_none());
    assert_eq!(unfetched.digital_release_date(), None);
    assert!(empty._tmdb_release_dates.as_ref().is_some_and(|dates| dates.is_empty()));
    assert_eq!(empty.digital_release_date(), None);

    Ok(())
}

#[laravel::test]
async fn tmdb_data_is_kept_as_given(_app: Application) -> laravel::Result<()> {
    // Arrange
    let origin_country = vec![String::from("US"), String::from("DE")];
    let collection = TmdbCollection {
        id: 2344,
        name: "The Matrix Collection".into(),
        poster_path: Some("/bV9qTVHTVf0gkW0j7p7M0ILD4pG.jpg".into()),
        backdrop_path: None,
    };
    let releases = vec![
        country(
            "US",
            (1..=6).map(|kind| release(kind, (1999, 3, 31))).collect::<Vec<_>>(),
        ),
        country(
            "DE",
            [TmdbRelease {
                certification: Some("16".into()),
                note: Some(String::new()),
                iso_639_1: Some("de".into()),
                ..release(THEATRICAL, (1999, 6, 17))
            }],
        ),
    ];
    let movie = create!(Movie::factory() {
        _tmdb_origin_country: &origin_country,
        _tmdb_belongs_to_collection: &collection,
        _tmdb_release_dates: &releases,
    })
    .await?;

    // Act
    let movie = Movie::find_or_fail(movie.id).await?;

    // Assert
    assert_eq!(movie._tmdb_origin_country.as_deref(), Some(&origin_country));
    assert_eq!(movie._tmdb_belongs_to_collection, Some(collection));
    assert_eq!(movie._tmdb_release_dates.as_deref(), Some(&releases));

    Ok(())
}

#[laravel::test]
async fn tmdb_ids_are_unique(_app: Application) -> laravel::Result<()> {
    // Arrange
    create!(Movie::factory() { tmdb_id: 603u32 }).await?;

    // Act
    let duplicate = create!(Movie::factory() { tmdb_id: 603u32 }).await;

    // Assert
    let error = duplicate.expect_err("a second movie with the same TMDB id was created");
    assert!(db::is_unique_violation(&error), "{error}");

    Ok(())
}
