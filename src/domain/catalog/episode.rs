use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;
use laravel::time::civil::{Date, Time, date, time};

use super::{TvSeason, TvShow, TvmazeImage};

#[model]
pub struct Episode {
    pub id: u64,
    pub tvmaze_id: u32,
    pub tv_show_id: u64,
    pub _tvmaze_name: String,
    pub _tvmaze_url: String,
    pub _tvmaze_season: u32,
    /// `None` for specials.
    pub _tvmaze_number: Option<u32>,
    pub _tvmaze_type: String,
    pub _tvmaze_airdate: Option<Date>,
    pub _tvmaze_airtime: Option<Time>,
    /// A made-up noon UTC when the episode has no airtime, so read `airs_at` instead.
    pub _tvmaze_airstamp: Option<Timestamp>,
    pub _tvmaze_runtime: Option<u32>,
    pub _tvmaze_summary: Option<String>,
    pub _tvmaze_image: Option<TvmazeImage>,
    /// When the episode airs, or `None` if only its date is known.
    pub airs_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub tv_show: BelongsTo<TvShow>,
}

impl Episode {
    /// The season with this episode's show and season number, or `None` if TVmaze has no such season.
    pub async fn season(&self) -> laravel::Result<Option<TvSeason>> {
        TvSeason::query()
            .filter(TvSeason::tv_show_id.eq(self.tv_show_id) & TvSeason::_tvmaze_number.eq(self._tvmaze_season))
            .first()
            .await
    }
}

#[factory(Episode)]
pub struct EpisodeFactory;

impl EpisodeFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Episode> {
        let tvmaze_id = fake.unique().number(1..=99_999_999u32);
        let (airdate, airtime) = (date(2026, 1, 4), time(21, 0, 0, 0));
        let airstamp = airdate
            .to_datetime(airtime)
            .in_tz("America/New_York")
            .expect("the airtime exists in New York")
            .timestamp();

        create!(Episode {
            tv_show: TvShow::factory(),
            tvmaze_id,
            _tvmaze_name: fake.sentence(),
            _tvmaze_url: format!("https://www.tvmaze.com/episodes/{tvmaze_id}"),
            _tvmaze_season: 1u32,
            _tvmaze_number: fake.number(1..=24u32),
            _tvmaze_type: "regular",
            _tvmaze_airdate: airdate,
            _tvmaze_airtime: airtime,
            _tvmaze_airstamp: airstamp,
            _tvmaze_runtime: 60u32,
            airs_at: airstamp,
        })
    }
}
