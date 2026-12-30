use laravel::time::civil::{Date, Time, time};
use laravel::time::{Timestamp, ToSpan};

use super::{TvSeason, TvShow};

const STREAMING_TIMEZONE: &str = "America/Los_Angeles";

/// What TVmaze says about when and where an episode airs. The channels are its season's, or its show's if it has none.
#[derive(Clone, Copy, Debug, Default)]
pub struct Airing {
    pub airdate: Option<Date>,
    pub airtime: Option<Time>,
    pub airstamp: Option<Timestamp>,
    pub network_id: Option<u32>,
    pub web_channel_id: Option<u32>,
}

impl Airing {
    /// An episode's airing on its season's channels, or its show's if TVmaze has no such season.
    pub(super) fn new(
        airdate: Option<Date>,
        airtime: Option<Time>,
        airstamp: Option<Timestamp>,
        show: &TvShow,
        season: Option<&TvSeason>,
    ) -> Self {
        // A season without channels doesn't fall back, because the show's are only its current ones...
        let (network, web_channel) = match season {
            Some(season) => (&season._tvmaze_network, &season._tvmaze_web_channel),
            None => (&show._tvmaze_network, &show._tvmaze_web_channel),
        };

        Self {
            airdate,
            airtime,
            airstamp,
            network_id: network.as_ref().map(|channel| channel.id),
            web_channel_id: web_channel.as_ref().map(|channel| channel.id),
        }
    }

    /// When the episode airs, or `None` if only its date is known.
    pub fn airs_at(&self) -> Option<Timestamp> {
        let airdate = self.airdate?;

        // Without an airtime, TVmaze's airstamp is a made-up noon...
        if self.airtime.is_some() {
            return self.airstamp;
        }

        if self.network_id.is_some() {
            return None;
        }

        let (release_time, day_offset) = streaming_release(self.web_channel_id?)?;

        airdate
            .checked_add(day_offset.days())
            .ok()?
            .to_datetime(release_time)
            .in_tz(STREAMING_TIMEZONE)
            .ok()
            .map(|released_at| released_at.timestamp())
    }
}

/// A streaming service's local release time, and its day relative to the airdate, by TVmaze web channel ID.
fn streaming_release(web_channel_id: u32) -> Option<(Time, i64)> {
    match web_channel_id {
        1 => Some((time(0, 0, 0, 0), 0)),     // Netflix
        107 => Some((time(0, 0, 0, 0), 0)),   // Paramount+
        329 => Some((time(0, 0, 0, 0), 0)),   // HBO Max
        311 => Some((time(16, 0, 0, 0), 0)),  // Dropout
        310 => Some((time(18, 0, 0, 0), -1)), // Apple TV
        _ => None,
    }
}
