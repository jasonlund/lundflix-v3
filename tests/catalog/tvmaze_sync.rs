use std::collections::{BTreeMap, BTreeSet};

use app::domain::catalog::{
    Episode, Title, TvSeason, TvShow, TvShowKind, TvmazeChannel, TvmazeCountry, TvmazeImage, TvmazeSchedule,
};
use app::domain::sources::runs::ImportRun;
use laravel::http::client::{self, HttpFake};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::TestCommand;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{date, time};
use serde_json::Value;

use super::tvmaze::{episode, season, show, special};

/// TVmaze answering each request for show 1 with the next of `bodies`.
fn fake_tvmaze(bodies: impl IntoIterator<Item = Value>) -> HttpFake {
    let responses = bodies
        .into_iter()
        .fold(client::sequence(), |responses, body| responses.push(body));

    client::fake()
        .with("api.tvmaze.com/shows/1*", responses)
        .prevent_stray_requests()
}

/// Under the Dome, with these seasons and episodes.
fn show_with(seasons: impl IntoIterator<Item = Value>, episodes: impl IntoIterator<Item = Value>) -> Value {
    let mut show = show();
    show["_embedded"]["seasons"] = seasons.into_iter().collect();
    show["_embedded"]["episodeswithspecials"] = episodes.into_iter().collect();

    show
}

fn with(mut body: Value, changes: Value) -> Value {
    let changes = changes.as_object().unwrap().clone();
    body.as_object_mut().unwrap().extend(changes);

    body
}

fn channel(id: u32) -> Value {
    json!({ "id": id, "name": format!("Channel {id}"), "country": null, "officialSite": null })
}

const NETFLIX: u32 = 1;
const DROPOUT: u32 = 311;

fn streaming_season(web_channel_id: u32) -> Value {
    with(
        season(),
        json!({ "network": null, "webChannel": channel(web_channel_id) }),
    )
}

/// An episode with only an air date, and the noon UTC airstamp TVmaze makes up for it.
fn untimed_episode(airdate: &str) -> Value {
    with(
        episode(),
        json!({ "airdate": airdate, "airtime": "", "airstamp": format!("{airdate}T12:00:00+00:00") }),
    )
}

fn timestamp(text: &str) -> Timestamp {
    text.parse().unwrap()
}

/// Each season's TVmaze number by its row ID.
fn season_numbers(show: &TvShow) -> BTreeMap<u64, u32> {
    show.seasons
        .iter()
        .map(|season| (season.id, season._tvmaze_number))
        .collect()
}

fn episode_ids(show: &TvShow) -> BTreeSet<u32> {
    show.episodes.iter().map(|episode| episode.tvmaze_id).collect()
}

/// Under the Dome, with these IDs on other sites.
fn show_with_ids(imdb: Option<&str>, thetvdb: Option<u32>) -> Value {
    with(show(), json!({ "externals": { "imdb": imdb, "thetvdb": thetvdb } }))
}

/// Give the saved show the values an IMDb import would.
async fn add_imdb_values() -> laravel::Result<()> {
    let mut show = saved_show().await?;
    update!(show {
        kind: TvShowKind::TvSeries
    })
    .await?;
    update!(show.title {
        _imdb_average_rating: "7.5".parse::<Decimal>()?,
        _imdb_num_votes: 1_000_000u32,
        _imdb_start_year: 2020i16,
        _imdb_end_year: 2025i16,
    })
    .await?;

    Ok(())
}

fn assert_no_imdb_values(show: &TvShow) {
    assert_eq!(show.kind, None);
    assert_eq!(show.title._imdb_average_rating, None);
    assert_eq!(show.title._imdb_num_votes, None);
    assert_eq!((show.title._imdb_start_year, show.title._imdb_end_year), (None, None));
}

fn sync(app: &Application) -> TestCommand {
    app.command("tvmaze:sync --show 1")
}

async fn saved_show() -> laravel::Result<TvShow> {
    TvShow::query()
        .with((TvShow::title, TvShow::seasons, TvShow::episodes))
        .filter(TvShow::tvmaze_id.eq(1u32))
        .first_or_fail()
        .await
}

