use std::env::consts::OS;
use std::sync::Mutex;

use laravel::config::Section;
use laravel::container::singleton;
use laravel::http::StatusCode;
use laravel::http::client::{self, Backoff, Response};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::fmt::serde::timestamp;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::config::services::Plex;

const PLEX_URL: &str = "https://clients.plex.tv";
const PRODUCT_NAME: &str = "lundflix";
const PRODUCT_VERSION: &str = "1.0.0";
const EPISODE_TYPE: &str = "4";
const MAX_ATTEMPTS: u32 = 3;

#[derive(Debug, thiserror::Error)]
pub enum PlexError {
    #[error("Plex rejected the access token")]
    AuthenticationFailed,

    #[error("The Plex request to {url} failed")]
    RequestFailed { url: String, source: client::Error },

    #[error("Plex returned server details that can't be read")]
    UnreadableResources(#[source] serde_json::Error),

    #[error("Plex lists no relay for a server this account owns")]
    RelayUnavailable,

    #[error("Plex returned library details that can't be read")]
    UnreadableLibrary(#[source] client::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentlyAdded {
    pub movies: Vec<Movie>,
    pub episodes: Vec<Episode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Movie {
    #[serde(rename = "ratingKey")]
    pub id: String,
    pub title: String,
    #[serde(rename = "addedAt", with = "timestamp::second::required")]
    pub added_at: Timestamp,
    #[serde(rename = "Guid", default)]
    pub external_ids: ExternalIds,
    pub year: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Episode {
    #[serde(rename = "ratingKey")]
    pub id: String,
    pub title: String,
    #[serde(rename = "addedAt", with = "timestamp::second::required")]
    pub added_at: Timestamp,
    /// These identify the episode, not its show.
    #[serde(rename = "Guid", default)]
    pub external_ids: ExternalIds,
    #[serde(rename = "grandparentRatingKey")]
    pub show_id: String,
    #[serde(rename = "grandparentTitle")]
    pub show_title: String,
    /// Plex leaves this out when the show hides its seasons.
    #[serde(rename = "parentRatingKey")]
    pub season_id: Option<String>,
    #[serde(rename = "parentIndex")]
    pub season_number: Option<u32>,
    #[serde(rename = "index")]
    pub episode_number: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<Guid>", into = "Vec<Guid>")]
pub struct ExternalIds {
    pub imdb: Option<String>,
    pub tmdb: Option<String>,
    pub tvdb: Option<String>,
}

impl From<Vec<Guid>> for ExternalIds {
    fn from(guids: Vec<Guid>) -> Self {
        let mut external_ids = Self::default();

        for guid in guids {
            match guid.id.split_once("://") {
                Some(("imdb", id)) => external_ids.imdb = Some(id.to_owned()),
                Some(("tmdb", id)) => external_ids.tmdb = Some(id.to_owned()),
                Some(("tvdb", id)) => external_ids.tvdb = Some(id.to_owned()),
                _ => {}
            }
        }

        external_ids
    }
}

impl From<ExternalIds> for Vec<Guid> {
    fn from(external_ids: ExternalIds) -> Self {
        [
            ("imdb", external_ids.imdb),
            ("tmdb", external_ids.tmdb),
            ("tvdb", external_ids.tvdb),
        ]
        .into_iter()
        .filter_map(|(source, id)| {
            id.map(|id| Guid {
                id: format!("{source}://{id}"),
            })
        })
        .collect()
    }
}

pub struct PlexClient {
    client_identifier: String,
    token: String,
    relay_uri: Mutex<Option<String>>,
}

#[singleton]
async fn plex_client(config: Section<Plex>) -> laravel::Result<PlexClient> {
    Ok(PlexClient::new(&config.client_identifier, &config.token))
}

impl PlexClient {
    pub fn new(client_identifier: &str, token: &str) -> Self {
        Self {
            client_identifier: client_identifier.to_owned(),
            token: token.to_owned(),
            relay_uri: Mutex::new(None),
        }
    }

    /// Fetch the name the server's owner gave it.
    pub async fn server_name(&self) -> Result<String, PlexError> {
        let server: Server = self.get_container("/", &[], &[]).await?;

        Ok(server.friendly_name)
    }

    /// Fetch the items most recently added to every movie and show library.
    ///
    /// The limit applies to each library, and Plex never returns more than 100 items for one. Items keep Plex's
    /// order, one library after another. If any request fails, the whole call does.
    pub async fn recently_added(&self, limit: u32) -> Result<RecentlyAdded, PlexError> {
        let libraries: Libraries = self.get_container("/library/sections", &[], &[]).await?;
        let mut movies = Vec::new();
        let mut episodes = Vec::new();

        for library in libraries.directory {
            match library.kind {
                LibraryKind::Movie => movies.extend(self.recent_items(&library.key, &[], limit).await?),
                LibraryKind::Show => {
                    episodes.extend(
                        self.recent_items(&library.key, &[("type", EPISODE_TYPE)], limit)
                            .await?,
                    );
                }
                LibraryKind::Other => {}
            }
        }

        Ok(RecentlyAdded { movies, episodes })
    }

    async fn recent_items<T: DeserializeOwned>(
        &self,
        library_key: &str,
        filters: &[(&str, &str)],
        limit: u32,
    ) -> Result<Vec<T>, PlexError> {
        let path = format!("/library/sections/{library_key}/recentlyAdded");
        let query = [&[("includeGuids", "1")], filters].concat();
        let limit = limit.to_string();
        let headers = [
            ("X-Plex-Container-Start", "0"),
            ("X-Plex-Container-Size", limit.as_str()),
        ];
        let items: Items<T> = self.get_container(&path, &query, &headers).await?;

        Ok(items.metadata)
    }

    async fn get_container<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Result<T, PlexError> {
        let response = self.get(path, query, headers).await?;
        let body: Body<T> = response.json().map_err(PlexError::UnreadableLibrary)?;

        Ok(body.media_container)
    }

    /// Send a `GET` request to the server this account owns, through its Plex relay.
    ///
    /// Failed connections, `429`s and `5xx`s are retried.
    ///
    /// Every failure is an error, so no caller can mistake one for an answer. A `404` is an error too, since a
    /// missing section or show must never authorize a delete.
    pub async fn get(
        &self,
        path: &str,
        query: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Result<Response, PlexError> {
        let relay_uri = self.relay_uri().await?;
        let result = self.send(format!("{relay_uri}{path}"), query, headers).await;

        // The relay's address can change, so the next request looks it up again...
        if let Err(PlexError::RequestFailed {
            source: client::Error::Connection(_),
            ..
        }) = &result
        {
            *self.relay_uri.lock().unwrap() = None;
        }

        result
    }

    async fn relay_uri(&self) -> Result<String, PlexError> {
        let remembered = self.relay_uri.lock().unwrap().clone();
        if let Some(relay_uri) = remembered {
            return Ok(relay_uri);
        }

        let relay_uri = self.find_relay_uri().await?;
        *self.relay_uri.lock().unwrap() = Some(relay_uri.clone());

        Ok(relay_uri)
    }

    async fn find_relay_uri(&self) -> Result<String, PlexError> {
        let query = [("includeHttps", "1"), ("includeRelay", "1"), ("includeIPv6", "1")];
        let response = self.send(format!("{PLEX_URL}/api/v2/resources"), &query, &[]).await?;

        // `response.json()` would quote the body, which holds access tokens, in its error...
        let resources: Vec<Resource> =
            serde_json::from_slice(response.bytes()).map_err(PlexError::UnreadableResources)?;

        resources
            .into_iter()
            .filter(Resource::is_owned_server)
            .flat_map(|server| server.connections)
            .find(|connection| connection.relay)
            .map(|connection| connection.uri)
            .ok_or(PlexError::RelayUnavailable)
    }

    async fn send(&self, url: String, query: &[(&str, &str)], headers: &[(&str, &str)]) -> Result<Response, PlexError> {
        let response = client::get(&url)
            .headers([
                ("X-Plex-Client-Identifier", self.client_identifier.as_str()),
                ("X-Plex-Product", PRODUCT_NAME),
                ("X-Plex-Version", PRODUCT_VERSION),
                ("X-Plex-Platform", OS),
                ("X-Plex-Device-Name", PRODUCT_NAME),
                ("X-Plex-Token", self.token.as_str()),
            ])
            .accept_json()
            .headers(headers.iter().copied())
            .query(query)
            .retry(MAX_ATTEMPTS, Backoff::exponential(1.seconds()))
            .retry_when(|error, _| is_temporary(error))
            .ensure_successful()
            .await;

        response.map_err(|error| match error {
            client::Error::Status(response) if response.status() == StatusCode::UNAUTHORIZED => {
                PlexError::AuthenticationFailed
            }
            source => PlexError::RequestFailed { url, source },
        })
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

#[derive(Deserialize)]
struct Resource {
    provides: String,
    owned: bool,
    #[serde(default)]
    connections: Vec<Connection>,
}

impl Resource {
    fn is_owned_server(&self) -> bool {
        self.owned && self.provides.split(',').any(|role| role == "server")
    }
}

#[derive(Deserialize)]
struct Connection {
    uri: String,
    relay: bool,
}

#[derive(Deserialize)]
struct Body<T> {
    #[serde(rename = "MediaContainer")]
    media_container: T,
}

#[derive(Deserialize)]
struct Server {
    #[serde(rename = "friendlyName")]
    friendly_name: String,
}

#[derive(Deserialize)]
struct Libraries {
    #[serde(rename = "Directory", default)]
    directory: Vec<Library>,
}

#[derive(Deserialize)]
struct Library {
    key: String,
    #[serde(rename = "type")]
    kind: LibraryKind,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum LibraryKind {
    Movie,
    Show,
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Items<T> {
    #[serde(rename = "Metadata", default = "Vec::new")]
    metadata: Vec<T>,
}

#[derive(Serialize, Deserialize)]
struct Guid {
    id: String,
}
