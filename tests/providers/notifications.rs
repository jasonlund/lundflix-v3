use app::config::services::Slack;
use app::domain::providers::notifications::{LibraryAdditions, announce_additions};
use app::domain::providers::services::plex::{Episode, ExternalIds, Movie, PlexClient, RecentlyAdded};
use laravel::http::client::HttpFake;
use laravel::notification::{self, NotificationFake};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

use crate::plex::fake_server;

fn movie(title: &str, year: Option<i32>) -> Movie {
    Movie {
        id: "10".to_owned(),
        title: title.to_owned(),
        added_at: Timestamp::UNIX_EPOCH,
        external_ids: ExternalIds::default(),
        year,
    }
}

/// An episode whose show ID is the show's title.
fn episode(show_title: &str, season_number: impl Into<Option<u32>>, episode_number: impl Into<Option<u32>>) -> Episode {
    Episode {
        id: "20".to_owned(),
        title: "Pilot".to_owned(),
        added_at: Timestamp::UNIX_EPOCH,
        external_ids: ExternalIds::default(),
        show_id: show_title.to_owned(),
        show_title: show_title.to_owned(),
        season_id: None,
        season_number: season_number.into(),
        episode_number: episode_number.into(),
    }
}

fn movies(movies: impl Into<Vec<Movie>>) -> RecentlyAdded {
    RecentlyAdded {
        movies: movies.into(),
        episodes: Vec::new(),
    }
}

fn episodes(episodes: impl Into<Vec<Episode>>) -> RecentlyAdded {
    RecentlyAdded {
        movies: Vec::new(),
        episodes: episodes.into(),
    }
}

fn fake_server_named(name: &str) -> HttpFake {
    fake_server(json!({ "MediaContainer": { "friendlyName": name } }))
}

async fn announce(app: &Application, items: &RecentlyAdded) -> laravel::Result<()> {
    let plex = app.resolve::<PlexClient>().await;

    announce_additions(&plex, items).await
}

fn sent_message(notifications: &NotificationFake) -> serde_json::Value {
    let sent = notifications.sent::<LibraryAdditions>();
    let [sent] = sent.as_slice() else {
        panic!("exactly one message should be sent");
    };

    serde_json::to_value(sent.message::<notification::Slack>().unwrap()).unwrap()
}

