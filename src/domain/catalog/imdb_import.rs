use std::collections::{HashMap, HashSet};
use std::path::Path;

use laravel::db::{self, col};
use laravel::model::{self, create, update};
use laravel::numeric::Decimal;
use laravel::stream::TryStreamExt;
use laravel::task;
use tokio::sync::mpsc;

use super::services::imdb::titles::{self, TitleCounts, TitleRow, TitleType};
use super::services::imdb::{ImdbError, ratings};
use super::{Movie, MovieKind, Title, Titleable, TvShow, TvShowKind, score};
use crate::domain::sources::runs::RunCounts;

pub const BASICS: &str = "title.basics.tsv.gz";
pub const RATINGS: &str = "title.ratings.tsv.gz";
const BATCH_SIZE: usize = 5_000;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{malformed} of {lines} lines in {file} are malformed, over the 0.1% limit")]
    TooManyMalformed {
        file: &'static str,
        malformed: u64,
        lines: u64,
    },
    #[error("The import would remove {removed} of {existing} IMDb titles, over the 2% limit")]
    TooManyRemovals { removed: usize, existing: usize },
    #[error("The import was interrupted")]
    Interrupted,
}

/// One title from the basics file, in the catalog's shape.
struct Incoming {
    imdb_id: u32,
    detail: Detail,
    primary_title: String,
    original_title: Option<String>,
    genres: Vec<String>,
    average_rating: Option<Decimal>,
    num_votes: Option<u32>,
    start_year: Option<i16>,
    end_year: Option<i16>,
}

/// The IMDb columns of a title's movie or TV show. The import reads only these, so it never
/// loads the data other sources keep on the same rows.
enum Existing {
    Movie(ImdbMovie),
    TvShow(ImdbShow),
}

#[derive(db::FromRow)]
struct ImdbMovie {
    id: u64,
    kind: MovieKind,
    _imdb_primary_title: String,
    _imdb_original_title: Option<String>,
    _imdb_runtime_minutes: Option<i32>,
    #[db(json)]
    _imdb_genres: Vec<String>,
}

impl ImdbMovie {
    const COLUMNS: [&str; 6] = [
        "id",
        "kind",
        "_imdb_primary_title",
        "_imdb_original_title",
        "_imdb_runtime_minutes",
        "_imdb_genres",
    ];
}

#[derive(db::FromRow)]
struct ImdbShow {
    id: u64,
    kind: TvShowKind,
    _imdb_primary_title: String,
    _imdb_original_title: Option<String>,
    #[db(json)]
    _imdb_genres: Vec<String>,
}

impl ImdbShow {
    const COLUMNS: [&str; 5] = [
        "id",
        "kind",
        "_imdb_primary_title",
        "_imdb_original_title",
        "_imdb_genres",
    ];
}

enum Detail {
    Movie {
        kind: MovieKind,
        runtime_minutes: Option<i32>,
    },
    TvShow {
        kind: TvShowKind,
    },
}

/// Bring the catalog in line with IMDb's basics and ratings files, in one transaction.
pub async fn import(basics: &Path, ratings: &Path) -> laravel::Result<RunCounts> {
    let ratings_path = ratings.to_owned();
    let ratings = task::spawn_blocking(move || ratings::load(&ratings_path)).await??;
    let lines = ratings.titles.len() as u64 + ratings.malformed;
    if is_over_malformed_limit(ratings.malformed, lines) {
        return Err(ImportError::TooManyMalformed {
            file: RATINGS,
            malformed: ratings.malformed,
            lines,
        }
        .into());
    }

    let basics = basics.to_owned();
    let year = laravel::now().year();

    // Model events wait in memory for the commit, which would hold a copy of every title written...
    model::without_events(db::transaction(async |_| {
        let mut remaining = existing_imdb_ids().await?;
        let existing = remaining.len();

        let (sender, mut batches) = mpsc::channel(2);
        let reader = task::spawn_blocking(move || read_titles(&basics, &ratings.titles, &sender));

        let mut changed = 0;
        while let Some(batch) = batches.recv().await {
            changed += sync_batch(batch, &mut remaining, year).await?;
        }

        let titles = reader.await??;
        if is_over_malformed_limit(titles.malformed, titles.read) {
            return Err(ImportError::TooManyMalformed {
                file: BASICS,
                malformed: titles.malformed,
                lines: titles.read,
            }
            .into());
        }

        let removed = remaining.len();
        if removed * 50 > existing {
            return Err(ImportError::TooManyRemovals { removed, existing }.into());
        }
        remove(remaining).await?;

        Ok(RunCounts {
            read: u32::try_from(titles.read)?,
            kept: u32::try_from(titles.kept)?,
            changed: u32::try_from(changed)?,
            removed: u32::try_from(removed)?,
            malformed: u32::try_from(titles.malformed + ratings.malformed)?,
        })
    }))
    .await
}

fn is_over_malformed_limit(malformed: u64, lines: u64) -> bool {
    malformed * 1000 > lines
}

