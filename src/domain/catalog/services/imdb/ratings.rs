use std::collections::HashMap;
use std::path::Path;

use csv::ByteRecord;

use super::ImdbError;
use super::tsv::{self, Malformed};

const COLUMNS: [&str; 3] = ["tconst", "averageRating", "numVotes"];
const EXPECTED_TITLES: usize = 1_700_000;

#[derive(Debug)]
pub struct Ratings {
    /// Each title's rating ×10 and number of votes, keyed by the number of its IMDb ID.
    pub titles: HashMap<u32, (u8, u32)>,
    pub malformed: u64,
}

/// Load every rating in a gzipped `title.ratings.tsv.gz`.
///
/// This blocks while it reads the whole file.
pub fn load(path: &Path) -> Result<Ratings, ImdbError> {
    let mut reader = tsv::open(path, "title.ratings", &COLUMNS)?;
    let mut record = ByteRecord::new();
    let mut ratings = Ratings {
        titles: HashMap::with_capacity(EXPECTED_TITLES),
        malformed: 0,
    };

    while reader.read_byte_record(&mut record)? {
        match parse(&record) {
            Ok((tconst, rating, votes)) => {
                ratings.titles.insert(tconst, (rating, votes));
            }
            Err(Malformed) => ratings.malformed += 1,
        }
    }

    Ok(ratings)
}

fn parse(record: &ByteRecord) -> Result<(u32, u8, u32), Malformed> {
    if record.len() != COLUMNS.len() {
        return Err(Malformed);
    }

    let tconst = tsv::field(record, 0)?.and_then(tsv::tconst).ok_or(Malformed)?;
    let rating = tsv::field(record, 1)?.and_then(rating).ok_or(Malformed)?;
    let votes = tsv::field(record, 2)?
        .and_then(|votes| votes.parse().ok())
        .ok_or(Malformed)?;

    Ok((tconst, rating, votes))
}

fn rating(text: &str) -> Option<u8> {
    let rating: f32 = text.parse().ok()?;

    (0.0..=10.0).contains(&rating).then(|| (rating * 10.0).round() as u8)
}
