use laravel::console::clap;
use laravel::container::Inject;
use laravel::time::{Span, ToSpan};

use super::services::download_source::{DownloadSourceClient, LAST_PAGE};
use super::sync;

/// Bring the downloads table up to date with the download source's newest listings.
#[derive(clap::Parser)]
#[command(name = "downloads:sync")]
pub struct SyncDownloads {
    /// Read at least this many pages, even when they have nothing new.
    #[arg(
        long,
        value_name = "COUNT",
        default_value_t = 1,
        value_parser = clap::value_parser!(u32).range(1..=i64::from(LAST_PAGE)),
    )]
    pages: u32,
}

#[laravel::console::command(isolated)]
impl SyncDownloads {
    fn isolation_lock_expires_at(&self) -> Span {
        30.minutes()
    }

    async fn handle(self, source: Inject<DownloadSourceClient>) -> laravel::Result<()> {
        sync::sync(&source, self.pages, LAST_PAGE).await
    }
}
