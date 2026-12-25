use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use laravel::console::{Console, command};

use super::imdb_import::{self, BASICS, RATINGS};
use crate::domain::sources::runs::{ImportRun, SourceFile};

/// Import IMDb's title datasets into the catalog.
#[command("imdb:import", isolated)]
pub async fn import_imdb(
    /// The directory holding title.basics.tsv.gz and title.ratings.tsv.gz.
    #[arg(long, value_name = "DIR")]
    from: PathBuf,
    console: &mut Console,
) -> laravel::Result<()> {
    let files = BTreeMap::from([source_file(&from, BASICS).await?, source_file(&from, RATINGS).await?]);
    let mut run = ImportRun::start("imdb", files).await?;

    match imdb_import::import(&from).await {
        Ok(counts) => {
            run.finish(counts).await?;
            console.success(format!(
                "Imported {} of {} IMDb titles: {} changed, {} removed, {} malformed.",
                counts.kept, counts.read, counts.changed, counts.removed, counts.malformed
            ));

            Ok(())
        }
        Err(error) => {
            run.fail(&error).await?;

            Err(error)
        }
    }
}

async fn source_file(dir: &Path, name: &str) -> laravel::Result<(String, SourceFile)> {
    let path = dir.join(name);
    let metadata = tokio::fs::metadata(&path)
        .await
        .map_err(|error| laravel::Error::from(error).context(format!("{} can't be read", path.display())))?;

    Ok((
        name.to_owned(),
        SourceFile {
            etag: None,
            bytes: metadata.len(),
        },
    ))
}
