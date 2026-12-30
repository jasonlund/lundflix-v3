use std::collections::BTreeMap;
use std::path::Path;

use laravel::db::Json;
use laravel::model::{Faker, IntoCreate, create, factory, model, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Succeeded,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceFile {
    pub etag: Option<String>,
    pub bytes: u64,
}

impl SourceFile {
    /// Describe the file at `path`, which was served with `etag` if it was downloaded.
    pub async fn read(path: &Path, etag: Option<String>) -> laravel::Result<Self> {
        let metadata = tokio::fs::metadata(path)
            .await
            .map_err(|error| laravel::Error::from(error).context(format!("{} can't be read", path.display())))?;

        Ok(Self {
            etag,
            bytes: metadata.len(),
        })
    }
}

#[model]
pub struct ImportRun {
    pub id: u64,
    pub source: String,
    pub status: RunStatus,
    pub started_at: Timestamp,
    pub finished_at: Option<Timestamp>,
    /// Keyed by file name, such as `title.basics.tsv.gz`.
    #[default]
    pub files: Json<BTreeMap<String, SourceFile>>,
    #[default]
    pub rows_read: u32,
    #[default]
    pub rows_kept: u32,
    #[default]
    pub rows_changed: u32,
    #[default]
    pub rows_removed: u32,
    #[default]
    pub rows_malformed: u32,
    #[default]
    pub rows_failed: u32,
    pub error: Option<String>,
}

/// What a run read and wrote. A run that saves as it goes records these along the way, and any other when it succeeds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RunCounts {
    pub read: u32,
    pub kept: u32,
    pub changed: u32,
    pub removed: u32,
    pub malformed: u32,
    pub failed: u32,
}

impl ImportRun {
    pub async fn start(source: &str) -> laravel::Result<Self> {
        create!(ImportRun {
            source,
            status: RunStatus::Running,
            started_at: laravel::now(),
        })
        .await
    }

    /// The oldest run, whatever its status.
    pub async fn first(source: &str) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::source.eq(source))
            .oldest(Self::id)
            .first()
            .await
    }

    pub async fn last_succeeded(source: &str) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::source.eq(source))
            .filter(Self::status.eq(RunStatus::Succeeded))
            .latest(Self::id)
            .first()
            .await
    }

    pub async fn record_files(&mut self, files: BTreeMap<String, SourceFile>) -> laravel::Result<()> {
        update!(self { files }).await
    }

    /// Record what the run has saved so far, so its counts are right even if it never finishes.
    pub async fn record_counts(&mut self, counts: RunCounts) -> laravel::Result<()> {
        update!(self {
            rows_read: counts.read,
            rows_kept: counts.kept,
            rows_changed: counts.changed,
            rows_removed: counts.removed,
            rows_malformed: counts.malformed,
            rows_failed: counts.failed,
        })
        .await
    }

    pub async fn finish(&mut self, counts: RunCounts) -> laravel::Result<()> {
        self.record_counts(counts).await?;

        update!(self {
            status: RunStatus::Succeeded,
            finished_at: laravel::now(),
        })
        .await
    }

    /// The source had nothing new, so the run read and wrote nothing.
    pub async fn skip(&mut self) -> laravel::Result<()> {
        update!(self {
            status: RunStatus::Skipped,
            finished_at: laravel::now(),
        })
        .await
    }

    /// The run's counts stay as last recorded, or at zero if it recorded none.
    pub async fn fail(&mut self, error: &laravel::Error) -> laravel::Result<()> {
        let message = error.chain().map(ToString::to_string).collect::<Vec<_>>().join(": ");

        update!(self {
            status: RunStatus::Failed,
            finished_at: laravel::now(),
            error: message,
        })
        .await
    }
}

#[factory(ImportRun)]
pub struct ImportRunFactory;

impl ImportRunFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ImportRun> {
        create!(ImportRun {
            source: "imdb",
            status: RunStatus::Succeeded,
            started_at: fake.past(1.day()),
            finished_at: laravel::now(),
        })
    }
}
