use app::domain::notifications::recently_added::notify_recently_added;
use app::domain::notifications::slack::RecentlyAddedNotification;
use app::domain::providers::services::plex::PlexClient;
use laravel::http::client::HttpFake;
use laravel::notification::{self, NotificationFake};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::fake_plex::{fake_libraries, items, libraries};

fn movie(title: &str, added_at: i64) -> Value {
    json!({ "ratingKey": title, "title": title, "addedAt": added_at })
}

fn episode(show: &str, number: u32, added_at: i64) -> Value {
    json!({
        "ratingKey": format!("{show} {number}"),
        "title": "Pilot",
        "addedAt": added_at,
        "grandparentRatingKey": show,
        "grandparentTitle": show,
        "parentIndex": 1,
        "index": number,
    })
}

fn fake_plex(movies: &[Value], episodes: &[Value]) -> HttpFake {
    fake_libraries()
        .with("/library/sections/1/recentlyAdded*", items(json!(movies)))
        .with("/library/sections/2/recentlyAdded*", items(json!(episodes)))
        .with("/library/sections", libraries(&[("1", "movie"), ("2", "show")]))
        .with(
            "plex.test:32400/",
            json!({ "MediaContainer": { "friendlyName": "Black Lodge" } }),
        )
}

async fn run_check(app: &Application) -> laravel::Result<()> {
    let plex = app.resolve::<PlexClient>().await;

    notify_recently_added(&plex).await
}

/// Run one check while these are the items Plex lists.
///
/// Time stands still from then on, so only `travel` can move a test into another minute.
async fn check(app: &Application, movies: &[Value], episodes: &[Value]) -> laravel::Result<()> {
    app.freeze_time();
    let _http = fake_plex(movies, episodes);

    run_check(app).await
}

/// The lines of each message, in the order they were sent.
fn sent_lines(notifications: &NotificationFake) -> Vec<Vec<String>> {
    notifications
        .sent::<RecentlyAddedNotification>()
        .iter()
        .map(|sent| sent.notification().lines.clone())
        .collect()
}

#[laravel::test]
async fn the_first_check_sends_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let movies = [movie("Dune", 100)];
    let episodes = [episode("Twin Peaks", 1, 90)];

    // Act
    check(&app, &movies, &episodes).await?;
    app.travel(1.hour());
    check(&app, &movies, &episodes).await?;

    // Assert
    notifications.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn an_item_added_after_an_empty_first_check_is_sent(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    check(&app, &[], &[]).await?;
    notifications.assert_nothing_sent();

    // Act
    check(&app, &[movie("Dune", 100)], &[]).await?;

    // Assert
    assert_eq!(sent_lines(&notifications), [["Dune"]]);

    Ok(())
}

#[laravel::test]
async fn a_new_movie_is_sent_once(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let movies = [movie("Inception", 200), movie("Dune", 100)];
    check(&app, &movies[1..], &[]).await?;

    // Act
    check(&app, &movies, &[]).await?;
    check(&app, &movies, &[]).await?;

    // Assert
    assert_eq!(sent_lines(&notifications), [["Inception"]]);

    Ok(())
}

#[laravel::test]
async fn items_sharing_the_newest_date_are_each_sent_once(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let movies = [movie("Dune", 100), movie("Inception", 100), movie("Zodiac", 100)];
    check(&app, &movies[..1], &[]).await?;

    // Act
    check(&app, &movies[..2], &[]).await?;
    check(&app, &movies, &[]).await?;
    check(&app, &movies, &[]).await?;

    // Assert
    assert_eq!(sent_lines(&notifications), [["Inception"], ["Zodiac"]]);

    Ok(())
}

