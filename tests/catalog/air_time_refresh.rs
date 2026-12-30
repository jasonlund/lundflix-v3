use app::domain::catalog::{Episode, TvSeason, TvShow, TvmazeChannel};
use laravel::http::client;
use laravel::model::{create, row};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Time, date};

const NETFLIX: u32 = 1;
const DROPOUT: u32 = 311;

fn channel(id: u32) -> TvmazeChannel {
    TvmazeChannel {
        id,
        name: format!("Channel {id}"),
        country: None,
        official_site: None,
    }
}

async fn create_show(web_channel_id: u32) -> laravel::Result<TvShow> {
    create!(TvShow::factory() {
        _tvmaze_network: None::<TvmazeChannel>,
        _tvmaze_web_channel: channel(web_channel_id),
    })
    .await
}

/// An episode of season 1 with only an air date, 2026-01-16, and this stored air time.
async fn create_untimed_episode(show: &TvShow, airs_at: Option<Timestamp>) -> laravel::Result<Episode> {
    create!(Episode::factory() {
        tv_show: show,
        _tvmaze_airdate: date(2026, 1, 16),
        _tvmaze_airtime: None::<Time>,
        _tvmaze_airstamp: timestamp("2026-01-16T12:00:00Z"),
        airs_at,
    })
    .await
}

fn timestamp(text: &str) -> Timestamp {
    text.parse().unwrap()
}

#[laravel::test]
async fn wrong_and_missing_air_times_are_corrected_without_any_requests(app: Application) -> laravel::Result<()> {
    // Arrange
    let show = create_show(DROPOUT).await?;
    create!(TvSeason::factory() { tv_show: &show, _tvmaze_web_channel: channel(NETFLIX) }).await?;
    let wrong = create_untimed_episode(&show, Some(timestamp("2026-01-16T12:00:00Z"))).await?;
    let missing = create_untimed_episode(&show, None).await?;
    let http = client::fake().prevent_stray_requests();

    // Act
    let command = app.command("tvmaze:refresh-air-times").await;

    // Assert
    command.assert_successful().assert_error_output_contains("2 episodes");
    http.assert_sent_count(0);
    let released_at = Some(timestamp("2026-01-16T08:00:00Z"));
    assert_eq!(Episode::find_or_fail(wrong.id).await?.airs_at, released_at);
    assert_eq!(Episode::find_or_fail(missing.id).await?.airs_at, released_at);

    Ok(())
}

#[laravel::test]
async fn unchanged_episodes_arent_written(app: Application) -> laravel::Result<()> {
    // Arrange
    let show = create_show(NETFLIX).await?;
    let untimed = create_untimed_episode(&show, Some(timestamp("2026-01-16T08:00:00Z"))).await?;
    let timed = Episode::factory().create().await?;
    app.travel(1.day());

    // Act
    let command = app.command("tvmaze:refresh-air-times").await;

    // Assert
    command.assert_successful().assert_error_output_contains("0 episodes");
    for episode in [untimed, timed] {
        let after = Episode::find_or_fail(episode.id).await?;
        assert_eq!(after.airs_at, episode.airs_at);
        assert_eq!(after.updated_at, episode.updated_at);
    }

    Ok(())
}

#[laravel::test]
async fn an_episode_with_no_season_uses_the_shows_channel(app: Application) -> laravel::Result<()> {
    // Arrange
    let show = create_show(NETFLIX).await?;
    create!(TvSeason::factory() { tv_show: &show, _tvmaze_number: 2u32, _tvmaze_web_channel: channel(DROPOUT) })
        .await?;
    let episode = create_untimed_episode(&show, None).await?;

    // Act
    let command = app.command("tvmaze:refresh-air-times").await;

    // Assert
    command.assert_successful();
    assert_eq!(
        Episode::find_or_fail(episode.id).await?.airs_at,
        Some(timestamp("2026-01-16T08:00:00Z"))
    );

    Ok(())
}

#[laravel::test]
async fn episodes_past_the_first_batch_are_corrected(app: Application) -> laravel::Result<()> {
    // Arrange
    let show = create_show(NETFLIX).await?;
    let episodes = (1..=1_001u32).map(|tvmaze_id| {
        row!(Episode {
            tv_show: &show,
            tvmaze_id,
            _tvmaze_name: "Pilot",
            _tvmaze_url: "https://www.tvmaze.com/episodes/1/pilot",
            _tvmaze_season: 1u32,
            _tvmaze_type: "regular",
            _tvmaze_airdate: date(2026, 1, 16),
        })
    });
    Episode::insert(episodes).await?;

    // Act
    let command = app.command("tvmaze:refresh-air-times").await;

    // Assert
    command
        .assert_successful()
        .assert_error_output_contains("1001 episodes");
    assert_eq!(Episode::query().filter(Episode::airs_at.is_null()).count().await?, 0);

    Ok(())
}
