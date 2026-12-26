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
    pub kind: Option<TvShowKind>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[morph_one(Title::titleable)]
    pub title: MorphOne<Title>,
}

#[factory(TvShow)]
pub struct TvShowFactory;

impl TvShowFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<TvShow> {
        create!(TvShow {})
    }
}