#[laravel::test]
async fn a_new_show_is_saved_with_its_title_seasons_and_episodes(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(timestamp("2026-06-15T12:00:00Z"));
    let http = fake_tvmaze([show()]);

    // Act
    let command = sync(&app).await;

    // Assert
    command
        .assert_successful()
        .assert_error_output_contains("Under the Dome");
    http.assert_sent_count(1);

    let cbs = TvmazeChannel {
        id: 2,
        name: "CBS".into(),
        country: Some(TvmazeCountry {
            name: "United States".into(),
            code: "US".into(),
            timezone: "America/New_York".into(),
        }),
        official_site: Some("https://www.cbs.com/".into()),
    };
    let show = saved_show().await?;
    assert_eq!(show.kind, None);
    assert_eq!(show.tvdb_id, Some(264492));
    assert_eq!(show._tvmaze_name, "Under the Dome");
    assert_eq!(show._tvmaze_type, "Scripted");
    assert_eq!(show._tvmaze_status, "Ended");
    assert_eq!(show._tvmaze_language.as_deref(), Some("English"));
    assert_eq!(*show._tvmaze_genres, ["Drama", "Thriller"]);
    assert_eq!(show._tvmaze_premiered, Some(date(2013, 6, 24)));
    assert_eq!(show._tvmaze_ended, Some(date(2015, 9, 10)));
    assert_eq!(
        (show._tvmaze_runtime, show._tvmaze_average_runtime),
        (Some(60), Some(61))
    );
    assert_eq!(
        show._tvmaze_schedule,
        TvmazeSchedule {
            time: Some(time(22, 0, 0, 0)),
            days: vec!["Thursday".into()],
        }
    );
    assert_eq!(show._tvmaze_network, Some(cbs.clone()));
    assert_eq!(
        show._tvmaze_web_channel,
        Some(TvmazeChannel {
            id: 1,
            name: "Netflix".into(),
            country: None,
            official_site: None,
        })
    );
    assert_eq!(
        show._tvmaze_image,
        Some(TvmazeImage {
            medium: "https://static.test/medium.jpg".into(),
            original: "https://static.test/original.jpg".into(),
        })
    );
    assert_eq!(show._tvmaze_summary.as_deref(), Some("<p>A town is sealed off.</p>"));
    assert_eq!(show._tvmaze_weight, 100);
    assert_eq!(show._tvmaze_url, "https://www.tvmaze.com/shows/1/under-the-dome");
    assert_eq!(show._tvmaze_updated, "2026-09-10T20:23:39Z".parse()?);

    assert_eq!(show.title.imdb_id, Some(1553656));
    assert_eq!(show.title.score, 10.0);

    let [season] = &*show.seasons else {
        panic!("expected one season, got {:?}", show.seasons);
    };
    assert_eq!((season.tvmaze_id, season._tvmaze_number), (2, 1));
    assert_eq!(season._tvmaze_network, Some(cbs));
    assert_eq!(season._tvmaze_web_channel, None);

    let [episode] = &*show.episodes else {
        panic!("expected one episode, got {:?}", show.episodes);
    };
    assert_eq!(episode.tvmaze_id, 185054);
    assert_eq!(episode._tvmaze_name, "Pilot");
    assert_eq!(
        episode._tvmaze_url,
        "https://www.tvmaze.com/episodes/185054/under-the-dome-1x01-pilot"
    );
    assert_eq!((episode._tvmaze_season, episode._tvmaze_number), (1, Some(1)));
    assert_eq!(episode._tvmaze_type, "regular");
    assert_eq!(episode._tvmaze_airdate, Some(date(2013, 6, 24)));
    assert_eq!(episode._tvmaze_airtime, Some(time(22, 0, 0, 0)));
    assert_eq!(episode._tvmaze_airstamp, Some("2013-06-25T02:00:00Z".parse()?));
    assert_eq!(episode._tvmaze_runtime, Some(60));
    assert_eq!(episode._tvmaze_summary.as_deref(), Some(""));
    assert_eq!(episode._tvmaze_image, None);
    assert_eq!(episode.airs_at, Some("2013-06-25T02:00:00Z".parse()?));

    Ok(())
}

