use std::collections::{BTreeMap, BTreeSet};

use laravel::notification;
use laravel::notification::ReceivesSlack;
use laravel::slack::{self, Markdown, Message, Route};

use crate::config::services::Slack;
use crate::domain::providers::services::plex::{Episode, Movie, PlexClient, RecentlyAdded};

const MAX_SECTION_CHARACTERS: usize = 3_000;

impl ReceivesSlack for Slack {
    fn slack_route(&self) -> Option<Route> {
        self.channel.as_deref().map(Route::channel)
    }
}

/// Queue one Slack message that lists these items.
///
/// Nothing is sent when there is nothing to list or no Slack channel is set.
pub async fn send_recently_added(plex: &PlexClient, items: &RecentlyAdded) -> laravel::Result<()> {
    let config = laravel::config();
    let slack = config.section::<Slack>();
    let lines = [movie_lines(&items.movies), show_lines(&items.episodes)].concat();

    if lines.is_empty() || slack.channel.is_none() {
        return Ok(());
    }

    let server_name = plex.server_name().await?;

    notification::to(slack)
        .queue(RecentlyAddedNotification { server_name, lines })
        .await
}

pub struct RecentlyAddedNotification {
    pub server_name: String,
    pub lines: Vec<String>,
}

#[notification]
impl RecentlyAddedNotification {
    fn slack(&self, _slack: &Slack) -> Message {
        let heading = format!("☑️ Added to the library of {}", self.server_name);
        let message = Message::new(format!("{heading}\n\n{}", self.lines.join("\n")))
            .unfurl_links(false)
            .unfurl_media(false);

        sections(&heading, &self.lines)
            .into_iter()
            .fold(message, Message::section)
    }
}

/// Fill each section with as many whole lines as Slack allows, starting with the heading.
fn sections(heading: &str, lines: &[String]) -> Vec<Markdown> {
    let mut sections = Vec::new();
    let mut section = slack::markdown!("*{heading}*\n");

    for line in lines {
        let extended = slack::markdown!("{section}\n{line}");

        if extended.as_str().chars().count() > MAX_SECTION_CHARACTERS {
            sections.push(section);
            section = slack::markdown!("{line}");
        } else {
            section = extended;
        }
    }

    sections.push(section);
    sections
}

fn movie_lines(movies: &[Movie]) -> Vec<String> {
    let mut movies: Vec<_> = movies.iter().collect();
    movies.sort_by_key(|movie| (movie.title.to_lowercase(), movie.year));

    movies
        .into_iter()
        .map(|movie| match movie.year {
            Some(year) => format!("{} ({year})", movie.title),
            None => movie.title.clone(),
        })
        .collect()
}

fn show_lines(episodes: &[Episode]) -> Vec<String> {
    let mut shows = BTreeMap::new();

    for episode in episodes {
        let (Some(season), Some(number @ 1..)) = (episode.season_number, episode.episode_number) else {
            continue;
        };

        // Different shows can share a title, so they're told apart by ID...
        let (_, numbers) = shows
            .entry(&episode.show_id)
            .or_insert_with(|| (&episode.show_title, BTreeSet::new()));
        numbers.insert((season, number));
    }

    let mut shows: Vec<_> = shows.into_values().collect();
    shows.sort_by_key(|(title, _)| title.to_lowercase());

    shows
        .into_iter()
        .map(|(title, numbers)| format!("{title} {}", episode_ranges(&numbers)))
        .collect()
}

/// Format season and episode numbers, such as `S01E01-E03, S01E05`.
fn episode_ranges(numbers: &BTreeSet<(u32, u32)>) -> String {
    let mut ranges: Vec<(u32, u32, u32)> = Vec::new();

    for &(season, number) in numbers {
        match ranges.last_mut() {
            Some((range_season, _, last)) if *range_season == season && *last + 1 == number => *last = number,
            _ => ranges.push((season, number, number)),
        }
    }

    let ranges: Vec<_> = ranges
        .into_iter()
        .map(|(season, first, last)| {
            if first == last {
                format!("S{season:02}E{first:02}")
            } else {
                format!("S{season:02}E{first:02}-E{last:02}")
            }
        })
        .collect();

    ranges.join(", ")
}
