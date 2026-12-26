use std::fs::File;
use std::path::Path;

use csv::{ByteRecord, Reader, ReaderBuilder};
use flate2::read::MultiGzDecoder;

use super::ImdbError;

const NULL: &[u8] = b"\\N";
const MAX_TCONST_DIGITS: usize = 8;

pub(super) type TsvReader = Reader<MultiGzDecoder<File>>;

/// A line that can't be trusted, which is counted and skipped.
pub(super) struct Malformed;

/// Open a gzipped IMDb dataset, and check that its columns are the ones expected.
pub(super) fn open(path: &Path, file: &'static str, columns: &[&str]) -> Result<TsvReader, ImdbError> {
    // IMDb doesn't quote fields, and titles hold bare `"`s...
    let mut reader = ReaderBuilder::new()
        .delimiter(b'\t')
        .quoting(false)
        .flexible(true)
        .from_reader(MultiGzDecoder::new(File::open(path)?));

    let headers = reader.byte_headers()?;
    if !headers.iter().eq(columns.iter().map(|column| column.as_bytes())) {
        let found = headers
            .iter()
            .map(String::from_utf8_lossy)
            .collect::<Vec<_>>()
            .join("\t");

        return Err(ImdbError::UnexpectedHeader { file, found });
    }

    Ok(reader)
}

/// The field's text, or `None` for IMDb's `\N`. Other backslashes are part of the text.
pub(super) fn field(record: &ByteRecord, index: usize) -> Result<Option<&str>, Malformed> {
    let bytes = record.get(index).ok_or(Malformed)?;
    if bytes == NULL {
        return Ok(None);
    }

    std::str::from_utf8(bytes).map(Some).map_err(|_| Malformed)
}

/// The number of an IMDb ID, such as `2980592` for `tt2980592`.
pub(in crate::domain::catalog::services) fn tconst(id: &str) -> Option<u32> {
    let digits = id.strip_prefix("tt")?;
    if digits.is_empty() || digits.len() > MAX_TCONST_DIGITS || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    digits.parse().ok()
}
