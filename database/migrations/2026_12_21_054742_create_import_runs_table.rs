use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("import_runs", |table| {
            table.id();
            table.string("source");
            table.enumeration("status", ["running", "succeeded", "failed", "skipped"]);
            table.timestamp("started_at");
            table.timestamp("finished_at").nullable();
            table.jsonb("files").default("{}");
            table.integer("rows_read").default(0);
            table.integer("rows_kept").default(0);
            table.integer("rows_changed").default(0);
            table.integer("rows_removed").default(0);
            table.integer("rows_malformed").default(0);
            table.text("error").nullable();
        })
        .await
}
