use laravel::container::Inject;
use laravel::schedule::{self, Schedule};
use laravel::time::ToSpan;

use crate::domain::notifications::recently_added;
use crate::domain::providers::services::plex::PlexClient;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    // A crashed check blocks later ones for this long, so it only needs to outlast a slow one...
    schedule
        .call(notify_recently_added)
        .name("notify-recently-added")
        .every_minute()
        .without_overlapping_for(15.minutes());

    schedule
        .command("imdb:import")
        .daily_at("14:00")
        .without_overlapping_for(3.hours())
        .on_one_runner();

    // The command's own lock keeps these two from overlapping, which the scheduler's locks wouldn't...
    schedule.command("downloads:sync").every_two_minutes().on_one_runner();
    schedule
        .command("downloads:sync --pages 40")
        .daily_at("09:31")
        .on_one_runner();
}

async fn notify_recently_added(plex: Inject<PlexClient>) -> laravel::Result<()> {
    recently_added::notify_recently_added(&plex).await
}
