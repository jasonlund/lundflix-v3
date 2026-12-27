use app::domain::sources::batches::send_in_batches;
use tokio::sync::mpsc;

#[laravel::test]
fn rows_arrive_in_full_batches_then_the_rest() {
    // Arrange
    let (sender, mut batches) = mpsc::channel(3);

    // Act
    let result = send_in_batches((1..=5).map(Ok::<_, String>), 2, &sender);

    // Assert
    assert_eq!(result, Ok(()));
    assert_eq!(batches.try_recv(), Ok(vec![1, 2]));
    assert_eq!(batches.try_recv(), Ok(vec![3, 4]));
    assert_eq!(batches.try_recv(), Ok(vec![5]));
}

#[laravel::test]
fn rows_stop_being_read_once_the_receiver_is_gone() {
    // Arrange
    let (sender, batches) = mpsc::channel(1);
    let mut read = 0;
    let rows = (1..=100).map(|row| {
        read += 1;
        Ok::<_, String>(row)
    });
    drop(batches);

    // Act
    let result = send_in_batches(rows, 2, &sender);

    // Assert
    assert_eq!(result, Ok(()));
    assert_eq!(read, 2);
}
