use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tv_seasons", |table| {
            table.id();
            table.integer("tvmaze_id").unique();
            table.foreign_id("tv_show_id").constrained().cascade_on_delete();
            table.integer("_tvmaze_number");
            table.jsonb("_tvmaze_network").nullable();
            table.jsonb("_tvmaze_web_channel").nullable();
            table.timestamps();

            table.unique(["tv_show_id", "_tvmaze_number"]);
        })
        .await
}
