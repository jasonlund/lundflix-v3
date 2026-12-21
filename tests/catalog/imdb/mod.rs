mod download;
mod ratings;
mod titles;

use std::io::Write;

use flate2::Compression;
use flate2::write::GzEncoder;
use tempfile::NamedTempFile;

/// A gzipped file holding the text, as IMDb publishes its datasets.
fn gzip(text: &str) -> NamedTempFile {
    let file = NamedTempFile::new().unwrap();
    let mut encoder = GzEncoder::new(file.as_file(), Compression::default());
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap();

    file
}
