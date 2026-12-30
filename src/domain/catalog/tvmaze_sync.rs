use std::collections::{HashMap, HashSet};

use laravel::db::{self, Json, raw, values};
use laravel::model::{Fill, create, update};
use laravel::numeric::Decimal;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, Time};

use super::services::tvmaze::{self, ShowDetails, TvmazeClient};
use super::{
    Airing, Episode, Title, TvSeason, TvShow, TvShowKind, TvmazeChannel, TvmazeCountry, TvmazeImage, TvmazeSchedule,
    TvmazeStats, show_score,
};

/// How many episodes are saved in one statement, which can bind 65,535 values.
const BATCH_SIZE: usize = 1_000;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("TVmaze has no show {id}")]
    ShowNotFound { id: u32 },

    #[error("The catalog leaves out {show_type} shows, so {name} (TVmaze show {id}) can't be saved")]
    ShowLeftOut { id: u32, name: String, show_type: String },

    #[error("TVmaze returned more than one season {number} for {name} (TVmaze show {id})")]
    DuplicateSeason { id: u32, name: String, number: u32 },

    #[error(
        "{name} (TVmaze show {id}) can't be saved with TVDB ID {tvdb_id}, because {other_name} (TVmaze show {other_id}) \
         already has it"
    )]
    TvdbIdTaken {
        id: u32,
        name: String,
        tvdb_id: u32,
        other_id: u32,
        other_name: String,
    },
}

/// Fetch a show from TVmaze and save it with its title, seasons and episodes.
pub async fn sync_show(tvmaze: &TvmazeClient, id: u32) -> laravel::Result<TvShow> {
    let details = tvmaze.show(id).await?.ok_or(SyncError::ShowNotFound { id })?;
    if !details.show.is_kept() {
        return Err(SyncError::ShowLeftOut {
            id,
            name: details.show.name,
            show_type: details.show.show_type,
        }
        .into());
    }

    save(details).await
}

/// Bring the catalog's copy of a show in line with TVmaze's, in one transaction. The caller checks that the show is of
/// a type the catalog keeps.
pub async fn save(details: ShowDetails) -> laravel::Result<TvShow> {
    let ShowDetails {
        show: incoming,
        seasons,
        episodes,
    } = details;
    check_season_numbers(&incoming, &seasons)?;

    db::transaction(async |_| {
        let existing = TvShow::query()
            .filter(TvShow::tvmaze_id.eq(incoming.id))
            .lock_for_update()
            .first()
            .await?;
        check_tvdb_id(&incoming).await?;
        let imdb_id = incoming.externals.imdb_id();
        let row = ShowRow::from(incoming);
        let mut show = match existing {
            Some(mut show) => {
                update!(show { ..row }).await?;
                show
            }
            None => create!(TvShow { ..row }).await?,
        };
        save_title(&mut show, imdb_id).await?;
        save_seasons(&show, seasons).await?;
        save_episodes(&show, episodes).await?;

        Ok(show)
    })
    .await
}

fn check_season_numbers(show: &tvmaze::Show, seasons: &[tvmaze::Season]) -> Result<(), SyncError> {
    let mut numbers = HashSet::new();
    match seasons.iter().find(|season| !numbers.insert(season.number)) {
        Some(duplicate) => Err(SyncError::DuplicateSeason {
            id: show.id,
            name: show.name.clone(),
            number: duplicate.number,
        }),
        None => Ok(()),
    }
}

async fn check_tvdb_id(show: &tvmaze::Show) -> laravel::Result<()> {
    let Some(tvdb_id) = show.externals.thetvdb else {
        return Ok(());
    };
    let other = TvShow::query()
        .filter(TvShow::tvdb_id.eq(tvdb_id) & TvShow::tvmaze_id.ne(show.id))
        .first()
        .await?;

    match other {
        Some(other) => Err(SyncError::TvdbIdTaken {
            id: show.id,
            name: show.name.clone(),
            tvdb_id,
            other_id: other.tvmaze_id,
            other_name: other._tvmaze_name,
        }
        .into()),
        None => Ok(()),
    }
}

/// Save the show's title and score, given the IMDb ID that TVmaze has for it.
async fn save_title(show: &mut TvShow, tvmaze_imdb_id: Option<u32>) -> laravel::Result<()> {
    let year = laravel::now().year();
    let tvmaze = TvmazeStats {
        weight: show._tvmaze_weight,
        premiered: show._tvmaze_premiered,
        ended: show._tvmaze_ended,
    };

    let Some(mut title) = show.title().lock_for_update().first().await? else {
        create!(Title {
            titleable: &*show,
            imdb_id: available_imdb_id(show, tvmaze_imdb_id).await?,
            score: show_score(None, None, None, None, tvmaze, year),
        })
        .await?;

        return Ok(());
    };

    let imdb_id = match tvmaze_imdb_id {
        Some(_) if tvmaze_imdb_id != title.imdb_id => available_imdb_id(show, tvmaze_imdb_id).await?,
        _ => title.imdb_id,
    };
    if imdb_id != title.imdb_id {
        // These describe the old ID, and the next IMDb import fills them in for the new one...
        update!(show {
            kind: None::<TvShowKind>
        })
        .await?;
        update!(title {
            imdb_id,
            _imdb_average_rating: None::<Decimal>,
            _imdb_num_votes: None::<u32>,
            _imdb_start_year: None::<i16>,
            _imdb_end_year: None::<i16>,
        })
        .await?;
    }

    let score = show_score(
        title._imdb_num_votes,
        title._imdb_average_rating.as_ref(),
        title._imdb_start_year,
        title._imdb_end_year,
        tvmaze,
        year,
    );
    update!(title { score }).await?;

    Ok(())
}

