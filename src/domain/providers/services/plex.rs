use std::env::consts::OS;
use std::sync::Mutex;

use laravel::config::Section;
use laravel::container::singleton;
use laravel::http::StatusCode;
use laravel::http::client::{self, Response};
use serde::Deserialize;

use crate::config::services::Plex;

const PLEX_URL: &str = "https://clients.plex.tv";
const PRODUCT_NAME: &str = "lundflix";
const PRODUCT_VERSION: &str = "1.0.0";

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

    /// Send a `GET` request to the server this account owns, through its Plex relay.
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
