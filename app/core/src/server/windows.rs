//! The windows that need a real browser, which the desktop shell opens: the `Browsers` it implements, and the
//! adapters that turn them into the board's `LikeWindow` and `FaBrowser`.
use std::collections::VecDeque;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use tokio::sync::mpsc;

use crate::furaffinity::{Cookies, Unavailable};
use crate::hub::Windows;
use crate::likes::{LikeOutcome, LikeWindow};
use crate::live::FaBrowser;
use crate::types::MatchState;

/// What the program's server may ask of the windows that need a real browser.
pub trait Browsers: Send + Sync + 'static {
    /// Opens the Fur Affinity sign-in window and returns the login cookies once the person is signed in.
    fn fa_sign_in(&self) -> impl Future<Output = Result<Cookies>> + Send;
    /// Favorites (or, with `favorite == false`, un-favorites) a submission in a window; the match's state afterwards:
    /// `Favorited`, `Already` (it was a favorite before), `Undone` or `Gone` (the submission no longer exists).
    fn fa_favorite(&self, post: u64, favorite: bool) -> impl Future<Output = Result<MatchState>> + Send;
    /// Opens the X sign-in window; returns once the person is signed in.
    fn x_sign_in(&self) -> impl Future<Output = Result<()>> + Send;
    /// Likes (or, with `like == false`, unlikes) the tweet in a window (`https://x.com/<user>/status/<id>`).
    fn x_like(&self, tweet_url: &str, like: bool) -> impl Future<Output = Result<LikeOutcome>> + Send;
    /// Scrolls your X Likes page in a window and sends the tweet numbers (digits only, newest first) in batches as
    /// they appear; returns Ok when the list ended. Dropping the receiver stops it and closes the window; if the
    /// window is closed first this returns an error.
    fn x_likes(&self, tweets: mpsc::Sender<Vec<String>>) -> impl Future<Output = Result<()>> + Send;
}

/// The shell's browsers as the board's windows. Their errors become `furaffinity::Unavailable`, which the page shows.
pub(super) struct Shell<B>(pub Arc<B>);

fn unavailable(error: anyhow::Error) -> anyhow::Error {
    Unavailable(format!("{error:#}")).into()
}

#[async_trait]
impl<B: Browsers> LikeWindow for Shell<B> {
    fn liked_tweets(&self) -> BoxStream<'static, Result<String>> {
        let (batches, receiver) = mpsc::channel(4);
        let browsers = Arc::clone(&self.0);
        let window = tokio::spawn(async move { browsers.x_likes(batches).await });
        stream::unfold((receiver, Some(window), VecDeque::new()), |(mut receiver, mut window, mut waiting)| async move {
            loop {
                if let Some(tweet) = waiting.pop_front() {
                    return Some((Ok(tweet), (receiver, window, waiting)));
                }
                if let Some(batch) = receiver.recv().await {
                    waiting.extend(batch);
                    continue;
                }
                // The window sent everything; it ends with the list, or says why it stopped.
                let error = match window.take()?.await {
                    Ok(Ok(())) => return None,
                    Ok(Err(error)) => unavailable(error),
                    Err(crashed) => unavailable(anyhow!("the X window stopped: {crashed}")),
                };
                return Some((Err(error), (receiver, None, waiting)));
            }
        })
        .boxed()
    }

    async fn like(&self, tweet: &str, action: &str) -> Result<String> {
        let outcome = self.0.x_like(&format!("https://x.com/i/status/{tweet}"), action == "like").await.map_err(unavailable)?;
        Ok(outcome.as_str().to_owned())
    }
}

#[async_trait]
impl<B: Browsers> FaBrowser for Shell<B> {
    async fn choice(&self, post: &str, action: &str) -> Result<MatchState> {
        let number = post.parse().map_err(|_| Unavailable(format!("{post} is not a Fur Affinity post number.")))?;
        self.0.fa_favorite(number, action == "favorite").await.map_err(unavailable)
    }
}

#[async_trait]
impl<B: Browsers> Windows for Shell<B> {
    async fn fa_sign_in(&self) -> Result<Cookies> {
        self.0.fa_sign_in().await.map_err(unavailable)
    }

    async fn x_sign_in(&self) -> Result<()> {
        self.0.x_sign_in().await.map_err(unavailable)
    }
}

/// Opens an address in the person's own browser, as the Fur Affinity tabs need: the userscript runs there.
pub fn open_in_browser(url: &str) {
    let mut command = if cfg!(windows) {
        // `start` would read the & in the address as the end of the command.
        let mut command = std::process::Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    match command.arg(url).spawn() {
        // Waited for, so the finished opener doesn't stay behind as a zombie process.
        Ok(mut opener) => drop(std::thread::spawn(move || opener.wait())),
        Err(error) => eprintln!("[developer] Could not open a Fur Affinity tab in the browser: {error}"),
    }
}
