use scraper::{ElementRef, Html};

use super::LayoutChange;
use super::markup::{find, readable, selector, text};
use crate::domain::catalog::services::imdb::tconst;

#[derive(Debug, Clone, Copy)]
pub enum TitleQuery<'a> {
    Name(&'a str),
    ImdbIds(&'a [u32]),
}

impl TitleQuery<'_> {
    /// The text to search for, where the source reads `|` as "or".
    pub(super) fn search(&self) -> String {
        match self {
            Self::Name(name) => name.replace('|', " ").trim().to_owned(),
            Self::ImdbIds(ids) => ids.iter().map(|id| format!("tt{id:07}")).collect::<Vec<_>>().join("|"),
        }
    }
}

/// A movie or TV show the download source has an entry for, which downloads are listed under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedTitle {
    pub title: String,
    pub year: Option<u16>,
    pub imdb_id: Option<u32>,
}

/// Read every result in the page's order, skipping up to 10% of them if they can't be read.
pub(super) fn read_titles(html: &str) -> Result<Vec<ListedTitle>, LayoutChange> {
    let document = Html::parse_document(html);
    let section = document
        .select(&selector("div.mGrid"))
        .next()
        .ok_or(LayoutChange::MissingListedTitles)?;

    readable(section.child_elements().map(read_title).collect())
}

fn read_title(result: ElementRef) -> Option<ListedTitle> {
    let heading = find(result, "b.MovieTitle")?;
    let title = Some(text(find(heading, "a")?)).filter(|title| !title.is_empty())?;
    let year = read_year(text(heading).strip_prefix(&title)?.trim())?;

    Some(ListedTitle {
        title,
        year,
        imdb_id: read_imdb_id(result)?,
    })
}

/// Read the year from the text after the title, such as `(1983)`. Any other text can't be read.
fn read_year(text: &str) -> Option<Option<u16>> {
    if text.is_empty() {
        return Some(None);
    }

    let year = text.strip_prefix('(')?.strip_suffix(')')?;
    if year.len() != 4 {
        return None;
    }

    year.parse().ok().map(Some)
}

/// Read the ID from the link to IMDb. Results IMDb doesn't have link to TMDB instead, and one with neither link can't
/// be read, so a markup change never looks like a missing ID.
fn read_imdb_id(result: ElementRef) -> Option<Option<u32>> {
    let Some(link) = find(result, r#"a[href*="imdb.com/title/"]"#) else {
        return find(result, r#"a[href*="themoviedb.org/"]"#).map(|_| None);
    };
    let (_, id) = link.attr("href")?.split_once("/title/")?;

    tconst(id.trim_end_matches('/')).map(Some)
}
