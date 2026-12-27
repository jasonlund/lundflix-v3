use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use laravel::console::{Console, clap, command};
use laravel::container::Inject;
use laravel::task;
use laravel::time::{Span, ToSpan};

use super::index_import::{self, ImportError};
use super::services::download_source::{DownloadSourceClient, LAST_PAGE};
use super::sync::{self, PageLimits};
use crate::domain::sources::runs::{ImportRun, RunCounts, SourceFile};

/// Load a full dump of the download source's index into the empty downloads table.
#[command("downloads:import", isolated)]
pub async fn import_downloads(
    /// The dump, a gzipped CSV.
    #[arg(long, value_name = "FILE")]
    from: PathBuf,
    console: &mut Console,
) -> laravel::Result<()> {
    // Without this, Ctrl+C would leave the run marked as running...
    let shutdown = console.trap_shutdown()?;
    let mut run = ImportRun::start("download_source").await?;

    let result = task::select! {
        biased;
        _ = shutdown.wait() => Err(ImportError::Interrupted.into()),
        result = import(&mut run, &from) => result,
    };

    match result {
        Ok(counts) => {
            run.finish(counts).await?;
            console.success(format!("Imported {} downloads.", counts.kept));

            Ok(())
        }
        Err(error) => {
            run.fail(&error).await?;

            Err(error)
        }
    }
}

async fn import(run: &mut ImportRun, from: &Path) -> laravel::Result<RunCounts> {
    let file = SourceFile::read(from, None).await?;
    let name = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
    run.record_files(BTreeMap::from([(name, file)])).await?;

    index_import::import(from).await
}

/// Bring the downloads table up to date with the download source's newest downloads.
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
        let limits = PageLimits {
            min: self.pages,
            max: LAST_PAGE,
        };

        sync::sync(&source, limits).await
    }
}
