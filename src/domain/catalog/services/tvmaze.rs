use std::collections::HashMap;
use std::fmt::Display;
use std::str::FromStr;
use std::time::{Duration, Instant};

use laravel::container::singleton;
use laravel::http::StatusCode;
use laravel::http::client::{self, Backoff};
use laravel::prelude::*;
use laravel::task;
use laravel::time::fmt::serde::timestamp;
use laravel::time::{Timestamp, civil};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use tokio::sync::Mutex;

use super::imdb;

const TVMAZE_URL: &str = "https://api.tvmaze.com";
const MAX_ATTEMPTS: u32 = 3;

/// TVmaze allows 20 requests every 10 seconds. This sends about 18, which leaves room for retries.
const REQUEST_INTERVAL: Duration = Duration::from_millis(550);

/// The types of show the catalog keeps, as TVmaze names them.
pub const KEPT_SHOW_TYPES: [&str; 9] = [
    "Scripted",
    "Documentary",
    "Reality",
    "Animation",
    "Variety",
    "Talk Show",
    "Game Show",
    "Panel Show",
    "Award Show",
];

const LEFT_OUT_SHOW_TYPES: [&str; 2] = ["News", "Sports"];

/// The types of episode the catalog keeps, as TVmaze names them.
pub const KEPT_EPISODE_TYPES: [&str; 2] = ["regular", "significant_special"];

const LEFT_OUT_EPISODE_TYPES: [&str; 1] = ["insignificant_special"];

#[derive(Debug, thiserror::Error)]
pub enum TvmazeError {
    #[error("The TVmaze request to {url} failed")]
    RequestFailed { url: String, source: client::Error },

    #[error("TVmaze returned details from {url} that can't be read")]
    Unreadable { url: String, source: client::Error },
}

/// A show as the index lists it, with only what's needed to decide whether to fetch the rest.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct IndexedShow {
    pub id: u32,
    #[serde(rename = "type")]
    pub show_type: String,
    #[serde(with = "timestamp::second::required")]
    pub updated: Timestamp,
}

impl IndexedShow {
    pub fn is_kept(&self) -> bool {
        is_kept_type(&self.show_type)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "ShowWithEmbeds")]