/// The IMDb ID, or `None` if another title already has it.
async fn available_imdb_id(show: &TvShow, imdb_id: Option<u32>) -> laravel::Result<Option<u32>> {
    let Some(id) = imdb_id else {
        return Ok(None);
    };
    if Title::query().filter(Title::imdb_id.eq(id)).exists().await? {
        tracing::warn!(
            tvmaze_id = show.tvmaze_id,
            imdb_id = id,
            "Another title already has this show's IMDb ID"
        );

        return Ok(None);
    }

    Ok(Some(id))
}

/// Make the show's seasons match `seasons`, taking over any that are stored under another show.
async fn save_seasons(show: &TvShow, seasons: Vec<tvmaze::Season>) -> laravel::Result<()> {
    let ids = seasons.iter().map(|season| season.id).collect::<Vec<_>>();
    show.seasons()
        .filter(TvSeason::tvmaze_id.is_not_in(&ids))
        .delete()
        .await?;
    let mut existing = TvSeason::query()
        .filter(TvSeason::tvmaze_id.is_in(&ids))
        .lock_for_update()
        .get()
        .await?
        .into_iter()
        .map(|season| (season.tvmaze_id, season))
        .collect::<HashMap<_, _>>();

    let (mut renumbered, mut new) = (Vec::new(), Vec::new());
    for season in seasons {
        let row = SeasonRow::new(show, season);
        match existing.remove(&row.tvmaze_id) {
            Some(mut season) if season.tv_show_id == row.tv_show_id && season._tvmaze_number == row._tvmaze_number => {
                update!(season { ..row }).await?;
            }
            Some(season) => renumbered.push((season.id, row)),
            None => new.push(row),
        }
    }

    // Seasons can swap numbers, and Postgres checks that they're unique after each row, so move them out of the way...
    let renumbered_ids = renumbered.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    TvSeason::query()
        .filter(TvSeason::id.is_in(renumbered_ids))
        .update_values(values! { _tvmaze_number: raw!("-_tvmaze_number - 1") })
        .await?;
    for (id, row) in renumbered {
        update!(TvSeason::query().filter(TvSeason::id.eq(id)) { ..row }).await?;
    }
    TvSeason::insert(new).await?;

    Ok(())
}

/// Make the show's episodes match the ones kept from `episodes`, taking over any that are stored under another show.
///
/// The seasons have to be saved first, because an episode airs on its season's channels.
async fn save_episodes(show: &TvShow, episodes: Vec<tvmaze::Episode>) -> laravel::Result<()> {
    let episodes = episodes
        .into_iter()
        .filter(tvmaze::Episode::is_kept)
        .collect::<Vec<_>>();
    let ids = episodes.iter().map(|episode| episode.id).collect::<Vec<_>>();
    show.episodes()
        .filter(Episode::tvmaze_id.is_not_in(&ids))
        .delete()
        .await?;
    let mut existing = Episode::query()
        .filter(Episode::tvmaze_id.is_in(&ids))
        .order_by(Episode::id.asc())
        .lock_for_update()
        .get()
        .await?
        .into_iter()
        .map(|episode| (episode.tvmaze_id, episode))
        .collect::<HashMap<_, _>>();
    let seasons = show
        .seasons()
        .get()
        .await?
        .into_iter()
        .map(|season| (season._tvmaze_number, season))
        .collect::<HashMap<_, _>>();

    let mut new = Vec::new();
    for episode in episodes {
        let season = seasons.get(&episode.season);
        let row = EpisodeRow::new(show, season, episode);
        match existing.remove(&row.tvmaze_id) {
            Some(mut episode) => update!(episode { ..row }).await?,
            None => new.push(row),
        }
    }

    let mut new = new.into_iter().peekable();
    while new.peek().is_some() {
        Episode::insert(new.by_ref().take(BATCH_SIZE)).await?;
    }

    Ok(())
}

