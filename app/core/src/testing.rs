//! Fakes for the engine's tests: a Telegram with messages in memory and local servers for the web services.
use std::collections::{BTreeMap, HashSet};
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use image::{ImageFormat, Rgb, RgbImage};
use serde_json::{Value, json};
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::bluesky;
use crate::chat::{Pages, Result as ChatResult, Telegram};
use crate::checks::{Check, Choices, Counts, Options};
use crate::e621::E621Account;
use crate::furaffinity;
use crate::live::{FaBrowser, Live, Parts};
use crate::likes::LikeWindow;
use crate::lookup::{Item, Services};
use crate::outcomes::AutoRule;
use crate::searches::{Fluffle, SauceNAO};
use crate::shared::{Limited, Rule, lock};
use crate::socials::Socials;
use crate::storage::ChatFolder;
use crate::telegram::{self, FileInfo, Filter, Kind, Message};
use crate::types::{Match, MatchState, Outcome, Row, Via};

pub fn jpeg() -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    RgbImage::from_pixel(100, 80, Rgb([200, 30, 30])).write_to(&mut out, ImageFormat::Jpeg).expect("encode a test picture");
    out.into_inner()
}

/// A card line as results.jsonl keeps it, in the shape the page shows.
pub fn card(message: i64, outcome: Outcome, matches: Vec<Match>) -> Row {
    Row {
        seq: 0,
        liked_on: None,
        chosen: None,
        message,
        date: None,
        apply: false,
        outcome,
        kept: None,
        source: Some("photo".into()),
        images: vec![],
        matches,
        closest: None,
        missed: i64::from(outcome == Outcome::NoMatch),
        notes: vec![],
        tweets: None,
        error: None,
        deleted: None,
        duplicate: None,
        moving: None,
        extra: serde_json::Map::new(),
    }
}

pub fn found(post: &str, site: Option<&str>, state: MatchState) -> Match {
    Match {
        post: post.into(),
        via: Via::Fluffle,
        score: Some(0.97),
        trusted: true,
        site: site.map(str::to_owned),
        thumb: None,
        state: Some(state),
        auto: None,
        wrong: None,
        mine: None,
        probable: None,
        post_score: None,
        views: None,
        faves: None,
        in_favorites: None,
        close_versions: None,
        fit: None,
    }
}

/// Waits until `done` is true; fails the test after ten seconds.
pub async fn until(mut done: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the condition came true");
}

pub fn photo(id: i64) -> Message {
    Message {
        id,
        chat_id: 1,
        date: 1_700_000_000 + id,
        text: String::new(),
        links: vec![],
        kind: Kind::Photo,
        album_id: None,
        file: Some(FileInfo { file_id: id as i32, mime_type: "image/jpeg".into(), size: 10, name: String::new(), duration: 0, width: 0, height: 0, thumbnail_id: None }),
        file_key: Some(format!("photo:{id}")),
    }
}

/// Whether Telegram lists the message under this filter: the fake's videos are messageVideo, files with a name are
/// documents.
fn listed(message: &Message, filter: Filter) -> bool {
    let document = message.file.as_ref().is_some_and(|file| !file.name.is_empty());
    match filter {
        Filter::Video => message.kind == Kind::Video && !document,
        Filter::Gif => message.kind == Kind::Gif,
        Filter::VideoNote => false,
        Filter::Document => document,
    }
}

pub fn video(id: i64) -> Message {
    let mut message = photo(id);
    message.kind = Kind::Video;
    message.file = Some(FileInfo { file_id: id as i32, mime_type: "video/mp4".into(), size: 3000, name: String::new(), duration: 4, width: 640, height: 360, thumbnail_id: Some(1) });
    message.file_key = Some(format!("file:{id}"));
    message
}