pub struct ShowDetails {
    pub show: Show,
    pub seasons: Vec<Season>,
    /// These include specials, which have no number.
    pub episodes: Vec<Episode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Show {
    pub id: u32,
    pub url: String,
    pub name: String,
    #[serde(rename = "type")]
    pub show_type: String,
    pub language: Option<String>,
    pub genres: Vec<String>,
    pub status: String,
    pub runtime: Option<u32>,
    pub average_runtime: Option<u32>,
    #[serde(deserialize_with = "empty_as_none")]
    pub premiered: Option<civil::Date>,
    #[serde(deserialize_with = "empty_as_none")]
    pub ended: Option<civil::Date>,
    pub schedule: Schedule,
    pub weight: u32,
    pub network: Option<Channel>,
    pub web_channel: Option<Channel>,
    pub externals: Externals,
    pub image: Option<Image>,
    pub summary: Option<String>,
    #[serde(with = "timestamp::second::required")]
    pub updated: Timestamp,
}

impl Show {
    pub fn is_kept(&self) -> bool {
        is_kept_type(&self.show_type)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Season {
    pub id: u32,
    pub number: u32,
    pub network: Option<Channel>,
    pub web_channel: Option<Channel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Episode {
    pub id: u32,
    pub url: String,
    pub name: String,
    pub season: u32,
    pub number: Option<u32>,
    #[serde(rename = "type")]
    pub episode_type: String,
    #[serde(deserialize_with = "empty_as_none")]
    pub airdate: Option<civil::Date>,
    #[serde(deserialize_with = "empty_as_none")]
    pub airtime: Option<civil::Time>,
    /// TVmaze makes up a time of noon UTC when the episode has no `airtime`.
    #[serde(deserialize_with = "empty_as_none")]
    pub airstamp: Option<Timestamp>,
    pub runtime: Option<u32>,
    pub image: Option<Image>,
    pub summary: Option<String>,
}

impl Episode {
    pub fn is_kept(&self) -> bool {
        KEPT_EPISODE_TYPES.contains(&self.episode_type.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Schedule {
    #[serde(deserialize_with = "empty_as_none")]
    pub time: Option<civil::Time>,
    pub days: Vec<String>,
}

/// A TV network or a streaming service.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: u32,
    pub name: String,
    pub country: Option<Country>,
    pub official_site: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Country {
    pub name: String,
    pub code: String,
    pub timezone: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Externals {
    pub thetvdb: Option<u32>,
    pub imdb: Option<String>,
}

impl Externals {
    /// The number of the show's IMDb ID, or `None` if it's missing or malformed.
    pub fn imdb_id(&self) -> Option<u32> {
        let imdb = self.imdb.as_deref()?;
        let id = imdb::tconst(imdb);
        if id.is_none() {
            tracing::warn!(imdb, "TVmaze returned a malformed IMDb ID");
        }

        id
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Image {
    pub medium: String,
    pub original: String,
}

#[derive(Default)]
pub struct TvmazeClient {
    last_request_at: Mutex<Option<Instant>>,
}

#[singleton]
async fn tvmaze_client() -> laravel::Result<TvmazeClient> {
    Ok(TvmazeClient::default())
}

impl TvmazeClient {
    /// Fetch one page of the show index, counting from 0, or `None` after the last page.
    ///
    /// Shows of every type are returned, including those the catalog leaves out.
    pub async fn shows(&self, page: u32) -> Result<Option<Vec<IndexedShow>>, TvmazeError> {
        let shows: Option<Vec<IndexedShow>> =
            missing_as_none(self.get(format!("{TVMAZE_URL}/shows?page={page}"), &[]).await)?;

        for show in shows.iter().flatten() {
            warn_of_unknown_type(show.id, &show.show_type);
        }

        Ok(shows)
    }

    /// Fetch when each show last changed, by the show's ID.
    pub async fn updates(&self) -> Result<HashMap<u32, Timestamp>, TvmazeError> {
        let updates: HashMap<u32, Updated> = self.get(format!("{TVMAZE_URL}/updates/shows"), &[]).await?;

        Ok(updates.into_iter().map(|(id, Updated(at))| (id, at)).collect())
    }

    /// Fetch a show with all its seasons and episodes, or `None` if TVmaze has no such show.
    pub async fn show(&self, id: u32) -> Result<Option<ShowDetails>, TvmazeError> {
        let embeds = [("embed[]", "seasons"), ("embed[]", "episodeswithspecials")];
        let details: Option<ShowDetails> =
            missing_as_none(self.get(format!("{TVMAZE_URL}/shows/{id}"), &embeds).await)?;

        if let Some(ShowDetails { show, episodes, .. }) = &details {
            warn_of_unknown_type(show.id, &show.show_type);
            for episode in episodes {
                warn_of_unknown_episode_type(episode);
            }
        }

        Ok(details)
    }

    /// Failed connections, `429`s and `5xx`s are retried.
    async fn get<T: DeserializeOwned>(&self, url: String, query: &[(&str, &str)]) -> Result<T, TvmazeError> {
        self.wait_for_turn().await;

        let result = client::get(&url)
            .accept_json()
            .query(query)
            .retry(MAX_ATTEMPTS, Backoff::exponential(1.seconds()))
            .retry_when(|error, _| is_temporary(error))
            .ensure_successful()
            .await;

        match result {
            Ok(response) => response
                .json()
                .map_err(|source| TvmazeError::Unreadable { url, source }),
            Err(source) => Err(TvmazeError::RequestFailed { url, source }),
        }
    }

    async fn wait_for_turn(&self) {
        // Holding the lock while sleeping makes concurrent requests queue up behind this one...
        let mut last_request_at = self.last_request_at.lock().await;

        if let Some(last_request_at) = *last_request_at {
            task::sleep(REQUEST_INTERVAL.saturating_sub(last_request_at.elapsed())).await;
        }

        *last_request_at = Some(Instant::now());
    }
}

/// Only a `404` means something is missing, so an outage can't look like a removed show.
fn missing_as_none<T>(result: Result<T, TvmazeError>) -> Result<Option<T>, TvmazeError> {
    match result {
        Err(TvmazeError::RequestFailed {
            source: client::Error::Status(response),
            ..
        }) if response.status() == StatusCode::NOT_FOUND => Ok(None),
        result => result.map(Some),
    }
}

fn is_temporary(error: &client::Error) -> bool {
    match error {
        client::Error::Connection(_) => true,
        client::Error::Status(response) => {
            response.status() == StatusCode::TOO_MANY_REQUESTS || response.status().is_server_error()
        }
        _ => false,
    }
}

fn is_kept_type(show_type: &str) -> bool {
    KEPT_SHOW_TYPES.contains(&show_type)
}

fn warn_of_unknown_type(show_id: u32, show_type: &str) {
    if !is_kept_type(show_type) && !LEFT_OUT_SHOW_TYPES.contains(&show_type) {
        tracing::warn!(show_id, show_type, "TVmaze returned an unknown show type");
    }
}

fn warn_of_unknown_episode_type(episode: &Episode) {
    let episode_type = episode.episode_type.as_str();
    if !episode.is_kept() && !LEFT_OUT_EPISODE_TYPES.contains(&episode_type) {
        tracing::warn!(
            episode_id = episode.id,
            episode_type,
            "TVmaze returned an unknown episode type"
        );
    }
}

/// TVmaze gives some missing dates and times as `""` and others as `null`.
fn empty_as_none<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr<Err: Display>,
{
    let value = Option::<String>::deserialize(deserializer)?;

    value
        .filter(|value| !value.is_empty())
        .map(|value| value.parse().map_err(serde::de::Error::custom))
        .transpose()
}

#[derive(Deserialize)]
struct Updated(#[serde(with = "timestamp::second::required")] Timestamp);

#[derive(Deserialize)]
struct ShowWithEmbeds {
    #[serde(flatten)]
    show: Show,
    #[serde(rename = "_embedded")]
    embeds: Embeds,
}

#[derive(Deserialize)]
struct Embeds {
    seasons: Vec<Season>,
    #[serde(rename = "episodeswithspecials")]
    episodes: Vec<Episode>,
}

impl From<ShowWithEmbeds> for ShowDetails {
    fn from(ShowWithEmbeds { show, embeds }: ShowWithEmbeds) -> Self {
        Self {
            show,
            seasons: embeds.seasons,
            episodes: embeds.episodes,
        }
    }
}
