use app::domain::downloads::services::download_source::RESULTS_TABLE_ID;

pub const SIGNED_OUT_PAGE: &str = include_str!("pages/signed_out.html");

/// An index page with only these rows.
pub fn page_with(rows: &str) -> String {
    format!(
        r#"<a href="?101">Movie/4K</a>
        <table id="{RESULTS_TABLE_ID}"><thead><tr><th><tbody>{rows}</table>"#
    )
}

/// One row of an index page. The details are the line that ends with its age and uploader.
pub fn row(id: u32, details: &str) -> String {
    format!(
        r#"<tr><td class="i p72"><a href="?101"></a>
        <td class="al"><a href="/t/{id}">Movie {id}</a><div class="sub">{details}</div>
        <td><td><a href="/download.php/{id}/Movie.{id}.download"></a><td>
        <td>1.5 GB<td>1,234<td>5,678<td>9</tr>"#
    )
}
