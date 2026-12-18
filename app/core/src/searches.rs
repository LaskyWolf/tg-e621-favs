//! Searching an image on Fluffle and SauceNAO for its e621 post, or for the other sites that have it.
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use anyhow::{Result, bail};
use reqwest::multipart::{Form, Part};
use reqwest::{Client, Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;
use tokio::time::{Instant, sleep, sleep_until};

use crate::furaffinity::fa_post_id;
use crate::links::{e621_post_id, tweet_id};
use crate::services::{LimitReached, RETRY_WAITS, patiently_after};
use crate::types::{Match, Via};

const FLUFFLE: &str = "https://api.fluffle.xyz/exact-search-by-file";
const SAUCENAO: &str = "https://saucenao.com/search.php";
/// Despite its name, Fluffle's "distance" grows toward 1 as an image gets closer to a copy: real copies score
/// about 0.93 and up, other images 0.55 and below. Below this score even an "exact" label is only shown for a
/// person to decide on.
pub const MIN_FLUFFLE_SCORE: f64 = 0.9;
/// Results Fluffle returns across all its sites (8 to 32), so other sites' copies can't crowd out e621.
const FLUFFLE_LIMIT: &str = "32";
pub const MIN_SAUCENAO_SIMILARITY: f64 = 90.0;
/// Seconds to wait each time Fluffle reports its limit, before giving up on this run.
const LIMIT_WAITS: [u64; 4] = [30, 60, 120, 300];
/// SauceNAO allows 4 searches every 30 seconds on a free account.
const SAUCE_SPACING: Duration = Duration::from_secs(8);
const SAUCE_SHORT_WAIT: Duration = Duration::from_secs(30);

/// One result in Fluffle's shape. SauceNAO tweets are given in it too, with `via` set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    #[serde(default)]
    pub url: String,
    /// "exact", "probable" or "unlikely".
    #[serde(rename = "match", default)]
    pub kind: String,
    pub distance: f64,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub thumbnail: Option<Thumbnail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<Via>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thumbnail {
    pub url: Option<String>,
}

/// (match or None, closest candidate or None, other sites' results).
pub type Found = (Option<Match>, Option<Match>, Vec<Row>);

pub fn new_match(post: String, via: Via, score: f64, trusted: bool, site: Option<&str>) -> Match {
    Match {
        post,
        via,
        score: Some(score),
        trusted,
        site: site.map(str::to_owned),
        thumb: None,
        state: None,
        auto: None,
        wrong: None,
        mine: None,
        probable: None,
        post_score: None,
        views: None,
        faves: None,
        in_favorites: None,
        close_versions: None, fit: None,
    }
}

/// Whether a Fluffle result is a copy close enough to favorite without a person checking it.
pub fn fluffle_trusted(row: &Row) -> bool {
    row.kind == "exact" && row.distance >= MIN_FLUFFLE_SCORE
}

/// A Fur Affinity match from a Fluffle result; None when its link is not a submission.
pub fn fa_match(row: &Row) -> Option<Match> {
    let mut found = new_match(fa_post_id(&row.url)?, Via::Fluffle, row.distance, fluffle_trusted(row), Some("furaffinity"));
    found.thumb = row.thumbnail.as_ref().and_then(|thumbnail| thumbnail.url.clone());
    Some(found)
}

fn likely(row: &Row) -> bool {
    matches!(row.kind.as_str(), "exact" | "probable")
}

/// (match or None, closest e621 candidate or None, likely results from other sites, best first).
///
/// The match is trusted, or untrusted when it is only close enough for a person to check.
pub fn fluffle_result(body: &Value) -> Result<Found> {
    let rows: Vec<Row> = serde_json::from_value(body["results"].clone())?;
    let mut candidates: Vec<(Match, bool)> = rows
        .iter()
        .filter_map(|row| Some((new_match(e621_post_id(&row.url)?, Via::Fluffle, row.distance, fluffle_trusted(row), None), likely(row))))
        .collect();
    candidates.sort_by(|(a, a_likely), (b, b_likely)| {
        (!a.trusted, !a_likely)
            .cmp(&(!b.trusted, !b_likely))
            .then(b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal))
    });
    let (best, reviewable) = match candidates.into_iter().next() {
        Some((best, reviewable)) => (Some(best), reviewable),
        None => (None, false),
    };
    let mut elsewhere: Vec<Row> = rows.into_iter().filter(|row| e621_post_id(&row.url).is_none() && likely(row)).collect();
    elsewhere.sort_by(|a, b| b.distance.total_cmp(&a.distance));
    Ok((best.clone().filter(|_| reviewable), best, elsewhere))
}

