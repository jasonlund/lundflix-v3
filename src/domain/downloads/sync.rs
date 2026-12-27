use std::collections::{HashMap, HashSet};

use laravel::db::{self, Values, excluded, raw, values};
use laravel::time::Timestamp;

use super::Download;
use super::services::download_source::{DownloadSourceClient, IndexRow};

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("Page {0} is the last and still had new downloads, so older ones may be missing")]
    ReachedLastPage(u32),
}

/// How many rows are saved in one statement, which can bind 65,535 values.
const BATCH_SIZE: usize = 1_000;

/// How many pages of the index a sync reads.
pub struct PageLimits {
    /// Read this many, even when they have nothing new.
    pub min: u32,
    /// Stop after this many, even when the last still has new rows.
    pub max: u32,
}

/// Read the index from page 1 until a page has nothing new, within the limits, and save every row.
///
/// Does nothing while the table is empty, because the first run would otherwise read every page. If the last page
/// allowed still has new rows, they're saved but the sync fails.
pub async fn sync(source: &DownloadSourceClient, limits: PageLimits) -> laravel::Result<()> {
    if !Download::query().exists().await? {
        return Ok(());
    }

    let mut rows = HashMap::new();
    let mut new_ids = HashSet::new();
    let mut page = 1;
    let last_page_had_new = loop {
        let page_rows = source.index(page).await?;
        let page_new_ids = find_new_ids(&page_rows).await?;
        let has_new = !page_new_ids.is_empty();
        new_ids.extend(page_new_ids);
        for row in page_rows {
            // A new download pushes others onto the next page, where they're read again...
            rows.entry(row.id).or_insert(row);
        }

        if page >= limits.max {
            break has_new;
        }
        if page >= limits.min && !has_new {
            break false;
        }
        page += 1;
    };

    let (read, new) = (rows.len(), new_ids.len());
    save(rows.into_values()).await?;
    // Short runs usually find nothing, but the daily run always logs, to show that it ran...
    if new > 0 || limits.min > 1 {
        tracing::info!(pages = page, read, new, "Synced downloads");
    }

    if last_page_had_new {
        return Err(SyncError::ReachedLastPage(limits.max).into());
    }

    Ok(())
}

async fn find_new_ids(rows: &[IndexRow]) -> laravel::Result<HashSet<u32>> {
    let mut ids: HashSet<_> = rows.iter().map(|row| row.id).collect();
    let existing = Download::query()
        .filter(Download::download_source_id.is_in(&ids))
        .pluck(Download::download_source_id)
        .await?;
    for id in existing {
        ids.remove(&id);
    }

    Ok(ids)
}

/// Save the rows in one transaction. If only the newest were saved, the next run would stop at them and leave a gap.
async fn save(rows: impl Iterator<Item = IndexRow>) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let mut rows = rows.map(|row| row_values(row, now));

    db::transaction(async |_| {
        loop {
            let batch: Vec<_> = rows.by_ref().take(BATCH_SIZE).collect();
            if batch.is_empty() {
                return Ok(());
            }

            db::table("downloads")
                .upsert(batch, ["download_source_id"], updates_on_conflict())
                .await?;
        }
    })
    .await
}

fn row_values(row: IndexRow, now: Timestamp) -> Values {
    values! {
        download_source_id: row.id,
        _download_source_name: row.name,
        _download_source_filename: row.filename,
        _download_source_category: row.category as i16,
        _download_source_subcategory: row.subcategory,
        _download_source_size_bytes: row.size,
        _download_source_availability: row.availability,
        _download_source_demand: row.demand,
        _download_source_completed: row.completed,
        _download_source_free: row.free,
        _download_source_uploader: row.uploader,
        _download_source_published_at: row.published_at,
        created_at: now,
        updated_at: now,
    }
}

/// What an existing row takes from the page: everything but its published time, which gets less exact as the
/// download gets older, and a missing uploader.
fn updates_on_conflict() -> Values {
    values! {
        _download_source_name: excluded("_download_source_name"),
        _download_source_filename: excluded("_download_source_filename"),
        _download_source_category: excluded("_download_source_category"),
        _download_source_subcategory: excluded("_download_source_subcategory"),
        _download_source_size_bytes: excluded("_download_source_size_bytes"),
        _download_source_availability: excluded("_download_source_availability"),
        _download_source_demand: excluded("_download_source_demand"),
        _download_source_completed: excluded("_download_source_completed"),
        _download_source_free: excluded("_download_source_free"),
        _download_source_uploader: raw!("coalesce(excluded._download_source_uploader, downloads._download_source_uploader)"),
        _download_source_published_at: raw!(
            "coalesce(downloads._download_source_published_at, excluded._download_source_published_at)"
        ),
        updated_at: excluded("updated_at"),
    }
}
