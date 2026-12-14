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
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct State {
    liked: Option<bool>,
    missing: bool,
    #[serde(rename = "signedOut")]
    signed_out: bool,
    path: String,
    nav: Vec<Option<String>>,
    articles: Vec<Vec<Option<String>>>,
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

/// Most likes one import reads.
const MOST_LIKES: usize = 5000;
/// Scrolls that bring nothing new before the end of the list is taken to be reached.
const STILL_ROUNDS: u32 = 8;
const SCROLL: &str = "window.scrollBy(0, window.innerHeight * 0.9)";

/// Your profile link among the side menu's links: the one that is a bare account name.
fn profile_path(nav: &[Option<String>]) -> Option<String> {
    const OTHER: [&str; 5] = ["/home", "/explore", "/notifications", "/messages", "/settings"];
    nav.iter().flatten().find(|href| {
        href.strip_prefix('/').is_some_and(|name| (1..=15).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            && !OTHER.contains(&href.as_str())
    }).cloned()
}

/// The number of the post an article shows: its first link that ends at a number, not a quote or photo inside it.
fn article_tweet(links: &[Option<String>]) -> Option<String> {
    links.iter().flatten().find_map(|href| {
        let id = href.strip_prefix('/')?.split_once("/status/")?.1;
        (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && !href[1..].split_once('/')?.0.is_empty()).then(|| id.to_string())
    })
}

/// Reads the Likes page round by round, X keeping only the nearby posts on the page.
#[derive(Default)]
struct Likes {
    found: std::collections::HashSet<String>,
    still: u32,
}

impl Likes {
    /// The tweet numbers in `articles` not seen before, in page order.
    fn round(&mut self, articles: &[Vec<Option<String>>]) -> Vec<String> {
        let fresh: Vec<String> = articles.iter().filter_map(|links| article_tweet(links)).filter(|id| self.found.insert(id.clone())).collect();
        self.still = if fresh.is_empty() { self.still + 1 } else { 0 };
        fresh
    }

    fn finished(&self) -> bool {
        self.still >= STILL_ROUNDS || self.found.len() >= MOST_LIKES
    }
}

/// Scrolls your Likes page in a window and sends the tweet numbers as they appear, newest first, until the end of the
/// list. Returns Ok when the list ended or when `tweets` was dropped (the caller has seen enough); the window closes.
pub async fn likes(app: &AppHandle, tweets: tokio::sync::mpsc::Sender<Vec<String>>) -> anyhow::Result<()> {
    use std::time::{Duration, Instant};
    let mut session = window(app, "https://x.com/home").open(app)?;
    let mut latest = State::default();
    let look = async |session: &mut crate::locked::Session, latest: &mut State, span: Duration| -> anyhow::Result<()> {
        let until = Instant::now() + span;
        while Instant::now() < until {
            if let Some(value) = session.next().await? {
                match serde_json::from_value(value) {
                    Ok(state) => *latest = state,
                    Err(error) => eprintln!("[developer] X window sent an unreadable report: {error}"),
                }
            }
        }
        Ok(())
    };
    let mut profile = None;
    for _ in 0..60 {
        look(&mut session, &mut latest, Duration::from_secs(1)).await?;
        profile = profile_path(&latest.nav);
        if profile.is_some() {
            break;
        }
    }
    let profile = profile.context("Sign in to X first: Sign in on X in the left column.")?;
    session.window.navigate(Url::parse(&format!("https://x.com{profile}/likes"))?)?;
    let mut likes = Likes::default();
    while !likes.finished() {
        look(&mut session, &mut latest, Duration::from_millis(1200)).await?;
        // Reports from before the page changed show another path and no posts: they count as a still round.
        let fresh = likes.round(if latest.path.ends_with("/likes") { &latest.articles } else { &[] });
        if !fresh.is_empty() && tweets.send(fresh).await.is_err() {
            return Ok(());
        }
        session.window.eval(SCROLL)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(liked: Option<bool>) -> State {
        State { liked, ..State::default() }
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

    fn links(items: &[&str]) -> Vec<Option<String>> {
        items.iter().map(|s| Some(s.to_string())).collect()
    }

    #[test]
    fn finds_your_profile_link_in_the_menu() {
        let nav = links(&["/home", "/explore", "/notifications", "/messages", "/someone_1", "/settings"]);
        assert_eq!(profile_path(&nav), Some("/someone_1".into()));
        assert_eq!(profile_path(&links(&["/home", "/i/bookmarks", "/a/b"])), None);
        assert_eq!(profile_path(&links(&["/this_name_is_too_long"])), None);
        assert_eq!(profile_path(&[None]), None);
    }

    #[test]
    fn takes_the_post_itself_not_a_quote_inside_it() {
        let own = links(&["/a", "/a/status/10", "/b/status/99", "/a/status/10/photo/1"]);
        assert_eq!(article_tweet(&own), Some("10".into()));
        assert_eq!(article_tweet(&links(&["/a/status/10/photo/1", "/b/status/5"])), Some("5".into()));
        assert_eq!(article_tweet(&links(&["/a", "/status/7", "/a/status/x"])), None);
        assert_eq!(article_tweet(&[None]), None);
    }

    #[test]
    fn stops_after_still_rounds_or_the_limit() {
        let mut likes = Likes::default();
        assert_eq!(likes.round(&[links(&["/a/status/1"]), links(&["/b/status/2"])]), ["1", "2"]);
        assert_eq!(likes.round(&[links(&["/a/status/2"]), links(&["/c/status/3"])]), ["3"]);
        for _ in 0..STILL_ROUNDS {
            assert!(!likes.finished());
            assert!(likes.round(&[links(&["/a/status/1"])]).is_empty());
        }
        assert!(likes.finished());
        let mut big = Likes::default();
        big.found.extend((0..MOST_LIKES).map(|n| n.to_string()));
        assert!(big.finished());
    }

    #[test]
    fn a_missing_tweet_ends_the_window() {
        let gone = State { missing: true, ..state(None) };
        assert_eq!(next_step(&gone, Action::Like, Progress::default()).unwrap(), Step::Done(LikeOutcome::Gone));
        assert_eq!(next_step(&gone, Action::Unlike, Progress::default()).unwrap(), Step::Done(LikeOutcome::Unliked));
    }
}