pub fn e621_post(id: i64, favorited: bool, score: i64) -> Value {
    json!({"id": id, "stats": {"is_favorited": favorited, "score": {"total": score}}, "sources": [],
           "files": {"preview": {"jpg": "p.jpg"}, "sample": {"jpg": "s.jpg"}, "original": {"url": "f.jpg"}}})
}

/// An e621 video post lasting `seconds`, `width` × `height`, the child of `parent` when given.
pub fn e621_video(id: i64, seconds: f64, width: u32, height: u32, parent: Option<i64>) -> Value {
    let mut post = e621_post(id, false, 0);
    post["files"]["meta"] = json!({"ext": "webm", "duration": seconds});
    post["files"]["original"] = json!({"url": format!("{id}.webm"), "width": width, "height": height});
    post["files"]["video"] = json!({"has": true, "original": {"url": format!("{id}.webm")}});
    post["relationships"] = json!({"parent_id": parent, "children": if parent.is_none() { json!([0]) } else { json!([]) }});
    post
}

pub fn fluffle_hit(url: &str, kind: &str, distance: f64, platform: &str) -> Value {
    json!({"url": url, "match": kind, "distance": distance, "platform": platform})
}

/// A Telegram chat held in memory, with the failures a test asks for.
#[derive(Default)]
pub struct Fake {
    pub messages: Mutex<BTreeMap<i64, Message>>,
    pub deleted: Mutex<Vec<i64>>,
    pub refuse_delete: Mutex<HashSet<i64>>,
    pub fail_download: Mutex<HashSet<i64>>,
    pub fail_history: AtomicBool,
    /// Reading a page of messages never answers, as a long chat does while a test stops the job.
    pub hang_history: AtomicBool,
    /// Listing the history never ends, like paging a big backlog in TDLib.
    pub hang_listing: AtomicBool,
    pub page_reads: AtomicUsize,
    pub fail_messages: AtomicBool,
    pub fail_count: AtomicBool,
    /// After one message was deleted, the next delete never answers.
    pub hold_delete: AtomicBool,
    pub delete_calls: AtomicUsize,
    pub downloads: AtomicUsize,
    pub replies: Mutex<Vec<(i64, String)>>,
}

impl Fake {
    pub fn add(&self, message: Message) {
        lock(&self.messages).insert(message.id, message);
    }

    pub fn deleted(&self) -> Vec<i64> {
        lock(&self.deleted).clone()
    }

    pub fn lost() -> telegram::Error {
        telegram::Error::Other("the connection was lost".into())
    }
}

struct Page(Vec<Message>, Arc<Fake>);

#[async_trait]
impl Pages for Page {
    fn total(&self) -> usize {
        self.0.len()
    }

    async fn next_page(&mut self) -> ChatResult<Vec<Message>> {
        self.1.page_reads.fetch_add(1, Ordering::SeqCst);
        if self.1.hang_history.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        Ok(std::mem::take(&mut self.0))
    }
}

#[async_trait]
impl Telegram for Arc<Fake> {
    async fn messages(&self, _chat: i64, ids: &[i64]) -> ChatResult<Vec<Option<Message>>> {
        if self.fail_messages.load(Ordering::SeqCst) {
            return Err(Fake::lost());
        }
        let all = lock(&self.messages);
        Ok(ids.iter().map(|id| all.get(id).cloned()).collect())
    }

    async fn message_count(&self, _chat: i64, filter: Option<Filter>) -> ChatResult<i64> {
        if self.fail_count.load(Ordering::SeqCst) {
            return Err(Fake::lost());
        }
        let all = lock(&self.messages);
        Ok(all.values().filter(|message| filter.is_none_or(|filter| listed(message, filter))).count() as i64)
    }

    async fn history(&self, _chat: i64, min_id: i64) -> ChatResult<Box<dyn Pages>> {
        if self.fail_history.load(Ordering::SeqCst) {
            return Err(Fake::lost());
        }
        if self.hang_listing.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        Ok(Box::new(Page(lock(&self.messages).values().filter(|message| message.id > min_id).cloned().collect(), Arc::clone(self))))
    }

