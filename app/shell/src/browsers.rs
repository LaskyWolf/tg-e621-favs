//! What the program's server may ask of the windows that need a real browser.
use crate::{fa, x};
use tauri::AppHandle;

pub trait Browsers: Send + Sync + 'static {
    /// Opens the Fur Affinity sign-in window and returns the login cookies once the person is signed in.
    fn fa_sign_in(&self) -> impl Future<Output = anyhow::Result<fa::Cookies>> + Send;
    /// Favorites (or, with `favorite == false`, un-favorites) a submission in a window.
    fn fa_favorite(&self, post: u64, favorite: bool) -> impl Future<Output = anyhow::Result<fa::Outcome>> + Send;
    /// Opens the X sign-in window; returns once the person is signed in.
    fn x_sign_in(&self) -> impl Future<Output = anyhow::Result<()>> + Send;
    /// Likes the tweet in a window (`https://x.com/<user>/status/<id>`).
    fn x_like(&self, tweet_url: &str) -> impl Future<Output = anyhow::Result<x::LikeOutcome>> + Send;
}

pub struct TauriBrowsers(pub AppHandle);

impl Browsers for TauriBrowsers {
    async fn fa_sign_in(&self) -> anyhow::Result<fa::Cookies> {
        fa::sign_in(&self.0).await
    }
    async fn fa_favorite(&self, post: u64, favorite: bool) -> anyhow::Result<fa::Outcome> {
        let action = if favorite { fa::Action::Favorite } else { fa::Action::Undo };
        fa::favorite(&self.0, post, action).await
    }
    async fn x_sign_in(&self) -> anyhow::Result<()> {
        x::sign_in(&self.0).await
    }
    async fn x_like(&self, tweet_url: &str) -> anyhow::Result<x::LikeOutcome> {
        x::like(&self.0, tweet_url).await
    }
}
