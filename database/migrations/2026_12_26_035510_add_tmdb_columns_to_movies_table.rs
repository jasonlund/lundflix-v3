use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("movies", |table| {
            table.integer("tmdb_id").nullable().unique();
            table.timestamp("tmdb_checked_at").nullable();
            table.timestamp("tmdb_fetched_at").nullable();
            table.text("_tmdb_overview").nullable();
            table.text("_tmdb_tagline").nullable();
            table.string("_tmdb_status").nullable();
            table.string("_tmdb_original_language").nullable();
            table.jsonb("_tmdb_origin_country").nullable();
            table.string("_tmdb_poster_path").nullable();
            table.string("_tmdb_backdrop_path").nullable();
            table.jsonb("_tmdb_belongs_to_collection").nullable();
            table.jsonb("_tmdb_release_dates").nullable();
        })
        .await
}
