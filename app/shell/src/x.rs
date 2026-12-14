//! The X window: signing in and liking a tweet in a real browser.
use crate::{
    locked::{Locked, wait_for_cookies},
    paths,
    urls::{X_HOSTS, site_page},
};
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Like,
    Unlike,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LikeOutcome {
    /// The tweet does not exist (any more).
    Gone,
    Liked,
    Unliked,
    /// It was liked before the window opened.
    Already,
}

/// What the page script reports (scripts/x.js).
#[derive(Debug, Deserialize)]
struct State {
    liked: Option<bool>,
    missing: bool,
    #[serde(rename = "signedOut")]
    signed_out: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Progress {
    sent: bool,
    looks: u32,
}

#[derive(Debug, PartialEq)]
enum Step {
    Done(LikeOutcome),
    Click(Progress),
    Wait(Progress),
}

/// Reports that follow a press without X showing the change, before giving up (about 12 x 0.7 s).
const MAX_LOOKS: u32 = 12;
const PRESS: &str = r#"document.querySelector('article [data-testid="like"], article [data-testid="unlike"]')?.click()"#;

/// The tweet number of `https://x.com/<user>/status/<id>` (or `/i/status/<id>`), for pages of X only.
pub fn tweet_id(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok().filter(|url| site_page(url, X_HOSTS))?;
    let segments: Vec<&str> = url.path_segments()?.collect();
    match segments.as_slice() {
        [_, "status", id] | [_, "status", id, ..] if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) => Some((*id).to_string()),
        _ => None,
    }
}

/// What the window does next given what its page shows. Errors when pressing the button changed nothing.
fn next_step(state: &State, action: Action, progress: Progress) -> anyhow::Result<Step> {
    if state.missing {
        return Ok(Step::Done(if action == Action::Like { LikeOutcome::Gone } else { LikeOutcome::Unliked }));
    }
    let Some(liked) = state.liked.filter(|_| !state.signed_out) else { return Ok(Step::Wait(progress)) };
    let wanted = action == Action::Like;
    if liked == wanted {
        return Ok(Step::Done(match (wanted, progress.sent) {
            (false, _) => LikeOutcome::Unliked,
            (true, true) => LikeOutcome::Liked,
            (true, false) => LikeOutcome::Already,
        }));
    }
    if progress.sent {
        if progress.looks > MAX_LOOKS {
            bail!("X did not confirm the change. Check the post before retrying.");
        }
        return Ok(Step::Wait(Progress { looks: progress.looks + 1, ..progress }));
    }
    Ok(Step::Click(Progress { sent: true, looks: 0 }))
}

fn window<'a>(app: &AppHandle, start: &'a str) -> Locked<'a> {
    Locked {
        label: "x",
        title: "X · Sign in if asked, then wait",
        busy: "Another X window is still open. Close it, then try again.",
        hosts: X_HOSTS,
        profile: paths::x_profile(&app.state::<crate::DataDir>().0),
        script: include_str!("../scripts/x.js"),
        start,
    }
}

/// Opens X's login page; returns once the person is signed in, and the window closes itself.
pub async fn sign_in(app: &AppHandle) -> anyhow::Result<()> {
    let session = window(app, "https://x.com/login").open(app)?;
    wait_for_cookies(&session, "https://x.com/", |cookies| cookies.iter().any(|cookie| cookie.name() == "auth_token").then_some(())).await
}

pub async fn like(app: &AppHandle, tweet_url: &str) -> anyhow::Result<LikeOutcome> {
    set_like(app, tweet_url, Action::Like).await
}

pub async fn unlike(app: &AppHandle, tweet_url: &str) -> anyhow::Result<LikeOutcome> {
    set_like(app, tweet_url, Action::Unlike).await
}

async fn set_like(app: &AppHandle, tweet_url: &str, action: Action) -> anyhow::Result<LikeOutcome> {
    let id = tweet_id(tweet_url).with_context(|| format!("Not a tweet address: {tweet_url}"))?;
    let start = format!("https://x.com/i/status/{id}");
    let mut session = window(app, &start).open(app)?;
    let mut progress = Progress::default();
    loop {
        let Some(value) = session.next().await? else { continue };
        let state: State = match serde_json::from_value(value) {
            Ok(state) => state,
            Err(error) => {
                eprintln!("[developer] X window sent an unreadable report: {error}");
                continue;
            }
        };
        match next_step(&state, action, progress)? {
            Step::Done(outcome) => return Ok(outcome),
            Step::Wait(next) => progress = next,
            Step::Click(next) => {
                progress = next;
                session.window.eval(PRESS)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(liked: Option<bool>) -> State {
        State { liked, missing: false, signed_out: false }
    }

    #[test]
    fn reads_tweet_numbers_from_x_addresses_only() {
        assert_eq!(tweet_id("https://x.com/someone/status/123456"), Some("123456".into()));
        assert_eq!(tweet_id("https://twitter.com/i/status/9?s=20"), Some("9".into()));
        assert_eq!(tweet_id("https://x.com/someone/status/123/photo/1"), Some("123".into()));
        assert_eq!(tweet_id("https://x.com/someone/status/abc"), None);
        assert_eq!(tweet_id("https://x.com/someone"), None);
        assert_eq!(tweet_id("https://evil.example/someone/status/123"), None);
        assert_eq!(tweet_id("http://x.com/someone/status/123"), None);
    }

    #[test]
    fn presses_once_and_confirms() {
        let Step::Click(progress) = next_step(&state(Some(false)), Action::Like, Progress::default()).unwrap() else { panic!() };
        assert_eq!(next_step(&state(Some(true)), Action::Like, progress).unwrap(), Step::Done(LikeOutcome::Liked));
        assert_eq!(next_step(&state(Some(true)), Action::Like, Progress::default()).unwrap(), Step::Done(LikeOutcome::Already));
        assert_eq!(next_step(&state(Some(true)), Action::Unlike, Progress::default()).unwrap(), Step::Click(progress));
        assert_eq!(next_step(&state(Some(false)), Action::Unlike, progress).unwrap(), Step::Done(LikeOutcome::Unliked));
    }

    #[test]
    fn waits_while_signed_out_or_unknown_and_gives_up_after_a_press_that_changed_nothing() {
        let waiting = Step::Wait(Progress::default());
        assert_eq!(next_step(&state(None), Action::Like, Progress::default()).unwrap(), waiting);
        let out = State { signed_out: true, ..state(Some(false)) };
        assert_eq!(next_step(&out, Action::Like, Progress::default()).unwrap(), waiting);
        let mut progress = Progress { sent: true, looks: 0 };
        for _ in 0..=MAX_LOOKS {
            let Step::Wait(next) = next_step(&state(Some(false)), Action::Like, progress).unwrap() else { panic!() };
            progress = next;
        }
        assert!(next_step(&state(Some(false)), Action::Like, progress).unwrap_err().to_string().contains("did not confirm"));
    }

    #[test]
    fn a_missing_tweet_ends_the_window() {
        let gone = State { missing: true, ..state(None) };
        assert_eq!(next_step(&gone, Action::Like, Progress::default()).unwrap(), Step::Done(LikeOutcome::Gone));
        assert_eq!(next_step(&gone, Action::Unlike, Progress::default()).unwrap(), Step::Done(LikeOutcome::Unliked));
    }
}
