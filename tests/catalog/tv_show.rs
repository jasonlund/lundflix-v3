use app::domain::catalog::{Episode, TvSeason, TvShow, TvmazeChannel, TvmazeCountry, TvmazeImage, TvmazeSchedule};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{date, time};

#[laravel::test]
async fn tvmaze_data_is_kept_as_given(_app: Application) -> laravel::Result<()> {
    // Arrange
    let updated: Timestamp = "2026-09-10T21:43:39Z".parse()?;
    let genres = vec![String::from("Drama"), String::from("Thriller")];
    let schedule = TvmazeSchedule {
        time: Some(time(22, 0, 0, 0)),
        days: vec!["Thursday".into()],
    };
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
        official_site: None,
    };
    let image = TvmazeImage {
        medium: "https://static.test/medium.jpg".into(),
        original: "https://static.test/original.jpg".into(),
    };
    let created = create!(TvShow::factory() {
        tvmaze_id: 1u32,
        tvdb_id: 264_492u32,
        _tvmaze_name: "Under the Dome",
        _tvmaze_type: "Scripted",
        _tvmaze_status: "Ended",
        _tvmaze_language: "English",
        _tvmaze_genres: &genres,
        _tvmaze_premiered: date(2013, 6, 24),
        _tvmaze_ended: date(2015, 9, 10),
        _tvmaze_runtime: 60u32,
        _tvmaze_average_runtime: 61u32,
        _tvmaze_schedule: &schedule,
        _tvmaze_network: &network,
        _tvmaze_web_channel: &web_channel,
        _tvmaze_image: &image,
        _tvmaze_summary: "<p>A town is sealed off.</p>",
        _tvmaze_weight: 100u32,
        _tvmaze_url: "https://www.tvmaze.com/shows/1/under-the-dome",
        _tvmaze_updated: updated,
    })
    .await?;

    // Act
    let show = TvShow::find_or_fail(created.id).await?;
    let is_stored_with_tvmaze_keys = TvShow::query()
        .filter(TvShow::_tvmaze_network.path("officialSite").eq("https://www.cbs.com/"))
        .exists()
        .await?;

    // Assert
    assert_eq!((show.tvmaze_id, show.tvdb_id), (1, Some(264_492)));
    assert_eq!(show._tvmaze_name, "Under the Dome");
    assert_eq!(show._tvmaze_type, "Scripted");
    assert_eq!(show._tvmaze_status, "Ended");
    assert_eq!(show._tvmaze_language.as_deref(), Some("English"));
    assert_eq!(*show._tvmaze_genres, genres);
    assert_eq!(show._tvmaze_premiered, Some(date(2013, 6, 24)));
    assert_eq!(show._tvmaze_ended, Some(date(2015, 9, 10)));
    assert_eq!(show._tvmaze_runtime, Some(60));
    assert_eq!(show._tvmaze_average_runtime, Some(61));
    assert_eq!(show._tvmaze_schedule, schedule);
    assert_eq!(show._tvmaze_network, Some(network));
    assert_eq!(show._tvmaze_web_channel, Some(web_channel));
    assert_eq!(show._tvmaze_image, Some(image));
    assert_eq!(show._tvmaze_summary.as_deref(), Some("<p>A town is sealed off.</p>"));
    assert_eq!(show._tvmaze_weight, 100);
    assert_eq!(show._tvmaze_url, "https://www.tvmaze.com/shows/1/under-the-dome");
    assert_eq!(show._tvmaze_updated, updated);
    assert!(is_stored_with_tvmaze_keys);

    Ok(())
}

#[laravel::test]
async fn tvmaze_ids_are_unique(_app: Application) -> laravel::Result<()> {
    // Arrange
    create!(TvShow::factory() { tvmaze_id: 1u32 }).await?;

    // Act
    let duplicate = create!(TvShow::factory() { tvmaze_id: 1u32 }).await;

    // Assert
    let error = duplicate.expect_err("a second show with the same TVmaze ID was created");
    assert!(db::is_unique_violation(&error), "{error}");

    Ok(())
}

