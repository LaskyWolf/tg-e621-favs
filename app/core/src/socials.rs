//! The photos of posts on X (through FxTwitter) and Bluesky. Port of backend/socials.py.
use std::net::IpAddr;

use anyhow::{Result, anyhow, bail};
use reqwest::{Client, StatusCode};
use serde_json::Value;
use url::Url;

use crate::services::{LimitReached, MAX_IMAGE_BYTES, patiently};

const FXTWITTER: &str = "https://api.fxtwitter.com";
const BSKY: &str = "https://public.api.bsky.app";
const PLC_DIRECTORY: &str = "https://plc.directory";
const PHOTO_HOST: &str = "pbs.twimg.com";

/// X refused the tweet: it is private, age-restricted or needs a login.
#[derive(Debug, thiserror::Error)]
#[error("X refused tweet {0}")]
pub struct TweetUnavailable(pub String);

/// Where each service lives. Only tests use anything else than `Hosts::default()`.
#[derive(Debug, Clone)]
pub struct Hosts {
    pub fxtwitter: String,
    pub bsky: String,
    pub plc_directory: String,
    pub photo_host: String,
    /// Photos must come over https and an account's own server must be a public https name.
    pub public_only: bool,
}

impl Default for Hosts {
    fn default() -> Self {
        Self {
            fxtwitter: FXTWITTER.into(),
            bsky: BSKY.into(),
            plc_directory: PLC_DIRECTORY.into(),
            photo_host: PHOTO_HOST.into(),
            public_only: true,
        }
    }
}

/// The HTTP side of reading X and Bluesky posts.
#[derive(Debug, Clone)]
pub struct Socials {
    pub http: Client,
    pub hosts: Hosts,
}

/// Whether an answer about a tweet says it no longer exists; `TweetUnavailable` when X refused it.
fn tweet_gone(code: u64, tweet: &str) -> Result<bool> {
    if matches!(code, 401 | 403) {
        return Err(TweetUnavailable(tweet.to_owned()).into());
    }
    Ok(code == 404)
}

fn did_document(did: &str, plc_directory: &str) -> Result<String> {
    if did.starts_with("did:plc:") {
        Ok(format!("{plc_directory}/{did}"))
    } else if let Some(host) = did.strip_prefix("did:web:") {
        Ok(format!("https://{host}/.well-known/did.json"))
    } else {
        bail!("Bluesky account {did} is of an unknown kind")
    }
}

/// Whether a server address is not a public https name.
pub fn unusual_server(address: &str) -> bool {
    let Ok(url) = Url::parse(address) else { return true };
    let host = url.host_str().unwrap_or("");
    let is_ip = host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok();
    url.scheme() != "https" || is_ip || host == "localhost" || host.ends_with(".localhost")
}

/// The file extension (with its dot) of a picture's MIME type; ".jpg" for one this doesn't know.
fn extension(mime: &str) -> &'static str {
    match mime {
        "image/png" => ".png",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "image/avif" => ".avif",
        "image/bmp" => ".bmp",
        _ => ".jpg",
    }
}

impl Socials {
    pub fn new(http: Client) -> Self {
        Self { http, hosts: Hosts::default() }
    }

    /// Socials that ask `hosts`, for tests with a local server.
    pub fn with_hosts(http: Client, hosts: Hosts) -> Self {
        Self { http, hosts }
    }

