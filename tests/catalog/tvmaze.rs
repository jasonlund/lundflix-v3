use std::collections::HashMap;
use std::time::{Duration, Instant};

use app::domain::catalog::services::tvmaze::{
    Channel, Country, Episode, Externals, Image, IndexedShow, Schedule, Season, Show, ShowDetails, TvmazeClient,
    TvmazeError,
};
use laravel::http::client;
use laravel::testing::prelude::*;
use laravel::time::civil::{date, time};
use serde_json::Value;

pub fn show() -> Value {
    json!({
        "id": 1,
        "url": "https://www.tvmaze.com/shows/1/under-the-dome",
        "name": "Under the Dome",
        "type": "Scripted",
        "language": "English",
        "genres": ["Drama", "Thriller"],
        "status": "Ended",
        "runtime": 60,
        "averageRuntime": 61,
        "premiered": "2013-06-24",
        "ended": "2015-09-10",
        "schedule": { "time": "22:00", "days": ["Thursday"] },
        "weight": 100,
        "network": cbs(),
        "webChannel": { "id": 1, "name": "Netflix", "country": null, "officialSite": null },
        "externals": { "tvrage": 25988, "thetvdb": 264492, "imdb": "tt1553656" },
        "image": { "medium": "https://static.test/medium.jpg", "original": "https://static.test/original.jpg" },
        "summary": "<p>A town is sealed off.</p>",
        "updated": 1789071819,
        "_embedded": {
            "seasons": [season()],
            "episodeswithspecials": [episode()],
        },
    })
}

pub fn season() -> Value {
    json!({ "id": 2, "number": 1, "network": cbs(), "webChannel": null })
}

pub fn episode() -> Value {
    json!({
        "id": 185054,
        "url": "https://www.tvmaze.com/episodes/185054/under-the-dome-1x01-pilot",
        "name": "Pilot",
        "season": 1,
        "number": 1,
        "type": "regular",
        "airdate": "2013-06-24",
        "airtime": "22:00",
        "airstamp": "2013-06-25T02:00:00+00:00",
        "runtime": 60,
        "image": null,
        "summary": "",
    })
}

pub fn special() -> Value {
    let mut special = episode();
    special["id"] = json!(27);
    special["name"] = json!("Inside Chester's Mill");
    special["number"] = json!(null);
    special["type"] = json!("insignificant_special");

    special
}

fn cbs() -> Value {
    json!({
        "id": 2,
        "name": "CBS",
        "country": { "name": "United States", "code": "US", "timezone": "America/New_York" },
        "officialSite": "https://www.cbs.com/",
    })
}

#[laravel::test]
async fn a_show_comes_with_its_seasons_episodes_and_specials(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut body = show();
    body["_embedded"]["episodeswithspecials"] = json!([episode(), special()]);
    let http = client::fake().with("api.tvmaze.com/*", body).prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let details = tvmaze.show(1).await?;

    // Assert
    let cbs = Channel {
        id: 2,
        name: "CBS".into(),
        country: Some(Country {
            name: "United States".into(),
            code: "US".into(),
            timezone: "America/New_York".into(),
        }),
        official_site: Some("https://www.cbs.com/".into()),
    };
    let pilot = Episode {
        id: 185054,
        url: "https://www.tvmaze.com/episodes/185054/under-the-dome-1x01-pilot".into(),
        name: "Pilot".into(),
        season: 1,
        number: Some(1),
        episode_type: "regular".into(),
        airdate: Some(date(2013, 6, 24)),
        airtime: Some(time(22, 0, 0, 0)),
        airstamp: Some("2013-06-25T02:00:00Z".parse()?),
        runtime: Some(60),
        image: None,
        summary: Some(String::new()),
    };
    let special = Episode {
        id: 27,
        name: "Inside Chester's Mill".into(),
        number: None,
        episode_type: "insignificant_special".into(),
        ..pilot.clone()
    };
    let expected = ShowDetails {
        show: Show {
            id: 1,
            url: "https://www.tvmaze.com/shows/1/under-the-dome".into(),
            name: "Under the Dome".into(),
            show_type: "Scripted".into(),
            language: Some("English".into()),
            genres: vec!["Drama".into(), "Thriller".into()],
            status: "Ended".into(),
            runtime: Some(60),
            average_runtime: Some(61),
            premiered: Some(date(2013, 6, 24)),
            ended: Some(date(2015, 9, 10)),
            schedule: Schedule {
                time: Some(time(22, 0, 0, 0)),
                days: vec!["Thursday".into()],
            },
            weight: 100,
            network: Some(cbs.clone()),
            web_channel: Some(Channel {
                id: 1,
                name: "Netflix".into(),
                country: None,
                official_site: None,
            }),
            externals: Externals {
                thetvdb: Some(264492),
                imdb: Some("tt1553656".into()),
            },
            image: Some(Image {
                medium: "https://static.test/medium.jpg".into(),
                original: "https://static.test/original.jpg".into(),
            }),
            summary: Some("<p>A town is sealed off.</p>".into()),
            updated: "2026-09-10T20:23:39Z".parse()?,
        },
        seasons: vec![Season {
            id: 2,
            number: 1,
            network: Some(cbs),
            web_channel: None,
        }],
        episodes: vec![pilot, special],
    };
    assert_eq!(details, Some(expected));
    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.url() == "https://api.tvmaze.com/shows/1?embed%5B%5D=seasons&embed%5B%5D=episodeswithspecials"
    });

    Ok(())
}

