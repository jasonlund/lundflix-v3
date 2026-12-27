use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("episodes", |table| {
            table.id();
            table.integer("tvmaze_id").unique();
            table.foreign_id("tv_show_id").constrained().cascade_on_delete();
            table.text("_tvmaze_name");
            table.text("_tvmaze_url");
            table.integer("_tvmaze_season");
            table.integer("_tvmaze_number").nullable();
            table.string("_tvmaze_type");
            table.date("_tvmaze_airdate").nullable();
            table.time("_tvmaze_airtime").nullable();
            table.timestamp_tz("_tvmaze_airstamp").nullable();
            table.integer("_tvmaze_runtime").nullable();
            table.text("_tvmaze_summary").nullable();
            table.jsonb("_tvmaze_image").nullable();
            table.timestamp("airs_at").nullable().index();
            table.timestamps();

            table.index(["tv_show_id", "_tvmaze_season"]);
        })
        .await
}