#[laravel::test]
async fn removing_the_newest_item_doesnt_resend_older_ones(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let movies = [movie("Inception", 200), movie("Dune", 100)];
    check(&app, &movies, &[]).await?;

    // Act
    check(&app, &movies[1..], &[]).await?;
    check(&app, &movies, &[]).await?;

    // Assert
    notifications.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn episodes_are_sent_together_once_their_show_is_quiet(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let episodes = [1, 2].map(|number| episode("Twin Peaks", number, number.into()));
    check(&app, &[], &[]).await?;
    check(&app, &[], &episodes[..1]).await?;
    app.travel(4.minutes());
    check(&app, &[], &episodes).await?;

    // The second episode restarted the wait, so five minutes after the first isn't enough...
    app.travel(4.minutes());
    check(&app, &[], &episodes).await?;
    notifications.assert_nothing_sent();

    // Act
    app.travel(1.minute());
    check(&app, &[], &episodes).await?;
    app.travel(1.hour());
    check(&app, &[], &episodes).await?;

    // Assert
    assert_eq!(sent_lines(&notifications), [["Twin Peaks S01E01-E02"]]);

    Ok(())
}

#[laravel::test]
async fn episodes_that_keep_arriving_are_sent_after_ten_minutes(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let episodes = [1, 2, 3, 4, 5].map(|number| episode("Twin Peaks", number, number.into()));
    check(&app, &[], &[]).await?;
    check(&app, &[], &episodes[..1]).await?;
    app.travel(4.minutes());
    check(&app, &[], &episodes[..2]).await?;
    app.travel(4.minutes());
    check(&app, &[], &episodes[..3]).await?;
    notifications.assert_nothing_sent();

    // Act
    app.travel(2.minutes());
    check(&app, &[], &episodes[..4]).await?;
    app.travel(1.minute());
    check(&app, &[], &episodes).await?;
    app.travel(5.minutes());
    check(&app, &[], &episodes).await?;

    // Assert
    assert_eq!(
        sent_lines(&notifications),
        [["Twin Peaks S01E01-E04"], ["Twin Peaks S01E05"]]
    );

    Ok(())
}

#[laravel::test]
async fn waits_are_counted_in_whole_minutes(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let episodes = [episode("Twin Peaks", 1, 100)];
    check(&app, &[], &[]).await?;
    app.travel_to("2026-12-20T18:45:00.9Z".parse::<Timestamp>()?);
    check(&app, &[], &episodes).await?;
    app.travel_to("2026-12-20T18:49:59.9Z".parse::<Timestamp>()?);
    check(&app, &[], &episodes).await?;
    notifications.assert_nothing_sent();

    // Act
    app.travel_to("2026-12-20T18:50:00.1Z".parse::<Timestamp>()?);
    check(&app, &[], &episodes).await?;

    // Assert
    assert_eq!(sent_lines(&notifications), [["Twin Peaks S01E01"]]);

    Ok(())
}

#[laravel::test]
async fn each_show_waits_separately(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let episodes = [episode("Twin Peaks", 1, 100), episode("Fargo", 1, 200)];
    check(&app, &[], &[]).await?;
    check(&app, &[], &episodes[..1]).await?;
    app.travel(3.minutes());
    check(&app, &[], &episodes).await?;

    // Act
    app.travel(2.minutes());
    check(&app, &[], &episodes).await?;
    app.travel(3.minutes());
    check(&app, &[], &episodes).await?;

    // Assert
    assert_eq!(sent_lines(&notifications), [["Twin Peaks S01E01"], ["Fargo S01E01"]]);

    Ok(())
}

#[laravel::test]
async fn shows_and_movies_ready_together_share_a_message(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let episodes = [episode("Twin Peaks", 1, 100), episode("Fargo", 1, 100)];
    check(&app, &[], &[]).await?;
    check(&app, &[], &episodes).await?;
    app.travel(5.minutes());

    // Act
    check(&app, &[movie("Dune", 200)], &episodes).await?;

    // Assert
    assert_eq!(
        sent_lines(&notifications),
        [["Dune", "Fargo S01E01", "Twin Peaks S01E01"]]
    );

    Ok(())
}

#[laravel::test]
async fn held_episodes_survive_a_gap_of_several_days(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    check(&app, &[], &[]).await?;
    check(&app, &[], &[episode("Twin Peaks", 1, 100)]).await?;
    app.travel(4.days());

    // Act
    check(&app, &[], &[]).await?;

    // Assert
    assert_eq!(sent_lines(&notifications), [["Twin Peaks S01E01"]]);

    Ok(())
}

#[laravel::test]
async fn a_failed_library_fetch_loses_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let movies = [movie("Dune", 100)];
    check(&app, &[], &[]).await?;

    // Act
    let failed = {
        let _http = fake_libraries()
            .with("/library/sections/1/recentlyAdded*", items(json!(movies)))
            .with("/library/sections/2/recentlyAdded*", 500)
            .with("/library/sections", libraries(&[("1", "movie"), ("2", "show")]));

        run_check(&app).await
    };
    let sent_by_failed_check = sent_lines(&notifications);
    check(&app, &movies, &[]).await?;

    // Assert
    assert!(failed.is_err());
    assert!(sent_by_failed_check.is_empty());
    assert_eq!(sent_lines(&notifications), [["Dune"]]);

    Ok(())
}

#[laravel::test]
async fn a_failed_server_name_lookup_loses_nothing(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let movies = [movie("Dune", 200)];
    let episodes = [episode("Twin Peaks", 1, 100)];
    check(&app, &[], &[]).await?;
    check(&app, &[], &episodes).await?;
    app.travel(5.minutes());

    // Act
    let failed = {
        let _http = fake_libraries()
            .with("/library/sections/1/recentlyAdded*", items(json!(movies)))
            .with("/library/sections/2/recentlyAdded*", items(json!(episodes)))
            .with("/library/sections", libraries(&[("1", "movie"), ("2", "show")]))
            .with("plex.test:32400/", 500);

        run_check(&app).await
    };
    let sent_by_failed_check = sent_lines(&notifications);
    check(&app, &movies, &episodes).await?;

    // Assert
    assert!(failed.is_err());
    assert!(sent_by_failed_check.is_empty());
    assert_eq!(sent_lines(&notifications), [["Dune", "Twin Peaks S01E01"]]);

    Ok(())
}

fn with_short_limits() -> Application {
    app::testing::configure()
        .with_env("RECENTLY_ADDED_QUIET_MINUTES", "2")
        .with_env("RECENTLY_ADDED_MAX_WAIT_MINUTES", "3")
        .create()
}

#[laravel::test(app = with_short_limits)]
async fn the_time_limits_can_be_changed(app: Application) -> laravel::Result<()> {
    // Arrange
    let notifications = notification::fake();
    let episodes = [
        episode("Twin Peaks", 1, 100),
        episode("Fargo", 1, 100),
        episode("Fargo", 2, 200),
        episode("Fargo", 3, 300),
    ];
    check(&app, &[], &[]).await?;
    check(&app, &[], &episodes[..2]).await?;
    app.travel(1.minute());
    check(&app, &[], &episodes[..3]).await?;

    // Act
    app.travel(1.minute());
    check(&app, &[], &episodes).await?;
    app.travel(1.minute());
    check(&app, &[], &episodes).await?;

    // Assert
    assert_eq!(
        sent_lines(&notifications),
        [["Twin Peaks S01E01"], ["Fargo S01E01-E03"]]
    );

    Ok(())
}
