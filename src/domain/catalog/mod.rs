mod movie;
pub mod services;
mod title;
mod tv_show;

pub use movie::{Movie, MovieFactory, MovieKind};
pub use title::{Title, TitleFactory, Titleable};
pub use tv_show::{TvShow, TvShowFactory, TvShowKind};
