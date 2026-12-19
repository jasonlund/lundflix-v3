use std::env::consts::OS;

use laravel::config::Section;
use laravel::container::singleton;
use laravel::http::StatusCode;
use laravel::http::client::{self, PendingRequest, Response};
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
        }
    }

    /// Find the Plex relay address of the server this account owns.
    pub async fn relay_uri(&self) -> Result<String, PlexError> {
        let query = [("includeHttps", "1"), ("includeRelay", "1"), ("includeIPv6", "1")];
        let response = self.get(PLEX_URL, "/api/v2/resources", &query, &[]).await?;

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

    /// Send a `GET` request, returning every failure as an error so no caller can mistake one for an answer.
    ///
    /// A `404` is an error too, since a missing section or show must never authorize a delete.
    pub async fn get(
        &self,
        uri: &str,
        path: &str,
        query: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Result<Response, PlexError> {
        let url = format!("{uri}{path}");

        let response = self
            .request(&url)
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

    fn request(&self, url: &str) -> PendingRequest {
        client::get(url)
            .headers([
                ("X-Plex-Client-Identifier", self.client_identifier.as_str()),
                ("X-Plex-Product", PRODUCT_NAME),
                ("X-Plex-Version", PRODUCT_VERSION),
                ("X-Plex-Platform", OS),
                ("X-Plex-Device-Name", PRODUCT_NAME),
                ("X-Plex-Token", self.token.as_str()),
            ])
            .accept_json()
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
