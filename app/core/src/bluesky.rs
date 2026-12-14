//! Likes on Bluesky, with the account's handle and an app password (Bluesky: Settings > Privacy and security).
//! Port of backend/bluesky.py.
use anyhow::{Result, anyhow};
use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::Mutex;
use url::Url;

use crate::services::patiently;
use crate::socials::Socials;

const PDS: &str = "https://bsky.social";
const APPVIEW: (&str, &str) = ("atproto-proxy", "did:web:api.bsky.app#bsky_appview");
const LIKE: &str = "app.bsky.feed.like";
/// What getPosts answers in one call.
const POSTS_AT_ONCE: usize = 25;

/// Bluesky can't be used right now; the message says why and what to do.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Unavailable(pub String);

/// How many likes a post has, and whether this account liked it. Stored as `like` in results.jsonl.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LikeState {
    pub count: i64,
    pub liked: bool,
}

/// A liked post that holds pictures.
#[derive(Debug, Clone, PartialEq)]
pub struct LikedPost {
    pub link: String,
    /// When you liked it, as Bluesky wrote it.
    pub liked_at: Option<String>,
    pub images: Vec<String>,
}

/// One page of `Account::liked_page`, newest first. `cursor` is None on the last page.
#[derive(Debug, Clone, PartialEq)]
pub struct LikedPage {
    pub posts: Vec<LikedPost>,
    pub cursor: Option<String>,
}

/// The full-size picture addresses of a post, including ones in a quote's media; empty for text and videos.
pub fn post_images(post: &Value) -> Vec<String> {
    let embed = &post["embed"];
    let images = embed["images"].as_array().or_else(|| embed["media"]["images"].as_array());
    images.into_iter().flatten().filter_map(|image| image["fullsize"].as_str().map(str::to_owned)).collect()
}

/// (account, key) for the Bluesky post a card links, or None.
pub fn post_link(url: &str) -> Option<(String, String)> {
    let url = Url::parse(url).ok()?;
    let parts: Vec<_> = url.path().split('/').collect();
    (parts.len() >= 5 && parts[1] == "profile" && parts[3] == "post").then(|| (parts[2].to_owned(), parts[4].to_owned()))
}

struct Session {
    access_jwt: String,
    did: String,
}

/// Acts on Bluesky as the signed-in account, signing in again when the session expires.
pub struct Account {
    http: Client,
    socials: Socials,
    pds: String,
    handle: String,
    password: String,
    session: Mutex<Option<std::sync::Arc<Session>>>,
}

/// The saved Bluesky account, or None before one is connected.
pub fn account_from(http: &Client, handle: Option<&str>, password: Option<&str>) -> Option<Account> {
    match (handle, password) {
        (Some(handle), Some(password)) if !handle.is_empty() && !password.is_empty() => Some(Account::new(http.clone(), handle, password)),
        _ => None,
    }
}

impl Account {
    pub fn new(http: Client, handle: &str, password: &str) -> Self {
        Self::with_servers(Socials::new(http), PDS, handle, password)
    }

    /// An account whose servers are `socials.hosts` and `pds`.
    pub fn with_servers(socials: Socials, pds: &str, handle: &str, password: &str) -> Self {
        Self { http: socials.http.clone(), socials, pds: pds.to_owned(), handle: handle.to_owned(), password: password.to_owned(), session: Mutex::new(None) }
    }

    async fn session(&self) -> Result<std::sync::Arc<Session>> {
        let mut session = self.session.lock().await;
        if let Some(session) = &*session {
            return Ok(session.clone());
        }
        let url = format!("{}/xrpc/com.atproto.server.createSession", self.pds);
        let body = json!({"identifier": self.handle, "password": self.password});
        let response = patiently(|| self.http.post(&url).json(&body).send(), true, None).await?;
        if matches!(response.status(), StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED) {
            return Err(Unavailable(
                "Bluesky refused the handle or app password. Make an app password in Bluesky: Settings > Privacy and security > App passwords.".into(),
            )
            .into());
        }
        let found: Value = response.error_for_status()?.json().await?;
        let fresh = std::sync::Arc::new(Session {
            access_jwt: found["accessJwt"].as_str().ok_or_else(|| anyhow!("Bluesky sent no session"))?.to_owned(),
            did: found["did"].as_str().ok_or_else(|| anyhow!("Bluesky sent no account number"))?.to_owned(),
        });
        *session = Some(fresh.clone());
        Ok(fresh)
    }