#[laravel::test]
async fn a_second_identical_run_changes_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let seasons = [season(), with(season(), json!({ "id": 3, "number": 2 }))];
    let episodes = [episode(), with(untimed_episode("2026-01-16"), json!({ "id": 5 }))];
    let body = show_with(seasons, episodes);
    let _http = fake_tvmaze([body.clone(), body]);
    app.travel_to(timestamp("2026-06-15T12:00:00Z"));
    sync(&app).await.assert_successful();
    let before = saved_show().await?;
    app.travel(1.day());

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    let after = saved_show().await?;
    assert_eq!((after.id, after.updated_at), (before.id, before.updated_at));
    assert_eq!(
        (after.title.id, after.title.updated_at),
        (before.title.id, before.title.updated_at)
    );
    let seasons = |show: &TvShow| {
        show.seasons
            .iter()
            .map(|season| (season.id, season.updated_at))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(after.seasons.len(), 2);
    assert_eq!(seasons(&after), seasons(&before));
    let episodes = |show: &TvShow| {
        show.episodes
            .iter()
            .map(|episode| (episode.id, episode.updated_at))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(after.episodes.len(), 2);
    assert_eq!(episodes(&after), episodes(&before));

    Ok(())
}

#[laravel::test]
async fn a_moved_air_date_changes_when_the_episode_airs(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_tvmaze([
        show_with([streaming_season(NETFLIX)], [untimed_episode("2026-01-16")]),
        show_with([streaming_season(NETFLIX)], [untimed_episode("2026-01-23")]),
    ]);
    sync(&app).await.assert_successful();
    let before = saved_show().await?;

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    let after = saved_show().await?;
    assert_eq!(after.episodes[0].id, before.episodes[0].id);
    assert_eq!(before.episodes[0].airs_at, Some(timestamp("2026-01-16T08:00:00Z")));
    assert_eq!(after.episodes[0].airs_at, Some(timestamp("2026-01-23T08:00:00Z")));

    Ok(())
}

#[laravel::test]
async fn a_season_that_moves_to_another_service_updates_its_untimed_episodes(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_tvmaze([
        show_with([streaming_season(DROPOUT)], [untimed_episode("2026-01-16")]),
        show_with([streaming_season(NETFLIX)], [untimed_episode("2026-01-16")]),
    ]);
    sync(&app).await.assert_successful();
    let before = saved_show().await?;

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    let after = saved_show().await?;
    assert_eq!(before.episodes[0].airs_at, Some(timestamp("2026-01-17T00:00:00Z")));
    assert_eq!(after.episodes[0].airs_at, Some(timestamp("2026-01-16T08:00:00Z")));

    Ok(())
}

#[laravel::test]
async fn an_episode_with_no_season_uses_the_shows_channel(app: Application) -> laravel::Result<()> {
    // Arrange
    let body = with(
        show_with([], [untimed_episode("2026-01-16")]),
        json!({ "network": null, "webChannel": channel(NETFLIX) }),
    );
    let _http = fake_tvmaze([body]);

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    assert_eq!(
        saved_show().await?.episodes[0].airs_at,
        Some(timestamp("2026-01-16T08:00:00Z"))
    );

    Ok(())
}

#[laravel::test]
async fn an_episode_whose_season_has_no_channel_doesnt_use_the_shows(app: Application) -> laravel::Result<()> {
    // Arrange
    let season = with(season(), json!({ "network": null, "webChannel": null }));
    let body = with(
        show_with([season], [untimed_episode("2026-01-16")]),
        json!({ "network": null, "webChannel": channel(NETFLIX) }),
    );
    let _http = fake_tvmaze([body]);

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    assert_eq!(saved_show().await?.episodes[0].airs_at, None);

    Ok(())
}

#[laravel::test]
async fn a_removed_season_and_episode_are_deleted(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_tvmaze([
        show_with(
            [season(), with(season(), json!({ "id": 3, "number": 2 }))],
            [episode(), with(episode(), json!({ "id": 5, "season": 2 }))],
        ),
        show_with([season()], [episode()]),
    ]);
    sync(&app).await.assert_successful();
    let other = Episode::factory().create().await?;

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    let show = saved_show().await?;
    assert_eq!(
        show.seasons.iter().map(|season| season.tvmaze_id).collect::<Vec<_>>(),
        [2]
    );
    assert_eq!(episode_ids(&show), [185054].into());
    assert!(other.fresh().await?.is_some());

    Ok(())
}

#[laravel::test]
async fn only_significant_specials_are_kept(app: Application) -> laravel::Result<()> {
    // Arrange
    let specials = [
        with(special(), json!({ "id": 5, "type": "significant_special" })),
        with(special(), json!({ "id": 6, "type": "insignificant_special" })),
        with(special(), json!({ "id": 7, "type": "hologram" })),
    ];
    let _http = fake_tvmaze([show_with([season()], specials)]);

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    assert_eq!(episode_ids(&saved_show().await?), [5].into());

    Ok(())
}

#[laravel::test]
async fn an_episode_that_becomes_an_insignificant_special_is_removed(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_tvmaze([
        show_with([season()], [episode()]),
        show_with(
            [season()],
            [with(
                episode(),
                json!({ "number": null, "type": "insignificant_special" }),
            )],
        ),
    ]);
    sync(&app).await.assert_successful();

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    assert_eq!(episode_ids(&saved_show().await?), [].into());

    Ok(())
}

#[laravel::test]
async fn a_season_and_episode_stored_under_another_show_move_to_this_one(app: Application) -> laravel::Result<()> {
    // Arrange
    let other = TvShow::factory().create().await?;
    let moved_season = create!(TvSeason::factory() { tv_show: &other, tvmaze_id: 2u32, _tvmaze_number: 1u32 }).await?;
    let moved_episode = create!(Episode::factory() { tv_show: &other, tvmaze_id: 185054u32 }).await?;
    let _http = fake_tvmaze([show()]);

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    let show = saved_show().await?;
    assert_ne!(show.id, other.id);
    assert_eq!(season_numbers(&show), [(moved_season.id, 1)].into());
    assert_eq!(
        show.episodes.iter().map(|episode| episode.id).collect::<Vec<_>>(),
        [moved_episode.id]
    );
    assert_eq!(other.seasons().count().await?, 0);
    assert_eq!(other.episodes().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn two_seasons_that_swap_numbers_keep_their_rows(app: Application) -> laravel::Result<()> {
    // Arrange
    let numbered = |first: u32, second: u32| {
        show_with(
            [
                with(season(), json!({ "id": 2, "number": first })),
                with(season(), json!({ "id": 3, "number": second })),
            ],
            [],
        )
    };
    let _http = fake_tvmaze([numbered(1, 2), numbered(2, 1)]);
    sync(&app).await.assert_successful();
    let before = saved_show().await?;

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    let swapped = season_numbers(&before)
        .into_iter()
        .map(|(id, number)| (id, 3 - number))
        .collect();
    assert_eq!(season_numbers(&saved_show().await?), swapped);

    Ok(())
}

#[laravel::test]
async fn a_show_with_more_episodes_than_one_statement_holds_is_saved(app: Application) -> laravel::Result<()> {
    // Arrange
    let episodes = (1..=4_100).map(|id| with(episode(), json!({ "id": id, "number": id })));
    let _http = fake_tvmaze([show_with([season()], episodes)]);

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    assert_eq!(saved_show().await?.episodes.len(), 4_100);

    Ok(())
}

#[laravel::test]
async fn a_show_without_an_imdb_id_is_scored_from_its_weight_and_years(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(timestamp("2026-06-15T12:00:00Z"));
    let body = with(
        show_with_ids(None, None),
        json!({ "weight": 42, "premiered": "2020-01-01", "ended": "2025-01-01" }),
    );
    let _http = fake_tvmaze([body]);

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    let show = saved_show().await?;
    assert_eq!(show.title.imdb_id, None);
    assert_eq!(show.title.score, 6.2);

    Ok(())
}

#[laravel::test]
async fn an_imdb_id_tvmaze_no_longer_has_is_kept_with_its_values(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(timestamp("2026-06-15T12:00:00Z"));
    let _http = fake_tvmaze([show_with_ids(Some("tt1553656"), None), show_with_ids(None, None)]);
    sync(&app).await.assert_successful();
    add_imdb_values().await?;

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    let show = saved_show().await?;
    assert_eq!(show.kind, Some(TvShowKind::TvSeries));
    assert_eq!(show.title.imdb_id, Some(1553656));
    assert_eq!(show.title._imdb_average_rating, Some("7.5".parse()?));
    assert_eq!(show.title._imdb_num_votes, Some(1_000_000));
    assert_eq!(
        (show.title._imdb_start_year, show.title._imdb_end_year),
        (Some(2020), Some(2025))
    );
    let expected = 1_000_001f64.ln() + 2.0 + 0.2;
    assert!((show.title.score - expected).abs() < 1e-9, "{}", show.title.score);

    Ok(())
}

#[laravel::test]
async fn a_changed_imdb_id_clears_the_old_ones_values(app: Application) -> laravel::Result<()> {
    // Arrange
    app.travel_to(timestamp("2026-06-15T12:00:00Z"));
    let _http = fake_tvmaze([
        show_with_ids(Some("tt0000005"), None),
        show_with_ids(Some("tt1553656"), None),
    ]);
    sync(&app).await.assert_successful();
    add_imdb_values().await?;

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    let show = saved_show().await?;
    assert_eq!(show.title.imdb_id, Some(1553656));
    assert_no_imdb_values(&show);
    assert_eq!(show.title.score, 10.0);

    Ok(())
}

#[laravel::test]
async fn an_imdb_id_another_title_has_is_left_empty(app: Application) -> laravel::Result<()> {
    // Arrange
    let movie = create!(Title::factory() { imdb_id: 1553656u32 }).await?;
    let _http = fake_tvmaze([
        show_with_ids(Some("tt0000005"), None),
        show_with_ids(Some("tt1553656"), None),
    ]);
    sync(&app).await.assert_successful();
    add_imdb_values().await?;

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    let show = saved_show().await?;
    assert_eq!(show.title.imdb_id, None);
    assert_no_imdb_values(&show);
    let movie = Title::find_or_fail(movie.id).await?;
    assert_eq!(movie.imdb_id, Some(1553656));

    Ok(())
}

#[laravel::test]
async fn a_tvdb_id_tvmaze_no_longer_has_is_cleared(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_tvmaze([show_with_ids(None, Some(264492)), show_with_ids(None, None)]);
    sync(&app).await.assert_successful();

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    assert_eq!(saved_show().await?.tvdb_id, None);

    Ok(())
}

#[laravel::test]
async fn a_tvdb_id_another_show_has_fails_and_changes_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let other = create!(TvShow::factory() { tvdb_id: 264492u32, _tvmaze_name: "Dome Under" }).await?;
    let _http = fake_tvmaze([
        show_with_ids(None, Some(5)),
        with(show_with_ids(None, Some(264492)), json!({ "name": "Renamed" })),
    ]);
    sync(&app).await.assert_successful();

    // Act
    let command = sync(&app).await;

    // Assert
    command
        .assert_failed()
        .assert_error_output_contains("Renamed")
        .assert_error_output_contains("Dome Under")
        .assert_error_output_contains("264492");
    let show = saved_show().await?;
    assert_eq!((show.tvdb_id, show._tvmaze_name.as_str()), (Some(5), "Under the Dome"));
    assert_eq!(TvShow::find_or_fail(other.id).await?.tvdb_id, Some(264492));

    Ok(())
}

#[laravel::test]
async fn a_duplicate_season_number_fails_and_changes_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let seasons = [season(), with(season(), json!({ "id": 3, "number": 1 }))];
    let _http = fake_tvmaze([show(), with(show_with(seasons, []), json!({ "name": "Renamed" }))]);
    sync(&app).await.assert_successful();

    // Act
    let command = sync(&app).await;

    // Assert
    command
        .assert_failed()
        .assert_error_output_contains("Renamed")
        .assert_error_output_contains("season 1");
    let show = saved_show().await?;
    assert_eq!(show._tvmaze_name, "Under the Dome");
    assert_eq!(show.seasons.len(), 1);
    assert_eq!(episode_ids(&show), [185054].into());

    Ok(())
}

#[laravel::test]
async fn a_show_missing_from_tvmaze_fails_and_is_left_alone(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = client::fake()
        .with("api.tvmaze.com/shows/1*", client::sequence().push(show()).push(404))
        .prevent_stray_requests();
    sync(&app).await.assert_successful();

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_failed();
    let show = saved_show().await?;
    assert_eq!((show.seasons.len(), show.episodes.len()), (1, 1));

    Ok(())
}

#[laravel::test]
async fn a_show_of_a_type_the_catalog_leaves_out_fails_and_saves_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_tvmaze([with(show(), json!({ "type": "News" }))]);

    // Act
    let command = sync(&app).await;

    // Assert
    command
        .assert_failed()
        .assert_error_output_contains("Under the Dome")
        .assert_error_output_contains("News");
    assert_eq!(TvShow::query().count().await?, 0);
    assert_eq!(Title::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn saving_one_show_isnt_recorded_as_a_run(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_tvmaze([show()]);

    // Act
    let command = sync(&app).await;

    // Assert
    command.assert_successful();
    assert_eq!(ImportRun::query().count().await?, 0);

    Ok(())
}
