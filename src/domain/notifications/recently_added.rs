use std::collections::{BTreeMap, BTreeSet};

use laravel::cache;
use laravel::prelude::*;
use laravel::time::{ExactDuration, RoundMode, Timestamp, TimestampRound, Unit};
use serde::{Deserialize, Serialize};

use crate::config::notifications::RecentlyAddedDebounce;
use crate::domain::notifications::slack::send_recently_added;
use crate::domain::providers::services::plex::{Episode, PlexClient, RecentlyAdded};

const PROGRESS_KEY: &str = "notifications:recently-added";
const ITEMS_PER_LIBRARY: u32 = 100;

/// Send a notification for the items added to Plex since the last check.
///
/// The first check only records what's already there. Movies are sent at once, while episodes are held until their
/// show goes quiet. A failed check saves nothing, so the next one finds the same items again.
pub async fn notify_recently_added(plex: &PlexClient) -> laravel::Result<()> {
    // Checks start moments apart within their minute, which would make some waits a whole check longer...
    let now = laravel::now()
        .timestamp()
        .round(TimestampRound::new().smallest(Unit::Minute).mode(RoundMode::Trunc))?;
    let mut items = plex.recently_added(ITEMS_PER_LIBRARY).await?;

    let Some(mut progress) = cache::get::<Progress>(PROGRESS_KEY).await? else {
        let mut progress = Progress::default();
        progress.advance(&items);

        return progress.save().await;
    };

    items.movies.retain(|movie| progress.is_new(&movie.id, movie.added_at));
    items
        .episodes
        .retain(|episode| progress.is_new(&episode.id, episode.added_at));
    progress.advance(&items);

    progress.hold(items.episodes, now);
    items.episodes = progress.release_ready(now, laravel::config().section::<RecentlyAddedDebounce>());

    send_recently_added(plex, &items).await?;

    progress.save().await
}

#[derive(Default, Serialize, Deserialize)]
struct Progress {
    /// `None` until Plex has had an item.
    newest_added_at: Option<Timestamp>,
    /// The items added at exactly that time. Others can still turn up with the same one.
    newest_ids: BTreeSet<String>,
    held_shows: BTreeMap<String, HeldShow>,
}

impl Progress {
    fn is_new(&self, id: &str, added_at: Timestamp) -> bool {
        let added_at = Some(added_at);

        added_at > self.newest_added_at || (added_at == self.newest_added_at && !self.newest_ids.contains(id))
    }

    fn advance(&mut self, items: &RecentlyAdded) {
        let movies = items.movies.iter().map(|movie| (&movie.id, movie.added_at));
        let episodes = items.episodes.iter().map(|episode| (&episode.id, episode.added_at));

        for (id, added_at) in movies.chain(episodes) {
            let added_at = Some(added_at);

            if added_at > self.newest_added_at {
                self.newest_added_at = added_at;
                self.newest_ids.clear();
            }

            if added_at == self.newest_added_at {
                self.newest_ids.insert(id.clone());
            }
        }
    }

    fn hold(&mut self, episodes: Vec<Episode>, now: Timestamp) {
        for episode in episodes {
            let show = self
                .held_shows
                .entry(episode.show_id.clone())
                .or_insert_with(|| HeldShow {
                    episodes: Vec::new(),
                    first_found_at: now,
                    last_found_at: now,
                });

            show.episodes.push(episode);
            show.last_found_at = now;
        }
    }

    fn release_ready(&mut self, now: Timestamp, debounce: &RecentlyAddedDebounce) -> Vec<Episode> {
        self.held_shows
            .extract_if(.., |_, show| show.is_ready(now, debounce))
            .flat_map(|(_, show)| show.episodes)
            .collect()
    }

    async fn save(&self) -> laravel::Result<()> {
        // The cache requires a lifetime, but progress should never expire...
        cache::put(PROGRESS_KEY, self, 10.years()).await
    }
}

#[derive(Serialize, Deserialize)]
struct HeldShow {
    episodes: Vec<Episode>,
    first_found_at: Timestamp,
    last_found_at: Timestamp,
}

impl HeldShow {
    fn is_ready(&self, now: Timestamp, debounce: &RecentlyAddedDebounce) -> bool {
        let quiet_for = ExactDuration::from(now.duration_since(self.last_found_at));
        let waited = ExactDuration::from(now.duration_since(self.first_found_at));

        quiet_for >= debounce.quiet_period || waited >= debounce.max_wait
    }
}