#[laravel::test]
async fn empty_dates_and_times_are_none(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut body = show();
    body["schedule"]["time"] = json!("");
    body["premiered"] = json!(null);
    body["ended"] = json!("");
    body["_embedded"]["episodeswithspecials"][0]["airdate"] = json!("");
    body["_embedded"]["episodeswithspecials"][0]["airtime"] = json!("");
    body["_embedded"]["episodeswithspecials"][0]["airstamp"] = json!(null);
    let _http = client::fake().with("api.tvmaze.com/*", body).prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let details = tvmaze.show(1).await?.unwrap();

    // Assert
    assert_eq!(details.show.schedule.time, None);
    assert_eq!(details.show.premiered, None);
    assert_eq!(details.show.ended, None);
    assert_eq!(details.episodes[0].airdate, None);
    assert_eq!(details.episodes[0].airtime, None);
    assert_eq!(details.episodes[0].airstamp, None);

    Ok(())
}

#[laravel::test]
async fn a_malformed_date_is_unreadable(app: Application) {
    // Arrange
    let mut body = show();
    body["premiered"] = json!("2013-06-31");
    let _http = client::fake().with("api.tvmaze.com/*", body).prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let result = tvmaze.show(1).await;

    // Assert
    assert!(matches!(result, Err(TvmazeError::Unreadable { .. })));
}

#[laravel::test]
async fn a_show_and_its_seasons_can_have_no_network_or_web_channel(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut body = show();
    body["network"] = json!(null);
    body["webChannel"] = json!(null);
    body["_embedded"]["seasons"][0]["network"] = json!(null);
    let _http = client::fake().with("api.tvmaze.com/*", body).prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let details = tvmaze.show(1).await?.unwrap();

    // Assert
    assert_eq!(details.show.network, None);
    assert_eq!(details.show.web_channel, None);
    assert_eq!(details.seasons[0].network, None);
    assert_eq!(details.seasons[0].web_channel, None);

    Ok(())
}

