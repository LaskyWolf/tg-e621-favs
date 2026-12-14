//! The Fur Affinity window: signing in and (un)favoriting a submission in a real browser, which gets past
//! Fur Affinity's browser checks.
use crate::{
    locked::{Locked, wait_for_cookies},
    paths,
    urls::{FA_HOSTS, site_page},
};
use anyhow::bail;
use serde::{Deserialize, Serialize};
use std::path::Path;
use tauri::{AppHandle, Manager};
use url::Url;

/// The two cookies that make up a Fur Affinity login (`a` and `b`).
pub use yiff_core::furaffinity::Cookies;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Favorite,
    Undo,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The submission does not exist (any more).
    Gone,
    Undone,
    Favorited,
    /// It was a favorite before the window opened.
    Already,
}

/// What the page script reports (scripts/fa.js).
#[derive(Debug, Deserialize)]
pub struct Page {
    load: String,
    url: String,
    links: Vec<String>,
    users: Option<String>,
    text: String,
}

#[derive(Debug, Default, PartialEq)]
struct State {
    link: Option<String>,
    favorited: bool,
    users: Option<u64>,
    missing: bool,
    signed_in: bool,
    return_to_post: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Progress {
    sent: bool,
    returned: bool,
}

#[derive(Debug, PartialEq)]
enum Step {
    Done(Outcome),
    GoPost(Progress),
    GoLink(String, Progress),
    Wait,
}

/// Fur Affinity's rule for programs: wait while this many registered users are online.
const MAX_USERS_ONLINE: u64 = 15_000;

fn site(raw: &str) -> Option<Url> {
    Url::parse(raw).ok().filter(|url| site_page(url, FA_HOSTS))
}

/// The keyed +Fav or -Fav link of this post among the page's links.
fn favorite_link<'a>(links: &'a [Url], post: &str) -> Option<&'a Url> {
    let paths = [format!("/fav/{post}"), format!("/fav/{post}/"), format!("/unfav/{post}"), format!("/unfav/{post}/")];
    links.iter().find(|url| paths.iter().any(|path| path == url.path()) && url.query_pairs().any(|(key, value)| key == "key" && !value.is_empty()))
}

fn submission_state(page: &Page, post: &str) -> State {
    let Some(current) = site(&page.url) else { return State::default() };
    let links: Vec<Url> = page.links.iter().filter_map(|link| site(link)).filter(|url| url.origin() == current.origin()).collect();
    let signed_in = links.iter().any(|url| url.path() == "/logout" || url.path().starts_with("/logout/"));
    let on_post = [format!("/view/{post}/"), format!("/view/{post}"), format!("/full/{post}/"), format!("/full/{post}")];
    if !on_post.iter().any(|path| path == current.path()) {
        return State { return_to_post: signed_in, ..State::default() };
    }
    let Some(link) = favorite_link(&links, post) else {
        // Fur Affinity's page for a deleted or never-made submission.
        if page.text.to_lowercase().contains("not in our database") {
            return State { missing: true, ..State::default() };
        }
        return State { signed_in, ..State::default() };
    };
    State {
        link: Some(link.to_string()),
        favorited: link.path().starts_with("/unfav/"),
        users: page.users.as_deref().and_then(|users| users.replace(',', "").parse().ok()),
        ..State::default()
    }
}

/// What the window does next on a submission page whose state is `state`. `progress.sent` says the favorite link
/// was followed; `progress.returned` that the window went back to the post once. Errors carry a message for the person.
fn next_step(state: &State, action: Action, progress: Progress) -> anyhow::Result<Step> {
    if state.missing {
        return Ok(Step::Done(if action == Action::Favorite { Outcome::Gone } else { Outcome::Undone }));
    }
    if state.return_to_post {
        if progress.returned {
            bail!("Fur Affinity redirected away from the submission. Check the post in your browser.");
        }
        return Ok(Step::GoPost(Progress { returned: true, ..progress }));
    }
    if let Some(link) = &state.link {
        return link_step(state, link, action, progress);
    }
    if state.signed_in {
        bail!("Fur Affinity shows no favorite button for this submission.");
    }
    Ok(Step::Wait)
}