    async fn history_of(&self, _chat: i64, filter: Filter) -> ChatResult<Box<dyn Pages>> {
        Ok(Box::new(Page(lock(&self.messages).values().rev().filter(|message| listed(message, filter)).cloned().collect(), Arc::clone(self))))
    }

    async fn delete_messages(&self, _chat: i64, ids: &[i64]) -> ChatResult<()> {
        self.delete_calls.fetch_add(1, Ordering::SeqCst);
        if self.hold_delete.load(Ordering::SeqCst) && !lock(&self.deleted).is_empty() {
            std::future::pending::<()>().await;
        }
        if ids.iter().any(|id| lock(&self.refuse_delete).contains(id)) {
            return Err(telegram::Error::Telegram { code: 400, message: "MESSAGE_DELETE_FORBIDDEN".into() });
        }
        lock(&self.deleted).extend(ids);
        let mut all = lock(&self.messages);
        for id in ids {
            all.remove(id);
        }
        Ok(())
    }

    async fn reply_to(&self, _chat: i64, message: i64, text: &str) -> ChatResult<i64> {
        let mut replies = lock(&self.replies);
        replies.push((message, text.to_owned()));
        Ok(9000 + replies.len() as i64)
    }

    async fn download_media(&self, message: &Message) -> ChatResult<Option<Vec<u8>>> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        if lock(&self.fail_download).contains(&message.id) {
            return Err(telegram::Error::Telegram { code: 400, message: "FILE_REFERENCE_EXPIRED".into() });
        }
        Ok(Some(jpeg()))
    }

    async fn download_thumbnail(&self, message: &Message) -> ChatResult<Option<Vec<u8>>> {
        Ok(message.file.as_ref().and_then(|file| file.thumbnail_id).map(|_| jpeg()))
    }

    async fn download_range(&self, _message: &Message, start: u64, length: u64) -> ChatResult<Option<Vec<u8>>> {
        Ok(Some((start..start + length).map(|byte| (byte % 251) as u8).collect()))
    }
}

pub struct Windows;

#[async_trait]
impl LikeWindow for Windows {
    fn liked_tweets(&self) -> BoxStream<'static, anyhow::Result<String>> {
        stream::empty().boxed()
    }

    async fn like(&self, _tweet: &str, action: &str) -> anyhow::Result<String> {
        Ok(if action == "like" { "liked" } else { "unliked" }.into())
    }
}

/// A Fur Affinity window that always reports `state`.
pub struct Window(pub MatchState);

#[async_trait]
impl FaBrowser for Window {
    async fn choice(&self, _post: &str, _action: &str) -> anyhow::Result<MatchState> {
        Ok(self.0)
    }
}

/// A folder, a Telegram, and a server for each web service.
pub struct Env {
    pub dir: TempDir,
    pub telegram: Arc<Fake>,
    pub e621: MockServer,
    pub fluffle: MockServer,
    pub sauce: MockServer,
    pub fx: MockServer,
    pub fa: MockServer,
    pub opened: Arc<Mutex<Vec<String>>>,
}

impl Env {
    /// e621 answers its posts from `posts` and takes every favorite; Fluffle finds nothing until a test says so.
    pub async fn new() -> Self {
        let env = Self {
            dir: tempfile::tempdir().expect("a temporary folder"),
            telegram: Arc::default(),
            e621: MockServer::start().await,
            fluffle: MockServer::start().await,
            sauce: MockServer::start().await,
            fx: MockServer::start().await,
            fa: MockServer::start().await,
            opened: Arc::default(),
        };
        Mock::given(method("POST")).and(path("/favorites.json")).respond_with(ResponseTemplate::new(200).set_body_json(json!({}))).mount(&env.e621).await;
        env.fluffle_answers(json!({"results": []})).await;
        env
    }

