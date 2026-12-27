use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::time::Timestamp;

#[model]
pub struct Download {
    pub id: u64,
    pub download_source_id: u32,
    pub _download_source_name: String,
    pub _download_source_filename: String,
    /// `72` is movies and `73` is TV.
    pub _download_source_category: i16,
    pub _download_source_subcategory: String,
    pub _download_source_size_bytes: u64,
    pub _download_source_availability: u32,
    pub _download_source_demand: u32,
    pub _download_source_completed: Option<u32>,
    pub _download_source_free: Option<bool>,
    pub _download_source_uploader: Option<String>,
    /// Approximate, because the source only gives a relative age.
    pub _download_source_published_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[factory(Download)]
pub struct DownloadFactory;

impl DownloadFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Download> {
        let name = format!("{} 2026 1080p WEB-DL", fake.words(3));

        create!(Download {
            download_source_id: fake.unique().number(1..=99_999_999u32),
            _download_source_filename: name.replace(' ', "."),
            _download_source_name: name,
            _download_source_category: *fake.pick(&[72i16, 73]),
            _download_source_subcategory: "Web-DL",
            _download_source_size_bytes: fake.number(500_000_000..=20_000_000_000u64),
            _download_source_availability: fake.number(1..=500u32),
            _download_source_demand: fake.number(0..=100u32),
            _download_source_completed: fake.number(0..=5_000u32),
            _download_source_free: fake.boolean(25),
            _download_source_uploader: fake.user_name(),
            _download_source_published_at: fake.past(30.days()),
        })
    }
}
