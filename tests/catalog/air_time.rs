use app::domain::catalog::Airing;
use laravel::time::Timestamp;
use laravel::time::civil::time;

const NETFLIX: u32 = 1;
const PRIME_VIDEO: u32 = 3;
const PARAMOUNT_PLUS: u32 = 107;
const APPLE_TV: u32 = 310;
const DROPOUT: u32 = 311;
const HBO_MAX: u32 = 329;

/// An episode without an airtime, with the noon UTC airstamp TVmaze makes up for it.
fn untimed(airdate: &str, web_channel_id: u32) -> Airing {
    Airing {
        airdate: Some(airdate.parse().unwrap()),
        airstamp: Some(timestamp(&format!("{airdate}T12:00:00Z"))),
        web_channel_id: Some(web_channel_id),
        ..Airing::default()
    }
}

fn timestamp(text: &str) -> Timestamp {
    text.parse().unwrap()
}

#[laravel::test]
fn streaming_episodes_air_at_their_services_release_time_in_winter() {
    // Arrange
    let services = [NETFLIX, PARAMOUNT_PLUS, HBO_MAX, DROPOUT, APPLE_TV];

    // Act
    let airs_at = services.map(|service| untimed("2026-01-16", service).airs_at());

    // Assert
    assert_eq!(
        airs_at,
        [
            Some(timestamp("2026-01-16T08:00:00Z")),
            Some(timestamp("2026-01-16T08:00:00Z")),
            Some(timestamp("2026-01-16T08:00:00Z")),
            Some(timestamp("2026-01-17T00:00:00Z")),
            Some(timestamp("2026-01-16T02:00:00Z")),
        ]
    );
}

#[laravel::test]
fn streaming_episodes_air_at_their_services_release_time_in_summer() {
    // Arrange
    let services = [NETFLIX, PARAMOUNT_PLUS, HBO_MAX, DROPOUT, APPLE_TV];

    // Act
    let airs_at = services.map(|service| untimed("2026-07-17", service).airs_at());

    // Assert
    assert_eq!(
        airs_at,
        [
            Some(timestamp("2026-07-17T07:00:00Z")),
            Some(timestamp("2026-07-17T07:00:00Z")),
            Some(timestamp("2026-07-17T07:00:00Z")),
            Some(timestamp("2026-07-17T23:00:00Z")),
            Some(timestamp("2026-07-17T01:00:00Z")),
        ]
    );
}

#[laravel::test]
fn apple_tv_episodes_keep_their_local_release_time_when_clocks_go_forward() {
    // Arrange
    let airdates = ["2026-03-08", "2026-03-09"];

    // Act
    let airs_at = airdates.map(|airdate| untimed(airdate, APPLE_TV).airs_at());

    // Assert
    assert_eq!(
        airs_at,
        [
            Some(timestamp("2026-03-08T02:00:00Z")),
            Some(timestamp("2026-03-09T01:00:00Z")),
        ]
    );
}

#[laravel::test]
fn apple_tv_episodes_keep_their_local_release_time_when_clocks_go_back() {
    // Arrange
    let airdates = ["2026-11-01", "2026-11-02"];

    // Act
    let airs_at = airdates.map(|airdate| untimed(airdate, APPLE_TV).airs_at());

    // Assert
    assert_eq!(
        airs_at,
        [
            Some(timestamp("2026-11-01T01:00:00Z")),
            Some(timestamp("2026-11-02T02:00:00Z")),
        ]
    );
}

#[laravel::test]
fn a_timed_streaming_episode_airs_at_its_airstamp() {
    // Arrange
    let airstamp = timestamp("2026-01-15T01:00:00Z");
    let airing = Airing {
        airtime: Some(time(20, 0, 0, 0)),
        airstamp: Some(airstamp),
        ..untimed("2026-01-14", HBO_MAX)
    };

    // Act
    let airs_at = airing.airs_at();

    // Assert
    assert_eq!(airs_at, Some(airstamp));
}

#[laravel::test]
fn an_untimed_episode_on_a_network_has_no_air_time() {
    // Arrange
    let airing = Airing {
        network_id: Some(1),
        ..untimed("2026-01-16", NETFLIX)
    };

    // Act
    let airs_at = airing.airs_at();

    // Assert
    assert_eq!(airs_at, None);
}

#[laravel::test]
fn an_untimed_episode_on_another_streaming_service_has_no_air_time() {
    // Arrange
    let airing = untimed("2026-01-16", PRIME_VIDEO);

    // Act
    let airs_at = airing.airs_at();

    // Assert
    assert_eq!(airs_at, None);
}

#[laravel::test]
fn an_episode_without_a_date_has_no_air_time() {
    // Arrange
    let airing = Airing {
        airdate: None,
        ..untimed("2026-01-16", NETFLIX)
    };

    // Act
    let airs_at = airing.airs_at();

    // Assert
    assert_eq!(airs_at, None);
}
