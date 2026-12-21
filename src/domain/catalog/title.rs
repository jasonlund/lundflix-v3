use laravel::model::{Faker, IntoCreate, MorphTo, MorphType, create, factory, model, morph};
use laravel::numeric::Decimal;
use laravel::time::Timestamp;

use super::{Movie, TvShow};

#[morph]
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
    pub imdb_rating: Option<Decimal>,
    pub imdb_votes: Option<u32>,
    pub start_year: Option<i16>,
    pub end_year: Option<i16>,
    #[default]
    pub score: f64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[morph_to]
    pub titleable: MorphTo<Titleable>,
}

#[factory(Title)]
pub struct TitleFactory;

impl TitleFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Title> {
        create!(Title {
            titleable: Movie::factory(),
            imdb_id: fake.unique().number(1..=99_999_999u32),
            imdb_rating: fake.decimal(1..=9, 1),
            imdb_votes: fake.number(5..=3_000_000u32),
            start_year: fake.number(1920..=2026i16),
        })
    }
}
