use std::fmt::Display;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;
use std::str::FromStr;

use csv::{Position, Reader, StringRecord};
use flate2::read::MultiGzDecoder;
use laravel::db;
use laravel::model::{Column, Fill};
use laravel::task;
use laravel::time::Timestamp;
use tokio::sync::mpsc;

use super::Download;
use super::services::download_source::Category;
use crate::domain::sources::batches::send_in_batches;
use crate::domain::sources::runs::RunCounts;

/// Postgres allows 65,535 values per statement, and each row has 14 with its timestamps.
const BATCH_SIZE: usize = 4_000;

/// The length of a `string` column in the migration.
const MAX_STRING_LENGTH: usize = 255;

const COLUMNS: [&str; 12] = [
    Download::download_source_id.name(),
    Download::_download_source_name.name(),
    Download::_download_source_filename.name(),
    Download::_download_source_category.name(),
    Download::_download_source_subcategory.name(),
    Download::_download_source_size_bytes.name(),
    Download::_download_source_availability.name(),
    Download::_download_source_demand.name(),
    Download::_download_source_completed.name(),
    Download::_download_source_free.name(),
    Download::_download_source_uploader.name(),
    Download::_download_source_published_at.name(),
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

    let rows = reader.records().map(|record| {
        let (position, reason) = match record {
            Ok(record) => match read_row(&record) {
                Ok(row) => return Ok(row),
                Err(reason) => (record.position().cloned(), reason),
            },
            Err(error) => {
                let reason = match error.kind() {
                    csv::ErrorKind::UnequalLengths { expected_len, len, .. } => {
                        format!("it has {len} values, not {expected_len}")
                    }
                    csv::ErrorKind::Utf8 { err, .. } => err.to_string(),
                    _ => return Err(error.into()),
                };

                (error.position().cloned(), reason)
            }
        };
        let line = first_line(path, &position.unwrap_or_else(Position::new))?;

        Err(ImportError::BadRow { line, reason }.into())
    });

    send_in_batches(rows, BATCH_SIZE, sender)
}

/// The line a row starts on, given the position `csv` reports for it.
///
/// That position is where the row before it ended, which can leave a line break and blank lines still to skip. Only a
/// bad row needs this and it ends the import, so the file is simply read again.
fn first_line(path: &Path, position: &Position) -> laravel::Result<u64> {
    let mut file = BufReader::new(MultiGzDecoder::new(File::open(path)?));
    io::copy(&mut file.by_ref().take(position.byte()), &mut io::sink())?;

    let mut line = position.line();
    for byte in file.bytes() {
        match byte? {
            b'\n' => line += 1,
            b'\r' => {}
            _ => break,
        }
    }

    Ok(line)
}

fn read_row(record: &StringRecord) -> Result<Row, String> {
    let row = Row {
        download_source_id: required(record, Download::download_source_id)?,
        _download_source_name: required(record, Download::_download_source_name)?,
        _download_source_filename: required(record, Download::_download_source_filename)?,
        _download_source_category: category(record)?,
        _download_source_subcategory: required(record, Download::_download_source_subcategory)?,
        _download_source_size_bytes: required(record, Download::_download_source_size_bytes)?,
        _download_source_availability: required(record, Download::_download_source_availability)?,
        _download_source_demand: required(record, Download::_download_source_demand)?,
        _download_source_completed: optional(record, Download::_download_source_completed)?,
        _download_source_free: optional(record, Download::_download_source_free)?,
        _download_source_uploader: optional(record, Download::_download_source_uploader)?,
        _download_source_published_at: optional(record, Download::_download_source_published_at)?,
    };
    check_fits(&row)?;

    Ok(row)
}

fn category(record: &StringRecord) -> Result<i16, String> {
    let column = Download::_download_source_category;
    let id = required(record, column)?;

    [Category::Movies, Category::Tv]
        .into_iter()
        .map(|category| category as i16)
        .find(|known| *known == id)
        .ok_or_else(|| format!("{}: {id} isn't a known category", column.name()))
}

fn required<T: FromStr<Err: Display>>(record: &StringRecord, column: Column<Download, T>) -> Result<T, String> {
    parse(record, column.name())?.ok_or_else(|| format!("{}: a value is required", column.name()))
}

fn optional<T: FromStr<Err: Display>>(
    record: &StringRecord,
    column: Column<Download, Option<T>>,
) -> Result<Option<T>, String> {
    parse(record, column.name())
}

fn parse<T: FromStr<Err: Display>>(record: &StringRecord, column: &str) -> Result<Option<T>, String> {
    let text = COLUMNS
        .iter()
        .position(|name| *name == column)
        .and_then(|index| record.get(index))
        .unwrap_or_default();
    if text.is_empty() {
        return Ok(None);
    }
    if text.contains('\0') {
        return Err(format!("{column}: the text has a NUL, which Postgres can't store"));
    }

    text.parse().map(Some).map_err(|error| format!("{column}: {error}"))
}

/// Refuse a value that parses but is too big for its column, because Postgres's own error has no line number.
fn check_fits(row: &Row) -> Result<(), String> {
    // Postgres integers are signed, so each holds only half of its field's range...
    let integers = [
        (Download::download_source_id.name(), row.download_source_id),
        (
            Download::_download_source_availability.name(),
            row._download_source_availability,
        ),
        (Download::_download_source_demand.name(), row._download_source_demand),
        (
            Download::_download_source_completed.name(),
            row._download_source_completed.unwrap_or_default(),
        ),
    ];
    for (column, number) in integers {
        if i32::try_from(number).is_err() {
            return Err(format!("{column}: {number} is too large"));
        }
    }

    let size = row._download_source_size_bytes;
    if i64::try_from(size).is_err() {
        let column = Download::_download_source_size_bytes.name();

        return Err(format!("{column}: {size} is too large"));
    }

    let strings = [
        (
            Download::_download_source_subcategory.name(),
            row._download_source_subcategory.as_str(),
        ),
        (
            Download::_download_source_uploader.name(),
            row._download_source_uploader.as_deref().unwrap_or_default(),
        ),
    ];
    for (column, text) in strings {
        if text.chars().count() > MAX_STRING_LENGTH {
            return Err(format!("{column}: longer than {MAX_STRING_LENGTH} characters"));
        }
    }

    Ok(())
}
