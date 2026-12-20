use laravel::config::Section;
use laravel::time::ExactDuration;

#[derive(Debug, Clone, Section)]
pub struct Notifications {
    /// How long a show must go without new episodes before its held ones are sent.
    #[env("NOTIFICATION_QUIET_MINUTES", minutes, default = 5)]
    pub quiet_period: ExactDuration,

    /// The longest a show's episodes are held while more keep arriving.
    #[env("NOTIFICATION_MAX_WAIT_MINUTES", minutes, default = 10)]
    pub max_wait: ExactDuration,
}