/// Every IMDb ID in the catalog, read as bare numbers so 1.2M titles fit in about 10 MB.
async fn existing_imdb_ids() -> laravel::Result<HashSet<u32>> {
    let mut ids = HashSet::with_capacity(usize::try_from(Title::query().count().await?)?);
    let mut cursor = db::query!("SELECT imdb_id FROM titles WHERE imdb_id IS NOT NULL").cursor_as::<u32>();
    while let Some(id) = cursor.try_next().await? {
        ids.insert(id);
    }

    Ok(ids)
}

/// Parse the basics file and send its titles on in batches, until the file ends or the
/// receiver stops listening.
fn read_titles(
    path: &Path,
    ratings: &HashMap<u32, (u8, u32)>,
    sender: &mpsc::Sender<Vec<Incoming>>,
) -> Result<TitleCounts, ImdbError> {
    let mut titles = titles::read(path)?;
    let mut batch = Vec::with_capacity(BATCH_SIZE);

    for row in titles.by_ref() {
        batch.push(incoming(row?, ratings));
        if batch.len() == BATCH_SIZE {
            let full = std::mem::replace(&mut batch, Vec::with_capacity(BATCH_SIZE));
            if sender.blocking_send(full).is_err() {
                return Ok(titles.counts());
            }
        }
    }
    if !batch.is_empty() {
        let _ = sender.blocking_send(batch);
    }

    Ok(titles.counts())
}

fn incoming(row: TitleRow, ratings: &HashMap<u32, (u8, u32)>) -> Incoming {
    let detail = match row.title_type {
        TitleType::Movie => Detail::Movie {
            kind: MovieKind::Movie,
            runtime_minutes: row.runtime_minutes,
        },
        TitleType::TvMovie => Detail::Movie {
            kind: MovieKind::TvMovie,
            runtime_minutes: row.runtime_minutes,
        },
        TitleType::TvSeries => Detail::TvShow {
            kind: TvShowKind::TvSeries,
        },
        TitleType::TvMiniSeries => Detail::TvShow {
            kind: TvShowKind::TvMiniSeries,
        },
    };
    let rating = ratings.get(&row.tconst);

    Incoming {
        imdb_id: row.tconst,
        detail,
        primary_title: row.primary_title,
        original_title: Some(row.original_title),
        genres: row
            .genres
            .map(|genres| genres.split(',').map(str::to_owned).collect())
            .unwrap_or_default(),
        average_rating: rating.map(|&(rating, _)| Decimal::from(rating) / Decimal::from(10)),
        num_votes: rating.map(|&(_, votes)| votes),
        start_year: row.start_year.and_then(|year| i16::try_from(year).ok()),
        end_year: row.end_year.and_then(|year| i16::try_from(year).ok()),
    }
}

/// Write the batch's new and changed titles, returning how many were written.
async fn sync_batch(batch: Vec<Incoming>, remaining: &mut HashSet<u32>, year: i16) -> laravel::Result<u64> {
    let ids = batch.iter().map(|title| title.imdb_id).collect::<Vec<_>>();
    let titles = Title::query().filter(Title::imdb_id.is_in(ids)).get().await?;
    let mut existing = with_details(titles).await?;

    let mut changed = 0;
    for incoming in batch {
        remaining.remove(&incoming.imdb_id);
        let written = match existing.remove(&incoming.imdb_id) {
            None => {
                create_title(incoming, year).await?;
                true
            }
            Some((title, detail)) => sync_title(title, detail, incoming, year).await?,
        };
        changed += u64::from(written);
    }

    Ok(changed)
}

async fn create_title(incoming: Incoming, year: i16) -> laravel::Result<()> {
    let score = score(
        incoming.num_votes,
        incoming.average_rating.as_ref(),
        incoming.start_year,
        incoming.end_year,
        year,
    );
    let Incoming {
        imdb_id,
        detail,
        primary_title,
        original_title,
        genres,
        average_rating,
        num_votes,
        start_year,
        end_year,
    } = incoming;

    // Two plain creates, because a nested create's savepoint stays in memory until the import commits...
    let titleable = match detail {
        Detail::Movie { kind, runtime_minutes } => Titleable::Movie(
            create!(Movie {
                kind,
                _imdb_primary_title: primary_title,
                _imdb_original_title: original_title,
                _imdb_runtime_minutes: runtime_minutes,
                _imdb_genres: genres,
            })
            .await?,
        ),
        Detail::TvShow { kind } => Titleable::TvShow(
            create!(TvShow {
                kind,
                _imdb_primary_title: primary_title,
                _imdb_original_title: original_title,
                _imdb_genres: genres,
            })
            .await?,
        ),
    };
    create!(Title {
        titleable: &titleable,
        imdb_id,
        _imdb_average_rating: average_rating,
        _imdb_num_votes: num_votes,
        _imdb_start_year: start_year,
        _imdb_end_year: end_year,
        score,
    })
    .await?;

    Ok(())
}