#[laravel::test]
async fn tvdb_ids_are_unique(_app: Application) -> laravel::Result<()> {
    // Arrange
    create!(TvShow::factory() { tvdb_id: 264_492u32 }).await?;

    // Act
    let duplicate = create!(TvShow::factory() { tvdb_id: 264_492u32 }).await;

    // Assert
    let error = duplicate.expect_err("a second show with the same TVDB ID was created");
    assert!(db::is_unique_violation(&error), "{error}");

    Ok(())
}

#[laravel::test]
async fn several_shows_can_have_no_tvdb_id(_app: Application) -> laravel::Result<()> {
    // Arrange
    let without_tvdb_id = TvShow::factory().state(|show, _| show.tvdb_id(None::<u32>));

    // Act
    let shows = without_tvdb_id.count(2).create().await?;

    // Assert
    assert!(shows.iter().all(|show| show.tvdb_id.is_none()));

    Ok(())
}

#[laravel::test]
async fn a_show_can_be_missing_every_nullable_column(_app: Application) -> laravel::Result<()> {
    // Arrange
    let schedule = TvmazeSchedule {
        time: None,
        days: Vec::new(),
    };
    let created = create!(TvShow {
        tvmaze_id: 1u32,
        _tvmaze_name: "Under the Dome",
        _tvmaze_type: "Scripted",
        _tvmaze_status: "In Development",
        _tvmaze_genres: Vec::<String>::new(),
        _tvmaze_schedule: &schedule,
        _tvmaze_weight: 0u32,
        _tvmaze_url: "https://www.tvmaze.com/shows/1/under-the-dome",
        _tvmaze_updated: laravel::now().timestamp(),
    })
    .await?;

    // Act
    let show = TvShow::find_or_fail(created.id).await?;

    // Assert
    assert_eq!((show.kind, show.tvdb_id), (None, None));
    assert_eq!(show._tvmaze_language, None);
    assert!(show._tvmaze_genres.is_empty());
    assert_eq!((show._tvmaze_premiered, show._tvmaze_ended), (None, None));
    assert_eq!((show._tvmaze_runtime, show._tvmaze_average_runtime), (None, None));
    assert_eq!(show._tvmaze_schedule, schedule);
    assert_eq!((show._tvmaze_network, show._tvmaze_web_channel), (None, None));
    assert_eq!(show._tvmaze_image, None);
    assert_eq!(show._tvmaze_summary, None);

    Ok(())
}

#[laravel::test]
async fn a_factory_builds_a_show_with_a_season_and_episodes(_app: Application) -> laravel::Result<()> {
    // Arrange
    let factory = TvShow::factory()
        .has(TvShow::seasons, TvSeason::factory())
        .has(TvShow::episodes, Episode::factory().count(3));

    // Act
    let created = factory.create().await?;

    // Assert
    let show = TvShow::query()
        .with((TvShow::seasons, TvShow::episodes))
        .find_or_fail(created.id)
        .await?;
    assert_eq!(show.seasons.len(), 1);
    assert_eq!(show.episodes.len(), 3);
    for episode in show.episodes.iter() {
        let season = episode.season().await?;
        assert_eq!(season.map(|season| season.id), Some(show.seasons[0].id));
    }

    Ok(())
}

#[laravel::test]
async fn deleting_shows_by_query_deletes_only_their_seasons_and_episodes(_app: Application) -> laravel::Result<()> {
    // Arrange
    let shows = TvShow::factory()
        .count(3)
        .has(TvShow::seasons, TvSeason::factory())
        .has(TvShow::episodes, Episode::factory().count(2))
        .create()
        .await?;
    let kept = &shows[2];

    // Act
    TvShow::query().filter(TvShow::id.ne(kept.id)).delete().await?;

    // Assert
    let seasons = TvSeason::query().get().await?;
    let episodes = Episode::query().get().await?;
    assert_eq!(TvShow::query().count().await?, 1);
    assert_eq!(seasons.len(), 1);
    assert!(seasons.iter().all(|season| season.tv_show_id == kept.id));
    assert_eq!(episodes.len(), 2);
    assert!(episodes.iter().all(|episode| episode.tv_show_id == kept.id));

    Ok(())
}
