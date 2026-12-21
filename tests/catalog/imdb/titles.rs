use app::domain::catalog::services::imdb::ImdbError;
use app::domain::catalog::services::imdb::titles::{self, TitleCounts, TitleRow, TitleType};

use super::gzip;

const HEADER: &str =
    "tconst\ttitleType\tprimaryTitle\toriginalTitle\tisAdult\tstartYear\tendYear\truntimeMinutes\tgenres\n";

/// Every title kept from the lines, with the counts after reading them all.
fn read(lines: &[&str]) -> (Vec<TitleRow>, TitleCounts) {
    let file = gzip(&format!("{HEADER}{}", lines.concat()));
    let mut titles = titles::read(file.path()).unwrap();
    let rows = titles.by_ref().collect::<Result<_, _>>().unwrap();

    (rows, titles.counts())
}

#[laravel::test]
fn movies_and_series_are_kept_with_every_field() {
    // Arrange
    let lines = [
        "tt2980592\tmovie\tThe Guest\tThe Guest\t0\t2014\t\\N\t100\tAction,Thriller\n",
        "tt0098936\ttvSeries\tTwin Peaks\tTwin Peaks\t0\t1990\t1991\t47\tCrime,Drama,Mystery\n",
        "tt4093826\ttvMiniSeries\tTwin Peaks: The Return\tTwin Peaks\t0\t2017\t2017\t60\tDrama\n",
        "tt0105665\ttvMovie\tDas Boot\tDas Boot\t0\t1985\t\\N\t\\N\t\\N\n",
    ];

    // Act
    let (rows, counts) = read(&lines);

    // Assert
    assert_eq!(
        rows,
        [
            TitleRow {
                tconst: 2_980_592,
                title_type: TitleType::Movie,
                primary_title: "The Guest".to_owned(),
                original_title: "The Guest".to_owned(),
                start_year: Some(2014),
                end_year: None,
                runtime_minutes: Some(100),
                genres: Some("Action,Thriller".to_owned()),
            },
            TitleRow {
                tconst: 98_936,
                title_type: TitleType::TvSeries,
                primary_title: "Twin Peaks".to_owned(),
                original_title: "Twin Peaks".to_owned(),
                start_year: Some(1990),
                end_year: Some(1991),
                runtime_minutes: Some(47),
                genres: Some("Crime,Drama,Mystery".to_owned()),
            },
            TitleRow {
                tconst: 4_093_826,
                title_type: TitleType::TvMiniSeries,
                primary_title: "Twin Peaks: The Return".to_owned(),
                original_title: "Twin Peaks".to_owned(),
                start_year: Some(2017),
                end_year: Some(2017),
                runtime_minutes: Some(60),
                genres: Some("Drama".to_owned()),
            },
            TitleRow {
                tconst: 105_665,
                title_type: TitleType::TvMovie,
                primary_title: "Das Boot".to_owned(),
                original_title: "Das Boot".to_owned(),
                start_year: Some(1985),
                end_year: None,
                runtime_minutes: None,
                genres: None,
            },
        ]
    );
    assert_eq!(
        counts,
        TitleCounts {
            read: 4,
            kept: 4,
            malformed: 0,
            invalid_values: 0,
        }
    );
}

#[laravel::test]
fn adult_titles_and_other_types_are_dropped_without_being_malformed() {
    // Arrange
    let lines = [
        "tt0000001\tmovie\tAdult Film\tAdult Film\t1\t2001\t\\N\t90\tAdult\n",
        "tt0000002\tshort\tA Short\tA Short\t0\t1894\t\\N\t1\tShort\n",
        "tt0000003\ttvEpisode\tPilot\tPilot\t0\t1990\t\\N\tforty\tDrama\n",
        "tt0000004\tvideoGame\tA Game\tA Game\t0\t2001\t\\N\t\\N\t\\N\n",
        "nm0000005\tvideo\tA Video\tA Video\t0\t2001\t\\N\t90\tDrama\n",
        "tt0000006\tmovie\t\\N\t\\N\t1\t2001\t\\N\t90\tAdult\n",
        "tt0000007\tmovie\tKept\tKept\t0\t2001\t\\N\t90\tDrama\n",
    ];

    // Act
    let (rows, counts) = read(&lines);

    // Assert
    assert_eq!(rows.iter().map(|row| row.tconst).collect::<Vec<_>>(), [7]);
    assert_eq!(
        counts,
        TitleCounts {
            read: 7,
            kept: 1,
            malformed: 0,
            invalid_values: 0,
        }
    );
}