/// The e621 post of a SauceNAO result, or None.
fn saucenao_post(data: &Value) -> Option<String> {
    let id = match &data["e621_id"] {
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        _ => String::new(),
    };
    if !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(id);
    }
    data["ext_urls"].as_array()?.iter().filter_map(Value::as_str).find_map(e621_post_id)
}

/// The tweet of a SauceNAO result in Fluffle's result shape, or None below a trusted similarity.
fn saucenao_tweet(row: &Value, score: f64) -> Option<Row> {
    let url = row["data"]["ext_urls"].as_array()?.iter().filter_map(Value::as_str).find(|url| tweet_id(url).is_some())?;
    if score < MIN_SAUCENAO_SIMILARITY {
        return None;
    }
    Some(Row {
        url: url.to_owned(),
        kind: "exact".into(),
        distance: score / 100.0,
        platform: Some("twitter".into()),
        thumbnail: Some(Thumbnail { url: row["header"]["thumbnail"].as_str().map(str::to_owned) }),
        via: Some(Via::Saucenao),
    })
}

/// (trusted match or None, closest e621 candidate or None, tweets) from a SauceNAO answer.
///
/// Tweets come in Fluffle's result shape, and only at a trusted similarity.
pub fn saucenao_result(body: &Value) -> Result<Found> {
    if body["header"]["status"].as_i64().unwrap_or(0) < 0 {
        bail!("SauceNAO could not search this image");
    }
    let mut scored = Vec::new();
    for row in body["results"].as_array().into_iter().flatten() {
        let similarity = &row["header"]["similarity"];
        let score = match similarity {
            Value::String(text) => text.parse::<f64>()?,
            other => other.as_f64().ok_or_else(|| anyhow::anyhow!("SauceNAO sent no similarity"))?,
        };
        scored.push((row, score));
    }
    let tweets = scored.iter().filter_map(|(row, score)| saucenao_tweet(row, *score)).collect();
    let mut best: Option<Match> = None;
    for (row, score) in &scored {
        if let Some(post) = saucenao_post(&row["data"]) {
            let found = new_match(post, Via::Saucenao, *score, *score >= MIN_SAUCENAO_SIMILARITY, None);
            if best.as_ref().is_none_or(|current| found.score > current.score) {
                best = Some(found);
            }
        }
    }
    Ok((best.clone().filter(|found| found.trusted), best, tweets))
}

fn png_part(png: &[u8]) -> reqwest::Result<Part> {
    Part::bytes(png.to_vec()).file_name("image.png").mime_str("image/png")
}

/// Searches spaced to the free account's limits; switches off for the run at the daily limit.
pub struct SauceNAO {
    key: Option<String>,
    endpoint: String,
    spacing: Duration,
    short_wait: Duration,
    retry: Vec<Duration>,
    off: StdMutex<Option<String>>,
    remaining: StdMutex<Option<i64>>,
    /// When the previous search started; held across a search so only one runs at a time.
    turn: Mutex<Option<Instant>>,
}

impl SauceNAO {
    pub fn new(key: Option<&str>) -> Self {
        Self::with(key, SAUCENAO, SAUCE_SPACING, SAUCE_SHORT_WAIT, RETRY_WAITS.to_vec())
    }

    /// A search that asks `endpoint`, spaces searches `spacing`, waits `short_wait` after the short limit and `retry`
    /// before each new try.
    pub fn with(key: Option<&str>, endpoint: &str, spacing: Duration, short_wait: Duration, retry: Vec<Duration>) -> Self {
        let key = key.filter(|key| !key.is_empty()).map(str::to_owned);
        let off = key.is_none().then(|| "no API key in config.json".to_owned());
        Self {
            key,
            endpoint: endpoint.to_owned(),
            spacing,
            short_wait,
            retry,
            off: StdMutex::new(off),
            remaining: StdMutex::new(None),
            turn: Mutex::new(None),
        }
    }

    /// Why SauceNAO is off for this run, if it is.
    pub fn off(&self) -> Option<String> {
        self.off.lock().ok()?.clone()
    }

