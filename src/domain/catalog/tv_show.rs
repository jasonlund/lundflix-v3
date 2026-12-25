use laravel::db::Json;
use laravel::model::{Faker, IntoCreate, MorphOne, create, factory, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use super::Title;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum TvShowKind {
    TvSeries,
    TvMiniSeries,
}

#[model]
pub struct TvShow {
    pub id: u64,
    pub kind: TvShowKind,
    pub _imdb_primary_title: String,
    pub _imdb_original_title: Option<String>,
    #[default]
    pub _imdb_genres: Json<Vec<String>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[morph_one(Title::titleable)]
    pub title: MorphOne<Title>,
}

#[factory(TvShow)]
pub struct TvShowFactory;

impl TvShowFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<TvShow> {
        create!(TvShow {
            kind: TvShowKind::TvSeries,
            _imdb_primary_title: fake.sentence(),
            _imdb_genres: vec![String::from("Drama")],
        })
    }
}
