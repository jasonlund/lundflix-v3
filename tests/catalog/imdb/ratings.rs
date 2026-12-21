use std::io::Write;

use app::domain::catalog::services::imdb::ratings;
use flate2::Compression;
use flate2::write::GzEncoder;
use tempfile::NamedTempFile;

use super::gzip;

const HEADER: &str = "tconst\taverageRating\tnumVotes\n";

#[laravel::test]
fn ratings_are_keyed_by_imdb_id() {
    // Arrange
    let file = gzip(&format!(
        "{HEADER}tt2980592\t6.7\t120345\ntt0000001\t10.0\t5\ntt12345678\t0.0\t0\n"
    ));

    // Act
    let ratings = ratings::load(file.path()).unwrap();

    // Assert
    assert_eq!(ratings.titles.len(), 3);
    assert_eq!(ratings.titles[&2_980_592], (67, 120_345));
    assert_eq!(ratings.titles[&1], (100, 5));
    assert_eq!(ratings.titles[&12_345_678], (0, 0));
    assert_eq!(ratings.malformed, 0);
}

#[laravel::test]
fn every_member_of_a_multi_member_gzip_is_read() {
    // Arrange
    let file = NamedTempFile::new().unwrap();
    for part in [
        format!("{HEADER}tt0000001\t7.3\t10\n"),
        "tt0000002\t8.1\t20\n".to_owned(),
    ] {
        let mut encoder = GzEncoder::new(file.as_file(), Compression::default());
        encoder.write_all(part.as_bytes()).unwrap();
        encoder.finish().unwrap();
    }

    // Act
    let ratings = ratings::load(file.path()).unwrap();

    // Assert
    assert_eq!(ratings.titles[&1], (73, 10));
    assert_eq!(ratings.titles[&2], (81, 20));
}

#[laravel::test]
fn malformed_lines_are_skipped_and_counted() {
    // Arrange
    let file = gzip(&format!(
        "{HEADER}tt0000001\t7.3\n\
         tt0000002\t7.3\t10\textra\n\
         nm0000003\t7.3\t10\n\
         tt0000004\t11.0\t10\n\
         tt0000005\tgood\t10\n\
         tt0000006\t7.3\tmany\n\
         tt0000007\t7.3\t-1\n\
         tt0000008\t7.3\t10\n"
    ));

    // Act
    let ratings = ratings::load(file.path()).unwrap();

    // Assert
    assert_eq!(ratings.titles.keys().collect::<Vec<_>>(), [&8]);
    assert_eq!(ratings.malformed, 7);
}
