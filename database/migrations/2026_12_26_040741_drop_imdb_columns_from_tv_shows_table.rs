use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("tv_shows", |table| {
            table.drop_column(["_imdb_primary_title", "_imdb_original_title", "_imdb_genres"]);
            table
                .enumeration("kind", ["tv_series", "tv_mini_series"])
                .nullable()
                .change();
        })
        .await
}
