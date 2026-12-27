use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("downloads", |table| {
            table.id();
            table.integer("download_source_id").unique();
            table.text("_download_source_name");
            table.text("_download_source_filename");
            table.small_integer("_download_source_category");
            table.string("_download_source_subcategory");
            table.big_integer("_download_source_size_bytes");
            table.integer("_download_source_availability");
            table.integer("_download_source_demand");
            table.integer("_download_source_completed").nullable();
            table.boolean("_download_source_free").nullable();
            table.string("_download_source_uploader").nullable();
            table.timestamp("_download_source_published_at").nullable();
            table.timestamps();
        })
        .await
}
