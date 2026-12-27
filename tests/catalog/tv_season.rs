use app::domain::catalog::{TvSeason, TvShow, TvmazeChannel, TvmazeCountry};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn tvmaze_data_is_kept_as_given(_app: Application) -> laravel::Result<()> {
    // Arrange
    let network = TvmazeChannel {
        id: 2,
        name: "CBS".into(),
        country: Some(TvmazeCountry {
            name: "United States".into(),
            code: "US".into(),
            timezone: "America/New_York".into(),
        }),
        official_site: Some("https://www.cbs.com/".into()),
    };
    let web_channel = TvmazeChannel {
        id: 1,
        name: "Netflix".into(),
        country: None,
        official_site: Some("https://www.netflix.com/".into()),
    };
    let created = create!(TvSeason::factory() {
        tvmaze_id: 6_233u32,
        _tvmaze_number: 2u32,
        _tvmaze_network: &network,
        _tvmaze_web_channel: &web_channel,
    })
    .await?;

    // Act
    let season = TvSeason::find_or_fail(created.id).await?;
    let is_stored_with_tvmaze_keys = TvSeason::query()
        .filter(
            TvSeason::_tvmaze_web_channel
                .path("officialSite")
                .eq("https://www.netflix.com/"),
        )
        .exists()
        .await?;

    // Assert
    assert_eq!((season.tvmaze_id, season._tvmaze_number), (6_233, 2));
    assert_eq!(season._tvmaze_network, Some(network));
    assert_eq!(season._tvmaze_web_channel, Some(web_channel));
    assert!(is_stored_with_tvmaze_keys);

    Ok(())
}

#[laravel::test]
async fn a_season_can_be_missing_every_nullable_column(_app: Application) -> laravel::Result<()> {
    // Arrange
    let show = TvShow::factory().create().await?;
    let created = create!(TvSeason {
        tv_show: &show,
        tvmaze_id: 6_233u32,
        _tvmaze_number: 1u32,
    })
    .await?;

    // Act
    let season = TvSeason::find_or_fail(created.id).await?;

    // Assert
    assert_eq!(season.tv_show_id, show.id);
    assert_eq!((season._tvmaze_network, season._tvmaze_web_channel), (None, None));

    Ok(())
}

#[laravel::test]
async fn tvmaze_ids_are_unique(_app: Application) -> laravel::Result<()> {
    // Arrange
    create!(TvSeason::factory() { tvmaze_id: 6_233u32 }).await?;

    // Act
    let duplicate = create!(TvSeason::factory() { tvmaze_id: 6_233u32 }).await;

    // Assert
    let error = duplicate.expect_err("a second season with the same TVmaze ID was created");
    assert!(db::is_unique_violation(&error), "{error}");

    Ok(())
}

#[laravel::test]
async fn season_numbers_are_unique_within_a_show(_app: Application) -> laravel::Result<()> {
    // Arrange
    let show = TvShow::factory().create().await?;
    create!(TvSeason::factory() { tv_show: &show, _tvmaze_number: 2u32 }).await?;

    // Act
    let duplicate = create!(TvSeason::factory() { tv_show: &show, _tvmaze_number: 2u32 }).await;

    // Assert
    let error = duplicate.expect_err("a second season 2 of the same show was created");
    assert!(db::is_unique_violation(&error), "{error}");

    Ok(())
}

#[laravel::test]
async fn shows_can_share_a_season_number(_app: Application) -> laravel::Result<()> {
    // Arrange
    let first = create!(TvSeason::factory() { _tvmaze_number: 2u32 }).await?;

    // Act
    let second = create!(TvSeason::factory() { _tvmaze_number: 2u32 }).await?;

    // Assert
    assert_ne!(first.tv_show_id, second.tv_show_id);
    assert_eq!(first._tvmaze_number, second._tvmaze_number);

    Ok(())
}
