use std::time::{Duration, Instant};

use app::domain::downloads::services::download_source::{
    Category, DownloadSourceClient, DownloadSourceError, IndexRow, LAST_PAGE, LayoutChange, RESULTS_TABLE_ID,
    SOURCE_URL,
};
use laravel::http::client::{self, FakeHandler, HttpFake};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const SIGNED_OUT_PAGE: &str = include_str!("pages/signed_out.html");

/// 20 rows of the source's own markup, half movies and half TV.
fn index_page() -> String {
    include_str!("pages/index.html").replace("{{ results_table_id }}", RESULTS_TABLE_ID)
}

fn page_with(rows: &str) -> String {
    format!(
        r#"<a href="?101">Movie/4K</a>
        <table id="{RESULTS_TABLE_ID}"><thead><tr><th><tbody>{rows}</table>"#
    )
}

fn row(details: &str) -> String {
    format!(
        r#"<tr><td class="i p72"><a href="?101"></a>
        <td class="al"><a href="/t/10">The Guest 2014</a><div class="sub">{details}</div>
        <td><td><a href="/download.php/10/The.Guest.2014.download"></a><td>
        <td>1.5 GB<td>1,234<td>5,678<td>9</tr>"#
    )
}

/// The index page with the sizes of its first rows made unreadable.
fn page_with_unreadable_rows(count: usize) -> String {
    let page = index_page();
    let mut rows = page.split("</tr>");
    let unreadable = rows.by_ref().take(count).map(|row| row.replace("B<td", "?<td"));

    unreadable
        .collect::<Vec<_>>()
        .into_iter()
        .chain(rows.map(str::to_owned))
        .collect::<Vec<_>>()
        .join("</tr>")
}

fn fake_source(response: impl Into<FakeHandler>) -> HttpFake {
    client::fake()
        .with(&format!("{SOURCE_URL}/*"), response)
        .prevent_stray_requests()
}

fn new_client() -> DownloadSourceClient {
    DownloadSourceClient::new(Some("testing-uid"), Some("testing-pass"))
}

fn seconds_before(now: Timestamp, seconds: u64) -> Option<Timestamp> {
    Some(now - Duration::from_secs(seconds))
}

#[laravel::test]
async fn a_page_of_the_index_is_read(app: Application) -> laravel::Result<()> {
    // Arrange
    app.freeze_time();
    let now = laravel::now().timestamp();
    let http = fake_source(index_page());
    let source = app.resolve::<DownloadSourceClient>().await;

    // Act
    let rows = source.index(3).await?;

    // Assert
    assert_eq!(rows.len(), 20);
    assert_eq!(
        rows[2],
        IndexRow {
            id: 7_953_891,
            name: "The Other Bennet Sister S01E01 1080p WEB H264-OUTPOST31".to_owned(),
            filename: "The.Other.Bennet.Sister.S01E01.1080p.WEB.H264-OUTPOST31".to_owned(),
            category: Category::Tv,
            subcategory: "TV/Web-DL".to_owned(),
            size: 2_244_120_412,
            completed: 11,
            availability: 10,
            demand: 6,
            free: false,
            uploader: Some("Marlowe".to_owned()),
            published_at: seconds_before(now, 270),
        }
    );
    assert_eq!(
        rows[3],
        IndexRow {
            id: 7_953_889,
            name: "Locked In 2023 DV 2160p WEB H265-RVKD".to_owned(),
            filename: "Locked.In.2023.DV.2160p.WEB.H265-RVKD".to_owned(),
            category: Category::Movies,
            subcategory: "Movie/4K".to_owned(),
            size: 14_066_017_894,
            completed: 7,
            availability: 8,
            demand: 17,
            free: true,
            uploader: Some("Marlowe".to_owned()),
            published_at: seconds_before(now, 282),
        }
    );
    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.url() == format!("{SOURCE_URL}/t?72;73;p=3")
            && request.has_header("cookie", "uid=testing-uid; pass=testing-pass")
    });

    Ok(())
}

#[laravel::test]
async fn counts_may_have_thousands_separators(_app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_source(page_with(&row("7.0 2014 Thriller | 1.0 hours ago by Wren")));

    // Act
    let rows = new_client().index(1).await?;

    // Assert
    assert_eq!(
        (rows[0].completed, rows[0].availability, rows[0].demand),
        (1_234, 5_678, 9)
    );

    Ok(())
}

