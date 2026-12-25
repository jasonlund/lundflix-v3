use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tv_shows", |table| {
            table.id();
            table.enumeration("kind", ["tv_series", "tv_mini_series"]);
            table.text("_imdb_primary_title");
            table.text("_imdb_original_title").nullable();
            table.jsonb("_imdb_genres").default("[]");
            table.timestamps();
        })
        .await
}
