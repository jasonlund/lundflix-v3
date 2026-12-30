pub mod ratings;
pub mod titles;
mod tsv;

use laravel::http::StatusCode;
use laravel::http::client::{self, StreamedResponse};
use laravel::stream::TryStreamExt;
use tempfile::TempPath;
use tokio::io::AsyncWriteExt;

pub(in crate::domain) use tsv::tconst;

pub const DATASETS_URL: &str = "https://datasets.imdbws.com";

#[derive(Debug, thiserror::Error)]
pub enum ImdbError {
    #[error("The IMDb request to {url} failed")]
    RequestFailed { url: String, source: client::Error },

    #[error("An IMDb dataset couldn't be saved or opened")]
    Io(#[from] std::io::Error),

    #[error("An IMDb dataset couldn't be read")]
    Unreadable(#[from] csv::Error),

    #[error("The IMDb {file} dataset has unexpected columns: {found}")]
    UnexpectedHeader { file: &'static str, found: String },
}

#[derive(Debug)]
pub enum Download {
    NotModified,
    /// The file is deleted when its path is dropped.
    Fetched {
        path: TempPath,
        etag: Option<String>,
    },
}

/// Download an IMDb dataset, unless it hasn't changed since the download that returned `prev_etag`.
///
/// The file is saved still compressed, in `storage/app/imdb`.
pub async fn download(url: &str, prev_etag: Option<&str>) -> Result<Download, ImdbError> {
    let mut request = client::get(url);
    if let Some(etag) = prev_etag {
        request = request.header("if-none-match", etag);
    }

    let response = match request.ensure_successful().stream().await {
        Ok(response) => response,
        Err(client::Error::Status(response)) if response.status() == StatusCode::NOT_MODIFIED => {
            return Ok(Download::NotModified);
        }
        Err(source) => return Err(request_failed(url, source)),
    };
    let etag = response.header("etag").map(str::to_owned);
    let path = save(url, response).await?;

    Ok(Download::Fetched { path, etag })
}

async fn save(url: &str, response: StreamedResponse) -> Result<TempPath, ImdbError> {
    let dir = laravel::config().app.storage_path("app/imdb");
    tokio::fs::create_dir_all(&dir).await?;

    let (file, path) = tempfile::Builder::new()
        .prefix("imdb-")
        .suffix(".tsv.gz")
        .tempfile_in(&dir)?
        .into_parts();
    let mut file = tokio::fs::File::from_std(file);
    let mut chunks = response.chunks();

    while let Some(chunk) = chunks.try_next().await.map_err(|source| request_failed(url, source))? {
        file.write_all(&chunk).await?;
    }
    file.flush().await?;

    Ok(path)
}

fn request_failed(url: &str, source: client::Error) -> ImdbError {
    ImdbError::RequestFailed {
        url: url.to_owned(),
        source,
    }
}
