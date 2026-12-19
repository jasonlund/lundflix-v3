use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct Sentry {
    #[env("SENTRY_DSN")]
    pub dsn: Option<String>,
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
