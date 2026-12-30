use std::collections::{HashMap, HashSet};

use laravel::db;
use laravel::model::update;

use super::{Airing, Episode, TvSeason, TvShow};

/// How many episodes are recalculated in one transaction.
const BATCH_SIZE: u64 = 1_000;

/// Work out again when every episode airs, from what's already stored, returning how many changed.
pub async fn refresh() -> laravel::Result<u64> {
    let mut changed = 0;
    let mut last_id = 0;
    loop {
        // Locking the episodes keeps a show being saved at the same time from being overwritten with an old air time...
        let batch = db::transaction(async |_| {
            let episodes = Episode::query()
                .filter(Episode::id.gt(last_id))
                .order_by(Episode::id.asc())
                .limit(BATCH_SIZE)
                .lock_for_update()
                .get()
                .await?;
            let Some(last) = episodes.last() else {
                return Ok(None);
            };

            Ok(Some((last.id, refresh_batch(episodes).await?)))
        })
        .await?;
        let Some((batch_last_id, batch_changed)) = batch else {
            return Ok(changed);
        };

        last_id = batch_last_id;
        changed += batch_changed;
    }
}

async fn refresh_batch(episodes: Vec<Episode>) -> laravel::Result<u64> {
    let show_ids = episodes
        .iter()
        .map(|episode| episode.tv_show_id)
        .collect::<HashSet<_>>();
    let shows = TvShow::query()
        .filter(TvShow::id.is_in(&show_ids))
        .get()
        .await?
        .into_iter()
        .map(|show| (show.id, show))
        .collect::<HashMap<_, _>>();
    let seasons = TvSeason::query()
        .filter(TvSeason::tv_show_id.is_in(&show_ids))
        .get()
        .await?
        .into_iter()
        .map(|season| ((season.tv_show_id, season._tvmaze_number), season))
        .collect::<HashMap<_, _>>();

    let mut changed = 0;
    for mut episode in episodes {
        let airs_at = Airing::new(
            episode._tvmaze_airdate,
            episode._tvmaze_airtime,
            episode._tvmaze_airstamp,
            &shows[&episode.tv_show_id],
            seasons.get(&(episode.tv_show_id, episode._tvmaze_season)),
        )
        .airs_at();
        if episode.airs_at != airs_at {
            update!(episode { airs_at }).await?;
            changed += 1;
        }
    }

    Ok(changed)
}