#[laravel::test]
async fn the_uploader_and_age_can_be_missing(app: Application) -> laravel::Result<()> {
    // Arrange
    app.freeze_time();
    let hour_ago = seconds_before(laravel::now().timestamp(), 3_600);
    let details = [
        "7.0 2014 Thriller | 1.0 hours ago",
        "7.0 2014 Thriller | by Wren",
        "7.0 2014 Thriller | a while ago by Wren",
        "7.0 2014 Thriller",
        "",
    ];
    let _http = fake_source(page_with(&details.map(row).concat()));

    // Act
    let rows = new_client().index(1).await?;

    // Assert
    let read: Vec<_> = rows
        .iter()
        .map(|row| (row.uploader.as_deref(), row.published_at))
        .collect();
    assert_eq!(
        read,
        [
            (None, hour_ago),
            (Some("Wren"), None),
            (Some("Wren"), None),
            (None, None),
            (None, None),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn ages_are_read_in_every_unit(app: Application) -> laravel::Result<()> {
    // Arrange
    app.freeze_time();
    let now = laravel::now().timestamp();
    let ages = [
        ("1 minute", 60),
        ("2.3 hours", 8_280),
        ("1.5 days", 129_600),
        ("2.0 weeks", 1_209_600),
        ("1.0 months", 2_592_000),
        ("2.0 years", 63_072_000),
    ];
    let _http = fake_source(page_with(
        &ages.map(|(age, _)| row(&format!("2014 | {age} ago by Wren"))).concat(),
    ));

    // Act
    let rows = new_client().index(1).await?;

    // Assert
    let read: Vec<_> = rows.iter().map(|row| row.published_at).collect();
    assert_eq!(read, ages.map(|(_, seconds)| seconds_before(now, seconds)));

    Ok(())
}

#[laravel::test]
async fn a_sign_in_page_means_the_login_expired(_app: Application) {
    // Arrange
    let _http = fake_source(SIGNED_OUT_PAGE);

    // Act
    let result = new_client().index(1).await;

    // Assert
    assert!(matches!(result, Err(DownloadSourceError::LoginExpired)));
}

#[laravel::test]
async fn a_missing_results_table_is_a_layout_change(_app: Application) {
    // Arrange
    let _http = fake_source(index_page().replace(RESULTS_TABLE_ID, "something-else"));

    // Act
    let result = new_client().index(1).await;

    // Assert
    assert!(matches!(
        result,
        Err(DownloadSourceError::LayoutChanged(LayoutChange::MissingTable))
    ));
}

#[laravel::test]
async fn a_table_without_rows_is_a_layout_change(_app: Application) {
    // Arrange
    let _http = fake_source(page_with(""));

    // Act
    let result = new_client().index(1).await;

    // Assert
    assert!(matches!(
        result,
        Err(DownloadSourceError::LayoutChanged(LayoutChange::NoRows))
    ));
}

#[laravel::test]
async fn a_tenth_of_the_rows_can_be_unreadable(_app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_source(page_with_unreadable_rows(2));

    // Act
    let rows = new_client().index(1).await?;

    // Assert
    assert_eq!(rows.len(), 18);
    assert_eq!(rows[0].id, 7_953_891);

    Ok(())
}

#[laravel::test]
async fn a_row_whose_category_is_not_listed_is_unreadable(_app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_source(index_page().replace(r#"<a href="?4">TV/Xvid</a>"#, ""));

    // Act
    let rows = new_client().index(1).await?;

    // Assert
    assert_eq!(rows.len(), 19);
    assert!(rows.iter().all(|row| !row.name.contains("XviD")));

    Ok(())
}

#[laravel::test]
async fn a_missing_category_list_is_a_layout_change(_app: Application) {
    // Arrange
    let page = index_page();
    let table = page.find("<table").unwrap();
    let _http = fake_source(&page[table..]);

    // Act
    let result = new_client().index(1).await;

    // Assert
    assert!(matches!(
        result,
        Err(DownloadSourceError::LayoutChanged(LayoutChange::UnreadableRows {
            unreadable: 20,
            total: 20
        }))
    ));
}

#[laravel::test]
async fn more_unreadable_rows_are_a_layout_change(_app: Application) {
    // Arrange
    let _http = fake_source(page_with_unreadable_rows(3));

    // Act
    let result = new_client().index(1).await;

    // Assert
    assert!(matches!(
        result,
        Err(DownloadSourceError::LayoutChanged(LayoutChange::UnreadableRows {
            unreadable: 3,
            total: 20
        }))
    ));
}

#[laravel::test]
async fn a_rate_limited_request_is_sent_again_after_the_wait_it_asks_for(_app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_source(
        client::sequence()
            .push(client::response().status(429).header("retry-after", "60"))
            .push(index_page()),
    );

    // Act
    let rows = new_client().index(1).await?;

    // Assert
    assert_eq!(rows.len(), 20);
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test]
async fn a_wait_that_is_too_long_makes_the_source_unavailable(_app: Application) {
    // Arrange
    let http = fake_source(client::response().status(429).header("retry-after", "3600"));

    // Act
    let result = new_client().index(1).await;

    // Assert
    assert!(matches!(
        result,
        Err(DownloadSourceError::Unavailable { status: Some(status), .. }) if status == 429
    ));
    http.assert_sent_count(1);
}

#[laravel::test]
async fn temporary_failures_are_retried(_app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_source(
        client::sequence()
            .push(client::failed_connection())
            .push(503)
            .push(500)
            .push(index_page()),
    );

    // Act
    let rows = new_client().index(1).await?;

    // Assert
    assert_eq!(rows.len(), 20);
    http.assert_sent_count(4);

    Ok(())
}

#[laravel::test]
async fn the_source_is_unavailable_after_four_failed_attempts(_app: Application) {
    // Arrange
    let http = fake_source(502);

    // Act
    let result = new_client().index(1).await;

    // Assert
    assert!(matches!(
        result,
        Err(DownloadSourceError::Unavailable { status: Some(status), source: None }) if status == 502
    ));
    http.assert_sent_count(4);
}

#[laravel::test]
async fn permanent_failures_are_not_retried(_app: Application) {
    // Arrange
    let http = fake_source(404);

    // Act
    let result = new_client().index(1).await;

    // Assert
    assert!(matches!(
        result,
        Err(DownloadSourceError::Unavailable { status: Some(status), .. }) if status == 404
    ));
    http.assert_sent_count(1);
}

#[laravel::test]
async fn nothing_is_sent_without_both_credentials(_app: Application) {
    for (uid, pass) in [
        (None, None),
        (Some("testing-uid"), None),
        (None, Some("testing-pass")),
        (Some("testing-uid"), Some(" ")),
    ] {
        // Arrange
        let http = fake_source(index_page());

        // Act
        let result = DownloadSourceClient::new(uid, pass).index(1).await;

        // Assert
        assert!(matches!(result, Err(DownloadSourceError::MissingCredentials)));
        http.assert_nothing_sent();
    }
}

#[laravel::test]
async fn nothing_is_sent_for_a_page_the_source_does_not_have(_app: Application) {
    for page in [0, LAST_PAGE + 1] {
        // Arrange
        let http = fake_source(index_page());

        // Act
        let result = new_client().index(page).await;

        // Assert
        assert!(matches!(result, Err(DownloadSourceError::PageOutOfRange(out)) if out == page));
        http.assert_nothing_sent();
    }
}

#[laravel::test]
async fn errors_never_hold_the_cookies(_app: Application) {
    // Arrange
    let http = client::fake()
        .with(
            &format!("{SOURCE_URL}/*p=1"),
            client::response()
                .status(404)
                .header("set-cookie", "uid=testing-uid; pass=testing-pass"),
        )
        .with(&format!("{SOURCE_URL}/*p=2"), client::failed_connection())
        .with(&format!("{SOURCE_URL}/*p=3"), SIGNED_OUT_PAGE)
        .with(&format!("{SOURCE_URL}/*p=4"), "")
        .prevent_stray_requests();
    let malformed = DownloadSourceClient::new(Some("testing-uid"), Some("testing-pass\u{7f}"));

    // Act
    let mut errors = vec![malformed.index(1).await.unwrap_err()];
    for page in 1..=4 {
        errors.push(new_client().index(page).await.unwrap_err());
    }

    // Assert
    for error in errors {
        let shown = format!("{error} {error:?}");
        assert!(
            !shown.contains("testing-uid") && !shown.contains("testing-pass"),
            "{shown}"
        );
    }
    http.assert_sent_count(7);
}

#[laravel::test]
async fn requests_are_spaced_out(_app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_source(index_page());
    let source = new_client();
    let started = Instant::now();

    // Act
    source.index(1).await?;
    source.index(2).await?;

    // Assert
    assert!(started.elapsed() >= Duration::from_millis(1_200));

    Ok(())
}
