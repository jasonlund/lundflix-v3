use std::fmt::Display;
use std::fs::File;
use std::path::Path;
use std::str::FromStr;

use csv::{Position, Reader, StringRecord};
use flate2::read::MultiGzDecoder;
use laravel::db;
use laravel::model::Fill;
use laravel::task;
use laravel::time::Timestamp;
use tokio::sync::mpsc;

use super::Download;
use super::services::download_source::Category;
use crate::domain::sources::runs::RunCounts;

/// Postgres allows 65,535 values per statement, and each row has 14 with its timestamps.
const BATCH_SIZE: usize = 4_000;

const COLUMNS: [&str; 12] = [
    "download_source_id",
    "_download_source_name",
    "_download_source_filename",
    "_download_source_category",
    "_download_source_subcategory",
    "_download_source_size_bytes",
    "_download_source_availability",
    "_download_source_demand",
    "_download_source_completed",
    "_download_source_free",
    "_download_source_uploader",
    "_download_source_published_at",
];

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("The downloads table already has rows")]
    TableNotEmpty,

    #[error("The file's header isn't the expected columns: {found}")]
    UnexpectedHeader { found: String },

    #[error("The file has no rows")]
    NoRows,

    #[error("The import was interrupted")]
    Interrupted,

    #[error("Line {line} can't be read: {reason}")]
    BadRow { line: u64, reason: String },
}

#[derive(Fill)]
#[fills(Download)]
struct Row {
    download_source_id: u32,
    _download_source_name: String,
    _download_source_filename: String,
    _download_source_category: i16,
    _download_source_subcategory: String,
    _download_source_size_bytes: u64,
    _download_source_availability: u32,
    _download_source_demand: u32,
    _download_source_completed: Option<u32>,
    _download_source_free: Option<bool>,
    _download_source_uploader: Option<String>,
    _download_source_published_at: Option<Timestamp>,
}

/// Load every row of the gzipped CSV at `path` into the table, in one transaction.
pub async fn import(path: &Path) -> laravel::Result<RunCounts> {
    let path = path.to_owned();

    db::transaction(async |_| {
        if Download::query().exists().await? {
            return Err(ImportError::TableNotEmpty.into());
        }

        let (sender, mut batches) = mpsc::channel(2);
        let reader = task::spawn_blocking(move || read_rows(&path, &sender));

        let mut inserted = 0;
        while let Some(batch) = batches.recv().await {
            inserted += Download::insert(batch).await?;
        }
        reader.await??;
        if inserted == 0 {
            return Err(ImportError::NoRows.into());
        }

        let rows = u32::try_from(inserted)?;

        Ok(RunCounts {
            read: rows,
            kept: rows,
            changed: rows,
            ..RunCounts::default()
        })
    })
    .await
}

/// Send the file's rows on in batches, until the file ends or the receiver stops listening.
fn read_rows(path: &Path, sender: &mpsc::Sender<Vec<Row>>) -> laravel::Result<()> {
    let mut reader = Reader::from_reader(MultiGzDecoder::new(File::open(path)?));
    let headers = reader.headers()?;
    if *headers != COLUMNS[..] {
        let found = headers.iter().collect::<Vec<_>>().join(",");

        return Err(ImportError::UnexpectedHeader { found }.into());
    }

    let mut batch = Vec::with_capacity(BATCH_SIZE);
    for record in reader.records() {
        let record = record?;
        let line = record.position().map_or(0, Position::line);
        batch.push(read_row(&record).map_err(|reason| ImportError::BadRow { line, reason })?);
        if batch.len() == BATCH_SIZE {
            let full = std::mem::replace(&mut batch, Vec::with_capacity(BATCH_SIZE));
            if sender.blocking_send(full).is_err() {
                return Ok(());
            }
        }
    }
    if !batch.is_empty() {
        let _ = sender.blocking_send(batch);
    }

    Ok(())
}

fn read_row(record: &StringRecord) -> Result<Row, String> {
    Ok(Row {
        download_source_id: required(record, "download_source_id")?,
        _download_source_name: required(record, "_download_source_name")?,
        _download_source_filename: required(record, "_download_source_filename")?,
        _download_source_category: category(record)?,
        _download_source_subcategory: required(record, "_download_source_subcategory")?,
        _download_source_size_bytes: required(record, "_download_source_size_bytes")?,
        _download_source_availability: required(record, "_download_source_availability")?,
        _download_source_demand: required(record, "_download_source_demand")?,
        _download_source_completed: optional(record, "_download_source_completed")?,
        _download_source_free: optional(record, "_download_source_free")?,
        _download_source_uploader: optional(record, "_download_source_uploader")?,
        _download_source_published_at: optional(record, "_download_source_published_at")?,
    })
}

fn category(record: &StringRecord) -> Result<i16, String> {
    let column = "_download_source_category";
    let id = required::<u32>(record, column)?;

    [Category::Movies, Category::Tv]
        .into_iter()
        .find(|category| category.id() == id)
        .map(|category| category as i16)
        .ok_or_else(|| format!("{column}: {id} isn't a known category"))
}

fn required<T: FromStr<Err: Display>>(record: &StringRecord, column: &str) -> Result<T, String> {
    optional(record, column)?.ok_or_else(|| format!("{column}: a value is required"))
}

fn optional<T: FromStr<Err: Display>>(record: &StringRecord, column: &str) -> Result<Option<T>, String> {
    let text = COLUMNS
        .iter()
        .position(|name| *name == column)
        .and_then(|index| record.get(index))
        .unwrap_or_default();
    if text.is_empty() {
        return Ok(None);
    }

    text.parse().map(Some).map_err(|error| format!("{column}: {error}"))
}
