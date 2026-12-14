//! Fur Affinity favorites, acting as a logged-in user. Port of backend/furaffinity.py.
//!
//! Fur Affinity has no API: the program asks for its pages with the `a` and `b` login cookies. Reading those
//! cookies (a browser's cookie file, or the program's own Fur Affinity window) and opening that window are
//! not here; whoever signs in hands the two cookies to `Account::new`.
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use reqwest::{Client, StatusCode, redirect::Policy};
use tokio::sync::Mutex;
use tokio::time::sleep;
use url::Url;

use crate::types::MatchState;

pub const SITE: &str = "https://www.furaffinity.net";
const HOSTS: [&str; 2] = ["furaffinity.net", "www.furaffinity.net"];
/// Fur Affinity's rule for bots: only act while fewer registered users than this are online.
pub const MAX_USERS_ONLINE: u64 = 15000;
/// Fur Affinity's page for a deleted submission.
const MISSING: &str = "not in our database";
const PAUSE: Duration = Duration::from_secs(1);
const MAX_REDIRECTS: usize = 5;

/// Fur Affinity can't be used right now; the message says why and what to do.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Unavailable(pub String);

fn unavailable(message: impl Into<String>) -> anyhow::Error {
    Unavailable(message.into()).into()
}

/// The submission number of a Fur Affinity `view` or `full` link, or None.
pub fn fa_post_id(url: &str) -> Option<String> {
    static PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/(?:view|full)/(\d+)/?$").expect("valid pattern"));
    let url = Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https") || !HOSTS.contains(&url.host_str()?) {
        return None;
    }
    Some(PATH.captures(url.path())?[1].to_owned())
}

fn number(text: &str) -> Option<i64> {
    text.replace(',', "").parse().ok()
}

