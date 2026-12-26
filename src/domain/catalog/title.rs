use laravel::model::{Faker, IntoCreate, MorphTo, MorphType, create, factory, model, morph};
use laravel::numeric::Decimal;
use laravel::time::Timestamp;

use super::{Movie, TvShow};

#[morph]
#[expect(
    clippy::large_enum_variant,
    reason = "a morph's variants must hold their models directly"
)]
pub enum Titleable {
    Movie(Movie),
    TvShow(TvShow),
}

#[model]
pub struct Title {
    pub id: u64,
    pub titleable_type: MorphType<Titleable>,
    pub titleable_id: u64,
    pub imdb_id: Option<u32>,
    pub _imdb_average_rating: Option<Decimal>,
    pub _imdb_num_votes: Option<u32>,
    pub _imdb_start_year: Option<i16>,
    pub _imdb_end_year: Option<i16>,
    #[default]
    pub score: f64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[morph_to]
    pub titleable: MorphTo<Titleable>,
}

const RECENCY_POINTS: f64 = 3.0;
const RECENCY_YEARS: f64 = 3.0;
const RATING_MIDPOINT: f64 = 6.5;
const RATING_WEIGHT: f64 = 0.2;

/// A title's ranking: its votes, its recency in `year`, and how far its rating sits from 6.5.
pub fn score(
    votes: Option<u32>,
    rating: Option<&Decimal>,
    start_year: Option<i16>,
    end_year: Option<i16>,
    year: i16,
) -> f64 {
    let votes = f64::from(votes.unwrap_or(0)).ln_1p();
    let recency = end_year.or(start_year).map_or(0.0, |last| {
        let age = f64::from(year.saturating_sub(last).max(0));

        RECENCY_POINTS * (1.0 - age / RECENCY_YEARS).max(0.0)
    });
    let rating = rating
        .and_then(Decimal::to_f64)
        .map_or(0.0, |rating| RATING_WEIGHT * (rating - RATING_MIDPOINT));

    votes + recency + rating
}

#[factory(Title)]
pub struct TitleFactory;

impl TitleFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Title> {
        create!(Title {
            titleable: Movie::factory(),
            imdb_id: fake.unique().number(1..=99_999_999u32),
            _imdb_average_rating: fake.decimal(1..=9, 1),
            _imdb_num_votes: fake.number(5..=3_000_000u32),
            _imdb_start_year: fake.number(1920..=2026i16),
        })
    }
}
