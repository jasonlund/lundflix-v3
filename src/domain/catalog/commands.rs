use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use laravel::console::{Console, Shutdown, clap, command};
use laravel::container::Inject;
use laravel::task;
use laravel::time::{Span, ToSpan};
use tempfile::TempPath;

use super::imdb_import::{self, BASICS, ImportError, RATINGS};
use super::services::imdb::{DATASETS_URL, Download, ImdbError, download};
use super::services::tmdb::TmdbClient;
use super::services::tvmaze::TvmazeClient;
use super::{air_time_refresh, tmdb_import, tvmaze_sync};
use crate::domain::sources::runs::{ImportRun, RunCounts, SourceFile};

/// Import IMDb's title datasets into the catalog, then fetch the movies that are due from TMDB.
#[derive(clap::Parser)]
#[command(name = "imdb:import")]
pub struct ImportImdb {
    /// Read title.basics.tsv.gz and title.ratings.tsv.gz from this directory instead of IMDb.
    #[arg(long, value_name = "DIR")]
    from: Option<PathBuf>,
    /// Download and import the datasets even if they haven't changed.
    #[arg(long, conflicts_with = "from")]
    force: bool,
}

#[laravel::console::command(isolated)]
impl ImportImdb {
    /// Fetching every movie from TMDB for the first time takes at least 4.5 hours.
    fn isolation_lock_expires_at(&self) -> Span {
        12.hours()
    }

    async fn handle(self, tmdb: Inject<TmdbClient>, console: &mut Console) -> laravel::Result<()> {
        // Without this, Ctrl+C would leave the downloads on disk and the run marked as running...
        let shutdown = console.trap_shutdown()?;
        import_imdb(self.from.as_deref(), self.force, &shutdown, console).await?;

        // The IMDb import is already done and recorded, so nothing here may fail the command...
        if tmdb.has_token()
            && let Err(error) = import_tmdb(&tmdb, &shutdown, console).await
        {
            laravel::report(error);
        }

        Ok(())
    }
}

async fn import_imdb(
    from: Option<&Path>,
    force: bool,
    shutdown: &Shutdown,
    console: &mut Console,
) -> laravel::Result<()> {
    let mut run = ImportRun::start("imdb").await?;

    let result = task::select! {
        biased;
        _ = shutdown.wait() => Err(ImportError::Interrupted.into()),
        result = import(&mut run, from, force) => result,
    };

    match result {
        Ok(Some(counts)) => {
            run.finish(counts).await?;
            console.success(format!(
                "Imported {} of {} IMDb titles: {} changed, {} removed, {} malformed.",
                counts.kept, counts.read, counts.changed, counts.removed, counts.malformed
            ));

            Ok(())
        }
        Ok(None) => {
            run.skip().await?;
            console.info("IMDb's datasets haven't changed since the last import.");

            Ok(())
        }
        Err(error) => {
            run.fail(&error).await?;

            Err(error)
        }
    }
}

async fn import_tmdb(tmdb: &TmdbClient, shutdown: &Shutdown, console: &mut Console) -> laravel::Result<()> {
    let mut run = ImportRun::start("tmdb").await?;

    let result = task::select! {
        biased;
        _ = shutdown.wait() => None,
        result = tmdb_import::import(&mut run, tmdb) => Some(result),
    };

    match result {
        Some(Ok(counts)) => {
            run.finish(counts).await?;
            console.success(format!(
                "Fetched {} of {} movies from TMDB: {} changed, {} removed, {} failed.",
                counts.kept, counts.read, counts.changed, counts.removed, counts.failed
            ));

            Ok(())
        }
        Some(Err(error)) => {
            run.fail(&error).await?;

            Err(error)
        }
        None => {
            run.fail(&ImportError::Interrupted.into()).await?;
            tracing::info!("The TMDB import was interrupted, and the next run continues from there");

            Ok(())
        }
    }
}

/// Import the files in `from`, or IMDb's current ones, returning `None` if those haven't changed.
async fn import(run: &mut ImportRun, from: Option<&Path>, force: bool) -> laravel::Result<Option<RunCounts>> {
    if let Some(dir) = from {
        let (basics, ratings) = (dir.join(BASICS), dir.join(RATINGS));

        return import_files(run, (&basics, None), (&ratings, None)).await.map(Some);
    }

    let previous = if force {
        None
    } else {
        ImportRun::last_succeeded("imdb").await?
    };
    let Some((basics, ratings)) = download_datasets(previous.as_ref()).await? else {
        return Ok(None);
    };

    import_files(run, (&basics.path, basics.etag), (&ratings.path, ratings.etag))
        .await
        .map(Some)
}

async fn import_files(
    run: &mut ImportRun,
    (basics, basics_etag): (&Path, Option<String>),
    (ratings, ratings_etag): (&Path, Option<String>),
) -> laravel::Result<RunCounts> {
    run.record_files(BTreeMap::from([
        (BASICS.to_owned(), SourceFile::read(basics, basics_etag).await?),
        (RATINGS.to_owned(), SourceFile::read(ratings, ratings_etag).await?),
    ]))
    .await?;

    imdb_import::import(basics, ratings).await
}

struct Dataset {
    path: TempPath,
    etag: Option<String>,
}

/// Download the basics and ratings files, unless neither has changed since the `previous` run.
async fn download_datasets(previous: Option<&ImportRun>) -> Result<Option<(Dataset, Dataset)>, ImdbError> {
    let etag = |name: &str| previous?.files.get(name)?.etag.as_deref();
    let basics_url = format!("{DATASETS_URL}/{BASICS}");
    let ratings_url = format!("{DATASETS_URL}/{RATINGS}");

    let (mut basics, mut ratings) = task::try_join!(
        download(&basics_url, etag(BASICS)),
        download(&ratings_url, etag(RATINGS)),
    )?;

    // The import needs both files, so an unchanged one is still downloaded when the other changed...
    match (&basics, &ratings) {
        (Download::NotModified, Download::Fetched { .. }) => basics = download(&basics_url, None).await?,
        (Download::Fetched { .. }, Download::NotModified) => ratings = download(&ratings_url, None).await?,
        _ => {}
    }

    let (
        Download::Fetched {
            path: basics,
            etag: basics_etag,
        },
        Download::Fetched {
            path: ratings,
            etag: ratings_etag,
        },
    ) = (basics, ratings)
    else {
        return Ok(None);
    };

    Ok(Some((
        Dataset {
            path: basics,
            etag: basics_etag,
        },
        Dataset {
            path: ratings,
            etag: ratings_etag,
        },
    )))
}

/// Save a TV show from TVmaze, with its seasons and episodes.
#[command("tvmaze:sync")]
pub async fn sync_tvmaze(
    /// The show's TVmaze ID.
    #[arg(long, value_name = "ID")]
    show: u32,
    tvmaze: Inject<TvmazeClient>,
    console: &mut Console,
) -> laravel::Result<()> {
    let show = tvmaze_sync::sync_show(&tvmaze, show).await?;
    console.success(format!("Saved {}.", show._tvmaze_name));

    Ok(())
}

/// Work out again when every episode airs, without asking TVmaze.
#[command("tvmaze:refresh-air-times")]
pub async fn refresh_air_times(console: &mut Console) -> laravel::Result<()> {
    let changed = air_time_refresh::refresh().await?;
    console.success(format!("Changed when {changed} episodes air."));

    Ok(())
}