    pub async fn fluffle_answers(&self, body: Value) {
        self.fluffle.reset().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(body)).mount(&self.fluffle).await;
    }

    /// e621 knows these posts. Asked "id:7 fav:user" it answers only for a favorite; asked "id:7,8" it lists them.
    pub async fn e621_has(&self, posts: Vec<Value>) {
        let answer = move |request: &wiremock::Request| {
            let tags = request.url.query_pairs().find(|(key, _)| key == "tags").map(|(_, tags)| tags.into_owned()).unwrap_or_default();
            let favorites_only = tags.contains(" fav:");
            // the versions of a drawing: "~id:4 ~parent:4 ~parent:5" lists 4 and the children of 4 and 5
            if tags.starts_with('~') {
                let wanted = |key: &str| tags.split(' ').filter_map(|tag| tag.strip_prefix(key)).map(str::to_owned).collect::<Vec<_>>();
                let (ids, parents) = (wanted("~id:"), wanted("~parent:"));
                let found: Vec<&Value> = posts.iter().filter(|post| ids.contains(&post["id"].to_string()) || parents.contains(&post["relationships"]["parent_id"].to_string())).collect();
                return ResponseTemplate::new(200).set_body_json(found);
            }
            let ids: Vec<&str> = tags.trim_start_matches("id:").split(' ').next().unwrap_or("").split(',').collect();
            let found: Vec<&Value> = posts.iter().filter(|post| ids.contains(&post["id"].to_string().as_str())).filter(|post| !favorites_only || post["stats"]["is_favorited"] == true).collect();
            ResponseTemplate::new(200).set_body_json(found)
        };
        Mock::given(method("GET")).and(path("/posts.json")).respond_with(answer).mount(&self.e621).await;
    }

    /// e621 refuses every favorite with its request limit.
    pub async fn e621_limit(&self) {
        Mock::given(method("POST")).and(path("/favorites.json")).respond_with(ResponseTemplate::new(429)).with_priority(1).mount(&self.e621).await;
    }

    pub fn fa_account(&self) -> furaffinity::Account {
        furaffinity::Account::with_base(&self.fa.uri(), &furaffinity::Cookies { a: "fake-a".into(), b: "fake-b".into() }, Duration::ZERO).expect("a Fur Affinity account")
    }

    /// Fur Affinity shows submission `post` with a +Fav button, 1,200 views and `faves` favorites.
    pub async fn fa_shows(&self, post: &str, faves: u32) {
        let html = format!(r#"<a href="/logout/">Log out</a> <div title="Views"><div>1,200</div></div> <div title="Favorites"><div>{faves}</div></div> <a href="/fav/{post}/?key=k">+Fav</a>"#);
        Mock::given(method("GET")).and(path(format!("/view/{post}/"))).respond_with(ResponseTemplate::new(200).set_body_string(html)).mount(&self.fa).await;
        Mock::given(method("GET")).and(path(format!("/fav/{post}/"))).respond_with(ResponseTemplate::new(200)).mount(&self.fa).await;
    }

    pub async fn fa_pages_read(&self, post: &str) -> usize {
        let wanted = format!("/view/{post}/");
        self.fa.received_requests().await.unwrap_or_default().iter().filter(|request| request.url.path() == wanted).count()
    }

    pub async fn favorites_asked(&self) -> usize {
        self.e621.received_requests().await.unwrap_or_default().iter().filter(|request| request.method.as_str() == "POST").count()
    }

    pub fn folder(&self) -> ChatFolder {
        ChatFolder::new(self.dir.path())
    }

    pub fn services(&self) -> Arc<Services> {
        self.services_with_sauce(None)
    }

    /// The services, with SauceNAO searching under `sauce_key` when given.
    pub fn services_with_sauce(&self, sauce_key: Option<&str>) -> Arc<Services> {
        let http = reqwest::Client::new();
        let hosts = crate::socials::Hosts { fxtwitter: self.fx.uri(), ..Default::default() };
        Arc::new(Services {
            socials: Socials::with_hosts(http.clone(), hosts),
            fluffle: Fluffle::with(&self.fluffle.uri(), vec![Duration::ZERO], vec![Duration::ZERO; 3]),
            sauce: SauceNAO::with(sauce_key, &self.sauce.uri(), Duration::ZERO, Duration::ZERO, vec![]),
            e621: E621Account::with_base(http.clone(), &self.e621.uri(), "fake-user", "fake-key", Duration::ZERO, vec![Duration::ZERO; 3]),
            telegram: Arc::new(Arc::clone(&self.telegram)) as Arc<dyn Telegram>,
            thumbs: Arc::new(Mutex::new(Limited::new(100))),
            http,
        })
    }

    pub fn options(&self) -> Options {
        Options { workers: 2, seen: Some(self.dir.path().join("seen.txt")), position: Some(self.dir.path().join("position.txt")), results: Some(self.dir.path().join("results.jsonl")), remember: true, ..Options::default() }
    }

    pub fn check(&self, options: Options, notices: &Arc<Mutex<Vec<String>>>) -> Check {
        let notices = Arc::clone(notices);
        Check {
            services: self.services(),
            fa: None,
            rule: Arc::new(Rule::new(AutoRule::default())),
            choices: Arc::new(Choices::default()),
            options,
            report: Arc::new(|_| {}),
            notice: Arc::new(move |text: &str| lock(&notices).push(text.to_owned())),
            delete: None,
        }
    }

    /// Checks the messages with these numbers, oldest first.
    pub async fn run(&self, check: Check, ids: &[i64]) -> anyhow::Result<Counts> {
        let items: Vec<anyhow::Result<Item>> = lock(&self.telegram.messages).values().filter(|message| ids.contains(&message.id)).map(|message| Ok(Item::Chat(message.clone()))).collect();
        check.run(stream::iter(items).boxed()).await
    }

    pub fn parts(&self, fa: Result<furaffinity::Account, String>) -> Parts {
        let opened = Arc::clone(&self.opened);
        Parts {
            telegram: Arc::new(Arc::clone(&self.telegram)) as Arc<dyn Telegram>,
            services: self.services(),
            bluesky: None::<bluesky::Account>,
            x: false,
            import_likes: false,
            fa,
            window: Arc::new(Windows),
            fa_browser: Arc::new(Window(MatchState::Favorited)),
            open_tab: Arc::new(move |url: &str| lock(&opened).push(url.to_owned())),
            folder: self.folder(),
            previews: self.dir.path().join("previews.jsonl"),
            fluffle_content: self.fluffle.uri(),
            chat: 1,
            chat_name: "Saved Messages".into(),
            delete_after: true,
            delete_skipped: true,
            rule: AutoRule::default(),
        }
    }

    /// The board, deleting from Telegram at once: the tests of Undo give it its wait back.
    pub fn live(&self) -> Arc<Live> {
        let live = Live::new(self.parts(Err("no Fur Affinity login".into())));
        *crate::shared::lock(&live.undo_window) = Duration::ZERO;
        live
    }

    /// Every line of results.jsonl.
    pub fn results(&self) -> Vec<Value> {
        read_lines(&self.dir.path().join("results.jsonl"))
    }

    /// The last card line of this message in results.jsonl.
    pub fn card(&self, message: i64) -> Value {
        self.results().into_iter().rfind(|line| line["message"] == message && line.get("outcome").is_some()).unwrap_or(Value::Null)
    }

    pub fn position(&self) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join("position.txt")).ok().map(|text| text.trim().to_owned())
    }
}

pub fn read_lines(file: &Path) -> Vec<Value> {
    std::fs::read_to_string(file).unwrap_or_default().lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

/// Fluffle finds one exact match on e621.
pub fn exact(post: i64) -> Value {
    json!({"results": [fluffle_hit(&format!("https://e621.net/posts/{post}"), "exact", 0.95, "e621")]})
}