/// Pair each title with its movie's or show's IMDb columns, keyed by IMDb ID.
async fn with_details(titles: Vec<Title>) -> laravel::Result<HashMap<u32, (Title, Existing)>> {
    let (movie_ids, show_ids) = detail_ids(&titles);
    let mut movies = db::table("movies")
        .select(ImdbMovie::COLUMNS)
        .filter(col("id").is_in(&movie_ids))
        .get::<ImdbMovie>()
        .await?
        .into_iter()
        .map(|movie| (movie.id, movie))
        .collect::<HashMap<_, _>>();
    let mut shows = db::table("tv_shows")
        .select(ImdbShow::COLUMNS)
        .filter(col("id").is_in(&show_ids))
        .get::<ImdbShow>()
        .await?
        .into_iter()
        .map(|show| (show.id, show))
        .collect::<HashMap<_, _>>();

    Ok(titles
        .into_iter()
        .filter_map(|title| {
            let detail = if title.titleable_type.is::<Movie>() {
                Existing::Movie(movies.remove(&title.titleable_id)?)
            } else {
                Existing::TvShow(shows.remove(&title.titleable_id)?)
            };

            Some((title.imdb_id?, (title, detail)))
        })
        .collect())
}

/// Update an existing title from its incoming copy, returning whether anything was written.
async fn sync_title(mut title: Title, detail: Existing, incoming: Incoming, year: i16) -> laravel::Result<bool> {
    let detail_changed = match (detail, &incoming.detail) {
        (Existing::Movie(movie), Detail::Movie { kind, runtime_minutes }) => {
            let changed = movie.kind != *kind
                || movie._imdb_primary_title != incoming.primary_title
                || movie._imdb_original_title != incoming.original_title
                || movie._imdb_runtime_minutes != *runtime_minutes
                || movie._imdb_genres != incoming.genres;
            if changed {
                update!(Movie::query().filter(Movie::id.eq(movie.id)) {
                    kind: *kind,
                    _imdb_primary_title: &incoming.primary_title,
                    _imdb_original_title: incoming.original_title.as_deref(),
                    _imdb_runtime_minutes: *runtime_minutes,
                    _imdb_genres: &incoming.genres,
                })
                .await?;
            }
            changed
        }
        (Existing::TvShow(show), Detail::TvShow { kind }) => {
            let changed = show.kind != *kind
                || show._imdb_primary_title != incoming.primary_title
                || show._imdb_original_title != incoming.original_title
                || show._imdb_genres != incoming.genres;
            if changed {
                update!(TvShow::query().filter(TvShow::id.eq(show.id)) {
                    kind: *kind,
                    _imdb_primary_title: &incoming.primary_title,
                    _imdb_original_title: incoming.original_title.as_deref(),
                    _imdb_genres: &incoming.genres,
                })
                .await?;
            }
            changed
        }
        _ => {
            replace_title(title, incoming, year).await?;
            return Ok(true);
        }
    };

    let score = score(
        incoming.num_votes,
        incoming.average_rating.as_ref(),
        incoming.start_year,
        incoming.end_year,
        year,
    );
    let title_changed = title._imdb_average_rating != incoming.average_rating
        || title._imdb_num_votes != incoming.num_votes
        || title._imdb_start_year != incoming.start_year
        || title._imdb_end_year != incoming.end_year
        || title.score != score;
    if title_changed {
        update!(title {
            _imdb_average_rating: incoming.average_rating,
            _imdb_num_votes: incoming.num_votes,
            _imdb_start_year: incoming.start_year,
            _imdb_end_year: incoming.end_year,
            score,
        })
        .await?;
    }

    Ok(detail_changed || title_changed)
}

/// A title that moved between movies and TV shows is created again in its new table.
async fn replace_title(title: Title, incoming: Incoming, year: i16) -> laravel::Result<()> {
    let (movie_ids, show_ids) = detail_ids(std::slice::from_ref(&title));
    title.delete().await?;
    Movie::query().filter(Movie::id.is_in(movie_ids)).delete().await?;
    TvShow::query().filter(TvShow::id.is_in(show_ids)).delete().await?;

    create_title(incoming, year).await
}

/// Delete titles that are no longer in IMDb's files, along with their movies and TV shows.
async fn remove(imdb_ids: HashSet<u32>) -> laravel::Result<()> {
    let imdb_ids = imdb_ids.into_iter().collect::<Vec<_>>();
    for chunk in imdb_ids.chunks(BATCH_SIZE) {
        let titles = Title::query().filter(Title::imdb_id.is_in(chunk)).get().await?;
        let (movie_ids, show_ids) = detail_ids(&titles);

        Movie::query().filter(Movie::id.is_in(movie_ids)).delete().await?;
        TvShow::query().filter(TvShow::id.is_in(show_ids)).delete().await?;
        Title::query().filter(Title::imdb_id.is_in(chunk)).delete().await?;
    }

    Ok(())
}

/// The IDs of the titles' movies and TV shows, which the morph doesn't delete with them.
fn detail_ids(titles: &[Title]) -> (Vec<u64>, Vec<u64>) {
    let (movies, shows): (Vec<&Title>, Vec<&Title>) =
        titles.iter().partition(|title| title.titleable_type.is::<Movie>());

    (
        movies.iter().map(|title| title.titleable_id).collect(),
        shows.iter().map(|title| title.titleable_id).collect(),
    )
}
