use laravel::time::civil::{Date, Time, time};
use laravel::time::{Timestamp, ToSpan};

const STREAMING_TIMEZONE: &str = "America/Los_Angeles";

/// What TVmaze says about when and where an episode airs. The channels are its season's, not its show's.
#[derive(Clone, Copy, Debug, Default)]
pub struct Airing {
    pub airdate: Option<Date>,
    pub airtime: Option<Time>,
    pub airstamp: Option<Timestamp>,
    pub network_id: Option<u32>,
    pub web_channel_id: Option<u32>,
}

impl Airing {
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