#[derive(Fill)]
#[fills(TvShow)]
struct ShowRow {
    tvmaze_id: u32,
    tvdb_id: Option<u32>,
    _tvmaze_name: String,
    _tvmaze_type: String,
    _tvmaze_status: String,
    _tvmaze_language: Option<String>,
    _tvmaze_genres: Json<Vec<String>>,
    _tvmaze_premiered: Option<Date>,
    _tvmaze_ended: Option<Date>,
    _tvmaze_runtime: Option<u32>,
    _tvmaze_average_runtime: Option<u32>,
    _tvmaze_schedule: TvmazeSchedule,
    _tvmaze_network: Option<TvmazeChannel>,
    _tvmaze_web_channel: Option<TvmazeChannel>,
    _tvmaze_image: Option<TvmazeImage>,
    _tvmaze_summary: Option<String>,
    _tvmaze_weight: u32,
    _tvmaze_url: String,
    _tvmaze_updated: Timestamp,
}

impl From<tvmaze::Show> for ShowRow {
    fn from(show: tvmaze::Show) -> Self {
        Self {
            tvmaze_id: show.id,
            tvdb_id: show.externals.thetvdb,
            _tvmaze_name: show.name,
            _tvmaze_type: show.show_type,
            _tvmaze_status: show.status,
            _tvmaze_language: show.language,
            _tvmaze_genres: Json(show.genres),
            _tvmaze_premiered: show.premiered,
            _tvmaze_ended: show.ended,
            _tvmaze_runtime: show.runtime,
            _tvmaze_average_runtime: show.average_runtime,
            _tvmaze_schedule: show.schedule.into(),
            _tvmaze_network: show.network.map(Into::into),
            _tvmaze_web_channel: show.web_channel.map(Into::into),
            _tvmaze_image: show.image.map(Into::into),
            _tvmaze_summary: show.summary,
            _tvmaze_weight: show.weight,
            _tvmaze_url: show.url,
            _tvmaze_updated: show.updated,
        }
    }
}

#[derive(Fill)]
#[fills(TvSeason)]
struct SeasonRow {
    tvmaze_id: u32,
    tv_show_id: u64,
    _tvmaze_number: u32,
    _tvmaze_network: Option<TvmazeChannel>,
    _tvmaze_web_channel: Option<TvmazeChannel>,
}

impl SeasonRow {
    fn new(show: &TvShow, season: tvmaze::Season) -> Self {
        Self {
            tvmaze_id: season.id,
            tv_show_id: show.id,
            _tvmaze_number: season.number,
            _tvmaze_network: season.network.map(Into::into),
            _tvmaze_web_channel: season.web_channel.map(Into::into),
        }
    }
}

#[derive(Fill)]
#[fills(Episode)]
struct EpisodeRow {
    tvmaze_id: u32,
    tv_show_id: u64,
    _tvmaze_name: String,
    _tvmaze_url: String,
    _tvmaze_season: u32,
    _tvmaze_number: Option<u32>,
    _tvmaze_type: String,
    _tvmaze_airdate: Option<Date>,
    _tvmaze_airtime: Option<Time>,
    _tvmaze_airstamp: Option<Timestamp>,
    _tvmaze_runtime: Option<u32>,
    _tvmaze_summary: Option<String>,
    _tvmaze_image: Option<TvmazeImage>,
    airs_at: Option<Timestamp>,
}

impl EpisodeRow {
    fn new(show: &TvShow, season: Option<&TvSeason>, episode: tvmaze::Episode) -> Self {
        let airing = Airing::new(episode.airdate, episode.airtime, episode.airstamp, show, season);

        Self {
            tvmaze_id: episode.id,
            tv_show_id: show.id,
            _tvmaze_name: episode.name,
            _tvmaze_url: episode.url,
            _tvmaze_season: episode.season,
            _tvmaze_number: episode.number,
            _tvmaze_type: episode.episode_type,
            _tvmaze_airdate: episode.airdate,
            _tvmaze_airtime: episode.airtime,
            _tvmaze_airstamp: episode.airstamp,
            _tvmaze_runtime: episode.runtime,
            _tvmaze_summary: episode.summary,
            _tvmaze_image: episode.image.map(Into::into),
            airs_at: airing.airs_at(),
        }
    }
}

impl From<tvmaze::Channel> for TvmazeChannel {
    fn from(channel: tvmaze::Channel) -> Self {
        Self {
            id: channel.id,
            name: channel.name,
            country: channel.country.map(Into::into),
            official_site: channel.official_site,
        }
    }
}

impl From<tvmaze::Country> for TvmazeCountry {
    fn from(country: tvmaze::Country) -> Self {
        Self {
            name: country.name,
            code: country.code,
            timezone: country.timezone,
        }
    }
}

impl From<tvmaze::Schedule> for TvmazeSchedule {
    fn from(schedule: tvmaze::Schedule) -> Self {
        Self {
            time: schedule.time,
            days: schedule.days,
        }
    }
}

impl From<tvmaze::Image> for TvmazeImage {
    fn from(image: tvmaze::Image) -> Self {
        Self {
            medium: image.medium,
            original: image.original,
        }
    }
}
