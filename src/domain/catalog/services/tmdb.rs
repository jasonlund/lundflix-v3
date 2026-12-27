use std::collections::BTreeSet;
use std::fmt;
use std::time::{Duration, Instant};

use laravel::config::Section;
use laravel::container::singleton;
use laravel::http::StatusCode;
use laravel::http::client::{self, Backoff};
use laravel::task;
use laravel::time::civil::Date;
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Deserializer};
use tokio::sync::Mutex;

use super::imdb::tconst;
use crate::config::services::Tmdb;

const TMDB_URL: &str = "https://api.themoviedb.org/3";
const MAX_ATTEMPTS: u32 = 3;

/// 25 requests a second, under TMDB's limit of around 40.
const REQUEST_SPACING: Duration = Duration::from_millis(40);

#[derive(Debug, thiserror::Error)]
pub enum TmdbError {
    #[error("TMDB_TOKEN isn't set")]
    MissingToken,

    #[error("TMDB rejected the access token")]
    AuthenticationFailed,

    #[error("The TMDB request to {url} failed")]
    RequestFailed { url: String, source: client::Error },

    #[error("The TMDB response from {url} can't be read")]
    UnreadableResponse { url: String, source: client::Error },

    #[error("TMDB has the movie {id}, but looking it up by its IMDb ID no longer works")]
    ImdbLookupBroken { id: MovieId },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovieId {
    Imdb(u32),
    Tmdb(u32),
}

impl fmt::Display for MovieId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Imdb(id) => write!(f, "tt{id:07}"),
            Self::Tmdb(id) => write!(f, "{id}"),
        }
    }
}

