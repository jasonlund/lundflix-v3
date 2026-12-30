use std::collections::{HashMap, HashSet};
use std::path::Path;

use laravel::db::{self, col};
use laravel::model::{self, MorphType, create, update};
use laravel::numeric::Decimal;
use laravel::stream::TryStreamExt;
use laravel::task;
use laravel::time::civil::Date;
use tokio::sync::mpsc;

use super::services::imdb::titles::{self, TitleCounts, TitleRow, TitleType};
use super::services::imdb::{ImdbError, ratings};
use super::{Movie, MovieKind, Title, Titleable, TvShow, TvShowKind, TvmazeStats, score, show_score};
use crate::domain::sources::batches::send_in_batches;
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
    #[error("The import would remove {removed} of {existing} IMDb movies, over the 2% limit")]
    TooManyRemovals { removed: usize, existing: usize },
    #[error("The import was interrupted")]
    Interrupted,
}

/// One title from the basics file, in the catalog's shape.
struct Incoming {
    imdb_id: u32,
    detail: Detail,
    stats: Stats,
}

enum Detail {
    Movie(MovieDetail),
    TvShow(TvShowKind),
}

struct MovieDetail {
    kind: MovieKind,
    primary_title: String,
    original_title: Option<String>,
    runtime_minutes: Option<i32>,
    genres: Vec<String>,
}

/// The IMDb values kept on a title, all empty for a show that IMDb no longer has.
#[derive(Default)]
struct Stats {
    average_rating: Option<Decimal>,
    num_votes: Option<u32>,
    start_year: Option<i16>,
    end_year: Option<i16>,
}

impl Stats {
    fn score(&self, year: i16) -> f64 {
        score(
            self.num_votes,
            self.average_rating.as_ref(),
            self.start_year,
            self.end_year,
            year,
        )
    }

    fn show_score(&self, show: &ImdbShow, year: i16) -> f64 {
        show_score(
            self.num_votes,
            self.average_rating.as_ref(),
            self.start_year,
            self.end_year,
            show.tvmaze_stats(),
            year,
        )
    }
}

/// The columns of a title's movie or TV show that the import needs, so it doesn't load the rest of what other
/// sources keep on the same rows.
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
    kind: Option<TvShowKind>,
    _tvmaze_weight: u32,
    _tvmaze_premiered: Option<Date>,
    _tvmaze_ended: Option<Date>,
}

impl ImdbShow {
    const COLUMNS: [&str; 5] = ["id", "kind", "_tvmaze_weight", "_tvmaze_premiered", "_tvmaze_ended"];

    fn tvmaze_stats(&self) -> TvmazeStats {
        TvmazeStats {
            weight: self._tvmaze_weight,
            premiered: self._tvmaze_premiered,
            ended: self._tvmaze_ended,
        }
    }
}

/// The IMDb IDs in the catalog that the import hasn't matched to a row of their own type yet.
struct Unmatched {
    movies: HashSet<u32>,
    shows: HashSet<u32>,
}

/// Bring the catalog in line with IMDb's basics and ratings files, in one transaction. Movies are
/// created and removed to match, but TV shows only have their IMDb values updated or cleared.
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
        let mut unmatched = Unmatched {
            movies: existing_imdb_ids(MorphType::of::<Movie>()).await?,
            shows: existing_imdb_ids(MorphType::of::<TvShow>()).await?,
        };
        let existing = unmatched.movies.len();

        let (sender, mut batches) = mpsc::channel(2);
        let reader = task::spawn_blocking(move || read_titles(&basics, &ratings.titles, &sender));

        let (mut kept, mut changed) = (0, 0);
        while let Some(batch) = batches.recv().await {
            let (batch_kept, batch_changed) = sync_batch(batch, &mut unmatched, year).await?;
            kept += batch_kept;
            changed += batch_changed;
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

        let removed = unmatched.movies.len();
        if removed * 50 > existing {
            return Err(ImportError::TooManyRemovals { removed, existing }.into());
        }
        remove(unmatched.movies).await?;
        changed += clear_shows(unmatched.shows, year).await?;

        Ok(RunCounts {
            read: u32::try_from(titles.read)?,
            kept: u32::try_from(kept)?,
            changed: u32::try_from(changed)?,
            removed: u32::try_from(removed)?,
            malformed: u32::try_from(titles.malformed + ratings.malformed)?,
            failed: 0,
        })
    }))
    .await
}

