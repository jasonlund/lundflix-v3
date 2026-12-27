use std::collections::HashMap;
use std::time::Duration;

use laravel::time::Timestamp;
use scraper::{ElementRef, Html, Selector};

use super::RESULTS_TABLE_ID;

const MAX_UNREADABLE_PERCENT: usize = 10;

#[derive(Debug, thiserror::Error)]
pub enum LayoutChange {
    #[error("The results table is missing")]
    MissingTable,

    #[error("The results table has no rows")]
    NoRows,

    #[error("{unreadable} of {total} rows can't be read")]
    UnreadableRows { unreadable: usize, total: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexRow {
    pub id: u32,
    pub name: String,
    /// The download's filename, without its extension.
    pub filename: String,
    pub category: Category,
    /// The name in the source's category list, such as `TV/Web-DL`.
    pub subcategory: String,
    /// In bytes, though the source rounds it to about three digits.
    pub size: u64,
    pub completed: u32,
    pub availability: u32,
    pub demand: u32,
    pub free: bool,
    pub uploader: Option<String>,
    /// Worked out from the row's age, such as `2.3 hours ago`, so it's approximate.
    pub published_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Movies = 72,
    Tv = 73,
}

impl Category {
    /// The source's ID for the category.
    pub fn id(self) -> u32 {
        self as u32
    }
}

/// Read every row of the results table, skipping up to 10% of them if they can't be read.
pub(super) fn read_rows(html: &str, now: Timestamp) -> Result<Vec<IndexRow>, LayoutChange> {
    let document = Html::parse_document(html);
    let table = document
        .select(&selector(&format!("table#{RESULTS_TABLE_ID}")))
        .next()
        .ok_or(LayoutChange::MissingTable)?;
    let subcategories = read_subcategories(&document);
    let results: Vec<_> = table
        .select(&selector("tbody > tr"))
        .map(|row| read_row(row, &subcategories, now))
        .collect();

    let total = results.len();
    if total == 0 {
        return Err(LayoutChange::NoRows);
    }

    let rows: Vec<_> = results.into_iter().flatten().collect();
    let unreadable = total - rows.len();
    if unreadable * 100 > total * MAX_UNREADABLE_PERCENT {
        return Err(LayoutChange::UnreadableRows { unreadable, total });
    }
    if unreadable > 0 {
        tracing::warn!(unreadable, total, "Skipped download source rows that can't be read");
    }

    Ok(rows)
}

/// Read the category list above the results table, which gives the name for each number.
fn read_subcategories(document: &Html) -> HashMap<u32, String> {
    document
        .select(&selector(&format!(r#"a[href^="?"], table#{RESULTS_TABLE_ID}"#)))
        .take_while(|element| element.value().name() == "a")
        .filter_map(|link| Some((read_subcategory_id(link)?, text(link))))
        .filter(|(_, name)| !name.is_empty())
        .collect()
}

fn read_row(row: ElementRef, subcategories: &HashMap<u32, String>, now: Timestamp) -> Option<IndexRow> {
    let cells: Vec<_> = row.child_elements().collect();
    let [icon, title, _, file, _, size, completed, availability, demand] = cells[..] else {
        return None;
    };
    let link = find(title, r#"a[href^="/t/"]"#)?;
    let (uploader, published_at) = read_details(&text(find(title, "div.sub")?), now);

    Some(IndexRow {
        id: link.attr("href")?.strip_prefix("/t/")?.parse().ok()?,
        name: Some(text(link)).filter(|name| !name.is_empty())?,
        filename: read_filename(find(file, "a[href]")?.attr("href")?)?,
        category: read_category(icon)?,
        subcategory: subcategories
            .get(&read_subcategory_id(find(icon, "a[href]")?)?)?
            .clone(),
        size: read_size(&text(size))?,
        completed: read_count(&text(completed))?,
        availability: read_count(&text(availability))?,
        demand: read_count(&text(demand))?,
        free: find(title, "span.free").is_some(),
        uploader,
        published_at,
    })
}

fn read_category(icon: ElementRef) -> Option<Category> {
    icon.value().classes().find_map(|class| match class {
        "p72" => Some(Category::Movies),
        "p73" => Some(Category::Tv),
        _ => None,
    })
}

/// Read the number from a category link such as `?48`.
fn read_subcategory_id(link: ElementRef) -> Option<u32> {
    link.attr("href")?.strip_prefix('?')?.parse().ok()
}

fn read_filename(href: &str) -> Option<String> {
    let (_, file) = href.rsplit_once('/')?;
    let (filename, _) = file.rsplit_once('.')?;

    (!filename.is_empty()).then(|| filename.to_owned())
}

fn read_size(size: &str) -> Option<u64> {
    let (amount, unit) = size.split_once(' ')?;
    let amount: f64 = amount.replace(',', "").parse().ok()?;
    let unit: u64 = match unit {
        "B" => 1,
        "KB" => 1 << 10,
        "MB" => 1 << 20,
        "GB" => 1 << 30,
        "TB" => 1 << 40,
        _ => return None,
    };

    (amount.is_finite() && amount >= 0.0).then(|| (amount * unit as f64).round() as u64)
}

fn read_count(count: &str) -> Option<u32> {
    count.replace(',', "").parse().ok()
}

/// Read the uploader and published time from a line such as `7.0 2021 Drama | 2.3 hours ago by someone`.
fn read_details(details: &str, now: Timestamp) -> (Option<String>, Option<Timestamp>) {
    let words: Vec<_> = details
        .rsplit('|')
        .next()
        .unwrap_or(details)
        .split_whitespace()
        .collect();
    let (age, uploader) = match words.iter().position(|word| *word == "by") {
        Some(by) => (&words[..by], words[by + 1..].join(" ")),
        None => (&words[..], String::new()),
    };

    (Some(uploader).filter(|name| !name.is_empty()), read_age(age, now))
}

fn read_age(age: &[&str], now: Timestamp) -> Option<Timestamp> {
    let [amount, unit, "ago"] = age else {
        return None;
    };
    let amount: f64 = amount.parse().ok()?;
    let unit = match unit.trim_end_matches('s') {
        "minute" => 60.0,
        "hour" => 3_600.0,
        "day" => 86_400.0,
        "week" => 7.0 * 86_400.0,
        "month" => 30.0 * 86_400.0,
        "year" => 365.0 * 86_400.0,
        _ => return None,
    };
    let age = Duration::try_from_secs_f64((amount * unit).round()).ok()?;

    now.checked_sub(age).ok()
}

fn find<'a>(element: ElementRef<'a>, css: &str) -> Option<ElementRef<'a>> {
    element.select(&selector(css)).next()
}

fn text(element: ElementRef) -> String {
    element.text().collect::<String>().trim().to_owned()
}

fn selector(css: &str) -> Selector {
    Selector::parse(css).expect("the selector should be valid")
}
