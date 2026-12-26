use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct Sentry {
    #[env("SENTRY_DSN")]
    pub dsn: Option<String>,
}

#[derive(Debug, Clone, Section)]
pub struct Slack {
    /// The ID of the channel or user that notifications go to. Without it, none are sent.
    #[env("SLACK_CHANNEL")]
    pub channel: Option<String>,
}

#[derive(Clone, Section)]
pub struct Plex {
    /// Identifies this installation to Plex, so it must stay the same between deploys.
    #[env("PLEX_CLIENT_IDENTIFIER", required)]
    pub client_identifier: String,

    /// The access token sent with every request to Plex.
    #[env("PLEX_TOKEN", required)]
    pub token: String,
}

#[derive(Clone, Section)]
pub struct Tmdb {
    /// The API Read Access Token sent with every request to TMDB. Without it, none are sent.
    #[env("TMDB_TOKEN")]
    pub token: Option<String>,
}

#[derive(Clone, Section)]
pub struct Downloads {
    /// Sent to the download source as its `uid` cookie. Without both cookies, it can't be used.
    #[env("DOWNLOADS_UID")]
    pub uid: Option<String>,

    /// Sent to the download source as its `pass` cookie.
    #[env("DOWNLOADS_PASS")]
    pub pass: Option<String>,
}
