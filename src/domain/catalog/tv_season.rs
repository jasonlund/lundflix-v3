use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

use super::{TvShow, TvmazeChannel};

#[model]
pub struct TvSeason {
    pub id: u64,
    pub tvmaze_id: u32,
    pub tv_show_id: u64,
    pub _tvmaze_number: u32,
    pub _tvmaze_network: Option<TvmazeChannel>,
    pub _tvmaze_web_channel: Option<TvmazeChannel>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub tv_show: BelongsTo<TvShow>,
}

#[factory(TvSeason)]
pub struct TvSeasonFactory;

impl TvSeasonFactory {
    /// Season numbers are unique within a show, so set them when giving a show several seasons.
    fn definition(fake: &mut Faker) -> impl IntoCreate<TvSeason> {
        create!(TvSeason {
            tv_show: TvShow::factory(),
            tvmaze_id: fake.unique().number(1..=99_999_999u32),
            _tvmaze_number: 1u32,
        })
    }
}
