//! The e621 account the favorites go to.
use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use reqwest::{Client, Method, Response, StatusCode};
use serde_json::Value;
use tokio::sync::Mutex;
use tokio::time::{Instant, sleep_until};

use crate::services::{LimitReached, Problem, RETRY_WAITS, patiently_after};

pub const E621: &str = "https://e621.net";
/// e621 allows about 2 requests per second; requests start at least this long apart.
pub const E621_PAUSE: Duration = Duration::from_secs(1);

/// What e621 sent about one post. `preview` and `large` are image URLs; either can be None, e.g. for a deleted file.
#[derive(Debug, Clone, PartialEq)]
pub struct PostFiles {
    pub favorited: bool,
    pub score: i64,
    pub preview: Option<String>,
    pub large: Option<String>,
    /// The moving file of a video or GIF post; None for a still picture.
    pub moving: Option<Moving>,
}

/// One version of a drawing on e621 and its small preview picture, None for a deleted file.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub post: String,
    pub preview: Option<String>,
    pub motion: Motion,
}

/// What tells a video or GIF post apart without opening it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Motion {
    /// A video or GIF, not a still picture.
    pub moving: bool,
    /// How long it lasts, when e621 says.
    pub seconds: Option<f64>,
    pub width: u32,
    pub height: u32,
    /// The smallest copy ffmpeg can take frames from: e621's 480p copy of a video when it made one.
    pub frames_from: Option<String>,
}

pub fn motion_of(post: &Value) -> Motion {
    let files = &post["files"];
    let text = |value: &Value| value.as_str().filter(|url| !url.is_empty()).map(str::to_owned);
    let video = &files["video"];
    let moving = video["has"].as_bool() == Some(true) || files["meta"]["ext"].as_str() == Some("gif");
    let frames_from = text(&video["samples"]["480p"]["url"])
        .or_else(|| text(&video["variants"]["mp4"]["url"]))
        .or_else(|| text(&files["original"]["url"]))
        .filter(|_| moving);
    let side = |key: &str| files["original"][key].as_u64().unwrap_or(0) as u32;
    Motion { moving, seconds: files["meta"]["duration"].as_f64().filter(|seconds| *seconds > 0.0), width: side("width"), height: side("height"), frames_from }
}

/// The file a video or GIF post plays.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Moving {
    /// An H.264 copy when e621 made one, which every web view plays, else the original file.
    Video { url: String },
    /// A GIF and how long one round of it lasts.
    Gif { url: String, seconds: Option<f64> },
}

fn moving_of(files: &Value) -> Option<Moving> {
    let text = |value: &Value| value.as_str().filter(|url| !url.is_empty()).map(str::to_owned);
    let video = &files["video"];
    if video["has"].as_bool() == Some(true) {
        let url = text(&video["variants"]["mp4"]["url"]).or_else(|| text(&video["original"]["url"]))?;
        return Some(Moving::Video { url });
    }
    (files["meta"]["ext"].as_str() == Some("gif"))
        .then(|| text(&files["original"]["url"]))
        .flatten()
        .map(|url| Moving::Gif { url, seconds: files["meta"]["duration"].as_f64() })
}

/// A string that must be present in `value[key]` but may be null.
fn url_at(value: &Value, path: &[&str]) -> Result<Option<String>> {
    let mut at = value;
    for key in path {
        at = at.get(key).ok_or_else(|| anyhow!("e621 sent no {}", path.join(".")))?;
    }
    Ok(at.as_str().filter(|url| !url.is_empty()).map(str::to_owned))
}

/// The `PostFiles` of one post object e621 sent.
pub fn post_files(found: &Value) -> Result<PostFiles> {
    let stats = &found["stats"];
    let preview = url_at(found, &["files", "preview", "jpg"])?;
    let large = url_at(found, &["files", "sample", "jpg"])?
        .or(url_at(found, &["files", "original", "url"])?)
        .or_else(|| preview.clone());
    Ok(PostFiles {
        favorited: stats["is_favorited"].as_bool().context("e621 sent no is_favorited")?,
        score: stats["score"]["total"].as_i64().context("e621 sent no score")?,
        preview,
        large,
        moving: moving_of(&found["files"]),
    })
}

/// Every e621 request goes through here, one at a time and spaced to its limit.
pub struct E621Account {
    http: Client,
    base: String,
    user: String,
    key: String,
    pause: Duration,
    waits: Vec<Duration>,
    /// When the previous request started; held across a request so only one runs at a time.
    turn: Mutex<Option<Instant>>,
    /// Posts e621 sent lately, so the next question about one of them, as a check asks two or three, takes no request.
    known: std::sync::Mutex<HashMap<String, (Instant, Value)>>,
}

