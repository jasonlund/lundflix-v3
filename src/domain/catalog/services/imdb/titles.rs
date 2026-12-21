use std::path::Path;

use csv::ByteRecord;

use super::ImdbError;
use super::tsv::{self, Malformed, TsvReader};

const COLUMNS: [&str; 9] = [
    "tconst",
    "titleType",
    "primaryTitle",
    "originalTitle",
    "isAdult",
    "startYear",
    "endYear",
    "runtimeMinutes",
    "genres",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleType {
    Movie,
    TvMovie,
    TvSeries,
    TvMiniSeries,
}

impl TitleType {
    fn from_imdb(title_type: &[u8]) -> Option<Self> {
        match title_type {
            b"movie" => Some(Self::Movie),
            b"tvMovie" => Some(Self::TvMovie),
            b"tvSeries" => Some(Self::TvSeries),
            b"tvMiniSeries" => Some(Self::TvMiniSeries),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleRow {
    pub tconst: u32,
    pub title_type: TitleType,
    pub primary_title: String,
    pub original_title: String,
    pub start_year: Option<i32>,
    pub end_year: Option<i32>,
    pub runtime_minutes: Option<i32>,
    /// IMDb's comma-separated list, as it appears in the file.
    pub genres: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TitleCounts {
    pub read: u64,
    pub kept: u64,
    pub malformed: u64,
    /// Years and runtimes that couldn't be read, on titles that were kept without them.
    pub invalid_values: u64,
}

/// The titles in a gzipped `title.basics.tsv.gz`, read one line at a time.
pub struct Titles {
    reader: TsvReader,
    record: ByteRecord,
    counts: TitleCounts,
}

/// Open a gzipped `title.basics.tsv.gz`, keeping only movies and series that aren't adult titles.
pub fn read(path: &Path) -> Result<Titles, ImdbError> {
    Ok(Titles {
        reader: tsv::open(path, "title.basics", &COLUMNS)?,
        record: ByteRecord::new(),
        counts: TitleCounts::default(),
    })
}

impl Titles {
    /// What has been read so far.
    pub fn counts(&self) -> TitleCounts {
        self.counts
    }
}

impl Iterator for Titles {
    /// An error means the file itself can't be read any further.
    type Item = Result<TitleRow, ImdbError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            match self.reader.read_byte_record(&mut self.record) {
                Ok(true) => {}
                Ok(false) => return None,
                Err(error) => return Some(Err(error.into())),
            }
            self.counts.read += 1;

            match parse(&self.record, &mut self.counts.invalid_values) {
                Ok(Some(row)) => {
                    self.counts.kept += 1;
                    return Some(Ok(row));
                }
                Ok(None) => {}
                Err(Malformed) => self.counts.malformed += 1,
            }
        }
    }
}

/// The title on this line, or `None` for a title the catalog leaves out.
fn parse(record: &ByteRecord, invalid_values: &mut u64) -> Result<Option<TitleRow>, Malformed> {
    if record.len() != COLUMNS.len() {
        return Err(Malformed);
    }

    let is_adult = match tsv::field(record, 4)? {
        Some("0") => false,
        Some("1") => true,
        _ => return Err(Malformed),
    };
    let Some(title_type) = TitleType::from_imdb(&record[1]) else {
        return Ok(None);
    };
    if is_adult {
        return Ok(None);
    }

    let tconst = tsv::field(record, 0)?.and_then(tsv::tconst).ok_or(Malformed)?;
    let primary_title = tsv::field(record, 2)?.ok_or(Malformed)?;
    let original_title = tsv::field(record, 3)?.ok_or(Malformed)?;
    let genres = tsv::field(record, 8)?.map(str::to_owned);

    Ok(Some(TitleRow {
        tconst,
        title_type,
        primary_title: primary_title.to_owned(),
        original_title: original_title.to_owned(),
        start_year: number(record, 5, invalid_values),
        end_year: number(record, 6, invalid_values),
        runtime_minutes: number(record, 7, invalid_values),
        genres,
    }))
}

fn number(record: &ByteRecord, index: usize, invalid_values: &mut u64) -> Option<i32> {
    let number = match tsv::field(record, index) {
        Ok(None) => return None,
        Ok(Some(text)) => text.parse().ok(),
        Err(Malformed) => None,
    };
    if number.is_none() {
        *invalid_values += 1;
    }

    number
}