/// `next_step` on a page that shows the post's +Fav or -Fav `link`.
fn link_step(state: &State, link: &str, action: Action, progress: Progress) -> anyhow::Result<Step> {
    let desired = action == Action::Favorite;
    if state.favorited == desired {
        return Ok(Step::Done(match (desired, progress.sent) {
            (false, _) => Outcome::Undone,
            (true, true) => Outcome::Favorited,
            (true, false) => Outcome::Already,
        }));
    }
    if progress.sent {
        bail!("Fur Affinity did not confirm the change. Check the submission before retrying.");
    }
    if state.users.is_some_and(|users| users >= MAX_USERS_ONLINE) {
        bail!("Fur Affinity asks programs to wait until fewer than 15,000 registered users are online.");
    }
    Ok(Step::GoLink(link.to_owned(), Progress { sent: true, returned: false }))
}

fn window<'a>(profile: &Path, start: &'a str) -> Locked<'a> {
    Locked {
        label: "fa",
        title: "Fur Affinity · Complete any browser check or sign in",
        busy: "Another Fur Affinity window is still open. Close it, then try again.",
        hosts: FA_HOSTS,
        profile: profile.to_path_buf(),
        script: include_str!("../scripts/fa.js"),
        start,
    }
}

fn profile(app: &AppHandle) -> anyhow::Result<std::path::PathBuf> {
    Ok(paths::fa_profile(&app.state::<crate::DataDir>().0))
}

/// Opens the sign-in page and returns the login once the person is signed in; the window then closes itself.
pub async fn sign_in(app: &AppHandle) -> anyhow::Result<Cookies> {
    let session = window(&profile(app)?, "https://www.furaffinity.net/login/").open(app)?;
    wait_for_cookies(&session, "https://www.furaffinity.net/", |cookies| {
        let value = |name: &str| cookies.iter().find(|cookie| cookie.name() == name).map(|cookie| cookie.value().to_string());
        Some(Cookies { a: value("a")?, b: value("b")? })
    })
    .await
}