    /// Signs in to check the handle and app password; `Unavailable` says what to do when Bluesky refuses them.
    pub async fn verify_login(&self) -> Result<()> {
        self.session().await.map(drop)
    }

    async fn forget_session(&self) {
        *self.session.lock().await = None;
    }

    /// One Bluesky call as this account; `appview` routes it to Bluesky's app view. The answer is JSON.
    async fn call(&self, method: Method, name: &str, appview: bool, query: &[(&str, String)], body: Option<Value>) -> Result<Value> {
        for attempt in 0..2 {
            let session = self.session().await?;
            let url = format!("{}/xrpc/{name}", self.pds);
            let response = patiently(|| {
                let mut request = self.http.request(method.clone(), &url).bearer_auth(&session.access_jwt).query(query);
                if appview {
                    request = request.header(APPVIEW.0, APPVIEW.1);
                }
                if let Some(body) = &body {
                    request = request.json(body);
                }
                request.send()
            }, true, None)
            .await?;
            let status = response.status();
            let text = response.text().await?;
            if matches!(status, StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED) && attempt == 0 && text.contains("ExpiredToken") {
                self.forget_session().await;
                continue;
            }
            if !status.is_success() {
                return Err(anyhow!("Bluesky answered {status} to {name}: {text}"));
            }
            return Ok(serde_json::from_str(&text)?);
        }
        Err(anyhow!("Bluesky kept refusing the session"))
    }

    /// The post as Bluesky shows it to this account, or None when it was deleted.
    async fn lookup(&self, post: &(String, String)) -> Result<Option<Value>> {
        self.session().await?; // a refused login is reported before anything else is asked
        let Some(did) = self.socials.bsky_did(&post.0).await? else { return Ok(None) };
        let uri = format!("at://{did}/app.bsky.feed.post/{}", post.1);
        let found = self.call(Method::GET, "app.bsky.feed.getPosts", true, &[("uris", uri)], None).await?;
        Ok(found["posts"].as_array().and_then(|posts| posts.first()).cloned())
    }

    /// The post's like count and whether this account liked it, or None when the post is gone.
    pub async fn state(&self, post: &(String, String)) -> Result<Option<LikeState>> {
        Ok(self.lookup(post).await?.map(|found| LikeState { count: found["likeCount"].as_i64().unwrap_or(0), liked: !found["viewer"]["like"].is_null() }))
    }

    /// One page of the posts you liked that hold pictures, newest first; pass the last page's cursor for the next.
    pub async fn liked_page(&self, cursor: Option<&str>) -> Result<LikedPage> {
        let did = self.session().await?.did.clone();
        let mut query = vec![("repo", did), ("collection", LIKE.to_owned()), ("limit", "100".to_owned())];
        query.extend(cursor.map(|cursor| ("cursor", cursor.to_owned())));
        let page = self.call(Method::GET, "com.atproto.repo.listRecords", false, &query, None).await?;
        let records = page["records"].as_array().cloned().unwrap_or_default();
        let mut posts = vec![];
        for chunk in records.chunks(POSTS_AT_ONCE) {
            let liked_at: Vec<(&str, Option<&str>)> = chunk
                .iter()
                .filter_map(|record| Some((record["value"]["subject"]["uri"].as_str()?, record["value"]["createdAt"].as_str())))
                .collect();
            let uris = liked_at.iter().map(|(uri, _)| ("uris", (*uri).to_owned())).collect::<Vec<_>>();
            let found = self.call(Method::GET, "app.bsky.feed.getPosts", true, &uris, None).await?;
            for post in found["posts"].as_array().into_iter().flatten() {
                let images = post_images(post);
                let (Some(uri), Some(author)) = (post["uri"].as_str(), post["author"]["did"].as_str()) else { continue };
                if images.is_empty() {
                    continue;
                }
                posts.push(LikedPost {
                    link: format!("https://bsky.app/profile/{author}/post/{}", uri.rsplit('/').next().unwrap_or(uri)),
                    liked_at: liked_at.iter().find(|(liked, _)| *liked == uri).and_then(|(_, at)| at.map(str::to_owned)),
                    images,
                });
            }
        }
        let cursor = page["cursor"].as_str().filter(|_| !records.is_empty()).map(str::to_owned);
        Ok(LikedPage { posts, cursor })
    }