#[laravel::test]
fn titles_are_read_as_they_appear() {
    // Arrange
    let lines = [
        "tt0000001\tmovie\tAC\\DC: Let There Be Rock\t\\Nope\t0\t1980\t\\N\t98\tMusic\n",
        "tt0000002\tmovie\t\"Weird Al\" Yankovic: The Ultimate Video Collection\t\"Weird Al\"\t0\t2003\t\\N\t\\N\tComedy\n",
    ];

    // Act
    let (rows, _) = read(&lines);

    // Assert
    assert_eq!(rows[0].primary_title, "AC\\DC: Let There Be Rock");
    assert_eq!(rows[0].original_title, "\\Nope");
    assert_eq!(
        rows[1].primary_title,
        "\"Weird Al\" Yankovic: The Ultimate Video Collection"
    );
    assert_eq!(rows[1].original_title, "\"Weird Al\"");
}

#[laravel::test]
fn the_longest_imdb_ids_are_read() {
    // Arrange
    let lines = ["tt12345678\tmovie\tA Recent Film\tA Recent Film\t0\t2024\t\\N\t90\tDrama\n"];

    // Act
    let (rows, _) = read(&lines);

    // Assert
    assert_eq!(rows[0].tconst, 12_345_678);
}

#[laravel::test]
fn unreadable_years_and_runtimes_are_left_out_of_a_kept_title() {
    // Arrange
    let lines = ["tt0000001\tmovie\tThe Guest\tThe Guest\t0\t2014\tsoon\tforty\tThriller\n"];

    // Act
    let (rows, counts) = read(&lines);

    // Assert
    assert_eq!(rows[0].start_year, Some(2014));
    assert_eq!(rows[0].end_year, None);
    assert_eq!(rows[0].runtime_minutes, None);
    assert_eq!(counts.kept, 1);
    assert_eq!(counts.invalid_values, 2);
}

#[laravel::test]
fn malformed_lines_are_skipped_and_counted() {
    // Arrange
    let lines = [
        "tt0000001\tmovie\tToo Few Fields\t0\t2014\n",
        "tt0000002\tmovie\tToo Many\tFields\t0\t2014\t\\N\t90\tDrama\textra\n",
        "nm0000003\tmovie\tA Person's ID\tA Person's ID\t0\t2014\t\\N\t90\tDrama\n",
        "tt123456789\tmovie\tToo Long\tToo Long\t0\t2014\t\\N\t90\tDrama\n",
        "tt0000005\tmovie\tUnsure\tUnsure\t\\N\t2014\t\\N\t90\tDrama\n",
        "tt0000006\tmovie\t\\N\tNo Title\t0\t2014\t\\N\t90\tDrama\n",
        "tt0000007\tmovie\tThe Guest\tThe Guest\t0\t2014\t\\N\t100\tThriller\n",
    ];

    // Act
    let (rows, counts) = read(&lines);

    // Assert
    assert_eq!(rows.iter().map(|row| row.tconst).collect::<Vec<_>>(), [7]);
    assert_eq!(
        counts,
        TitleCounts {
            read: 7,
            kept: 1,
            malformed: 6,
            invalid_values: 0,
        }
    );
}

#[laravel::test]
fn unexpected_columns_are_an_error() {
    // Arrange
    let file = gzip("tconst\tprimaryTitle\ttitleType\n");

    // Act
    let result = titles::read(file.path());

    // Assert
    assert!(matches!(
        result,
        Err(ImdbError::UnexpectedHeader { file: "title.basics", found }) if found == "tconst\tprimaryTitle\ttitleType"
    ));
}
