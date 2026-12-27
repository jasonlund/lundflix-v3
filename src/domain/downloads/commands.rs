use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use laravel::console::{Console, command};
use laravel::task;

use super::index_import::{self, ImportError};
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
    let metadata = tokio::fs::metadata(from)
        .await
        .map_err(|error| laravel::Error::from(error).context(format!("{} can't be read", from.display())))?;
    let name = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let file = SourceFile {
        etag: None,
        bytes: metadata.len(),
    };
    run.record_files(BTreeMap::from([(name, file)])).await?;

    index_import::import(from).await
}
