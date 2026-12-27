use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("tv_shows", |table| {
            table.integer("tvmaze_id").unique();
            table.integer("tvdb_id").nullable().unique();
            table.text("_tvmaze_name");
            table.string("_tvmaze_type");
            table.string("_tvmaze_status");
            table.string("_tvmaze_language").nullable();
            table.jsonb("_tvmaze_genres");
            table.date("_tvmaze_premiered").nullable();
            table.date("_tvmaze_ended").nullable();
            table.integer("_tvmaze_runtime").nullable();
            table.integer("_tvmaze_average_runtime").nullable();
            table.jsonb("_tvmaze_schedule");
            table.jsonb("_tvmaze_network").nullable();
            table.jsonb("_tvmaze_web_channel").nullable();
            table.jsonb("_tvmaze_image").nullable();
            table.text("_tvmaze_summary").nullable();
            table.integer("_tvmaze_weight");
            table.text("_tvmaze_url");
            table.timestamp("_tvmaze_updated");
        })
        .await
}
