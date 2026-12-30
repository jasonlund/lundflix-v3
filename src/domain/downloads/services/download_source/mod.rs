mod index;
mod listed_titles;
mod markup;

use std::io::{self, Read};
use std::time::{Duration, Instant};

use flate2::read::MultiGzDecoder;
use laravel::config::Section;
use laravel::container::singleton;
use laravel::http::StatusCode;
use laravel::http::client::{self, Backoff, Response};
use laravel::prelude::*;
use laravel::task;
use tokio::sync::Mutex;

use crate::config::services::Downloads;

pub use index::{Category, IndexRow};
pub use listed_titles::{ListedTitle, TitleQuery};

pub const SOURCE_URL: &str = "https://iptorrents.com";
pub const RESULTS_TABLE_ID: &str = "torrents";

/// The source lists nothing past this page.
pub const LAST_PAGE: u32 = 1_000;

/// The source returns no more titles than this for a search.
pub const MAX_IMDB_IDS: usize = 48;

const SIGN_IN_FORM: &str = "do-login.php";
const REQUEST_SPACING: Duration = Duration::from_millis(1_200);
const MAX_ATTEMPTS: u32 = 4;

#[derive(Debug, thiserror::Error)]
pub enum DownloadSourceError {
    #[error("DOWNLOADS_UID and DOWNLOADS_PASS must both be set to use the download source")]
    MissingCredentials,

    #[error("The download source has no page {0}, only 1 to {LAST_PAGE}")]
    PageOutOfRange(u32),

    #[error("The download source returns at most {MAX_IMDB_IDS} titles for a search, so it can't look up {0} IMDb IDs")]
    TooManyImdbIds(usize),

    #[error("The download source's login has expired, so DOWNLOADS_UID and DOWNLOADS_PASS need new values")]
    LoginExpired,

    #[error("The download source's page couldn't be decompressed")]
    UnreadablePage(#[from] io::Error),

    #[error("The download source's page layout has changed")]
    LayoutChanged(#[from] LayoutChange),

    #[error("The download source is unavailable{}", describe_status(.status))]
    Unavailable {
        status: Option<StatusCode>,
        source: Option<client::Error>,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum LayoutChange {
    #[error("The results table is missing")]
    MissingTable,

    #[error("The results table has no rows")]
    NoRows,

    #[error("The listed titles are missing")]
    MissingListedTitles,

    #[error("{unreadable} of {total} rows can't be read")]
    UnreadableRows { unreadable: usize, total: usize },
}

fn describe_status(status: &Option<StatusCode>) -> String {
    status
        .map(|status| format!(": it returned {status}"))
        .unwrap_or_default()
}

impl From<client::Error> for DownloadSourceError {
    fn from(error: client::Error) -> Self {
        match error {
            // The response's debug output would include its cookies...
            client::Error::Status(response) => Self::Unavailable {
                status: Some(response.status()),
                source: None,
            },
            source => Self::Unavailable {
                status: None,
                source: Some(source),
            },
        }
    }
}

pub struct DownloadSourceClient {
    cookie: Option<String>,
    last_request_ended_at: Mutex<Option<Instant>>,
}

#[singleton]
async fn download_source_client(config: Section<Downloads>) -> laravel::Result<DownloadSourceClient> {
    Ok(DownloadSourceClient::new(config.uid.as_deref(), config.pass.as_deref()))
}

impl DownloadSourceClient {
    pub fn new(uid: Option<&str>, pass: Option<&str>) -> Self {
        let cookie = match (uid.map(str::trim), pass.map(str::trim)) {
            (Some(uid), Some(pass)) if !uid.is_empty() && !pass.is_empty() => Some(format!("uid={uid}; pass={pass}")),
            _ => None,
        };

        Self {
            cookie,
            last_request_ended_at: Mutex::new(None),
        }
    }

    /// Fetch one page of the combined movie and TV index, newest first.
    ///
    /// Calls take turns, so only one request is ever in flight. A page with a few rows that can't be read still
    /// succeeds without them.
    pub async fn index(&self, page: u32) -> Result<Vec<IndexRow>, DownloadSourceError> {
        if !(1..=LAST_PAGE).contains(&page) {
            return Err(DownloadSourceError::PageOutOfRange(page));
        }

        let (movies, tv) = (Category::Movies.id(), Category::Tv.id());
        let html = self
            .page(&format!("{SOURCE_URL}/t?{movies};{tv};p={page}"), &[])
            .await?;

        Ok(index::read_rows(&html, laravel::now().timestamp())?)
    }

    /// Look up movies on the first page of results, in the page's order.
    ///
    /// Names also match actors, and only the first 48 matches are returned, so choosing the right one is up to the
    /// caller. A blank name or no IDs finds nothing, without a request.
    pub async fn find_movies(&self, query: TitleQuery<'_>) -> Result<Vec<ListedTitle>, DownloadSourceError> {
        self.find_titles("movies", query).await
    }

    /// Look up TV shows as [`find_movies`](Self::find_movies) does. The source lists some films as TV, so these can
    /// include films.
    pub async fn find_shows(&self, query: TitleQuery<'_>) -> Result<Vec<ListedTitle>, DownloadSourceError> {
        self.find_titles("tv", query).await
    }

    async fn find_titles(&self, path: &str, query: TitleQuery<'_>) -> Result<Vec<ListedTitle>, DownloadSourceError> {
        if let TitleQuery::ImdbIds(ids) = query
            && ids.len() > MAX_IMDB_IDS
        {
            return Err(DownloadSourceError::TooManyImdbIds(ids.len()));
        }

        // The source answers a blank search with the first of all its titles...
        let search = query.search();
        if search.is_empty() {
            return Ok(Vec::new());
        }

        let html = self.page(&format!("{SOURCE_URL}/{path}"), &[("q", &search)]).await?;

        Ok(listed_titles::read_titles(&html)?)
    }

    async fn page(&self, url: &str, query: &[(&str, &str)]) -> Result<String, DownloadSourceError> {
        let cookie = self.cookie.as_deref().ok_or(DownloadSourceError::MissingCredentials)?;
        let html = read_html(&self.get(url, query, cookie).await?)?;

        // The source answers an expired login with its sign-in page and a 200...
        if html.contains(SIGN_IN_FORM) {
            return Err(DownloadSourceError::LoginExpired);
        }

        Ok(html)
    }

    async fn get(&self, url: &str, query: &[(&str, &str)], cookie: &str) -> Result<Response, client::Error> {
        let mut last_request_ended_at = self.last_request_ended_at.lock().await;
        if let Some(ended_at) = *last_request_ended_at {
            task::sleep(REQUEST_SPACING.saturating_sub(ended_at.elapsed())).await;
        }

        let result = client::get(url)
            .query(query)
            .header("cookie", cookie)
            .retry(MAX_ATTEMPTS, Backoff::exponential(2.seconds()))
            .retry_when(|error, _| is_temporary(error))
            .total_timeout(5.minutes())
            .ensure_successful()
            .await;
        *last_request_ended_at = Some(Instant::now());

        result
    }
}

/// The source compresses every page, even when asked not to, and the HTTP client doesn't decompress them.
fn read_html(response: &Response) -> io::Result<String> {
    if response.header("content-encoding") != Some("gzip") {
        return Ok(response.text().into_owned());
    }

    let mut html = Vec::new();
    MultiGzDecoder::new(&response.bytes()[..]).read_to_end(&mut html)?;

    Ok(String::from_utf8_lossy(&html).into_owned())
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