/// Favorites (or un-favorites) submission `post` in a window. The person may have to pass a browser check or sign in
/// there first; the window closes when the change is confirmed.
pub async fn favorite(app: &AppHandle, post: u64, action: Action) -> anyhow::Result<Outcome> {
    let start = format!("https://www.furaffinity.net/view/{post}/");
    let post = post.to_string();
    let mut session = window(&profile(app)?, &start).open(app)?;
    let mut progress = Progress::default();
    // Reports from the page load we last acted on are stale: its link is already followed.
    let mut acted_on: Option<String> = None;
    loop {
        let Some(value) = session.next().await? else { continue };
        let page: Page = match serde_json::from_value(value) {
            Ok(page) => page,
            Err(error) => {
                eprintln!("[developer] Fur Affinity window sent an unreadable report: {error}");
                continue;
            }
        };
        if acted_on.as_deref() == Some(page.load.as_str()) {
            continue;
        }
        let go = |target: &str| -> anyhow::Result<()> {
            session.window.navigate(Url::parse(target)?)?;
            Ok(())
        };
        match next_step(&submission_state(&page, &post), action, progress)? {
            Step::Done(outcome) => return Ok(outcome),
            Step::Wait => {}
            Step::GoPost(next) => {
                progress = next;
                acted_on = Some(page.load);
                go(&start)?;
            }
            Step::GoLink(link, next) => {
                progress = next;
                acted_on = Some(page.load);
                go(&link)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(url: &str, links: &[&str], text: &str) -> Page {
        Page { load: "l".into(), url: url.into(), links: links.iter().map(|s| s.to_string()).collect(), users: Some("9,000".into()), text: text.into() }
    }

    const FAV: &str = "https://www.furaffinity.net/fav/42/?key=abc";
    const UNFAV: &str = "https://www.furaffinity.net/unfav/42/?key=abc";
    const LOGOUT: &str = "https://www.furaffinity.net/logout/";

    #[test]
    fn finds_the_keyed_favorite_link_only() {
        let state = submission_state(&page("https://www.furaffinity.net/view/42/", &[LOGOUT, FAV], ""), "42");
        assert_eq!(state.link.as_deref(), Some(FAV));
        assert!(!state.favorited);
        assert_eq!(state.users, Some(9000));
        let unkeyed = submission_state(&page("https://www.furaffinity.net/view/42/", &[LOGOUT, "https://www.furaffinity.net/fav/42/"], ""), "42");
        assert!(unkeyed.link.is_none() && unkeyed.signed_in);
        let other = submission_state(&page("https://www.furaffinity.net/view/42/", &["https://www.furaffinity.net/fav/43/?key=abc"], ""), "42");
        assert!(other.link.is_none());
        let off_site = submission_state(&page("https://www.furaffinity.net/view/42/", &["https://evil.example/fav/42/?key=abc"], ""), "42");
        assert!(off_site.link.is_none());
    }

    #[test]
    fn recognises_a_favorited_post_a_missing_post_and_a_foreign_page() {
        assert!(submission_state(&page("https://www.furaffinity.net/view/42/", &[UNFAV], ""), "42").favorited);
        assert!(submission_state(&page("https://www.furaffinity.net/view/42/", &[LOGOUT], "The submission is not in our database"), "42").missing);
        assert_eq!(submission_state(&page("https://evil.example/view/42/", &[FAV], ""), "42"), State::default());
        assert!(submission_state(&page("https://www.furaffinity.net/msg/pms/", &[LOGOUT], ""), "42").return_to_post);
    }

    #[test]
    fn favorites_once_then_confirms() {
        let state = State { link: Some(FAV.into()), ..State::default() };
        let Step::GoLink(link, progress) = next_step(&state, Action::Favorite, Progress::default()).unwrap() else { panic!() };
        assert_eq!(link, FAV);
        assert!(progress.sent);
        let done = State { link: Some(UNFAV.into()), favorited: true, ..State::default() };
        assert_eq!(next_step(&done, Action::Favorite, progress).unwrap(), Step::Done(Outcome::Favorited));
        assert_eq!(next_step(&done, Action::Favorite, Progress::default()).unwrap(), Step::Done(Outcome::Already));
        assert_eq!(next_step(&state, Action::Undo, Progress::default()).unwrap(), Step::Done(Outcome::Undone));
    }

    #[test]
    fn refuses_to_repeat_or_to_push_when_busy() {
        let state = State { link: Some(FAV.into()), ..State::default() };
        let sent = Progress { sent: true, returned: false };
        assert!(next_step(&state, Action::Favorite, sent).unwrap_err().to_string().contains("did not confirm"));
        let busy = State { users: Some(15_000), ..state };
        assert!(next_step(&busy, Action::Favorite, Progress::default()).unwrap_err().to_string().contains("15,000"));
    }

    #[test]
    fn returns_to_the_post_once_and_reports_missing_or_waits() {
        let away = State { return_to_post: true, ..State::default() };
        let Step::GoPost(progress) = next_step(&away, Action::Favorite, Progress::default()).unwrap() else { panic!() };
        assert!(next_step(&away, Action::Favorite, progress).is_err());
        let gone = State { missing: true, ..State::default() };
        assert_eq!(next_step(&gone, Action::Favorite, Progress::default()).unwrap(), Step::Done(Outcome::Gone));
        assert_eq!(next_step(&State::default(), Action::Favorite, Progress::default()).unwrap(), Step::Wait);
        let signed_in = State { signed_in: true, ..State::default() };
        assert!(next_step(&signed_in, Action::Favorite, Progress::default()).is_err());
    }
}