    /// Searches SauceNAO still allows today, as its last answer said.
    pub fn remaining(&self) -> Option<i64> {
        *self.remaining.lock().ok()?
    }

    fn switch_off(&self, why: &str) {
        if let Ok(mut off) = self.off.lock() {
            *off = Some(why.to_owned());
        }
    }

    pub async fn search(&self, http: &Client, png: &[u8]) -> Result<Found> {
        if self.off().is_some() {
            return Ok((None, None, vec![]));
        }
        let mut last = self.turn.lock().await;
        let Some(response) = self.send(http, png, &mut last).await? else {
            return Ok((None, None, vec![]));
        };
        if matches!(response.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            self.switch_off("SauceNAO refused the API key");
            return Ok((None, None, vec![]));
        }
        let body: Value = response.error_for_status()?.json().await?;
        if let Some(left) = &body["header"]["long_remaining"].as_i64().or_else(|| body["header"]["long_remaining"].as_str()?.parse().ok()) {
            *self.remaining.lock().map_err(|_| anyhow::anyhow!("lock poisoned"))? = Some(*left);
        }
        saucenao_result(&body)
    }

    /// SauceNAO's answer, asked again once after its short limit; None when its daily limit switched it off.
    async fn send(&self, http: &Client, png: &[u8], last: &mut Option<Instant>) -> Result<Option<Response>> {
        let key = self.key.clone().unwrap_or_default();
        for attempt in 0..2 {
            if let Some(previous) = *last {
                sleep_until(previous + self.spacing).await;
            }
            *last = Some(Instant::now());
            // A search whose answer was lost still counts toward the daily limit, so it isn't sent again.
            let response = patiently_after(&self.retry, || async {
                let form = Form::new()
                    .text("output_type", "2")
                    .text("numres", "6")
                    .text("db", "999")
                    .text("dedupe", "2")
                    .text("api_key", key.clone())
                    .part("file", png_part(png)?);
                http.post(&self.endpoint).multipart(form).send().await
            }, false, None)
            .await?;
            if response.status() != StatusCode::TOO_MANY_REQUESTS {
                return Ok(Some(response));
            }
            let body: Value = response.json().await.unwrap_or(Value::Null);
            let message = body["header"]["message"].as_str().unwrap_or("");
            if message.contains("Daily") || attempt > 0 {
                self.switch_off("daily limit reached, back tomorrow");
                return Ok(None);
            }
            sleep(self.short_wait).await;
        }
        Ok(None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FluffleState {
    Online,
    Limited,
    Offline,
}

impl FluffleState {
    /// The word the page shows.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Limited => "limited",
            Self::Offline => "offline",
        }
    }
}

/// Fluffle, and what its last answer said about it.
pub struct Fluffle {
    endpoint: String,
    waits: Vec<Duration>,
    retry: Vec<Duration>,
    status: StdMutex<Option<FluffleState>>,
}

impl Default for Fluffle {
    fn default() -> Self {
        Self::with(FLUFFLE, LIMIT_WAITS.iter().map(|&seconds| Duration::from_secs(seconds)).collect(), RETRY_WAITS.to_vec())
    }
}

impl Fluffle {
    /// Fluffle at `endpoint`: `waits` after each report of its limit, `retry` before each new try.
    pub fn with(endpoint: &str, waits: Vec<Duration>, retry: Vec<Duration>) -> Self {
        Self { endpoint: endpoint.to_owned(), waits, retry, status: StdMutex::new(None) }
    }

    /// "online", "limited" or "offline" after Fluffle's last answer; None before any.
    pub fn status(&self) -> Option<FluffleState> {
        *self.status.lock().ok()?
    }

    fn set(&self, state: FluffleState) {
        if let Ok(mut status) = self.status.lock() {
            *status = Some(state);
        }
    }