/// (views, favorites) shown on a submission page, in the beta or the classic theme; None if it shows neither.
pub fn stats(html: &str) -> Option<(i64, i64)> {
    let find = |name: &str| {
        let beta = Regex::new(&format!(r#"title="{name}">\s*<div>\s*([\d,]+)"#)).ok()?;
        let classic = Regex::new(&format!(r"<b>{name}:</b>\s*(?:<a[^>]*>)?\s*([\d,]+)")).ok()?;
        let found = beta.captures(html).or_else(|| classic.captures(html))?;
        number(&found[1])
    };
    Some((find("Views")?, find("Favorites")?))
}

/// What the program knows of one Fur Affinity login.
#[derive(Debug, Clone)]
pub struct Cookies {
    pub a: String,
    pub b: String,
}

/// Acts on Fur Affinity as the logged-in user, one request at a time.
pub struct Account {
    http: Client,
    base: Url,
    cookie: String,
    pause: Duration,
    lock: Mutex<()>,
}

impl Account {
    pub fn new(cookies: &Cookies) -> anyhow::Result<Self> {
        Self::with_base(SITE, cookies, PAUSE)
    }

    pub fn with_base(base: &str, cookies: &Cookies, pause: Duration) -> anyhow::Result<Self> {
        // Redirects are followed by hand so the login goes along on every hop, and never leaves Fur Affinity.
        let http = Client::builder().redirect(Policy::none()).user_agent("tg-e621-favs/1.0").build()?;
        Ok(Self { http, base: Url::parse(base)?, cookie: format!("a={}; b={}", cookies.a, cookies.b), pause, lock: Mutex::new(()) })
    }

    async fn get(&self, path: &str) -> anyhow::Result<String> {
        let mut url = self.base.join(path)?;
        let _turn = self.lock.lock().await;
        let mut hops = 0;
        let response = loop {
            let host = url.host_str().unwrap_or("");
            if host != self.base.host_str().unwrap_or("") && !HOSTS.contains(&host) {
                return Err(unavailable(format!("Fur Affinity sent the request to another site ({host}).")));
            }
            let response = self.http.get(url.clone()).header("Cookie", &self.cookie).send().await?;
            sleep(self.pause).await;
            if response.headers().get("cf-mitigated").is_some_and(|value| value == "challenge") {
                return Err(unavailable(
                    "Fur Affinity's protection (Cloudflare) is blocking this program, so it can't favorite there now. \
                     Try again later, or press +Fav on the site yourself.",
                ));
            }
            let Some(location) = redirect_to(&response) else { break response };
            if hops == MAX_REDIRECTS {
                return Err(unavailable("Fur Affinity kept redirecting. Try again later."));
            }
            hops += 1;
            url = url.join(&location)?;
        };
        Ok(response.error_for_status()?.text().await?)
    }

    /// The submission page, after checking the login and Fur Affinity's rule for bots.
    pub async fn page(&self, post: &str) -> anyhow::Result<String> {
        let html = self.get(&format!("/view/{post}/")).await?;
        if !html.contains("/logout") {
            return Err(unavailable("Fur Affinity logged you out. Sign in again from Accounts, then try again."));
        }
        static ONLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([\d,]+)\s*<strong>registered</strong>").expect("valid pattern"));
        if let Some(online) = ONLINE.captures(&html)
            && number(&online[1]).is_some_and(|users| users as u64 >= MAX_USERS_ONLINE)
        {
            return Err(unavailable(format!(
                "Fur Affinity is busy ({} users online) and asks bots to wait until fewer than {MAX_USERS_ONLINE} are. Try again later.",
                &online[1]
            )));
        }
        Ok(html)
    }

    /// The `href` of the page's link that starts with `/{action}/{post}/?key=`, if any.
    fn action_link(html: &str, action: &str, post: &str) -> Option<String> {
        let pattern = format!(r#"href="(/{action}/{}/\?key=\w+)""#, regex::escape(post));
        Some(Regex::new(&pattern).ok()?.captures(html)?[1].to_owned())
    }

    /// True if added now, false if it already was a favorite. `html` is the submission page, if already read.
    pub async fn favorite(&self, post: &str, html: Option<String>) -> anyhow::Result<bool> {
        let html = match html {
            Some(html) => html,
            None => self.page(post).await?,
        };
        if html.contains(&format!("/unfav/{post}/")) {
            return Ok(false);
        }
        let link = Self::action_link(&html, "fav", post).ok_or_else(|| unavailable(format!("Fur Affinity shows no +Fav button on submission {post}.")))?;
        self.get(&link).await?;
        Ok(true)
    }

    /// Favorites a submission when `liked(views, favorites)` is true, with one page read.
    ///
    /// Returns the state and the counts: `Already` when it is a favorite, `Favorited` when added now,
    /// `WouldFavorite` when it isn't liked enough or the page shows no counts, `Gone` when Fur Affinity no
    /// longer has it.
    pub async fn favorite_if_liked(&self, post: &str, liked: impl Fn(i64, i64) -> bool) -> anyhow::Result<(MatchState, Option<(i64, i64)>)> {
        let html = self.page(post).await?;
        let has = |action: &str| html.contains(&format!("/{action}/{post}/"));
        if html.contains(MISSING) && !has("fav") && !has("unfav") {
            return Ok((MatchState::Gone, None));
        }
        let counts = stats(&html);
        if has("unfav") {
            return Ok((MatchState::Already, counts));
        }
        match counts {
            Some((views, favorites)) if liked(views, favorites) => {
                let added = self.favorite(post, Some(html)).await?;
                Ok((if added { MatchState::Favorited } else { MatchState::Already }, counts))
            }
            _ => Ok((MatchState::WouldFavorite, counts)),
        }
    }

    pub async fn unfavorite(&self, post: &str) -> anyhow::Result<()> {
        let html = self.page(post).await?;
        if let Some(link) = Self::action_link(&html, "unfav", post) {
            self.get(&link).await?;
        }
        Ok(())
    }

    /// The full-size image of a submission.
    pub async fn image_url(&self, post: &str) -> anyhow::Result<Option<String>> {
        static IMAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"href="(//d\.furaffinity\.net/art/[^"]+)""#).expect("valid pattern"));
        Ok(IMAGE.captures(&self.page(post).await?).map(|found| format!("https:{}", &found[1])))
    }
}

/// Where a redirect answer points, as written in its `Location` header.
fn redirect_to(response: &reqwest::Response) -> Option<String> {
    let status = response.status();
    let redirects = matches!(
        status,
        StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND | StatusCode::SEE_OTHER | StatusCode::TEMPORARY_REDIRECT | StatusCode::PERMANENT_REDIRECT
    );
    redirects.then(|| response.headers().get("location")?.to_str().ok().map(str::to_owned))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn cookies() -> Cookies {
        Cookies { a: "fake-a".into(), b: "fake-b".into() }
    }

    fn account(server: &MockServer) -> Account {
        Account::with_base(&server.uri(), &cookies(), Duration::ZERO).unwrap()
    }

    fn page(post: &str, extra: &str) -> String {
        format!(r#"<a href="/logout/">Log out</a> <div title="Views"><div>1,200</div></div> <div title="Favorites"><div>80</div></div> {extra} {post}"#)
    }

    async fn serve(server: &MockServer, route: &str, body: String) {
        Mock::given(method("GET")).and(path(route)).respond_with(ResponseTemplate::new(200).set_body_string(body)).mount(server).await;
    }

    #[test]
    fn post_ids_come_only_from_fur_affinity_submission_links() {
        assert_eq!(fa_post_id("https://www.furaffinity.net/view/123/").as_deref(), Some("123"));
        assert_eq!(fa_post_id("https://furaffinity.net/full/9").as_deref(), Some("9"));
        for url in ["https://furaffinity.net.evil.example/view/1/", "https://www.furaffinity.net/user/a/", "ftp://furaffinity.net/view/1/", "nope"] {
            assert_eq!(fa_post_id(url), None, "{url}");
        }
    }

    #[test]
    fn stats_reads_the_beta_and_the_classic_theme() {
        assert_eq!(stats(&page("1", "")), Some((1200, 80)));
        assert_eq!(stats("<b>Views:</b> 50 <b>Favorites:</b> <a href=\"/x\">7</a>"), Some((50, 7)));
        assert_eq!(stats("nothing"), None);
    }

    #[tokio::test]
    async fn a_page_without_the_login_says_to_sign_in_again() {
        let server = MockServer::start().await;
        serve(&server, "/view/1/", "<html>guest</html>".into()).await;
        let error = account(&server).page("1").await.unwrap_err();
        assert!(error.downcast_ref::<Unavailable>().unwrap().0.contains("logged you out"));
    }

    #[tokio::test]
    async fn a_busy_site_asks_the_program_to_wait() {
        let server = MockServer::start().await;
        serve(&server, "/view/1/", page("1", "15,000 <strong>registered</strong>")).await;
        let error = account(&server).page("1").await.unwrap_err();
        assert!(error.downcast_ref::<Unavailable>().unwrap().0.contains("busy"));
    }

    #[tokio::test]
    async fn favoriting_follows_the_fav_link_with_the_login() {
        let server = MockServer::start().await;
        serve(&server, "/view/5/", page("5", r#"<a href="/fav/5/?key=abc123">+Fav</a>"#)).await;
        Mock::given(path("/fav/5/")).and(header("cookie", "a=fake-a; b=fake-b")).respond_with(ResponseTemplate::new(200)).expect(1).mount(&server).await;
        assert!(account(&server).favorite("5", None).await.unwrap());
    }

    #[tokio::test]
    async fn a_favorite_already_there_is_not_pressed_again() {
        let server = MockServer::start().await;
        serve(&server, "/view/5/", page("5", r#"<a href="/unfav/5/?key=abc">-Fav</a>"#)).await;
        assert!(!account(&server).favorite("5", None).await.unwrap());
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_page_with_no_fav_button_says_so() {
        let server = MockServer::start().await;
        serve(&server, "/view/5/", page("5", "")).await;
        let error = account(&server).favorite("5", None).await.unwrap_err();
        assert!(error.downcast_ref::<Unavailable>().unwrap().0.contains("no +Fav button"));
    }

    #[tokio::test]
    async fn favorite_if_liked_reports_each_state_with_one_page_read() {
        let server = MockServer::start().await;
        serve(&server, "/view/1/", page("1", r#"<a href="/fav/1/?key=k">+Fav</a>"#)).await;
        serve(&server, "/view/2/", page("2", r#"<a href="/unfav/2/?key=k">-Fav</a>"#)).await;
        serve(&server, "/view/3/", "<a href=\"/logout/\">x</a> The submission is not in our database".into()).await;
        Mock::given(path_regex("^/fav/")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
        let account = account(&server);
        assert_eq!(account.favorite_if_liked("1", |views, _| views > 5000).await.unwrap(), (MatchState::WouldFavorite, Some((1200, 80))));
        assert_eq!(account.favorite_if_liked("1", |_, faves| faves >= 80).await.unwrap(), (MatchState::Favorited, Some((1200, 80))));
        assert_eq!(account.favorite_if_liked("2", |_, _| true).await.unwrap().0, MatchState::Already);
        assert_eq!(account.favorite_if_liked("3", |_, _| true).await.unwrap(), (MatchState::Gone, None));
    }

    #[tokio::test]
    async fn a_redirect_to_another_site_is_refused_and_one_inside_keeps_the_login() {
        let server = MockServer::start().await;
        Mock::given(path("/view/1/")).respond_with(ResponseTemplate::new(302).insert_header("location", "http://evil.example/")).mount(&server).await;
        Mock::given(path("/view/2/")).respond_with(ResponseTemplate::new(302).insert_header("location", "/view/3/")).mount(&server).await;
        Mock::given(path("/view/3/")).and(header("cookie", "a=fake-a; b=fake-b")).respond_with(ResponseTemplate::new(200).set_body_string(page("3", ""))).mount(&server).await;
        let account = account(&server);
        let error = account.page("1").await.unwrap_err();
        assert!(error.downcast_ref::<Unavailable>().unwrap().0.contains("another site"));
        assert!(account.page("2").await.is_ok());
    }

    #[tokio::test]
    async fn undo_follows_the_unfav_link() {
        let server = MockServer::start().await;
        serve(&server, "/view/5/", page("5", r#"<a href="/unfav/5/?key=abc">-Fav</a>"#)).await;
        Mock::given(path("/unfav/5/")).respond_with(ResponseTemplate::new(200)).expect(1).mount(&server).await;
        account(&server).unfavorite("5").await.unwrap();
    }

    #[tokio::test]
    async fn endless_redirects_give_up() {
        let server = MockServer::start().await;
        Mock::given(path("/view/1/")).respond_with(ResponseTemplate::new(302).insert_header("location", "/view/1/")).mount(&server).await;
        let error = account(&server).page("1").await.unwrap_err();
        assert!(error.downcast_ref::<Unavailable>().unwrap().0.contains("kept redirecting"));
        assert_eq!(server.received_requests().await.unwrap().len(), MAX_REDIRECTS + 1);
    }

    #[tokio::test]
    async fn a_cloudflare_challenge_is_reported() {
        let server = MockServer::start().await;
        Mock::given(path("/view/1/")).respond_with(ResponseTemplate::new(403).insert_header("cf-mitigated", "challenge")).mount(&server).await;
        let error = account(&server).page("1").await.unwrap_err();
        assert!(error.downcast_ref::<Unavailable>().unwrap().0.contains("Cloudflare"));
    }

    #[tokio::test]
    async fn the_image_is_the_full_size_link() {
        let server = MockServer::start().await;
        serve(&server, "/view/1/", page("1", r#"<a href="//d.furaffinity.net/art/a/1/x.png">Download</a>"#)).await;
        assert_eq!(account(&server).image_url("1").await.unwrap().as_deref(), Some("https://d.furaffinity.net/art/a/1/x.png"));
    }
}
