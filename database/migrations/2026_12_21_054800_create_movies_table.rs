use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("movies", |table| {
            table.id();
            table.enumeration("kind", ["movie", "tv_movie"]);
            table.text("_imdb_primary_title");
            table.text("_imdb_original_title").nullable();
            table.integer("_imdb_runtime_minutes").nullable();
            table.jsonb("_imdb_genres").default("[]");
            table.timestamps();
        })
        .await
}