/// How long a post e621 sent answers for it: a check's questions about one post come within seconds of each other.
/// A favorite added or removed here forgets the post at once.
const KNOWN_FOR: Duration = Duration::from_secs(600);

impl E621Account {
    pub fn new(http: Client, user: &str, api_key: &str) -> Self {
        Self::with_base(http, E621, user, api_key, E621_PAUSE, RETRY_WAITS.to_vec())
    }

    /// An account that asks `base`, pauses `pause` between requests and waits `waits` before each new try.
    pub fn with_base(http: Client, base: &str, user: &str, api_key: &str, pause: Duration, waits: Vec<Duration>) -> Self {
        Self { http, base: base.to_owned(), user: user.to_owned(), key: api_key.to_owned(), pause, waits, turn: Mutex::new(None), known: Default::default() }
    }

    /// The answer to one request, tried again on temporary failures. A 429 is `LimitReached`.
    /// `failed` collects the tries that failed.
    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        form: &[(&str, String)],
        failed: Option<&mut Vec<Problem>>,
    ) -> Result<Response> {
        let response = patiently_after(&self.waits, || self.send(method.clone(), path, query, form), true, failed).await?;
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            return Err(LimitReached("e621 reports its request limit".into()).into());
        }
        Ok(response)
    }

    async fn send(&self, method: Method, path: &str, query: &[(&str, String)], form: &[(&str, String)]) -> reqwest::Result<Response> {
        let mut last = self.turn.lock().await;
        // Counted from the previous start, so the time e621 takes to answer is part of the pause.
        if let Some(previous) = *last {
            sleep_until(previous + self.pause).await;
        }
        *last = Some(Instant::now());
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .basic_auth(&self.user, Some(&self.key))
            // e621 asks every client to identify itself and its user.
            .header("User-Agent", format!("tg-e621-favs/1.0 (by {} on e621)", self.user))
            .query(query);
        if !form.is_empty() {
            request = request.form(form);
        }
        request.send().await
    }

    pub async fn is_favorite(&self, post: &str) -> Result<bool> {
        let Some(found) = self.post(post).await? else { return Ok(false) };
        Ok(post_files(&found)?.favorited)
    }

    /// What e621 sent about `post`, None for a post it doesn't have; asked once for the questions of a check.
    pub async fn post(&self, post: &str) -> Result<Option<Value>> {
        if let Some(found) = self.known(post) {
            return Ok(Some(found));
        }
        Ok(self.posts_json(&[post.to_owned()]).await?.into_iter().next())
    }

    fn known(&self, post: &str) -> Option<Value> {
        let known = crate::shared::lock(&self.known);
        known.get(post).filter(|(when, _)| when.elapsed() < KNOWN_FOR).map(|(_, found)| found.clone())
    }

    fn remember(&self, found: &[Value]) {
        let mut known = crate::shared::lock(&self.known);
        known.retain(|_, (when, _)| when.elapsed() < KNOWN_FOR);
        for post in found {
            if let Some(id) = post["id"].as_i64() {
                known.insert(id.to_string(), (Instant::now(), post.clone()));
            }
        }
    }

    fn forget(&self, post: &str) {
        crate::shared::lock(&self.known).remove(post);
    }

    /// The posts e621 sent for these numbers, up to 100; the ones it sent lately take no request.
    async fn posts_json(&self, posts: &[String]) -> Result<Vec<Value>> {
        let (mut found, asked): (Vec<Value>, Vec<String>) = {
            let mut found = vec![];
            let mut asked = vec![];
            for post in posts {
                match self.known(post) {
                    Some(known) => found.push(known),
                    None => asked.push(post.clone()),
                }
            }
            (found, asked)
        };
        if !asked.is_empty() {
            let query = [("tags", format!("id:{}", asked.join(","))), ("limit", "100".to_owned())];
            let response = self.request(Method::GET, "/posts.json", &query, &[], None).await?;
            let sent: Vec<Value> = response.error_for_status()?.json().await?;
            self.remember(&sent);
            found.extend(sent);
        }
        Ok(found)
    }

    /// `{post: files}` for up to 100 posts. Deleted posts are missing.
    pub async fn posts(&self, posts: &[String]) -> Result<HashMap<String, PostFiles>> {
        self.posts_json(posts)
            .await?
            .iter()
            .map(|post| Ok((post["id"].as_i64().context("e621 sent a post without an id")?.to_string(), post_files(post)?)))
            .collect()
    }

    /// `post` and the other versions e621 links to it, with their small preview pictures: its parent, the parent's
    /// other children and its own children, as e621 groups the versions of one drawing (with or without text, other
    /// colors...). Empty when e621 links no other version to it, or doesn't have it.
    pub async fn family(&self, post: &str) -> Result<Vec<Version>> {
        let Some(first) = self.post(post).await? else { return Ok(vec![]) };
        let relationships = &first["relationships"];
        let parent = relationships["parent_id"].as_i64().map(|parent| parent.to_string());
        let children = relationships["children"].as_array().is_some_and(|children| !children.is_empty());
        if parent.is_none() && !children {
            return Ok(vec![]);
        }
        let root = parent.as_deref().unwrap_or(post);
        let tags = format!("~id:{root} ~parent:{root} ~parent:{post}");
        let response = self.request(Method::GET, "/posts.json", &[("tags", tags), ("limit", "50".to_owned())], &[], None).await?;
        let found: Vec<Value> = response.error_for_status()?.json().await?;
        self.remember(&found);
        Ok(found
            .iter()
            .filter_map(|other| {
                let preview = url_at(other, &["files", "preview", "jpg"]).ok().flatten();
                Some(Version { post: other["id"].as_i64()?.to_string(), preview, motion: motion_of(other) })
            })
            .collect())
    }

    /// True when this added the favorite, false when it was already there.
    pub async fn favorite(&self, post: &str) -> Result<bool> {
        self.forget(post);
        let mut failed = vec![];
        let form = [("post_id", post.to_owned())];
        let response = self.request(Method::POST, "/favorites.json", &[], &form, Some(&mut failed)).await?;
        // e621 answers 422 for a post that is already a favorite, and for other refusals.
        if response.status() == StatusCode::UNPROCESSABLE_ENTITY && self.is_favorite(post).await? {
            // After a try whose answer was lost, the favorite is almost surely that try's own.
            return Ok(!failed.is_empty());
        }
        response.error_for_status()?;
        Ok(true)
    }

    pub async fn unfavorite(&self, post: &str) -> Result<()> {
        self.forget(post);
        let response = self.request(Method::DELETE, &format!("/favorites/{post}.json"), &[], &[], None).await?;
        if response.status() != StatusCode::NOT_FOUND {
            response.error_for_status()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    fn e621_post(id: i64) -> Value {
        json!({"id": id, "stats": {"is_favorited": false, "score": {"total": 3}}, "sources": [],
               "files": {"preview": {"jpg": "p.jpg"}, "sample": {"jpg": "s.jpg"}, "original": {"url": "f.jpg"}}})
    }

    fn account(server: &MockServer, pause: Duration) -> E621Account {
        E621Account::with_base(Client::new(), &server.uri(), "fake-user", "fake-key", pause, vec![Duration::ZERO; 3])
    }

    #[tokio::test]
    async fn the_versions_of_a_post_are_its_parent_and_the_parent_s_children_with_itself() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/posts.json"))
            .respond_with(|request: &Request| {
                let tags = request.url.query_pairs().find(|(key, _)| key == "tags").map(|(_, tags)| tags.into_owned()).unwrap_or_default();
                let mut child = e621_post(5);
                child["relationships"] = json!({"parent_id": 4});
                ResponseTemplate::new(200).set_body_json(match tags.as_str() {
                    "id:5" => json!([child]),
                    "~id:4 ~parent:4 ~parent:5" => json!([e621_post(4), child, e621_post(6)]),
                    // a post e621 links nothing to: no second request
                    "id:8" => json!([e621_post(8)]),
                    _ => json!([]),
                })
            })
            .mount(&server)
            .await;
        let account = account(&server, Duration::ZERO);
        let family = account.family("5").await.unwrap();
        assert_eq!(family.iter().map(|version| version.post.as_str()).collect::<Vec<_>>(), ["4", "5", "6"]);
        assert_eq!((family[1].post.as_str(), family[1].preview.as_deref()), ("5", Some("p.jpg")));
        assert!(account.family("9").await.unwrap().is_empty());
        let before = server.received_requests().await.unwrap().len();
        assert!(account.family("8").await.unwrap().is_empty());
        assert_eq!(server.received_requests().await.unwrap().len(), before + 1);
    }

    #[tokio::test]
    async fn a_check_asks_e621_about_a_post_once() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/posts.json")).respond_with(ResponseTemplate::new(200).set_body_json(json!([e621_post(5)]))).mount(&server).await;
        Mock::given(method("POST")).and(path("/favorites.json")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
        let account = account(&server, Duration::ZERO);
        // the versions, whether it is a favorite, and its score: one request
        assert!(account.family("5").await.unwrap().is_empty());
        assert!(!account.is_favorite("5").await.unwrap());
        assert_eq!(account.posts(&["5".into()]).await.unwrap()["5"].score, 3);
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
        // a favorite added here makes the next question a new one
        account.favorite("5").await.unwrap();
        account.is_favorite("5").await.unwrap();
        assert_eq!(server.received_requests().await.unwrap().len(), 3);
    }

    #[test]
    fn a_video_plays_its_h264_copy_a_gif_its_file_and_a_still_picture_nothing() {
        let mut post = e621_post(1);
        assert_eq!(post_files(&post).unwrap().moving, None);
        post["files"]["video"] = json!({"has": true, "original": {"url": "v.webm"}, "variants": {"mp4": {"url": "v.mp4"}}});
        assert_eq!(post_files(&post).unwrap().moving, Some(Moving::Video { url: "v.mp4".into() }));
        post["files"]["video"]["variants"] = json!({});
        assert_eq!(post_files(&post).unwrap().moving, Some(Moving::Video { url: "v.webm".into() }));
        let mut gif = e621_post(2);
        gif["files"]["meta"] = json!({"ext": "gif", "duration": 7.0});
        gif["files"]["original"]["url"] = json!("g.gif");
        assert_eq!(post_files(&gif).unwrap().moving, Some(Moving::Gif { url: "g.gif".into(), seconds: Some(7.0) }));
        assert_eq!(serde_json::to_value(post_files(&gif).unwrap().moving).unwrap(), json!({"gif": {"url": "g.gif", "seconds": 7.0}}));
    }

    #[test]
    fn large_falls_back_to_the_original_then_the_preview() {
        let mut post = e621_post(1);
        post["files"]["sample"]["jpg"] = Value::Null;
        assert_eq!(post_files(&post).unwrap().large.as_deref(), Some("f.jpg"));
        post["files"]["original"]["url"] = Value::Null;
        assert_eq!(post_files(&post).unwrap().large.as_deref(), Some("p.jpg"));
    }

    #[tokio::test]
    async fn requests_start_a_pause_apart_counting_the_answer_time() {
        let starts = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = starts.clone();
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(move |_: &Request| {
                seen.lock().unwrap().push(std::time::Instant::now());
                ResponseTemplate::new(200).set_body_json(json!([])).set_delay(Duration::from_millis(200))
            })
            .mount(&server)
            .await;
        let account = account(&server, Duration::from_millis(300));
        for _ in 0..3 {
            account.posts(&["1".into()]).await.unwrap();
        }
        let starts = starts.lock().unwrap();
        for pair in starts.windows(2) {
            let gap = pair[1] - pair[0];
            assert!(gap > Duration::from_millis(290) && gap < Duration::from_millis(400), "{gap:?}");
        }
    }

    #[tokio::test]
    async fn posts_are_tried_again_after_a_server_error() {
        let server = MockServer::start().await;
        Mock::given(path("/posts.json")).respond_with(ResponseTemplate::new(502)).up_to_n_times(1).mount(&server).await;
        Mock::given(path("/posts.json")).respond_with(ResponseTemplate::new(200).set_body_json(json!([e621_post(7)]))).mount(&server).await;
        let found = account(&server, Duration::ZERO).posts(&["7".into()]).await.unwrap();
        assert_eq!(found["7"].score, 3);
        assert_eq!(found["7"].large.as_deref(), Some("s.jpg"));
    }

    #[tokio::test]
    async fn a_limit_answer_stops_the_run() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(429)).mount(&server).await;
        let error = account(&server, Duration::ZERO).posts(&["7".into()]).await.unwrap_err();
        assert!(error.downcast_ref::<LimitReached>().is_some());
    }

    async fn favorite_after(first: ResponseTemplate) -> bool {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(first).up_to_n_times(1).mount(&server).await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(422)).mount(&server).await;
        let mut favorited = e621_post(7);
        favorited["stats"]["is_favorited"] = json!(true);
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(json!([favorited]))).mount(&server).await;
        account(&server, Duration::ZERO).favorite("7").await.unwrap()
    }

    #[tokio::test]
    async fn a_favorite_whose_answer_was_lost_still_counts_as_added_by_this_program() {
        assert!(favorite_after(ResponseTemplate::new(502)).await);
        assert!(!favorite_after(ResponseTemplate::new(422)).await); // it was there before
    }

    #[tokio::test]
    async fn requests_carry_the_login_and_the_user_agent() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(201)).mount(&server).await;
        assert!(account(&server, Duration::ZERO).favorite("9").await.unwrap());
        let seen: Request = server.received_requests().await.unwrap().remove(0);
        assert_eq!(seen.body, b"post_id=9");
        assert_eq!(seen.headers["user-agent"], "tg-e621-favs/1.0 (by fake-user on e621)");
        assert!(seen.headers.contains_key("authorization"));
    }
}
