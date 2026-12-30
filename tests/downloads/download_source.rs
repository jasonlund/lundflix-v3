use std::io::Write;
use std::time::{Duration, Instant};

use app::domain::downloads::services::download_source::{
    Category, DownloadSourceClient, DownloadSourceError, IndexRow, LAST_PAGE, LayoutChange, ListedTitle,
    RESULTS_TABLE_ID, SOURCE_URL, TitleQuery,
};
use flate2::Compression;
use flate2::write::GzEncoder;
use laravel::http::client::{self, FakeHandler, FakeResponse, HttpFake};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

use crate::pages::{SIGNED_OUT_PAGE, page_with, row};

const MOVIE_BY_IMDB_ID: &str = include_str!("pages/movie_by_imdb_id.html");
const MOVIES_BY_IMDB_IDS: &str = include_str!("pages/movies_by_imdb_ids.html");
const SHOWS_WITHOUT_IMDB_IDS: &str = include_str!("pages/shows_without_imdb_ids.html");
const NO_MATCHES: &str = include_str!("pages/no_matches.html");
const MOVIE_WITH_SYMBOLS: &str = include_str!("pages/movie_with_symbols.html");
const SHOWS_BY_NAME: &str = include_str!("pages/shows_by_name.html");

/// 20 rows of the source's own markup, half movies and half TV.
fn index_page() -> String {
    saved_page(include_str!("pages/index.html"))
}

fn saved_page(html: &str) -> String {
    html.replace("{{ results_table_id }}", RESULTS_TABLE_ID)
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

fn gzip(html: &str) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(html.as_bytes()).unwrap();

    encoder.finish().unwrap()
}

