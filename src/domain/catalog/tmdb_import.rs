use std::error::Error;
use std::mem;

use laravel::db::{self, Builder, col};
use laravel::model::{MorphType, update};
use laravel::stream::{self, StreamExt};
use laravel::time::{Timestamp, ToSpan};

use super::services::tmdb::{Collection, MovieDetails, MovieId, ReleaseDate, TmdbClient, TmdbError};
use super::{Movie, Titleable, TmdbCollection, TmdbCountryReleases, TmdbRelease};
use crate::domain::sources::runs::{ImportRun, RunCounts};

/// TMDB's terms don't allow keeping its data for over 6 months, and this leaves a month for failed rechecks.
const RECHECK_AFTER_DAYS: i64 = 150;

pub(super) const BATCH_SIZE: u32 = 100;
pub(super) const CONCURRENT_MOVIES: usize = 8;

const MAX_FAILURES_IN_A_ROW: u32 = 10;

#[derive(Debug, thiserror::Error)]
#[error("TMDB failed for {MAX_FAILURES_IN_A_ROW} movies in a row")]
pub struct TooManyFailures(#[source] TmdbError);

/// A movie to ask TMDB about. A first load reads hundreds of thousands of these at once, so they stay small.
#[derive(Clone, Copy, db::FromRow)]
pub(super) struct CatalogMovie {
    pub(super) id: u64,
    pub(super) imdb_id: u32,
    pub(super) tmdb_id: Option<u32>,
}

/// Counts failed requests, and says when there are enough of them to stop asking TMDB.
#[derive(Default)]
pub(super) struct Failures {
    in_a_row: u32,
}

impl Failures {
    /// Return the answer, or `None` if it failed but the run can go on.
    pub(super) fn check<T>(
        &mut self,
        counts: &mut RunCounts,
        id: MovieId,
        answer: Result<T, TmdbError>,
    ) -> laravel::Result<Option<T>> {
        let error = match answer {
            Ok(answer) => {
                self.in_a_row = 0;
                return Ok(Some(answer));
            }
            Err(error) => error,
        };

        self.in_a_row += 1;
        counts.failed += 1;
        tracing::warn!(movie = %id, error = &error as &dyn Error, "A movie couldn't be fetched from TMDB");

        if matches!(error, TmdbError::AuthenticationFailed) {
            return Err(error.into());
        }
        if self.in_a_row == MAX_FAILURES_IN_A_ROW {
            return Err(TooManyFailures(error).into());
        }

        Ok(None)
    }
}

/// Fetch the movies that are due from TMDB and save what it has for them.
///
/// Every batch is saved along with the run's counts, so stopping partway loses at most one batch.
pub async fn import(run: &mut ImportRun, tmdb: &TmdbClient) -> laravel::Result<RunCounts> {
    let mut answers = stream::iter(due_movies().await?)
        .map(|due| async move { (due, fetch(tmdb, due).await) })
        .buffered(CONCURRENT_MOVIES);
    let mut counts = RunCounts::default();
    let mut failures = Failures::default();
    let mut batch = Vec::new();

    while let Some((due, answer)) = answers.next().await {
        counts.read += 1;

        match failures.check(&mut counts, MovieId::Imdb(due.imdb_id), answer) {
            Ok(Some(details)) => batch.push((due, details)),
            Ok(None) => {}
            Err(error) => {
                save_batch(run, counts, batch).await?;
                return Err(error);
            }
        }

        if counts.read.is_multiple_of(BATCH_SIZE) {
            counts = save_batch(run, counts, mem::take(&mut batch)).await?;
        }
    }

    save_batch(run, counts, batch).await
}

async fn due_movies() -> laravel::Result<Vec<CatalogMovie>> {
    catalog_movies()
        .filter(
            col("movies.tmdb_checked_at").is_null()
                & (col("titles._imdb_num_votes").ge(1) | col("movies.tmdb_id").is_not_null())
                | col("movies.tmdb_checked_at").lt(laravel::now() - RECHECK_AFTER_DAYS.days()),
        )
        .order_by(db::raw!("coalesce(titles._imdb_num_votes, 0)").desc())
        .order_by("movies.id")
        .get()
        .await
}

/// Every movie with an IMDb ID, to read as [`CatalogMovie`]s.
pub(super) fn catalog_movies() -> Builder {
    db::table("movies")
        .join(
            "titles",
            col("titles.titleable_id").eq(col("movies.id"))
                & col("titles.titleable_type").eq(MorphType::<Titleable>::of::<Movie>()),
        )
        .select(["movies.id", "titles.imdb_id", "movies.tmdb_id"])
        .filter(col("titles.imdb_id").is_not_null())
}

/// Ask by TMDB ID when there is one, and by IMDb ID if TMDB dropped it or no longer links it to this movie.
async fn fetch(tmdb: &TmdbClient, due: CatalogMovie) -> Result<Option<MovieDetails>, TmdbError> {
    if let Some(tmdb_id) = due.tmdb_id
        && let Some(details) = tmdb.movie(MovieId::Tmdb(tmdb_id)).await?
        && details.imdb_id == Some(due.imdb_id)
    {
        return Ok(Some(details));
    }

    find_by_imdb_id(tmdb, due).await
}

/// Look the movie up by its IMDb ID, which TMDB decides when several of its movies name the same one.
///
/// An answer that names another IMDb ID counts as not found. Otherwise two movies could keep taking the same TMDB ID
/// from each other.
pub(super) async fn find_by_imdb_id(tmdb: &TmdbClient, movie: CatalogMovie) -> Result<Option<MovieDetails>, TmdbError> {
    let details = tmdb.movie(MovieId::Imdb(movie.imdb_id)).await?;

    Ok(details.filter(|details| details.imdb_id.is_none_or(|imdb_id| imdb_id == movie.imdb_id)))
}

/// Save the answers and the run's counts together, returning the counts with the batch's added.
async fn save_batch(
    run: &mut ImportRun,
    counts: RunCounts,
    batch: Vec<(CatalogMovie, Option<MovieDetails>)>,
) -> laravel::Result<RunCounts> {
    db::transaction(async |_| {
        let counts = save_answers(counts, batch).await?;
        run.record_counts(counts).await?;

        Ok(counts)
    })
    .await
}

/// Save what TMDB has for each movie, or clear the ones it doesn't have, and add them to the counts.
pub(super) async fn save_answers(
    mut counts: RunCounts,
    answers: Vec<(CatalogMovie, Option<MovieDetails>)>,
) -> laravel::Result<RunCounts> {
    for (movie, details) in answers {
        if let Some(details) = details {
            counts.kept += 1;
            counts.changed += u32::from(save(movie, details).await?);
        } else {
            let cleared = Movie::query().filter(Movie::id.eq(movie.id));
            clear(cleared, Some(laravel::now().timestamp())).await?;
            counts.removed += u32::from(movie.tmdb_id.is_some());
        }
    }

    Ok(counts)
}

/// Save what TMDB has for the movie, returning whether any of it differs from what was stored.
async fn save(due: CatalogMovie, details: MovieDetails) -> laravel::Result<bool> {
    // TMDB IDs are unique, so a movie that holds this one from an older answer gives it up...
    let holder = Movie::query()
        .filter(Movie::tmdb_id.eq(details.id))
        .filter(Movie::id.ne(due.id));
    clear(holder, None).await?;

    let mut movie = Movie::find_or_fail(due.id).await?;
    let previous = movie.clone();
    let now = laravel::now();
    update!(movie {
        tmdb_id: details.id,
        tmdb_checked_at: &now,
        tmdb_fetched_at: &now,
        _tmdb_overview: details.overview,
        _tmdb_tagline: details.tagline,
        _tmdb_status: details.status,
        _tmdb_original_language: details.original_language,
        _tmdb_origin_country: details.origin_country,
        _tmdb_poster_path: details.poster_path,
        _tmdb_backdrop_path: details.backdrop_path,
        _tmdb_belongs_to_collection: details.belongs_to_collection.map(TmdbCollection::from),
        _tmdb_release_dates: by_country(details.release_dates),
    })
    .await?;

    Ok(tmdb_data(&movie) != tmdb_data(&previous))
}

/// Everything TMDB gave for the movie, without when it was asked.
fn tmdb_data(movie: &Movie) -> impl PartialEq + '_ {
    (
        movie.tmdb_id,
        (&movie._tmdb_overview, &movie._tmdb_tagline, &movie._tmdb_status),
        (&movie._tmdb_original_language, movie._tmdb_origin_country.as_deref()),
        (&movie._tmdb_poster_path, &movie._tmdb_backdrop_path),
        &movie._tmdb_belongs_to_collection,
        movie._tmdb_release_dates.as_deref(),
    )
}

