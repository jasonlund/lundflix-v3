use std::collections::BTreeMap;

use laravel::db::Json;
use laravel::model::{Faker, IntoCreate, create, factory, model};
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
    pub error: Option<String>,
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