fn is_over_malformed_limit(malformed: u64, lines: u64) -> bool {
    malformed * 1000 > lines
}

/// Every IMDb ID of one type in the catalog, read as bare numbers so 1.2M titles fit in about 10 MB.
async fn existing_imdb_ids(titleable_type: MorphType<Titleable>) -> laravel::Result<HashSet<u32>> {
    let count = Title::query()
        .filter(Title::titleable_type.eq(titleable_type))
        .count()
        .await?;
    let mut ids = HashSet::with_capacity(usize::try_from(count)?);
    let mut cursor =
        db::query!("SELECT imdb_id FROM titles WHERE titleable_type = {titleable_type} AND imdb_id IS NOT NULL")
            .cursor_as::<u32>();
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
    let rows = titles.by_ref().map(|row| row.map(|row| incoming(row, ratings)));
    send_in_batches(rows, BATCH_SIZE, sender)?;

    Ok(titles.counts())
}

fn incoming(row: TitleRow, ratings: &HashMap<u32, (u8, u32)>) -> Incoming {
    let rating = ratings.get(&row.tconst);
    let stats = Stats {
        average_rating: rating.map(|&(rating, _)| Decimal::from(rating) / Decimal::from(10)),
        num_votes: rating.map(|&(_, votes)| votes),
        start_year: row.start_year.and_then(|year| i16::try_from(year).ok()),
        end_year: row.end_year.and_then(|year| i16::try_from(year).ok()),
    };

    Incoming {
        imdb_id: row.tconst,
        detail: match row.title_type {
            TitleType::Movie => Detail::Movie(movie_detail(row, MovieKind::Movie)),
            TitleType::TvMovie => Detail::Movie(movie_detail(row, MovieKind::TvMovie)),
            TitleType::TvSeries => Detail::TvShow(TvShowKind::TvSeries),
            TitleType::TvMiniSeries => Detail::TvShow(TvShowKind::TvMiniSeries),
        },
        stats,
    }
}

fn movie_detail(row: TitleRow, kind: MovieKind) -> MovieDetail {
    MovieDetail {
        kind,
        primary_title: row.primary_title,
        original_title: Some(row.original_title),
        runtime_minutes: row.runtime_minutes,
        genres: row
            .genres
            .map(|genres| genres.split(',').map(str::to_owned).collect())
            .unwrap_or_default(),
    }
}

/// Create the batch's new movies and update its existing titles, returning how many of its rows
/// apply to the catalog and how many of those were written.
///
/// A row whose type differs from the catalog's is skipped, which leaves its ID in `unmatched`.
async fn sync_batch(batch: Vec<Incoming>, unmatched: &mut Unmatched, year: i16) -> laravel::Result<(u64, u64)> {
    let ids = batch.iter().map(|title| title.imdb_id).collect::<Vec<_>>();
    let titles = Title::query().filter(Title::imdb_id.is_in(ids)).get().await?;
    let mut existing = with_details(titles).await?;

    let (mut kept, mut changed) = (0, 0);
    for Incoming { imdb_id, detail, stats } in batch {
        let Some((mut title, current)) = existing.remove(&imdb_id) else {
            if let Detail::Movie(detail) = detail {
                create_movie(imdb_id, detail, stats, year).await?;
                kept += 1;
                changed += 1;
            }
            continue;
        };

        let (detail_changed, score) = match (current, detail) {
            (Existing::Movie(movie), Detail::Movie(detail)) => {
                unmatched.movies.remove(&imdb_id);
                (sync_movie(&movie, detail).await?, stats.score(year))
            }
            (Existing::TvShow(show), Detail::TvShow(kind)) => {
                unmatched.shows.remove(&imdb_id);
                (sync_kind(&show, Some(kind)).await?, stats.show_score(&show, year))
            }
            _ => continue,
        };
        let stats_changed = sync_stats(&mut title, stats, score).await?;
        kept += 1;
        changed += u64::from(detail_changed || stats_changed);
    }

    Ok((kept, changed))
}

