use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_DEBUG", "true"),
            ("BCRYPT_ROUNDS", "4"),
            ("BROADCAST_CONNECTION", "discard"),
            ("CACHE_STORE", "memory"),
            ("DOWNLOADS_PASS", "testing-pass"),
            ("DOWNLOADS_UID", "testing-uid"),
            ("FEATURE_STORE", "memory"),
            ("INERTIA_SSR", "false"),
            ("MAIL_MAILER", "log"),
            ("OTEL_SDK_DISABLED", "true"),
            ("PLEX_CLIENT_IDENTIFIER", "lundflix-testing"),
            ("PLEX_TOKEN", "testing-token"),
            ("QUEUE_CONNECTION", "sync"),
            ("RECENTLY_ADDED_MAX_WAIT_MINUTES", "10"),
            ("RECENTLY_ADDED_QUIET_MINUTES", "5"),
            ("SEARCH_ENGINE", "database"),
            ("SESSION_DRIVER", "memory"),
            ("SLACK_CHANNEL", "C0TESTING"),
            ("SMS_SENDER", "log"),
            ("TMDB_TOKEN", "testing-token"),
            ("WORKFLOW_STORE", "memory"),
        ])
        .refresh_database()
}