    /// True if liked now, false if it already was liked; None when the post is gone.
    pub async fn like(&self, post: &(String, String)) -> Result<Option<bool>> {
        let Some(found) = self.lookup(post).await? else { return Ok(None) };
        if !found["viewer"]["like"].is_null() {
            return Ok(Some(false));
        }
        let now = OffsetDateTime::now_utc().format(&Rfc3339)?;
        let record = json!({"$type": LIKE, "subject": {"uri": found["uri"], "cid": found["cid"]}, "createdAt": now});
        let body = json!({"repo": self.session().await?.did, "collection": LIKE, "record": record});
        self.call(Method::POST, "com.atproto.repo.createRecord", false, &[], Some(body)).await?;
        Ok(Some(true))
    }

    pub async fn unlike(&self, post: &(String, String)) -> Result<()> {
        let Some(found) = self.lookup(post).await? else { return Ok(()) };
        if let Some(like) = found["viewer"]["like"].as_str() {
            let body = json!({"repo": self.session().await?.did, "collection": LIKE, "rkey": like.rsplit('/').next().unwrap_or(like)});
            self.call(Method::POST, "com.atproto.repo.deleteRecord", false, &[], Some(body)).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::socials::Hosts;
    use std::sync::{Arc, Mutex as StdMutex};
    use wiremock::matchers::path_regex;
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    #[derive(Default)]
    struct Seen {
        calls: Vec<String>,
        record: Option<Value>,
        deleted: Option<Value>,
        expired: bool,
    }

    /// A fake Bluesky that records the calls it gets.
    async fn server(liked: Option<&str>, likes: i64, expired_once: bool) -> (MockServer, Account, Arc<StdMutex<Seen>>) {
        let seen = Arc::new(StdMutex::new(Seen { expired: expired_once, ..Seen::default() }));
        let liked = liked.map(str::to_owned);
        let state = seen.clone();
        let server = MockServer::start().await;
        Mock::given(path_regex("xrpc"))
            .respond_with(move |request: &Request| {
                let name = request.url.path().rsplit('.').next().unwrap_or("").to_owned();
                let mut seen = state.lock().unwrap();
                seen.calls.push(name.clone());
                let authorized = request.headers.get("authorization").is_some_and(|value| value == "Bearer jwt");
                if name != "createSession" && seen.expired && authorized {
                    seen.expired = false;
                    return ResponseTemplate::new(400).set_body_json(json!({"error": "ExpiredToken"}));
                }
                match name.as_str() {
                    "resolveHandle" => ResponseTemplate::new(200).set_body_json(json!({"did": "did:plc:artist"})),
                    "createSession" => ResponseTemplate::new(200).set_body_json(json!({"accessJwt": "jwt", "did": "did:plc:me"})),
                    "getPosts" => {
                        let viewer = liked.as_ref().map_or(json!({}), |like| json!({"like": like}));
                        ResponseTemplate::new(200).set_body_json(json!({"posts": [{"uri": "at://did:plc:artist/app.bsky.feed.post/k1",
                            "cid": "c1", "likeCount": likes, "viewer": viewer}]}))
                    }
                    "createRecord" => {
                        seen.record = serde_json::from_slice(&request.body).ok();
                        ResponseTemplate::new(200).set_body_json(json!({"uri": "at://did:plc:me/app.bsky.feed.like/r9"}))
                    }
                    "deleteRecord" => {
                        seen.deleted = serde_json::from_slice(&request.body).ok();
                        ResponseTemplate::new(200).set_body_json(json!({}))
                    }
                    _ => ResponseTemplate::new(404),
                }
            })
            .mount(&server)
            .await;
        let uri = server.uri();
        let hosts = Hosts { bsky: uri.clone(), ..Hosts::default() };
        let account = Account::with_servers(Socials { http: Client::new(), hosts }, &uri, "me.bsky.social", "pw");
        (server, account, seen)
    }

    fn artist_post() -> (String, String) {
        ("artist.bsky.social".into(), "k1".into())
    }

    #[tokio::test]
    async fn reads_the_like_count_and_whether_you_liked_it() {
        let (_server, account, _) = server(Some("at://did:plc:me/app.bsky.feed.like/r1"), 42, false).await;
        assert_eq!(account.state(&artist_post()).await.unwrap(), Some(LikeState { count: 42, liked: true }));
    }

    #[tokio::test]
    async fn likes_the_post_it_found_and_can_undo_it() {
        let (_server, account, seen) = server(None, 7, false).await;
        assert_eq!(account.like(&artist_post()).await.unwrap(), Some(true));
        let record = seen.lock().unwrap().record.clone().unwrap();
        assert_eq!(record["record"]["subject"], json!({"uri": "at://did:plc:artist/app.bsky.feed.post/k1", "cid": "c1"}));
        assert_eq!((&record["repo"], &record["collection"]), (&json!("did:plc:me"), &json!("app.bsky.feed.like")));

        let (_server, account, seen) = server(Some("at://did:plc:me/app.bsky.feed.like/r1"), 7, false).await;
        account.unlike(&artist_post()).await.unwrap();
        let deleted = seen.lock().unwrap().deleted.clone().unwrap();
        assert_eq!(deleted, json!({"repo": "did:plc:me", "collection": "app.bsky.feed.like", "rkey": "r1"}));
    }

    #[tokio::test]
    async fn an_already_liked_post_is_not_liked_twice() {
        let (_server, account, seen) = server(Some("at://did:plc:me/app.bsky.feed.like/r1"), 7, false).await;
        assert_eq!(account.like(&artist_post()).await.unwrap(), Some(false));
        assert!(!seen.lock().unwrap().calls.contains(&"createRecord".to_owned()));
    }

    #[tokio::test]
    async fn signs_in_again_when_the_session_expired() {
        let (_server, account, seen) = server(None, 3, true).await;
        assert_eq!(account.state(&artist_post()).await.unwrap().unwrap().count, 3);
        assert_eq!(seen.lock().unwrap().calls.iter().filter(|call| *call == "createSession").count(), 2);
    }

    #[tokio::test]
    async fn a_refused_login_says_what_to_do() {
        let server = MockServer::start().await;
        Mock::given(path_regex("createSession$")).respond_with(ResponseTemplate::new(401).set_body_json(json!({"error": "AuthenticationRequired"}))).mount(&server).await;
        let account = Account::with_servers(Socials::new(Client::new()), &server.uri(), "me", "wrong");
        let error = account.state(&artist_post()).await.unwrap_err();
        assert!(error.downcast_ref::<Unavailable>().unwrap().0.contains("app password"));
    }

    #[tokio::test]
    async fn lists_the_liked_posts_with_pictures_newest_first_and_skips_the_rest() {
        let server = MockServer::start().await;
        Mock::given(path_regex("createSession$")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"accessJwt": "jwt", "did": "did:plc:me"}))).mount(&server).await;
        let records: Vec<_> = (1..=2)
            .map(|n| json!({"value": {"subject": {"uri": format!("at://did:plc:a/app.bsky.feed.post/p{n}")}, "createdAt": format!("2026-01-0{n}T00:00:00Z")}}))
            .collect();
        Mock::given(path_regex("listRecords$")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"records": records}))).mount(&server).await;
        let posts = json!({"posts": [
            {"uri": "at://did:plc:a/app.bsky.feed.post/p1", "author": {"did": "did:plc:a"}, "embed": {"images": [{"fullsize": "https://cdn/p1.jpg"}]}},
            {"uri": "at://did:plc:a/app.bsky.feed.post/p2", "author": {"did": "did:plc:a"}, "embed": null}]});
        Mock::given(path_regex("getPosts$")).respond_with(ResponseTemplate::new(200).set_body_json(posts)).mount(&server).await;
        let account = Account::with_servers(Socials::new(Client::new()), &server.uri(), "me", "pw");
        let page = account.liked_page(None).await.unwrap();
        assert_eq!(page.cursor, None);
        assert_eq!(
            page.posts,
            [LikedPost { link: "https://bsky.app/profile/did:plc:a/post/p1".into(), liked_at: Some("2026-01-01T00:00:00Z".into()), images: vec!["https://cdn/p1.jpg".into()] }]
        );
    }

    #[test]
    fn a_post_link_names_the_account_and_the_key() {
        assert_eq!(post_link("https://bsky.app/profile/a.bsky.social/post/3abc"), Some(("a.bsky.social".into(), "3abc".into())));
        assert_eq!(post_link("https://bsky.app/profile/a"), None);
        assert_eq!(post_link("https://x.com/a/status/5"), None);
    }

    #[test]
    fn pictures_come_from_the_post_or_its_quoted_media() {
        let direct = json!({"embed": {"images": [{"fullsize": "a"}]}});
        let quoted = json!({"embed": {"media": {"images": [{"fullsize": "b"}]}}});
        assert_eq!((post_images(&direct), post_images(&quoted), post_images(&json!({"embed": null}))), (vec!["a".to_owned()], vec!["b".to_owned()], vec![]));
    }
}
