use app::domain::catalog::{Episode, TvSeason, TvShow, TvmazeImage};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Time, date, time};

#[laravel::test]
async fn tvmaze_data_is_kept_as_given(_app: Application) -> laravel::Result<()> {
    // Arrange
    let airstamp: Timestamp = "2013-06-25T02:00:00Z".parse()?;
    let image = TvmazeImage {
        medium: "https://static.test/medium.jpg".into(),
        original: "https://static.test/original.jpg".into(),
    };
    let created = create!(Episode::factory() {
        tvmaze_id: 1u32,
        _tvmaze_name: "Pilot",
        _tvmaze_url: "https://www.tvmaze.com/episodes/1/under-the-dome-1x01-pilot",
        _tvmaze_season: 1u32,
        _tvmaze_number: 1u32,
        _tvmaze_type: "regular",
        _tvmaze_airdate: date(2013, 6, 24),
        _tvmaze_airtime: time(22, 0, 0, 0),
        _tvmaze_airstamp: airstamp,
        _tvmaze_runtime: 60u32,
        _tvmaze_summary: "<p>The dome comes down.</p>",
        _tvmaze_image: &image,
        airs_at: airstamp,
    })
    .await?;

    // Act
    let episode = Episode::find_or_fail(created.id).await?;

    // Assert
    assert_eq!(episode.tvmaze_id, 1);
    assert_eq!(episode._tvmaze_name, "Pilot");
    assert_eq!(
        episode._tvmaze_url,
        "https://www.tvmaze.com/episodes/1/under-the-dome-1x01-pilot"
    );
    assert_eq!((episode._tvmaze_season, episode._tvmaze_number), (1, Some(1)));
    assert_eq!(episode._tvmaze_type, "regular");
    assert_eq!(episode._tvmaze_airdate, Some(date(2013, 6, 24)));
    assert_eq!(episode._tvmaze_airtime, Some(time(22, 0, 0, 0)));
    assert_eq!(episode._tvmaze_airstamp, Some(airstamp));
    assert_eq!(episode._tvmaze_runtime, Some(60));
    assert_eq!(episode._tvmaze_summary.as_deref(), Some("<p>The dome comes down.</p>"));
    assert_eq!(episode._tvmaze_image, Some(image));
    assert_eq!(episode.airs_at, Some(airstamp));

    Ok(())
}

#[laravel::test]
async fn an_untimed_episode_keeps_its_made_up_airstamp(_app: Application) -> laravel::Result<()> {
    // Arrange
    let noon: Timestamp = "2025-02-14T12:00:00Z".parse()?;
    let created = create!(Episode::factory() {
        _tvmaze_airdate: date(2025, 2, 14),
        _tvmaze_airtime: None::<Time>,
        _tvmaze_airstamp: noon,
        airs_at: None::<Timestamp>,
    })
    .await?;

    // Act
    let episode = Episode::find_or_fail(created.id).await?;

    // Assert
    assert_eq!(episode._tvmaze_airtime, None);
    assert_eq!(episode._tvmaze_airstamp, Some(noon));
    assert_eq!(episode.airs_at, None);

    Ok(())
}

#[laravel::test]
async fn an_episode_can_be_missing_every_nullable_column(_app: Application) -> laravel::Result<()> {
    // Arrange
    let show = TvShow::factory().create().await?;
    let created = create!(Episode {
        tv_show: &show,
        tvmaze_id: 1u32,
        _tvmaze_name: "Behind the Scenes",
        _tvmaze_url: "https://www.tvmaze.com/episodes/1/under-the-dome-s01-special",
        _tvmaze_season: 1u32,
        _tvmaze_type: "insignificant_special",
    })
    .await?;

    // Act
    let episode = Episode::find_or_fail(created.id).await?;

    // Assert
    assert_eq!(episode.tv_show_id, show.id);
    assert_eq!(episode._tvmaze_number, None);
    assert_eq!((episode._tvmaze_airdate, episode._tvmaze_airtime), (None, None));
    assert_eq!((episode._tvmaze_airstamp, episode.airs_at), (None, None));
    assert_eq!(episode._tvmaze_runtime, None);
    assert_eq!(episode._tvmaze_summary, None);
    assert_eq!(episode._tvmaze_image, None);

    Ok(())
}

#[laravel::test]
async fn tvmaze_ids_are_unique(_app: Application) -> laravel::Result<()> {
    // Arrange
    create!(Episode::factory() { tvmaze_id: 1u32 }).await?;

    // Act
    let duplicate = create!(Episode::factory() { tvmaze_id: 1u32 }).await;

    // Assert
    let error = duplicate.expect_err("a second episode with the same TVmaze ID was created");
    assert!(db::is_unique_violation(&error), "{error}");

    Ok(())
}

#[laravel::test]
async fn an_episode_finds_its_own_shows_season(_app: Application) -> laravel::Result<()> {
    // Arrange
    let show = TvShow::factory().create().await?;
    create!(TvSeason::factory() { _tvmaze_number: 2u32 }).await?;
    create!(TvSeason::factory() { tv_show: &show, _tvmaze_number: 1u32 }).await?;
    let expected = create!(TvSeason::factory() { tv_show: &show, _tvmaze_number: 2u32 }).await?;
    let episode = create!(Episode::factory() { tv_show: &show, _tvmaze_season: 2u32 }).await?;

    // Act
    let season = episode.season().await?;

    // Assert
    assert_eq!(season.map(|season| season.id), Some(expected.id));

    Ok(())
}

#[laravel::test]
async fn an_episode_can_have_no_season(_app: Application) -> laravel::Result<()> {
    // Arrange
    let show = TvShow::factory().create().await?;
    create!(TvSeason::factory() { _tvmaze_number: 2u32 }).await?;
    create!(TvSeason::factory() { tv_show: &show, _tvmaze_number: 1u32 }).await?;
    let episode = create!(Episode::factory() { tv_show: &show, _tvmaze_season: 2u32 }).await?;

    // Act
    let season = episode.season().await?;

    // Assert
    assert!(season.is_none(), "found {season:?}");

    Ok(())
}
