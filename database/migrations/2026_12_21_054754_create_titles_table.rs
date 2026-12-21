use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("titles", |table| {
            table.id();
            // Written out instead of `morphs` so each movie or show has exactly one title.
            table.string("titleable_type");
            table.big_integer("titleable_id");
            table.unique(["titleable_type", "titleable_id"]);
            table.integer("imdb_id").nullable().unique();
            table.decimal("imdb_rating", 3, 1).nullable();
            table.integer("imdb_votes").nullable();
            table.small_integer("start_year").nullable();
            table.small_integer("end_year").nullable();
            table.double("score").default(0).index();
            table.timestamps();
        })
        .await
}
