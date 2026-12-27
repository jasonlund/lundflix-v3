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

/// Read at least `min_pages` pages of the index, then on until a page has nothing new, and save every row.
///
/// Does nothing while the table is empty, because the first run would otherwise read every page. If `last_page`
/// still has new rows, they're saved but the sync fails.
pub async fn sync(source: &DownloadSourceClient, min_pages: u32, last_page: u32) -> laravel::Result<()> {
    if !Download::query().exists().await? {
        return Ok(());
    }

    let mut rows = HashMap::new();
    let mut new_ids = HashSet::new();
    let mut page = 1;
    let reached_last_page = loop {
        let page_rows = source.index(page).await?;
        let page_new_ids = find_new_ids(&page_rows).await?;
        let has_new = !page_new_ids.is_empty();
        new_ids.extend(page_new_ids);
        for row in page_rows {
            // A new listing pushes others onto the next page, where they're read again...
            rows.entry(row.id).or_insert(row);
        }

        if page >= last_page {
            break has_new;
        }
        if page >= min_pages && !has_new {
            break false;
        }
        page += 1;
    };

    let (read, new) = (rows.len(), new_ids.len());
    save(rows.into_values()).await?;
    if new > 0 || min_pages > 1 {
        tracing::info!(pages = page, read, new, "Synced downloads");
    }

    if reached_last_page {
        return Err(SyncError::ReachedLastPage(last_page).into());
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
    let mut rows = rows.map(|row| values(row, now));

    db::transaction(async |_| {
        loop {
            let batch: Vec<_> = rows.by_ref().take(BATCH_SIZE).collect();
            if batch.is_empty() {
                return Ok(());
            }

            db::table("downloads")
                .upsert(batch, ["download_source_id"], updates())
                .await?;
        }
    })
    .await
}

fn values(row: IndexRow, now: Timestamp) -> Values {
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
/// listing gets older, and a missing uploader.
fn updates() -> Values {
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