/// Clear everything from TMDB. Without a `checked_at`, the movies become due again.
async fn clear(movies: Builder<Movie>, checked_at: Option<Timestamp>) -> laravel::Result<()> {
    update!(movies {
        tmdb_id: None::<u32>,
        tmdb_checked_at: checked_at,
        tmdb_fetched_at: None::<Timestamp>,
        _tmdb_overview: None::<String>,
        _tmdb_tagline: None::<String>,
        _tmdb_status: None::<String>,
        _tmdb_original_language: None::<String>,
        _tmdb_origin_country: None::<Vec<String>>,
        _tmdb_poster_path: None::<String>,
        _tmdb_backdrop_path: None::<String>,
        _tmdb_belongs_to_collection: None::<TmdbCollection>,
        _tmdb_release_dates: None::<Vec<TmdbCountryReleases>>,
    })
    .await?;

    Ok(())
}

/// Group TMDB's release dates back into the countries they came in.
fn by_country(release_dates: Vec<ReleaseDate>) -> Vec<TmdbCountryReleases> {
    let mut countries = Vec::<TmdbCountryReleases>::new();
    for release in release_dates {
        let dated = TmdbRelease {
            release_date: release.date,
            release_type: release.kind,
            certification: release.certification,
            note: release.note,
            iso_639_1: release.language,
        };

        match countries.last_mut() {
            Some(country) if country.iso_3166_1 == release.country => country.release_dates.push(dated),
            _ => countries.push(TmdbCountryReleases {
                iso_3166_1: release.country,
                release_dates: vec![dated],
            }),
        }
    }

    countries
}

impl From<Collection> for TmdbCollection {
    fn from(collection: Collection) -> Self {
        Self {
            id: collection.id,
            name: collection.name,
            poster_path: collection.poster_path,
            backdrop_path: collection.backdrop_path,
        }
    }
}
