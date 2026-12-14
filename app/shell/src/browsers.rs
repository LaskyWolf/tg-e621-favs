//! The windows the program's server asks for, opened by this shell.
use crate::{fa, x};
use tauri::AppHandle;
use yiff_core::furaffinity::Cookies;
use yiff_core::likes::LikeOutcome;
use yiff_core::server::Browsers;
use yiff_core::types::MatchState;

pub struct TauriBrowsers(pub AppHandle);

impl Browsers for TauriBrowsers {
    async fn fa_sign_in(&self) -> anyhow::Result<Cookies> {
        fa::sign_in(&self.0).await
    }
    async fn fa_favorite(&self, post: u64, favorite: bool) -> anyhow::Result<MatchState> {
        let action = if favorite { fa::Action::Favorite } else { fa::Action::Undo };
        Ok(match fa::favorite(&self.0, post, action).await? {
            fa::Outcome::Gone => MatchState::Gone,
            fa::Outcome::Undone => MatchState::Undone,
            fa::Outcome::Favorited => MatchState::Favorited,
            fa::Outcome::Already => MatchState::Already,
        })
    }
    async fn x_sign_in(&self) -> anyhow::Result<()> {
        x::sign_in(&self.0).await
    }
    async fn x_like(&self, tweet_url: &str, like: bool) -> anyhow::Result<LikeOutcome> {
        if like { x::like(&self.0, tweet_url).await } else { x::unlike(&self.0, tweet_url).await }
    }
    async fn x_likes(&self, tweets: tokio::sync::mpsc::Sender<Vec<String>>) -> anyhow::Result<()> {
        x::likes(&self.0, tweets).await
    }
}