/// A movie's details, with TMDB's values as it gives them, including empty strings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MovieDetails {
    pub id: u32,
    #[serde(default, deserialize_with = "imdb_id")]
    pub imdb_id: Option<u32>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub status: Option<String>,
    pub original_language: Option<String>,
    #[serde(default)]
    pub origin_country: Vec<String>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub belongs_to_collection: Option<Collection>,
    /// Required, so a response without them can't pass for a movie that has none.
    #[serde(deserialize_with = "release_dates")]
    pub release_dates: Vec<ReleaseDate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Collection {
    pub id: u32,
    pub name: String,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseDate {
    pub country: String,
    /// TMDB's release type, from `1` for a premiere to `6` for TV. A digital release is `4`.
    pub kind: u8,
    pub date: Date,
    pub certification: Option<String>,
    pub note: Option<String>,
    pub language: Option<String>,
}

pub struct TmdbClient {
    token: Option<String>,
    next_request_at: Mutex<Instant>,
}

#[singleton]
async fn tmdb_client(config: Section<Tmdb>) -> laravel::Result<TmdbClient> {
    Ok(TmdbClient::new(config.token.as_deref()))
}

impl TmdbClient {
    /// Without a token, every call fails with [`TmdbError::MissingToken`].
    pub fn new(token: Option<&str>) -> Self {
        Self {
            token: token.map(str::to_owned),
            next_request_at: Mutex::new(Instant::now()),
        }
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    /// Fetch a movie's details and release dates, or `None` if TMDB doesn't have the movie.
    ///
    /// Looking a movie up by its IMDb ID works, but TMDB [doesn't document or guarantee it][staff post]. A broken
    /// lookup could answer `404` for every movie, so one that isn't found is checked against the documented
    /// [`/find/{imdb_id}`][find]. If that has the movie, this fails with [`TmdbError::ImdbLookupBroken`], and the
    /// fix is to use `/find` first, then request the details by TMDB ID.
    ///
    /// [staff post]: https://www.themoviedb.org/talk/51b60cc7760ee359996bcaa7
    /// [find]: https://developer.themoviedb.org/reference/find-by-id
    pub async fn movie(&self, id: MovieId) -> Result<Option<MovieDetails>, TmdbError> {
        let result = self
            .get(&format!("/movie/{id}"), &[("append_to_response", "release_dates")])
            .await;

        match result {
            Err(TmdbError::RequestFailed {
                source: client::Error::Status(response),
                ..
            }) if response.status() == StatusCode::NOT_FOUND => {
                if matches!(id, MovieId::Imdb(_)) && self.can_find(id).await? {
                    return Err(TmdbError::ImdbLookupBroken { id });
                }

                Ok(None)
            }
            result => result.map(Some),
        }
    }

    /// Whether TMDB's documented search by IMDb ID has a movie.
    async fn can_find(&self, id: MovieId) -> Result<bool, TmdbError> {
        let found: Found = self
            .get(&format!("/find/{id}"), &[("external_source", "imdb_id")])
            .await?;

        Ok(!found.movie_results.is_empty())
    }

    /// Fetch the TMDB IDs of the movies that changed on a day, leaving out adult ones.
    ///
    /// If any page fails, the whole call does.
    ///
    /// TMDB caches these lists for hours, so a day read soon after it ends can lack its last changes.
    pub async fn changed_movies(&self, date: Date) -> Result<BTreeSet<u32>, TmdbError> {
        let date = date.to_string();
        let mut ids = BTreeSet::new();
        let mut page = 1;

        loop {
            let changes: Changes = self
                .get(
                    "/movie/changes",
                    &[
                        ("start_date", date.as_str()),
                        ("end_date", date.as_str()),
                        ("page", page.to_string().as_str()),
                    ],
                )
                .await?;

            // TMDB leaves some movies' `adult` null, and those are kept...
            ids.extend(
                changes
                    .results
                    .iter()
                    .filter(|movie| movie.adult != Some(true))
                    .map(|movie| movie.id),
            );

            if page >= changes.total_pages {
                return Ok(ids);
            }
            page += 1;
        }
    }

    /// Reserve the next start time and wait for it, so requests start evenly spaced but can overlap.
    async fn wait_for_turn(&self) {
        let now = Instant::now();
        let starts_at = {
            let mut next_request_at = self.next_request_at.lock().await;
            let starts_at = now.max(*next_request_at);
            *next_request_at = starts_at + REQUEST_SPACING;

            starts_at
        };

        task::sleep(starts_at - now).await;
    }

    /// Failed connections, `429`s and `5xx`s are retried.
    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T, TmdbError> {
        let token = self.token.as_deref().ok_or(TmdbError::MissingToken)?;
        let url = format!("{TMDB_URL}{path}");
        self.wait_for_turn().await;

        let response = client::get(&url)
            .token(token)
            .accept_json()
            .query(query)
            .retry(MAX_ATTEMPTS, Backoff::exponential(1.seconds()))
            .retry_when(|error, _| is_temporary(error))
            .ensure_successful()
            .await;

        match response {
            Ok(response) => response
                .json()
                .map_err(|source| TmdbError::UnreadableResponse { url, source }),
            Err(client::Error::Status(response)) if response.status() == StatusCode::UNAUTHORIZED => {
                Err(TmdbError::AuthenticationFailed)
            }
            Err(source) => Err(TmdbError::RequestFailed { url, source }),
        }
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

fn imdb_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u32>, D::Error> {
    let id = Option::<String>::deserialize(deserializer)?;

    Ok(id.as_deref().and_then(tconst))
}

fn release_dates<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<ReleaseDate>, D::Error> {
    let countries = Countries::deserialize(deserializer)?.results;

    Ok(countries
        .into_iter()
        .flat_map(|Country { country, release_dates }| {
            release_dates.into_iter().map(move |release| ReleaseDate {
                country: country.clone(),
                kind: release.kind,
                date: release.release_date.to_zoned_datetime(TimeZone::UTC).date(),
                certification: release.certification,
                note: release.note,
                language: release.language,
            })
        })
        .collect())
}

#[derive(Deserialize)]
struct Countries {
    results: Vec<Country>,
}

#[derive(Deserialize)]
struct Country {
    #[serde(rename = "iso_3166_1")]
    country: String,
    release_dates: Vec<Release>,
}

#[derive(Deserialize)]
struct Release {
    #[serde(rename = "type")]
    kind: u8,
    /// Midnight UTC on the day of the release.
    release_date: Timestamp,
    certification: Option<String>,
    note: Option<String>,
    #[serde(rename = "iso_639_1")]
    language: Option<String>,
}

#[derive(Deserialize)]
struct Found {
    movie_results: Vec<IgnoredAny>,
}

#[derive(Deserialize)]
struct Changes {
    results: Vec<ChangedMovie>,
    total_pages: u32,
}

#[derive(Deserialize)]
struct ChangedMovie {
    id: u32,
    adult: Option<bool>,
}
