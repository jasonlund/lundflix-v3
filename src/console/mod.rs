mod inspire;

use laravel::container::Inject;
use laravel::schedule::{self, Schedule};
use laravel::time::ToSpan;

use crate::domain::notifications::recently_added;
use crate::domain::providers::services::plex::PlexClient;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.command("inspire").hourly();

    // A crashed check blocks later ones for this long, so it only needs to outlast a slow one...
    schedule
        .call(notify_recently_added)
        .name("notify-recently-added")
        .every_minute()
        .without_overlapping_for(15.minutes());
}

async fn notify_recently_added(plex: Inject<PlexClient>) -> laravel::Result<()> {
    recently_added::notify_recently_added(&plex).await
}
