use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("import_runs", |table| {
            table.integer("rows_failed").default(0);
        })
        .await
}