fn section_texts(message: &serde_json::Value) -> Vec<&str> {
    message["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| block["text"]["text"].as_str().unwrap())
        .collect()
}

/// The lines listed under the heading of a message with one section.
fn listed_lines(notifications: &NotificationFake) -> Vec<String> {
    let message = sent_message(notifications);
    let sections = section_texts(&message);
    let [section] = sections.as_slice() else {
        panic!("the message should have one section");
    };
    let (_, list) = section.split_once("\n\n").unwrap();

    list.lines().map(str::to_owned).collect()
}

#[laravel::test]
async fn one_queued_message_lists_movies_then_shows(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_server_named("Black Lodge");
    let notifications = notification::fake();
    let items = RecentlyAdded {
        movies: vec![movie("The Matrix", Some(1999)), movie("Inception", Some(2010))],
        episodes: [1, 2, 3, 5].map(|number| episode("Breaking Bad", 1, number)).to_vec(),
    };

    // Act
    announce(&app, &items).await?;

    // Assert
    let list = "Inception (2010)\nThe Matrix (1999)\nBreaking Bad S01E01-E03, S01E05";
    let message = sent_message(&notifications);

    notifications.assert_sent_to_where::<LibraryAdditions>(app.config().section::<Slack>(), |sent| sent.queued());
    assert_eq!(
        section_texts(&message),
        [format!("*☑️ Added to the library of Black Lodge*\n\n{list}")]
    );
    assert_eq!(
        message["text"],
        format!("☑️ Added to the library of Black Lodge\n\n{list}")
    );

    Ok(())
}

#[laravel::test]
async fn movies_are_sorted_by_title_ignoring_case(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_server_named("Black Lodge");
    let notifications = notification::fake();
    let items = movies([
        movie("The Guest", None),
        movie("eXistenZ", Some(1999)),
        movie("Dune", Some(2021)),
        movie("Zodiac", Some(2007)),
        movie("Dune", Some(1984)),
    ]);

    // Act
    announce(&app, &items).await?;

    // Assert
    assert_eq!(
        listed_lines(&notifications),
        [
            "Dune (1984)",
            "Dune (2021)",
            "eXistenZ (1999)",
            "The Guest",
            "Zodiac (2007)"
        ]
    );

    Ok(())
}

#[laravel::test]
async fn each_show_gets_one_line_sorted_by_title(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_server_named("Black Lodge");
    let notifications = notification::fake();
    let items = episodes([
        episode("Twin Peaks", 1, 1),
        episode("iZombie", 1, 1),
        episode("Breaking Bad", 1, 1),
        episode("Twin Peaks", 1, 2),
    ]);

    // Act
    announce(&app, &items).await?;

    // Assert
    assert_eq!(
        listed_lines(&notifications),
        ["Breaking Bad S01E01", "iZombie S01E01", "Twin Peaks S01E01-E02"]
    );

    Ok(())
}

#[laravel::test]
async fn consecutive_episodes_are_combined_within_a_season(app: Application) -> laravel::Result<()> {
    for (numbers, expected) in [
        (vec![(1, 5)], "S01E05"),
        (vec![(1, 1), (1, 3), (1, 4), (1, 5)], "S01E01, S01E03-E05"),
        (vec![(1, 1), (1, 2), (2, 3)], "S01E01-E02, S02E03"),
        (vec![(2, 1), (1, 3), (1, 1), (1, 2)], "S01E01-E03, S02E01"),
        (vec![(1, 1), (1, 2), (1, 2), (1, 3)], "S01E01-E03"),
        (vec![(1, 1), (0, 1), (0, 2)], "S00E01-E02, S01E01"),
        (vec![(12, 99), (12, 100)], "S12E99-E100"),
    ] {
        // Arrange
        let _http = fake_server_named("Black Lodge");
        let notifications = notification::fake();
        let added: Vec<_> = numbers
            .into_iter()
            .map(|(season, number)| episode("Twin Peaks", season, number))
            .collect();

        // Act
        announce(&app, &episodes(added)).await?;

        // Assert
        assert_eq!(listed_lines(&notifications), [format!("Twin Peaks {expected}")]);
    }

    Ok(())
}

#[laravel::test]
async fn episodes_without_a_usable_number_are_left_out(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_server_named("Black Lodge");
    let notifications = notification::fake();
    let items = episodes([
        episode("Twin Peaks", 1, 0),
        episode("Twin Peaks", 1, 1),
        episode("Twin Peaks", 1, None),
        episode("Twin Peaks", None, 2),
        episode("The Daily Show", None, None),
    ]);

    // Act
    announce(&app, &items).await?;

    // Assert
    assert_eq!(listed_lines(&notifications), ["Twin Peaks S01E01"]);

    Ok(())
}

#[laravel::test]
async fn different_shows_with_the_same_title_stay_separate(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_server_named("Black Lodge");
    let notifications = notification::fake();
    let remake = Episode {
        show_id: "remake".to_owned(),
        ..episode("Battlestar Galactica", 1, 2)
    };
    let items = episodes([episode("Battlestar Galactica", 1, 1), remake]);

    // Act
    announce(&app, &items).await?;

    // Assert
    assert_eq!(
        listed_lines(&notifications),
        ["Battlestar Galactica S01E01", "Battlestar Galactica S01E02"]
    );

    Ok(())
}

#[laravel::test]
async fn special_characters_are_escaped(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_server_named("Bob & <Laura>");
    let notifications = notification::fake();
    let items = RecentlyAdded {
        movies: vec![movie("<!channel>", None)],
        episodes: vec![episode("Law & Order", 1, 1)],
    };

    // Act
    announce(&app, &items).await?;

    // Assert
    let message = sent_message(&notifications);
    let list = "&lt;!channel&gt;\nLaw &amp; Order S01E01";

    assert_eq!(
        section_texts(&message),
        [format!(
            "*☑️ Added to the library of Bob &amp; &lt;Laura&gt;*\n\n{list}"
        )]
    );
    assert_eq!(
        message["text"],
        format!("☑️ Added to the library of Bob &amp; &lt;Laura&gt;\n\n{list}")
    );

    Ok(())
}

#[laravel::test]
async fn long_lists_are_split_between_lines(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_server_named("Black Lodge");
    let notifications = notification::fake();
    let added: Vec<_> = (100..400)
        .map(|number| movie(&format!("Fast & Furious {number}"), None))
        .collect();

    // Act
    announce(&app, &movies(added)).await?;

    // Assert
    let message = sent_message(&notifications);
    let sections = section_texts(&message);
    let lengths: Vec<_> = sections.iter().map(|section| section.chars().count()).collect();
    let expected: Vec<_> = (100..400)
        .map(|number| format!("Fast &amp; Furious {number}"))
        .collect();
    let line_length = expected[0].len() + 1;

    assert_eq!(
        sections.join("\n"),
        format!("*☑️ Added to the library of Black Lodge*\n\n{}", expected.join("\n"))
    );
    assert!(lengths.len() > 1);
    assert!(lengths.iter().all(|length| *length <= 3_000));
    assert!(
        lengths[..lengths.len() - 1]
            .iter()
            .all(|length| length + line_length > 3_000)
    );

    Ok(())
}

#[laravel::test]
async fn nothing_is_sent_without_items_to_list(app: Application) -> laravel::Result<()> {
    for items in [
        movies([]),
        episodes([episode("Twin Peaks", 1, 0), episode("Twin Peaks", None, None)]),
    ] {
        // Arrange
        let http = fake_server_named("Black Lodge");
        let notifications = notification::fake();

        // Act
        announce(&app, &items).await?;

        // Assert
        notifications.assert_nothing_sent();
        http.assert_nothing_sent();
    }

    Ok(())
}

fn without_a_channel() -> Application {
    app::testing::configure().with_env("SLACK_CHANNEL", "").create()
}

#[laravel::test(app = without_a_channel)]
async fn nothing_is_sent_without_a_channel(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_server_named("Black Lodge");
    let notifications = notification::fake();

    // Act
    announce(&app, &movies([movie("Inception", Some(2010))])).await?;

    // Assert
    notifications.assert_nothing_sent();
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn a_failed_server_name_lookup_is_an_error(app: Application) {
    // Arrange
    let _http = fake_server(404);
    let notifications = notification::fake();

    // Act
    let result = announce(&app, &movies([movie("Inception", Some(2010))])).await;

    // Assert
    assert!(result.is_err());
    notifications.assert_nothing_sent();
}