async fn create_movie(imdb_id: u32, detail: MovieDetail, stats: Stats, year: i16) -> laravel::Result<()> {
    // Two plain creates, because a nested create's savepoint stays in memory until the import commits...
    let movie = create!(Movie {
        kind: detail.kind,
        _imdb_primary_title: detail.primary_title,
        _imdb_original_title: detail.original_title,
        _imdb_runtime_minutes: detail.runtime_minutes,
        _imdb_genres: detail.genres,
    })
    .await?;
    create!(Title {
        titleable: &movie,
        imdb_id,
        score: stats.score(year),
        _imdb_average_rating: stats.average_rating,
        _imdb_num_votes: stats.num_votes,
        _imdb_start_year: stats.start_year,
        _imdb_end_year: stats.end_year,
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

/// Update the movie if it differs from IMDb's copy, returning whether it did.
async fn sync_movie(movie: &ImdbMovie, detail: MovieDetail) -> laravel::Result<bool> {
    let changed = movie.kind != detail.kind
        || movie._imdb_primary_title != detail.primary_title
        || movie._imdb_original_title != detail.original_title
        || movie._imdb_runtime_minutes != detail.runtime_minutes
        || movie._imdb_genres != detail.genres;
    if changed {
        update!(Movie::query().filter(Movie::id.eq(movie.id)) {
            kind: detail.kind,
            _imdb_primary_title: detail.primary_title,
            _imdb_original_title: detail.original_title,
            _imdb_runtime_minutes: detail.runtime_minutes,
            _imdb_genres: detail.genres,
        })
        .await?;
    }

    Ok(changed)
}

/// Update the show's kind if it differs, returning whether it did.
async fn sync_kind(show: &ImdbShow, kind: Option<TvShowKind>) -> laravel::Result<bool> {
    let changed = show.kind != kind;
    if changed {
        update!(TvShow::query().filter(TvShow::id.eq(show.id)) { kind }).await?;
    }

    Ok(changed)
}

/// Update the title's IMDb values and score if any differ, returning whether they did.
async fn sync_stats(title: &mut Title, stats: Stats, score: f64) -> laravel::Result<bool> {
    let changed = title._imdb_average_rating != stats.average_rating
        || title._imdb_num_votes != stats.num_votes
        || title._imdb_start_year != stats.start_year
        || title._imdb_end_year != stats.end_year
        || title.score != score;
    if changed {
        update!(title {
            _imdb_average_rating: stats.average_rating,
            _imdb_num_votes: stats.num_votes,
            _imdb_start_year: stats.start_year,
            _imdb_end_year: stats.end_year,
            score,
        })
        .await?;
    }

    Ok(changed)
}

/// Delete movies that are no longer in IMDb's files, along with their titles.
async fn remove(imdb_ids: HashSet<u32>) -> laravel::Result<()> {
    let imdb_ids = imdb_ids.into_iter().collect::<Vec<_>>();
    for chunk in imdb_ids.chunks(BATCH_SIZE) {
        let titles = Title::query().filter(Title::imdb_id.is_in(chunk)).get().await?;
        let (movie_ids, _) = detail_ids(&titles);

        Movie::query().filter(Movie::id.is_in(movie_ids)).delete().await?;
        Title::query().filter(Title::imdb_id.is_in(chunk)).delete().await?;
    }

    Ok(())
}

/// Clear the IMDb values of shows that IMDb no longer lists as TV, returning how many still had any.
async fn clear_shows(imdb_ids: HashSet<u32>, year: i16) -> laravel::Result<u64> {
    let imdb_ids = imdb_ids.into_iter().collect::<Vec<_>>();
    let mut cleared = 0;
    for chunk in imdb_ids.chunks(BATCH_SIZE) {
        let titles = Title::query().filter(Title::imdb_id.is_in(chunk)).get().await?;
        for (mut title, current) in with_details(titles).await?.into_values() {
            let Existing::TvShow(show) = current else {
                continue;
            };
            let kind_changed = sync_kind(&show, None).await?;
            let stats = Stats::default();
            let score = stats.show_score(&show, year);
            let stats_changed = sync_stats(&mut title, stats, score).await?;
            cleared += u64::from(kind_changed || stats_changed);
        }
    }

    Ok(cleared)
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
