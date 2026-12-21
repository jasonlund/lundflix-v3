use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tv_shows", |table| {
            table.id();
            table.enumeration("kind", ["tv_series", "tv_mini_series"]);
            table.text("primary_title");
            table.text("original_title").nullable();
            table.jsonb("genres").default("[]");
            table.timestamps();
        })
        .await
}
