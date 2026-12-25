use laravel::db::Json;
use laravel::model::{Faker, IntoCreate, MorphOne, create, factory, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use super::Title;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum MovieKind {
    Movie,
    TvMovie,
}

#[model]
pub struct Movie {
    pub id: u64,
    pub kind: MovieKind,
    pub _imdb_primary_title: String,
    pub _imdb_original_title: Option<String>,
    pub _imdb_runtime_minutes: Option<i32>,
    #[default]
    pub _imdb_genres: Json<Vec<String>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[morph_one(Title::titleable)]
    pub title: MorphOne<Title>,
}

#[factory(Movie)]
pub struct MovieFactory;

impl MovieFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Movie> {
        create!(Movie {
            kind: MovieKind::Movie,
            _imdb_primary_title: fake.sentence(),
            _imdb_runtime_minutes: fake.number(80..=180),
            _imdb_genres: vec![String::from("Drama")],
        })
    }
}