#[laravel::test]
async fn a_missing_show_is_none(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = client::fake().with("api.tvmaze.com/*", 404).prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let details = tvmaze.show(1).await?;

    // Assert
    assert_eq!(details, None);
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn a_show_without_its_embedded_lists_is_unreadable(_app: Application) {
    for list in ["seasons", "episodeswithspecials"] {
        // Arrange
        let mut body = show();
        body["_embedded"].as_object_mut().unwrap().remove(list);
        let _http = client::fake().with("api.tvmaze.com/*", body).prevent_stray_requests();
        let tvmaze = TvmazeClient::default();

        // Act
        let result = tvmaze.show(1).await;

        // Assert
        let Err(TvmazeError::Unreadable { url, .. }) = result else {
            panic!("a show without its {list} should be unreadable");
        };
        assert_eq!(url, "https://api.tvmaze.com/shows/1");
    }
}

#[laravel::test]
async fn an_index_page_lists_its_shows(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = client::fake()
        .with("api.tvmaze.com/*", json!([show()]))
        .prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let shows = tvmaze.shows(3).await?;

    // Assert
    assert_eq!(
        shows,
        Some(vec![IndexedShow {
            id: 1,
            show_type: "Scripted".into(),
            updated: "2026-09-10T20:23:39Z".parse()?,
        }])
    );
    http.assert_sent(|request| request.url() == "https://api.tvmaze.com/shows?page=3");

    Ok(())
}

#[laravel::test]
async fn the_index_page_after_the_last_is_none(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = client::fake().with("api.tvmaze.com/*", 404).prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let shows = tvmaze.shows(99999).await?;

    // Assert
    assert_eq!(shows, None);

    Ok(())
}

#[laravel::test]
async fn updates_say_when_each_show_last_changed(app: Application) -> laravel::Result<()> {
    // Arrange
    let http = client::fake()
        .with("api.tvmaze.com/*", json!({ "1": 1789071819, "305": 1794611901 }))
        .prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let updates = tvmaze.updates().await?;

    // Assert
    assert_eq!(
        updates,
        HashMap::from([
            (1, "2026-09-10T20:23:39Z".parse()?),
            (305, "2026-11-13T23:18:21Z".parse()?),
        ])
    );
    http.assert_sent(|request| request.url() == "https://api.tvmaze.com/updates/shows");

    Ok(())
}

#[laravel::test]
async fn missing_updates_are_a_request_failure(app: Application) {
    // Arrange
    let _http = client::fake().with("api.tvmaze.com/*", 404).prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let result = tvmaze.updates().await;

    // Assert
    assert!(matches!(result, Err(TvmazeError::RequestFailed { .. })));
}

#[laravel::test]
async fn temporary_failures_are_retried(_app: Application) -> laravel::Result<()> {
    for failures in [
        client::sequence().push(429),
        client::sequence().push(client::failed_connection()),
    ] {
        // Arrange
        let http = client::fake()
            .with("api.tvmaze.com/*", failures.push(show()))
            .prevent_stray_requests();
        let tvmaze = TvmazeClient::default();

        // Act
        let details = tvmaze.show(1).await?;

        // Assert
        assert!(details.is_some());
        http.assert_sent_count(2);
    }

    Ok(())
}

#[laravel::test]
async fn a_lasting_outage_is_a_request_failure(app: Application) {
    // Arrange
    let http = client::fake().with("api.tvmaze.com/*", 500).prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let result = tvmaze.show(1).await;

    // Assert
    let Err(TvmazeError::RequestFailed { url, source }) = result else {
        panic!("an outage should be a request failure");
    };
    assert_eq!(url, "https://api.tvmaze.com/shows/1");
    assert_eq!(source.response().unwrap().status(), 500);
    http.assert_sent_count(3);
}

#[laravel::test]
async fn shows_of_every_type_are_returned_but_only_some_are_kept(app: Application) -> laravel::Result<()> {
    // Arrange
    let types = [
        ("Scripted", true),
        ("Documentary", true),
        ("Reality", true),
        ("Animation", true),
        ("Variety", true),
        ("Talk Show", true),
        ("Game Show", true),
        ("Panel Show", true),
        ("Award Show", true),
        ("News", false),
        ("Sports", false),
        ("Hologram", false),
    ];
    let index = types.map(|(show_type, _)| json!({ "id": 1, "type": show_type, "updated": 1789071819 }));
    let _http = client::fake()
        .with("api.tvmaze.com/*", json!(index))
        .prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let shows = tvmaze.shows(0).await?.unwrap();

    // Assert
    let kept: Vec<_> = shows
        .iter()
        .map(|show| (show.show_type.as_str(), show.is_kept()))
        .collect();
    assert_eq!(kept, types);

    Ok(())
}

#[laravel::test]
async fn a_show_of_an_unknown_type_is_returned_but_not_kept(app: Application) -> laravel::Result<()> {
    // Arrange
    let mut body = show();
    body["type"] = json!("Hologram");
    let _http = client::fake().with("api.tvmaze.com/*", body).prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let details = tvmaze.show(1).await?.unwrap();

    // Assert
    assert_eq!(details.show.show_type, "Hologram");
    assert!(!details.show.is_kept());

    Ok(())
}

#[laravel::test]
async fn requests_are_spaced_out_across_the_whole_app(app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = client::fake()
        .with("api.tvmaze.com/*", json!([]))
        .prevent_stray_requests();
    let first = app.resolve::<TvmazeClient>().await;
    let second = app.resolve::<TvmazeClient>().await;
    let started_at = Instant::now();

    // Act
    first.shows(0).await?;
    second.shows(1).await?;

    // Assert
    assert!(started_at.elapsed() >= Duration::from_millis(550));

    Ok(())
}

#[laravel::test]
fn an_imdb_id_is_none_when_its_missing_or_malformed() {
    // Arrange
    let imdb = [Some("tt1553656"), None, Some(""), Some("1553656"), Some("tt15x3656")];

    // Act
    let ids = imdb.map(|imdb| {
        let externals = Externals {
            thetvdb: None,
            imdb: imdb.map(str::to_owned),
        };

        externals.imdb_id()
    });

    // Assert
    assert_eq!(ids, [Some(1553656), None, None, None, None]);
}

#[laravel::test]
async fn episodes_of_every_type_are_returned_but_only_some_are_kept(app: Application) -> laravel::Result<()> {
    // Arrange
    let types = [
        ("regular", true),
        ("significant_special", true),
        ("insignificant_special", false),
        ("hologram", false),
    ];
    let mut body = show();
    body["_embedded"]["episodeswithspecials"] = json!(types.map(|(episode_type, _)| {
        let mut episode = episode();
        episode["type"] = json!(episode_type);

        episode
    }));
    let _http = client::fake().with("api.tvmaze.com/*", body).prevent_stray_requests();
    let tvmaze = app.resolve::<TvmazeClient>().await;

    // Act
    let details = tvmaze.show(1).await?.unwrap();

    // Assert
    let kept: Vec<_> = details
        .episodes
        .iter()
        .map(|episode| (episode.episode_type.as_str(), episode.is_kept()))
        .collect();
    assert_eq!(kept, types);

    Ok(())
}