fn compressed(body: Vec<u8>) -> FakeResponse {
    client::response().header("content-encoding", "gzip").body(body)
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
    let _http = fake_source(page_with(&row(10, "7.0 2014 Thriller | 1.0 hours ago by Wren")));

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
    let _http = fake_source(page_with(&details.map(|details| row(10, details)).concat()));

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
        &ages
            .map(|(age, _)| row(10, &format!("2014 | {age} ago by Wren")))
            .concat(),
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

#[laravel::test]
async fn a_movie_is_found_by_its_imdb_id(_app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_source(saved_page(MOVIE_BY_IMDB_ID));

    // Act
    let movies = new_client().find_movies(TitleQuery::ImdbIds(&[86_250])).await?;

    // Assert
    assert_eq!(
        movies,
        [ListedTitle {
            title: "Scarface".to_owned(),
            year: Some(1983),
            imdb_id: Some(86_250),
        }]
    );
    http.assert_sent_count(1);
    http.assert_sent(|request| {
        request.url() == format!("{SOURCE_URL}/movies?q=tt0086250")
            && request.has_header("cookie", "uid=testing-uid; pass=testing-pass")
    });

    Ok(())
}

#[laravel::test]
async fn shows_are_found_by_name_in_the_order_of_the_page(_app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_source(saved_page(SHOWS_BY_NAME));

    // Act
    let shows = new_client().find_shows(TitleQuery::Name("The Pitt")).await?;

    // Assert
    let found: Vec<_> = shows
        .iter()
        .map(|show| (show.title.as_str(), show.year, show.imdb_id))
        .collect();
    assert_eq!(
        found,
        [
            ("The Pitt", Some(2025), Some(31_938_062)),
            (
                "Flesh and Blood: The Hammer Heritage of Horror",
                Some(1994),
                Some(199_528)
            ),
            ("Hitting the Apex", Some(2015), Some(4_973_112)),
            (
                "THE FURTHER MIS-ADVENTURES OF CLIFF BOOTH",
                Some(2026),
                Some(36_408_401)
            ),
            ("Ex-S: The Wicker Man", Some(1998), Some(1_310_436)),
            ("Voyage of Time: The IMAX Experience", Some(2016), Some(6_024_606)),
        ]
    );
    http.assert_sent(|request| request.url() == format!("{SOURCE_URL}/tv?q=The+Pitt"));

    Ok(())
}

#[laravel::test]
async fn several_imdb_ids_are_found_in_one_search(_app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_source(saved_page(MOVIES_BY_IMDB_IDS));

    // Act
    let movies = new_client()
        .find_movies(TitleQuery::ImdbIds(&[86_250, 234_215]))
        .await?;

    // Assert
    let ids: Vec<_> = movies.iter().map(|movie| movie.imdb_id).collect();
    assert_eq!(ids, [Some(234_215), Some(86_250)]);
    http.assert_sent_count(1);
    http.assert_sent(|request| request.url() == format!("{SOURCE_URL}/movies?q=tt0086250%7Ctt0234215"));

    Ok(())
}

#[laravel::test]
async fn a_listed_title_may_have_no_imdb_id(_app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_source(saved_page(SHOWS_WITHOUT_IMDB_IDS));

    // Act
    let shows = new_client()
        .find_shows(TitleQuery::Name("The Great British Bake Off"))
        .await?;

    // Assert
    let ids: Vec<_> = shows.iter().map(|show| show.imdb_id).collect();
    assert_eq!(ids, [None, None, Some(4_057_258), Some(1_877_368)]);

    Ok(())
}

#[laravel::test]
async fn no_matches_is_an_empty_list(_app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_source(NO_MATCHES);

    // Act
    let movies = new_client().find_movies(TitleQuery::Name("zzqqxxyy")).await?;

    // Assert
    assert_eq!(movies, []);

    Ok(())
}

#[laravel::test]
async fn a_missing_results_section_is_a_layout_change(_app: Application) {
    // Arrange
    let _http = fake_source(NO_MATCHES.replace("mGrid", "something-else"));

    // Act
    let result = new_client().find_movies(TitleQuery::Name("zzqqxxyy")).await;

    // Assert
    assert!(matches!(
        result,
        Err(DownloadSourceError::LayoutChanged(LayoutChange::MissingListedTitles))
    ));
}

#[laravel::test]
async fn names_with_symbols_are_encoded_and_titles_decoded(_app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_source(saved_page(MOVIE_WITH_SYMBOLS));
    let name = "Fast & Furious Presents: Hobbs & Shaw";

    // Act
    let movies = new_client().find_movies(TitleQuery::Name(name)).await?;

    // Assert
    assert_eq!(movies.len(), 1);
    assert_eq!(movies[0].title, name);
    http.assert_sent(|request| {
        request.url() == format!("{SOURCE_URL}/movies?q=Fast+%26+Furious+Presents%3A+Hobbs+%26+Shaw")
    });

    Ok(())
}

#[laravel::test]
async fn a_listed_title_may_have_no_year(_app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = fake_source(MOVIE_BY_IMDB_ID.replace(" (1983)", ""));

    // Act
    let movies = new_client().find_movies(TitleQuery::ImdbIds(&[86_250])).await?;

    // Assert
    assert_eq!(movies.len(), 1);
    assert_eq!((movies[0].title.as_str(), movies[0].year), ("Scarface", None));

    Ok(())
}

#[laravel::test]
async fn a_result_with_an_unexpected_title_year_or_link_is_unreadable(_app: Application) {
    for (expected, unexpected) in [
        (">Scarface</a>", "></a>"),
        ("(1983)", "1983"),
        ("(1983)", "(83)"),
        ("(1983)", "(1983-1985)"),
        (
            "https://www.imdb.com/title/tt0086250/",
            "https://example.com/tt0086250/",
        ),
        (
            "https://www.imdb.com/title/tt0086250/",
            "https://www.imdb.com/title/86250/",
        ),
    ] {
        // Arrange
        let _http = fake_source(MOVIE_BY_IMDB_ID.replace(expected, unexpected));

        // Act
        let result = new_client().find_movies(TitleQuery::ImdbIds(&[86_250])).await;

        // Assert
        assert!(
            matches!(
                result,
                Err(DownloadSourceError::LayoutChanged(LayoutChange::UnreadableRows {
                    unreadable: 1,
                    total: 1
                }))
            ),
            "{unexpected}: {result:?}"
        );
    }
}

#[laravel::test]
async fn a_pipe_in_a_name_is_searched_as_a_space(_app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_source(NO_MATCHES);

    // Act
    new_client().find_movies(TitleQuery::Name(" Face|Off ")).await?;

    // Assert
    http.assert_sent(|request| request.url() == format!("{SOURCE_URL}/movies?q=Face+Off"));

    Ok(())
}

#[laravel::test]
async fn nothing_is_sent_for_a_blank_query(_app: Application) -> laravel::Result<()> {
    for query in [
        TitleQuery::Name(""),
        TitleQuery::Name(" "),
        TitleQuery::Name("|"),
        TitleQuery::ImdbIds(&[]),
    ] {
        // Arrange
        let http = fake_source(saved_page(MOVIE_BY_IMDB_ID));

        // Act
        let movies = new_client().find_movies(query).await?;

        // Assert
        assert_eq!(movies, []);
        http.assert_nothing_sent();
    }

    Ok(())
}

#[laravel::test]
async fn as_many_imdb_ids_as_the_source_returns_are_sent(_app: Application) -> laravel::Result<()> {
    // Arrange
    let http = fake_source(NO_MATCHES);

    // Act
    new_client().find_movies(TitleQuery::ImdbIds(&[86_250; 48])).await?;

    // Assert
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn nothing_is_sent_for_more_imdb_ids_than_the_source_returns(_app: Application) {
    // Arrange
    let http = fake_source(NO_MATCHES);

    // Act
    let result = new_client().find_movies(TitleQuery::ImdbIds(&[86_250; 49])).await;

    // Assert
    assert!(matches!(result, Err(DownloadSourceError::TooManyImdbIds(49))));
    http.assert_nothing_sent();
}

#[laravel::test]
async fn a_lookup_needs_a_login_that_works(_app: Application) {
    // Arrange
    let _http = fake_source(SIGNED_OUT_PAGE);

    // Act
    let result = new_client().find_shows(TitleQuery::Name("The Pitt")).await;

    // Assert
    assert!(matches!(result, Err(DownloadSourceError::LoginExpired)));
}

#[laravel::test]
async fn a_lookup_is_spaced_out_from_an_index_request(_app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = client::fake()
        .with(&format!("{SOURCE_URL}/t?*"), index_page())
        .with(&format!("{SOURCE_URL}/movies?*"), NO_MATCHES)
        .prevent_stray_requests();
    let source = new_client();
    let started = Instant::now();

    // Act
    source.index(1).await?;
    source.find_movies(TitleQuery::Name("Scarface")).await?;

    // Assert
    assert!(started.elapsed() >= Duration::from_millis(1_200));

    Ok(())
}

#[laravel::test]
async fn compressed_pages_are_read(_app: Application) -> laravel::Result<()> {
    // Arrange
    let _http = client::fake()
        .with(&format!("{SOURCE_URL}/t?*"), compressed(gzip(&index_page())))
        .with(&format!("{SOURCE_URL}/movies?*"), compressed(gzip(MOVIE_BY_IMDB_ID)))
        .prevent_stray_requests();
    let source = new_client();

    // Act
    let rows = source.index(1).await?;
    let movies = source.find_movies(TitleQuery::ImdbIds(&[86_250])).await?;

    // Assert
    assert_eq!(rows.len(), 20);
    assert_eq!(movies.len(), 1);

    Ok(())
}

#[laravel::test]
async fn a_compressed_sign_in_page_means_the_login_expired(_app: Application) {
    // Arrange
    let _http = fake_source(compressed(gzip(SIGNED_OUT_PAGE)));

    // Act
    let result = new_client().index(1).await;

    // Assert
    assert!(matches!(result, Err(DownloadSourceError::LoginExpired)));
}

#[laravel::test]
async fn a_compressed_page_that_is_cut_short_is_an_error(_app: Application) {
    // Arrange
    let mut body = gzip(&index_page());
    body.truncate(body.len() / 2);
    let _http = fake_source(compressed(body));

    // Act
    let result = new_client().index(1).await;

    // Assert
    assert!(matches!(result, Err(DownloadSourceError::UnreadablePage(_))));
}
