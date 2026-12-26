use laravel::db::{self, Json};
use laravel::model::{Faker, IntoCreate, MorphOne, create, factory, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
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
    pub tmdb_id: Option<u32>,
    pub tmdb_checked_at: Option<Timestamp>,
    pub tmdb_fetched_at: Option<Timestamp>,
    pub _tmdb_overview: Option<String>,
    pub _tmdb_tagline: Option<String>,
    pub _tmdb_status: Option<String>,
    pub _tmdb_original_language: Option<String>,
    pub _tmdb_origin_country: Option<Json<Vec<String>>>,
    pub _tmdb_poster_path: Option<String>,
    pub _tmdb_backdrop_path: Option<String>,
    pub _tmdb_belongs_to_collection: Option<TmdbCollection>,
    /// `None` until TMDB is fetched, and empty when TMDB has no release dates.
    pub _tmdb_release_dates: Option<Json<Vec<TmdbCountryReleases>>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[morph_one(Title::titleable)]
    pub title: MorphOne<Title>,
}

impl Movie {
    /// The earliest US digital release date.
    pub fn digital_release_date(&self) -> Option<Date> {
        self._tmdb_release_dates
            .iter()
            .flat_map(|countries| countries.iter())
            .filter(|country| country.iso_3166_1 == "US")
            .flat_map(|country| &country.release_dates)
            .filter(|release| release.release_type == TmdbRelease::DIGITAL)
            .map(|release| release.release_date)
            .min()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, db::Json)]
pub struct TmdbCollection {
    pub id: u32,
    pub name: String,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TmdbCountryReleases {
    pub iso_3166_1: String,
    pub release_dates: Vec<TmdbRelease>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TmdbRelease {
    pub release_date: Date,
    /// 1 is a premiere, 2 limited theatrical, 3 theatrical, 4 digital, 5 physical and 6 TV.
    #[serde(rename = "type")]
    pub release_type: u8,
    pub certification: Option<String>,
    pub note: Option<String>,
    pub iso_639_1: Option<String>,
}

impl TmdbRelease {
    pub const DIGITAL: u8 = 4;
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
