use laravel::db::{self, Json};
use laravel::model::{Faker, HasMany, IntoCreate, MorphOne, create, factory, model};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, Time, time};
use serde::{Deserialize, Serialize};

use super::{Episode, Title, TvSeason};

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
    pub tvmaze_id: u32,
    pub tvdb_id: Option<u32>,
    pub _tvmaze_name: String,
    pub _tvmaze_type: String,
    pub _tvmaze_status: String,
    pub _tvmaze_language: Option<String>,
    pub _tvmaze_genres: Json<Vec<String>>,
    pub _tvmaze_premiered: Option<Date>,
    pub _tvmaze_ended: Option<Date>,
    pub _tvmaze_runtime: Option<u32>,
    pub _tvmaze_average_runtime: Option<u32>,
    pub _tvmaze_schedule: TvmazeSchedule,
    pub _tvmaze_network: Option<TvmazeChannel>,
    pub _tvmaze_web_channel: Option<TvmazeChannel>,
    pub _tvmaze_image: Option<TvmazeImage>,
    pub _tvmaze_summary: Option<String>,
    pub _tvmaze_weight: u32,
    pub _tvmaze_url: String,
    pub _tvmaze_updated: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[morph_one(Title::titleable)]
    pub title: MorphOne<Title>,
    #[has_many]
    pub seasons: HasMany<TvSeason>,
    #[has_many]
    pub episodes: HasMany<Episode>,
}

/// A TV network or a streaming service.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, db::Json)]
#[serde(rename_all = "camelCase")]
pub struct TvmazeChannel {
    pub id: u32,
    pub name: String,
    pub country: Option<TvmazeCountry>,
    pub official_site: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TvmazeCountry {
    pub name: String,
    pub code: String,
    pub timezone: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, db::Json)]
pub struct TvmazeSchedule {
    pub time: Option<Time>,
    pub days: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, db::Json)]
pub struct TvmazeImage {
    pub medium: String,
    pub original: String,
}

#[factory(TvShow)]
pub struct TvShowFactory;

impl TvShowFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<TvShow> {
        let tvmaze_id = fake.unique().number(1..=99_999_999u32);
        let schedule = TvmazeSchedule {
            time: Some(time(21, 0, 0, 0)),
            days: vec!["Sunday".into()],
        };
        let network = TvmazeChannel {
            id: 8,
            name: "HBO".into(),
            country: Some(TvmazeCountry {
                name: "United States".into(),
                code: "US".into(),
                timezone: "America/New_York".into(),
            }),
            official_site: Some("https://www.hbo.com/".into()),
        };

        create!(TvShow {
            tvmaze_id,
            _tvmaze_name: fake.sentence(),
            _tvmaze_type: "Scripted",
            _tvmaze_status: "Running",
            _tvmaze_language: "English",
            _tvmaze_genres: vec![String::from("Drama")],
            _tvmaze_runtime: 60u32,
            _tvmaze_average_runtime: 60u32,
            _tvmaze_schedule: schedule,
            _tvmaze_network: network,
            _tvmaze_weight: fake.number(0..=100u32),
            _tvmaze_url: format!("https://www.tvmaze.com/shows/{tvmaze_id}"),
            _tvmaze_updated: fake.past(30.days()),
        })
    }
}
