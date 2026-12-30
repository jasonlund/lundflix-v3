use scraper::{ElementRef, Selector};

use super::LayoutChange;

const MAX_UNREADABLE_PERCENT: usize = 10;

/// Keep the rows that could be read, unless more than 10% of them couldn't.
pub(super) fn readable<T>(results: Vec<Option<T>>) -> Result<Vec<T>, LayoutChange> {
    let total = results.len();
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

pub(super) fn find<'a>(element: ElementRef<'a>, css: &str) -> Option<ElementRef<'a>> {
    element.select(&selector(css)).next()
}

pub(super) fn text(element: ElementRef) -> String {
    element.text().collect::<String>().trim().to_owned()
}

pub(super) fn selector(css: &str) -> Selector {
    Selector::parse(css).expect("the selector should be valid")
}