    pub async fn search(&self, http: &Client, png: &[u8]) -> Result<Found> {
        for wait in &self.waits {
            let answer = patiently_after(&self.retry, || async {
                let form = Form::new().part("File", png_part(png)?).text("Limit", FLUFFLE_LIMIT);
                http.post(&self.endpoint).multipart(form).send().await
            }, true, None)
            .await;
            let response = match answer {
                Ok(response) => response,
                Err(error) => {
                    // Any failure to reach Fluffle shows on the page, then goes on to the caller.
                    self.set(FluffleState::Offline);
                    return Err(error.into());
                }
            };
            if response.status() != StatusCode::TOO_MANY_REQUESTS {
                self.set(if response.status().is_success() { FluffleState::Online } else { FluffleState::Offline });
                return fluffle_result(&response.error_for_status()?.json().await?);
            }
            self.set(FluffleState::Limited);
            eprintln!("Fluffle reports its limit, waiting {} seconds", wait.as_secs());
            sleep(*wait).await;
        }
        Err(LimitReached("Fluffle keeps reporting its request limit".into()).into())
    }
}

/// (match or None, closest candidate or None, other sites that have the image, best first).
///
/// SauceNAO only searches images without a trusted Fluffle match, and only when given: its searches are few a day.
/// A trusted SauceNAO match wins over an untrusted Fluffle one.
pub async fn find_post(http: &Client, fluffle: &Fluffle, sauce: Option<&SauceNAO>, png: &[u8]) -> Result<Found> {
    let (found, closest, elsewhere) = fluffle.search(http, png).await?;
    if found.as_ref().is_some_and(|found| found.trusted) {
        return Ok((found, None, vec![]));
    }
    let Some(sauce) = sauce else {
        return Ok(if found.is_some() { (found, None, vec![]) } else { (None, closest, elsewhere) });
    };
    let (sauce_found, sauce_closest, sauce_tweets) = sauce.search(http, png).await?;
    if sauce_found.is_some() || found.is_some() {
        return Ok((sauce_found.or(found), None, vec![]));
    }
    Ok((None, closest.or(sauce_closest), [elsewhere, sauce_tweets].concat()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn row(url: &str, kind: &str, distance: f64, platform: &str) -> Value {
        json!({"url": url, "match": kind, "distance": distance, "platform": platform})
    }

    fn fluffle_body(kind: &str, distance: f64) -> Value {
        json!({"results": [row("https://e621.net/posts/7", kind, distance, "e621")]})
    }

    fn sauce(similarity: &str, data: Value) -> Value {
        json!({"header": {"status": 0, "long_remaining": 42}, "results": [{"header": {"similarity": similarity}, "data": data}]})
    }

    fn post_of(found: Option<Match>) -> Option<(String, bool)> {
        found.map(|found| (found.post, found.trusted))
    }

    #[test]
    fn fluffle_scores_count_up_toward_a_copy() {
        // Fluffle's answer for a real comic page: the copies score 0.93 and up, the others below 0.55.
        let body = json!({"results": [
            row("https://twitter.com/a/status/1", "exact", 0.983, "twitter"),
            row("https://e621.net/posts/2758410", "exact", 0.933, "e621"),
            row("https://e621.net/posts/4892774", "unlikely", 0.489, "e621"),
            row("https://e621.net/posts/4592908", "unlikely", 0.292, "e621"),
        ]});
        assert_eq!(post_of(fluffle_result(&body).unwrap().0), Some(("2758410".into(), true)));
    }

    #[test]
    fn a_miss_keeps_the_highest_scoring_e621_result() {
        let body = json!({"results": [
            row("https://e621.net/posts/1", "unlikely", 0.29, "e621"),
            row("https://e621.net/posts/2", "unlikely", 0.49, "e621"),
        ]});
        assert_eq!(fluffle_result(&body).unwrap().1.unwrap().post, "2");
    }

    #[test]
    fn fluffle_trusts_only_close_exact_e621_matches() {
        assert_eq!(post_of(fluffle_result(&fluffle_body("exact", 0.95)).unwrap().0), Some(("7".into(), true)));
    }

    #[test]
    fn fluffle_offers_probable_and_nearer_exact_matches_for_review() {
        for body in [fluffle_body("probable", 0.95), fluffle_body("exact", 0.6)] {
            assert_eq!(post_of(fluffle_result(&body).unwrap().0), Some(("7".into(), false)));
        }
    }

    #[test]
    fn fluffle_ignores_far_and_unlikely_results_but_keeps_the_closest() {
        for body in [fluffle_body("unlikely", 0.4), fluffle_body("unlikely", 0.97)] {
            let (found, closest, _) = fluffle_result(&body).unwrap();
            assert!(found.is_none());
            assert_eq!(closest.unwrap().post, "7");
        }
    }

    #[test]
    fn fluffle_names_other_sites_that_have_the_image() {
        let body = json!({"results": [
            row("https://www.furaffinity.net/view/1/", "exact", 0.95, "Fur Affinity"),
            row("https://x.com/a/status/1", "unlikely", 0.95, "Twitter"),
            row("https://bsky.app/1", "unlikely", 0.95, "Bluesky"),
        ]});
        let (found, closest, elsewhere) = fluffle_result(&body).unwrap();
        assert_eq!((found, closest), (None, None));
        let platforms: Vec<_> = elsewhere.iter().map(|row| row.platform.as_deref()).collect();
        assert_eq!(platforms, [Some("Fur Affinity")]);
    }

    #[test]
    fn fluffle_picks_the_closest() {
        let body = json!({"results": [row("https://e621.net/posts/1", "exact", 0.93, "e621"), row("https://e621.net/posts/2", "exact", 0.98, "e621")]});
        assert_eq!(fluffle_result(&body).unwrap().0.unwrap().post, "2");
    }

    #[test]
    fn a_fur_affinity_result_becomes_a_match_with_its_thumbnail() {
        let body = json!({"results": [{"url": "https://www.furaffinity.net/view/5/", "match": "exact", "distance": 0.95,
                                       "platform": "Fur Affinity", "thumbnail": {"url": "https://t/5.jpg"}}]});
        let (_, _, elsewhere) = fluffle_result(&body).unwrap();
        let found = fa_match(&elsewhere[0]).unwrap();
        assert_eq!((found.post.as_str(), found.site.as_deref(), found.thumb.as_deref(), found.trusted), ("5", Some("furaffinity"), Some("https://t/5.jpg"), true));
    }

    #[test]
    fn saucenao_needs_90_percent_and_an_e621_post() {
        assert_eq!(saucenao_result(&sauce("96", json!({"e621_id": 7}))).unwrap().0.unwrap().post, "7");
        let by_link = sauce("96", json!({"ext_urls": ["https://e621.net/posts/8"]}));
        assert_eq!(saucenao_result(&by_link).unwrap().0.unwrap().post, "8");
        let (found, closest, _) = saucenao_result(&sauce("89.9", json!({"e621_id": 7}))).unwrap();
        assert!(found.is_none());
        assert_eq!(closest.unwrap().score, Some(89.9));
        let (found, closest, tweets) = saucenao_result(&sauce("96", json!({"danbooru_id": 7}))).unwrap();
        assert_eq!((found, closest, tweets.len()), (None, None, 0));
    }

    #[test]
    fn saucenao_reports_a_tweet_only_at_a_trusted_similarity() {
        let urls = json!({"ext_urls": ["https://twitter.com/i/web/status/5"]});
        let tweets = saucenao_result(&sauce("93", urls.clone())).unwrap().2;
        assert_eq!(tweets.len(), 1);
        assert_eq!((tweets[0].url.as_str(), tweets[0].via, tweets[0].distance), ("https://twitter.com/i/web/status/5", Some(Via::Saucenao), 0.93));
        assert!(saucenao_result(&sauce("80", urls)).unwrap().2.is_empty());
        assert!(saucenao_result(&json!({"header": {"status": -1}})).is_err());
    }

    fn fast_sauce(server: &MockServer, key: &str) -> SauceNAO {
        SauceNAO::with(Some(key), &server.uri(), Duration::ZERO, Duration::ZERO, vec![Duration::ZERO; 3])
    }

    #[tokio::test]
    async fn saucenao_reads_the_remaining_searches_and_keeps_its_key_out_of_the_url() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(sauce("96", json!({"e621_id": 9})))).mount(&server).await;
        let searcher = fast_sauce(&server, "fake-sauce");
        let (found, _, _) = searcher.search(&Client::new(), b"png").await.unwrap();
        assert_eq!(found.unwrap().post, "9");
        assert_eq!(searcher.remaining(), Some(42));
        let seen = server.received_requests().await.unwrap().remove(0);
        assert!(!seen.url.as_str().contains("fake-sauce"));
    }

    #[tokio::test]
    async fn saucenao_daily_limit_switches_it_off_and_says_so() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(429).set_body_json(json!({"header": {"message": "Daily Search Limit Exceeded."}})))
            .mount(&server)
            .await;
        let searcher = fast_sauce(&server, "k");
        let http = Client::new();
        searcher.search(&http, b"png").await.unwrap();
        searcher.search(&http, b"png").await.unwrap();
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
        assert!(searcher.off().unwrap().contains("daily limit"));
    }

    #[tokio::test]
    async fn saucenao_without_a_key_is_off() {
        let searcher = SauceNAO::new(None);
        assert_eq!(searcher.off().as_deref(), Some("no API key in config.json"));
        assert_eq!(searcher.search(&Client::new(), b"png").await.unwrap().2.len(), 0);
    }

    #[tokio::test]
    async fn saucenao_never_repeats_a_search_whose_answer_was_lost() {
        // A server that closes the connection without answering: the search may have counted.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let tries = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = tries.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut buffer = vec![0; 65536];
                let _ = tokio::io::AsyncReadExt::read(&mut socket, &mut buffer).await;
            }
        });
        let searcher = SauceNAO::with(Some("key"), &format!("http://{address}"), Duration::ZERO, Duration::ZERO, vec![Duration::ZERO; 3]);
        assert!(searcher.search(&Client::new(), b"png").await.is_err());
        assert_eq!(tries.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    fn fluffle_at(server: &MockServer) -> Fluffle {
        Fluffle::with(&server.uri(), vec![Duration::ZERO], vec![Duration::ZERO; 3])
    }

    #[tokio::test]
    async fn fluffle_says_online_after_an_answer_limited_on_a_limit_and_offline_when_unreachable() {
        let http = Client::new();
        for (answer, state) in [
            (ResponseTemplate::new(200).set_body_json(json!({"results": []})), FluffleState::Online),
            (ResponseTemplate::new(429), FluffleState::Limited),
            (ResponseTemplate::new(503), FluffleState::Offline),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(answer).mount(&server).await;
            let fluffle = fluffle_at(&server);
            assert_eq!(fluffle.status(), None);
            let _ = fluffle.search(&http, b"png").await;
            assert_eq!(fluffle.status(), Some(state));
        }
        let fluffle = Fluffle::with("http://127.0.0.1:1", vec![Duration::ZERO], vec![Duration::ZERO; 3]);
        assert!(fluffle.search(&http, b"png").await.is_err());
        assert_eq!(fluffle.status(), Some(FluffleState::Offline));
    }

    #[tokio::test]
    async fn a_lasting_fluffle_limit_stops_the_run() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(429)).mount(&server).await;
        let error = fluffle_at(&server).search(&Client::new(), b"png").await.unwrap_err();
        assert!(error.downcast_ref::<LimitReached>().is_some());
    }

    #[tokio::test]
    async fn saucenao_searches_only_what_fluffle_missed() {
        let fluffle_server = MockServer::start().await;
        let sauce_server = MockServer::start().await;
        Mock::given(path("/")).respond_with(ResponseTemplate::new(200).set_body_json(fluffle_body("unlikely", 0.4))).mount(&fluffle_server).await;
        Mock::given(path("/")).respond_with(ResponseTemplate::new(200).set_body_json(sauce("96", json!({"e621_id": 9})))).mount(&sauce_server).await;
        let http = Client::new();
        let (found, closest, _) = find_post(&http, &fluffle_at(&fluffle_server), Some(&fast_sauce(&sauce_server, "k")), b"png").await.unwrap();
        assert_eq!((found.unwrap().post, closest), ("9".into(), None));

        // A trusted Fluffle match is not searched again on SauceNAO.
        let trusted = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(fluffle_body("exact", 0.95))).mount(&trusted).await;
        let (found, _, _) = find_post(&http, &fluffle_at(&trusted), Some(&fast_sauce(&sauce_server, "k")), b"png").await.unwrap();
        assert_eq!(found.unwrap().post, "7");
        assert_eq!(sauce_server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_miss_keeps_the_closest_candidate_and_the_other_sites() {
        let fluffle_server = MockServer::start().await;
        let sauce_server = MockServer::start().await;
        let body = json!({"results": [row("https://e621.net/posts/3", "unlikely", 0.4, "e621"),
                                      row("https://www.furaffinity.net/view/1/", "probable", 0.7, "Fur Affinity")]});
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(body)).mount(&fluffle_server).await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(sauce("50", json!({})))).mount(&sauce_server).await;
        let (found, closest, elsewhere) = find_post(&Client::new(), &fluffle_at(&fluffle_server), Some(&fast_sauce(&sauce_server, "k")), b"png").await.unwrap();
        assert_eq!((found, closest.unwrap().post, elsewhere.len()), (None, "3".into(), 1));
    }
}