    /// FxTwitter's list of a tweet's photos; empty when it has none or no longer exists.
    pub async fn tweet_media(&self, tweet: &str) -> Result<Vec<Value>> {
        let url = format!("{}/status/{tweet}", self.hosts.fxtwitter);
        let response = patiently(|| self.http.get(&url).send(), true, None).await?;
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            return Err(LimitReached("FxTwitter reports its request limit".into()).into());
        }
        if tweet_gone(u64::from(response.status().as_u16()), tweet)? {
            return Ok(vec![]);
        }
        let body: Value = response.error_for_status()?.json().await?;
        let code = body["code"].as_u64().ok_or_else(|| anyhow!("FxTwitter sent no code for tweet {tweet}"))?;
        if tweet_gone(code, tweet)? {
            return Ok(vec![]);
        }
        if code != 200 {
            bail!("FxTwitter answered {code} for tweet {tweet}");
        }
        Ok(body["tweet"]["media"]["photos"].as_array().cloned().unwrap_or_default())
    }

    /// How many likes a tweet has, from FxTwitter; None when it is gone or X won't show it.
    pub async fn tweet_like_count(&self, tweet: &str) -> Result<Option<i64>> {
        let url = format!("{}/status/{tweet}", self.hosts.fxtwitter);
        let response = patiently(|| self.http.get(&url).send(), true, None).await?;
        if response.status() != StatusCode::OK {
            return Ok(None);
        }
        let body: Value = response.json().await?;
        Ok(if body["code"] == 200 { body["tweet"]["likes"].as_i64() } else { None })
    }

    /// (URL, content) of one photo FxTwitter listed. `size` is X's name for a photo size, such as "orig".
    async fn tweet_photo(&self, tweet: &str, photo: &Value, size: Option<&str>) -> Result<(String, Vec<u8>)> {
        let listed = photo["url"].as_str().ok_or_else(|| anyhow!("FxTwitter listed a photo without a URL"))?;
        let parts = Url::parse(listed)?;
        if parts.host_str() != Some(self.hosts.photo_host.as_str()) || (self.hosts.public_only && parts.scheme() != "https") {
            bail!("FxTwitter gave a photo on another host: {}", parts.host_str().unwrap_or(""));
        }
        let url = match size {
            Some(size) => format!("{}?name={size}", listed.split('?').next().unwrap_or(listed)),
            None => listed.to_owned(),
        };
        let image = patiently(|| self.http.get(&url).send(), true, None).await?;
        if matches!(image.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(TweetUnavailable(tweet.to_owned()).into());
        }
        let content = image.error_for_status()?.bytes().await?;
        if content.len() > MAX_IMAGE_BYTES {
            bail!("A photo of tweet {tweet} is too large");
        }
        Ok((url, content.to_vec()))
    }

    /// URLs and contents of a tweet's photos. Empty when it has none or no longer exists.
    pub async fn tweet_photos(&self, tweet: &str, size: Option<&str>) -> Result<Vec<(String, Vec<u8>)>> {
        let mut photos = vec![];
        for photo in self.tweet_media(tweet).await? {
            photos.push(self.tweet_photo(tweet, &photo, size).await?);
        }
        Ok(photos)
    }

    /// The DID of a Bluesky account given as a handle or a DID; None when the handle no longer exists.
    pub async fn bsky_did(&self, account: &str) -> Result<Option<String>> {
        if account.starts_with("did:") {
            return Ok(Some(account.to_owned()));
        }
        let url = format!("{}/xrpc/com.atproto.identity.resolveHandle", self.hosts.bsky);
        let response = patiently(|| self.http.get(&url).query(&[("handle", account)]).send(), true, None).await?;
        if response.status() == StatusCode::BAD_REQUEST {
            return Ok(None);
        }
        let body: Value = response.error_for_status()?.json().await?;
        Ok(Some(body["did"].as_str().ok_or_else(|| anyhow!("Bluesky sent no DID for {account}"))?.to_owned()))
    }

    /// The account's own server (PDS), where the originals live; None when the account is deleted.
    async fn bsky_server(&self, did: &str) -> Result<Option<String>> {
        let url = did_document(did, &self.hosts.plc_directory)?;
        let document = patiently(|| self.http.get(&url).send(), true, None).await?;
        if matches!(document.status(), StatusCode::NOT_FOUND | StatusCode::GONE) {
            return Ok(None);
        }
        let body: Value = document.error_for_status()?.json().await?;
        let pds = body["service"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|service| service["id"].as_str().is_some_and(|id| id.ends_with("#atproto_pds")))
            .and_then(|service| service["serviceEndpoint"].as_str())
            .ok_or_else(|| anyhow!("Bluesky account {did} names no server"))?;
        // The DID document is written by the account owner, so its server must be a public https name.
        if self.hosts.public_only && unusual_server(pds) {
            bail!("Bluesky account {did} names an unusual server: {pds}");
        }
        Ok(Some(pds.trim_end_matches('/').to_owned()))
    }

    /// The pictures the record of a Bluesky post lists; empty when the post is deleted.
    async fn post_images(&self, pds: &str, did: &str, key: &str) -> Result<Vec<Value>> {
        let url = format!("{pds}/xrpc/com.atproto.repo.getRecord");
        let query = [("repo", did), ("collection", "app.bsky.feed.post"), ("rkey", key)];
        let record = patiently(|| self.http.get(&url).query(&query).send(), true, None).await?;
        if record.status() == StatusCode::BAD_REQUEST {
            return Ok(vec![]); // the post is deleted
        }
        let body: Value = record.error_for_status()?.json().await?;
        let embed = &body["value"]["embed"];
        let holder = if embed["media"].is_null() { embed } else { &embed["media"] };
        Ok(holder["images"].as_array().cloned().unwrap_or_default())
    }

    /// (file extension, content) of each picture of a Bluesky post, as the artist uploaded it.
    /// Empty when the post has none or no longer exists.
    pub async fn bsky_photos(&self, post: &(String, String)) -> Result<Vec<(String, Vec<u8>)>> {
        let (account, key) = post;
        let Some(did) = self.bsky_did(account).await? else { return Ok(vec![]) };
        let Some(pds) = self.bsky_server(&did).await? else { return Ok(vec![]) }; // the account no longer exists
        let mut photos = vec![];
        for picture in self.post_images(&pds, &did, key).await? {
            let cid = picture["image"]["ref"]["$link"].as_str().ok_or_else(|| anyhow!("A picture of Bluesky post {key} has no reference"))?;
            let url = format!("{pds}/xrpc/com.atproto.sync.getBlob");
            let image = patiently(|| self.http.get(&url).query(&[("did", did.as_str()), ("cid", cid)]).send(), true, None).await?;
            let content = image.error_for_status()?.bytes().await?;
            if content.len() > MAX_IMAGE_BYTES {
                bail!("A picture of Bluesky post {key} is too large");
            }
            let mime = picture["image"]["mimeType"].as_str().unwrap_or("");
            photos.push((extension(mime).to_owned(), content.to_vec()));
        }
        Ok(photos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{method, path, path_regex, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn socials(server: &MockServer) -> Socials {
        let uri = server.uri();
        let hosts = Hosts {
            fxtwitter: uri.clone(),
            bsky: uri.clone(),
            plc_directory: uri,
            photo_host: "127.0.0.1".into(),
            public_only: false,
        };
        Socials { http: Client::new(), hosts }
    }

    fn tweet(photos: &[&str]) -> Value {
        json!({"code": 200, "tweet": {"media": {"photos": photos.iter().map(|url| json!({"url": url})).collect::<Vec<_>>()}}})
    }

    #[tokio::test]
    async fn every_photo_of_a_tweet_can_ask_for_the_original_size() {
        let server = MockServer::start().await;
        let photo = format!("{}/media/a.jpg?name=small", server.uri());
        Mock::given(path("/status/5")).respond_with(ResponseTemplate::new(200).set_body_json(tweet(&[&photo]))).mount(&server).await;
        Mock::given(path("/media/a.jpg")).and(query_param("name", "orig")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"pic".to_vec())).mount(&server).await;
        let photos = socials(&server).tweet_photos("5", Some("orig")).await.unwrap();
        assert_eq!(photos, [(format!("{}/media/a.jpg?name=orig", server.uri()), b"pic".to_vec())]);
    }

    #[tokio::test]
    async fn a_deleted_tweet_has_no_photos_and_a_refused_one_says_so() {
        let server = MockServer::start().await;
        Mock::given(path("/status/1")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
        Mock::given(path("/status/2")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"code": 404}))).mount(&server).await;
        Mock::given(path("/status/3")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"code": 401}))).mount(&server).await;
        Mock::given(path("/status/4")).respond_with(ResponseTemplate::new(429)).mount(&server).await;
        let socials = socials(&server);
        assert!(socials.tweet_media("1").await.unwrap().is_empty());
        assert!(socials.tweet_media("2").await.unwrap().is_empty());
        assert!(socials.tweet_media("3").await.unwrap_err().downcast_ref::<TweetUnavailable>().is_some());
        assert!(socials.tweet_media("4").await.unwrap_err().downcast_ref::<LimitReached>().is_some());
    }

    #[tokio::test]
    async fn a_photo_on_an_unexpected_host_is_never_downloaded() {
        let server = MockServer::start().await;
        Mock::given(path("/status/5")).respond_with(ResponseTemplate::new(200).set_body_json(tweet(&["https://evil.example/a.jpg"]))).mount(&server).await;
        assert!(socials(&server).tweet_photos("5", None).await.is_err());
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn the_like_count_is_none_when_the_tweet_is_gone() {
        let server = MockServer::start().await;
        Mock::given(path("/status/1")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"code": 200, "tweet": {"likes": 12}}))).mount(&server).await;
        Mock::given(path("/status/2")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
        let socials = socials(&server);
        assert_eq!(socials.tweet_like_count("1").await.unwrap(), Some(12));
        assert_eq!(socials.tweet_like_count("2").await.unwrap(), None);
    }

    async fn bluesky_server(server: &MockServer, pds: &str) {
        Mock::given(path_regex("resolveHandle$")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"did": "did:plc:abc"}))).mount(server).await;
        let document = json!({"service": [{"id": "#atproto_pds", "type": "AtprotoPersonalDataServer", "serviceEndpoint": pds}]});
        Mock::given(path("/did:plc:abc")).respond_with(ResponseTemplate::new(200).set_body_json(document)).mount(server).await;
        Mock::given(path_regex("getRecord$")).and(query_param("rkey", "gone")).respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "RecordNotFound"}))).mount(server).await;
        let images: Vec<_> = ["c1", "c2"].iter().map(|cid| json!({"image": {"ref": {"$link": cid}, "mimeType": "image/png"}})).collect();
        let record = json!({"value": {"embed": {"$type": "app.bsky.embed.images", "images": images}}});
        Mock::given(path_regex("getRecord$")).respond_with(ResponseTemplate::new(200).set_body_json(record)).mount(server).await;
        for cid in ["c1", "c2"] {
            Mock::given(method("GET")).and(path_regex("getBlob$")).and(query_param("cid", cid)).respond_with(ResponseTemplate::new(200).set_body_bytes(cid.as_bytes().to_vec())).mount(server).await;
        }
    }

    #[tokio::test]
    async fn bluesky_pictures_come_from_the_artists_own_server() {
        let server = MockServer::start().await;
        bluesky_server(&server, &server.uri()).await;
        let socials = socials(&server);
        let photos = socials.bsky_photos(&("artist.bsky.social".into(), "3abc".into())).await.unwrap();
        assert_eq!(photos, [(".png".to_owned(), b"c1".to_vec()), (".png".to_owned(), b"c2".to_vec())]);
        assert!(socials.bsky_photos(&("artist.bsky.social".into(), "gone".into())).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_bluesky_account_cannot_send_downloads_to_this_computer() {
        let server = MockServer::start().await;
        Mock::given(path("/did:plc:abc")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"service": [
            {"id": "#atproto_pds", "serviceEndpoint": "https://127.0.0.1:8621"}]}))).mount(&server).await;
        let mut socials = socials(&server);
        socials.hosts.public_only = true;
        assert!(socials.bsky_photos(&("did:plc:abc".into(), "3abc".into())).await.is_err());
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[test]
    fn only_public_https_names_are_usual_servers() {
        assert!(!unusual_server("https://pds.example"));
        for address in ["http://pds.example", "https://127.0.0.1", "https://[::1]:8000", "https://localhost", "https://a.localhost", "nope"] {
            assert!(unusual_server(address), "{address}");
        }
    }

    #[test]
    fn a_did_names_its_document() {
        assert_eq!(did_document("did:plc:x", "https://plc.directory").unwrap(), "https://plc.directory/did:plc:x");
        assert_eq!(did_document("did:web:a.example", "").unwrap(), "https://a.example/.well-known/did.json");
        assert!(did_document("did:key:x", "").is_err());
    }
}
