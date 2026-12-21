use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("movies", |table| {
            table.id();
            table.enumeration("kind", ["movie", "tv_movie"]);
            table.text("primary_title");
            table.text("original_title").nullable();
            table.integer("runtime_minutes").nullable();
            table.jsonb("genres").default("[]");
            table.timestamps();
        })
        .await
}
