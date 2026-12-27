use tokio::sync::mpsc;

/// Send a file's rows from a blocking reader to an async import, `size` at a time, until the rows end or the
/// receiver stops listening.
///
/// A row that can't be read ends the batches, and its error is returned.
pub fn send_in_batches<T, E>(
    rows: impl Iterator<Item = Result<T, E>>,
    size: usize,
    sender: &mpsc::Sender<Vec<T>>,
) -> Result<(), E> {
    let mut rows = rows.fuse();

    loop {
        let batch = rows.by_ref().take(size).collect::<Result<Vec<_>, _>>()?;
        if batch.is_empty() || sender.blocking_send(batch).is_err() {
            return Ok(());
        }
    }
}
