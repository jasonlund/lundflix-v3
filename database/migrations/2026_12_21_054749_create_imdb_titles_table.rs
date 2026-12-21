use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("imdb_titles", |table| {
            table.integer("tconst").primary();
            table.string("title_type");
            table.text("primary_title");
            table.text("original_title").nullable();
            table.small_integer("start_year").nullable();
            table.small_integer("end_year").nullable();
            // Some IMDb runtimes are longer than a small integer can hold.
            table.integer("runtime_minutes").nullable();
            table.string("genres").nullable();
            table.decimal("rating", 3, 1).nullable();
            table.integer("votes").nullable();
            table.timestamp("updated_at");
        })
        .await
}
