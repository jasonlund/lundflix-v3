use std::collections::{BTreeMap, BTreeSet};

use laravel::db::{self, col};
use laravel::model::update;
use laravel::stream::{self, StreamExt};
use laravel::task;
use laravel::time::civil::Date;
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan};

use super::Movie;
use super::services::tmdb::{MovieDetails, MovieId, TmdbClient};
use super::tmdb_import::{
    BATCH_SIZE, CONCURRENT_MOVIES, CatalogMovie, Failures, catalog_movies, find_by_imdb_id, save_answers,
};
use crate::domain::sources::runs::{ImportRun, RunCounts};

/// How long after a UTC day ends its change list and its movies' details can still be cached without its last changes.
const SETTLES_AFTER_HOURS: i64 = 12;

/// What TMDB answered for the movies of ours that a batch of changed movies affects.
#[derive(Default)]
struct Batch {
    answers: Vec<(CatalogMovie, Option<MovieDetails>)>,
    failed: Vec<CatalogMovie>,
}

/// Refetch the movies that changed on TMDB on the finished days that no run has read yet.
///
/// Every batch is saved along with the run's counts. A run that stops partway drops the batch it was on, because the
/// next one reads the same days again.
pub async fn import(run: &mut ImportRun, tmdb: &TmdbClient) -> laravel::Result<RunCounts> {
    let changed = changed_movies(run, tmdb).await?;
    let mut counts = RunCounts::default();
    let mut failures = Failures::default();

    for ids in changed.chunks(BATCH_SIZE as usize) {
        match fetch(tmdb, ids, &mut counts, &mut failures).await {
            Ok(batch) => counts = save_batch(run, counts, batch).await?,
            Err(error) => {
                run.record_counts(counts).await?;
                return Err(error);
            }
        }
    }

    Ok(counts)
}

/// The TMDB IDs on the change lists of every day the run should read, each once.
async fn changed_movies(run: &ImportRun, tmdb: &TmdbClient) -> laravel::Result<Vec<u32>> {
    let previous = match ImportRun::last_succeeded(&run.source).await? {
        Some(run) => Some(run),
        None => ImportRun::first("tmdb").await?,
    };
    let Some(previous) = previous else {
        return Ok(Vec::new());
    };
    let end = first_unfinished_day(run.started_at);
    let days = first_unfinished_day(previous.started_at)
        .series(1.day())
        .take_while(|day| *day < end);

    let mut changed = BTreeSet::new();
    for day in days {
        changed.extend(tmdb.changed_movies(day).await?);
    }

    Ok(changed.into_iter().collect())
}

fn first_unfinished_day(at: Timestamp) -> Date {
    (at - SETTLES_AFTER_HOURS.hours())
        .to_zoned_datetime(TimeZone::UTC)
        .date()
}

/// Fetch the changed movies, and work out what each of our movies they affect should have.
async fn fetch(
    tmdb: &TmdbClient,
    ids: &[u32],
    counts: &mut RunCounts,
    failures: &mut Failures,
) -> laravel::Result<Batch> {
    let mut fetches = stream::iter(ids.iter().copied())
        .map(|id| async move { (id, tmdb.movie(MovieId::Tmdb(id)).await) })
        .buffered(CONCURRENT_MOVIES);
    let mut found = Vec::new();
    let mut failed_ids = Vec::new();
    while let Some((id, answer)) = fetches.next().await {
        counts.read += 1;

        match failures.check(counts, MovieId::Tmdb(id), answer)? {
            Some(details) => found.extend(details),
            None => failed_ids.push(id),
        }
    }

    let mut batch = Batch::default();
    let mut unsettled = Vec::new();
    for movie in affected_movies(ids, &found).await? {
        if movie.tmdb_id.is_some_and(|id| failed_ids.contains(&id)) {
            batch.failed.push(movie);
        } else if let Some(details) = settled(movie, &found) {
            batch.answers.push((movie, Some(details.clone())));
        } else {
            unsettled.push(movie);
        }
    }

    let mut lookups = stream::iter(unsettled)
        .map(|movie| async move { (movie, find_by_imdb_id(tmdb, movie).await) })
        .buffered(CONCURRENT_MOVIES);
    while let Some((movie, answer)) = lookups.next().await {
        match failures.check(counts, MovieId::Imdb(movie.imdb_id), answer)? {
            Some(details) => batch.answers.push((movie, details)),
            None => batch.failed.push(movie),
        }
    }

    Ok(batch)
}

/// Our movies that hold a changed TMDB ID or that TMDB now names, each once.
///
/// These are two queries because one `OR` across both tables couldn't use both of their indexes.
async fn affected_movies(changed: &[u32], found: &[MovieDetails]) -> laravel::Result<Vec<CatalogMovie>> {
    let named = found.iter().filter_map(|details| details.imdb_id).collect::<Vec<_>>();
    let (holding, named) = task::try_join!(
        catalog_movies()
            .filter(col("movies.tmdb_id").is_in(changed))
            .get::<CatalogMovie>(),
        catalog_movies()
            .filter(col("titles.imdb_id").is_in(named))
            .get::<CatalogMovie>(),
    )?;

    let movies = holding.into_iter().chain(named).map(|movie| (movie.id, movie));

    Ok(movies.collect::<BTreeMap<_, _>>().into_values().collect())
}

/// The only answer that names the movie's IMDb ID, unless the movie holds another TMDB ID.
fn settled(movie: CatalogMovie, found: &[MovieDetails]) -> Option<&MovieDetails> {
    let mut naming = found.iter().filter(|details| details.imdb_id == Some(movie.imdb_id));
    let details = naming.next()?;

    (naming.next().is_none() && movie.tmdb_id.is_none_or(|id| id == details.id)).then_some(details)
}

/// Save the batch and the run's counts together, returning the counts with the batch's added.
async fn save_batch(run: &mut ImportRun, counts: RunCounts, batch: Batch) -> laravel::Result<RunCounts> {
    db::transaction(async |_| {
        let failed = batch.failed.iter().map(|movie| movie.id).collect::<Vec<_>>();
        let due = Movie::query().filter(Movie::id.is_in(failed));
        update!(due {
            tmdb_checked_at: None::<Timestamp>
        })
        .await?;

        let counts = save_answers(counts, batch.answers).await?;
        run.record_counts(counts).await?;

        Ok(counts)
    })
    .await
}
