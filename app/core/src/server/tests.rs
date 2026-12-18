//! The routes as the page uses them, driven through the router: the welcome screen with a fake Telegram login, and
//! the board with the engine's fakes. Made-up data only.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures_util::StreamExt;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use serde_json::{Value, json};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use super::windows::{Browsers, Shell};
use super::{App, router};
use crate::chat;
use crate::furaffinity::Cookies;
use crate::hub::{Connect, Hub, Session};
use crate::likes::{LikeOutcome, LikeWindow};
use crate::live::Live;
use crate::shared::lock;
use crate::storage;
use crate::telegram::{self, Account, ChatKind, LoginState};
use crate::testing::{Env, Fake, card, found, photo, read_lines, until, video};
use crate::types::{MatchState, Outcome, Row};

const TOKEN: &str = "t";
const PORT: u16 = 8621;
const HOST: &str = "127.0.0.1:8621";
const KEYS: [(&str, &str); 4] = [("telegram_api_id", "1234567"), ("telegram_api_hash", "hash"), ("e621_username", "ann"), ("e621_api_key", "key")];

/// A Telegram login: logged in or not, and one that asks for a password when it has one.
struct FakeSession {
    state: Mutex<LoginState>,
    password: Option<String>,
    codes: Mutex<Vec<String>>,
    logged_out: AtomicBool,
    closed: AtomicBool,
    offline_chats: AtomicBool,
    photo_requests: Mutex<Vec<i64>>,
    engine: Arc<Fake>,
}

/// The code step; `again` marks the code asked for a second time.
fn sms(again: bool) -> LoginState {
    LoginState::Code { sent_by: if again { "by a call".into() } else { "by SMS".into() }, other_way: !again }
}

#[async_trait]
impl Session for FakeSession {
    fn login_state(&self) -> LoginState {
        lock(&self.state).clone()
    }

    async fn send_phone(&self, phone: &str) -> telegram::Result<LoginState> {
        lock(&self.codes).push(phone.to_owned());
        *lock(&self.state) = sms(false);
        Ok(sms(false))
    }

    async fn request_qr(&self) -> telegram::Result<LoginState> {
        if matches!(*lock(&self.state), LoginState::Qr { .. }) {
            return Err(telegram::Error::Telegram { code: 400, message: "Call to requestQrCodeAuthentication unexpected".into() });
        }
        let qr = LoginState::Qr { link: "tg://login?token=abc".into() };
        *lock(&self.state) = qr.clone();
        Ok(qr)
    }

    async fn send_code_another_way(&self) -> telegram::Result<LoginState> {
        *lock(&self.state) = sms(true);
        Ok(sms(true))
    }

    async fn send_code(&self, code: &str) -> telegram::Result<LoginState> {
        if code != "12345" {
            return Err(telegram::Error::Telegram { code: 400, message: "PHONE_CODE_INVALID".into() });
        }
        let next = if self.password.is_some() { LoginState::Password { hint: String::new() } } else { LoginState::Ready };
        *lock(&self.state) = next.clone();
        Ok(next)
    }

    async fn send_password(&self, password: &str) -> telegram::Result<LoginState> {
        if Some(password) != self.password.as_deref() {
            return Err(telegram::Error::Telegram { code: 400, message: "PASSWORD_HASH_INVALID".into() });
        }
        *lock(&self.state) = LoginState::Ready;
        Ok(LoginState::Ready)
    }

    async fn account(&self) -> telegram::Result<Account> {
        Ok(Account { id: 1, name: "Ann".into() })
    }

    async fn me_chat(&self) -> telegram::Result<i64> {
        Ok(1)
    }

    async fn chats(&self) -> telegram::Result<Vec<telegram::Chat>> {
        if self.offline_chats.load(Ordering::SeqCst) {
            return Err(telegram::Error::Other("offline".into()));
        }
        let chat = |id, name: &str, kind| telegram::Chat { id, name: name.into(), kind };
        Ok(vec![chat(1, "Saved Messages", ChatKind::Saved), chat(-10, "Art", ChatKind::Channel), chat(-20, "Friends", ChatKind::Group), chat(5, "Ann", ChatKind::User)])
    }

    async fn chat_photo(&self, chat: i64) -> telegram::Result<Option<Vec<u8>>> {
        lock(&self.photo_requests).push(chat);
        Ok((chat == -10).then(|| b"jpeg".to_vec()))
    }

    async fn log_out(&self) -> telegram::Result<()> {
        self.logged_out.store(true, Ordering::SeqCst);
        *lock(&self.state) = LoginState::Closed;
        Ok(())
    }

    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    fn engine(&self) -> Arc<dyn chat::Telegram> {
        Arc::new(Arc::clone(&self.engine))
    }
}

/// Windows that sign in at once and report what a test says.
#[derive(Default)]
struct FakeBrowsers {
    likes: Mutex<Vec<(String, bool)>>,
    x_list: Mutex<Option<Vec<Vec<String>>>>,
}

impl Browsers for FakeBrowsers {
    async fn fa_sign_in(&self) -> anyhow::Result<Cookies> {
        Ok(Cookies { a: "fake-a".into(), b: "fake-b".into() })
    }

    async fn fa_favorite(&self, _post: u64, favorite: bool) -> anyhow::Result<MatchState> {
        Ok(if favorite { MatchState::Favorited } else { MatchState::Undone })
    }

    async fn x_sign_in(&self) -> anyhow::Result<()> {
        Ok(())
    }

    async fn x_like(&self, tweet_url: &str, like: bool) -> anyhow::Result<LikeOutcome> {
        lock(&self.likes).push((tweet_url.to_owned(), like));
        Ok(if like { LikeOutcome::Liked } else { LikeOutcome::Unliked })
    }

    async fn x_likes(&self, tweets: tokio::sync::mpsc::Sender<Vec<String>>) -> anyhow::Result<()> {
        let batches = lock(&self.x_list).take();
        let Some(batches) = batches else { anyhow::bail!("the X window was closed") };
        for batch in batches {
            tweets.send(batch).await?;
        }
        Ok(())
    }
}

struct Rig {
    env: Env,
    hub: Arc<Hub>,
    app: Router,
    dist: tempfile::TempDir,
    sessions: Arc<Mutex<Vec<Arc<FakeSession>>>>,
    offline: Arc<AtomicBool>,
}

impl Rig {
    /// A hub whose Telegram logins are `authorized` or not, with `password` for two-step verification. Not loaded.
    async fn new(authorized: bool, password: Option<&str>) -> Rig {
        let env = Env::new().await;
        Mock::given(method("GET")).and(path("/favorites.json")).respond_with(ResponseTemplate::new(200).set_body_json(json!([]))).mount(&env.e621).await;
        let sessions: Arc<Mutex<Vec<Arc<FakeSession>>>> = Arc::default();
        let offline = Arc::new(AtomicBool::new(false));
        let (made, down, engine, password) = (Arc::clone(&sessions), Arc::clone(&offline), Arc::clone(&env.telegram), password.map(str::to_owned));
        let connect: Connect = Arc::new(move |_api_id, _api_hash| {
            let session = Arc::new(FakeSession {
                state: Mutex::new(if authorized { LoginState::Ready } else { LoginState::Phone }),
                password: password.clone(),
                codes: Mutex::default(),
                logged_out: AtomicBool::new(false),
                closed: AtomicBool::new(false),
                offline_chats: AtomicBool::new(false),
                photo_requests: Mutex::default(),
                engine: Arc::clone(&engine),
            });
            let offline = down.load(Ordering::SeqCst);
            if !offline {
                lock(&made).push(Arc::clone(&session));
            }
            Box::pin(async move {
                if offline {
                    return Err(telegram::Error::Other("no network".into()));
                }
                Ok(session as Arc<dyn Session>)
            })
        });
        let browsers = Arc::new(FakeBrowsers::default());
        let opened = Arc::clone(&env.opened);
        let hub = Arc::new(Hub::with_e621(env.dir.path().to_owned(), reqwest::Client::new(), connect, Arc::new(Shell(Arc::clone(&browsers))), Arc::new(move |url: &str| lock(&opened).push(url.to_owned())), &env.e621.uri()));
        let dist = tempfile::tempdir().expect("a folder for the page");
        let app = router(App::new(Arc::clone(&hub), TOKEN, PORT, dist.path().to_owned()));
        Rig { env, hub, app, dist, sessions, offline }
    }

    /// A board on the engine's fakes with these cards, as if its chat had been chosen.
    async fn board_with(cards: Vec<Row>) -> (Rig, Arc<Live>) {
        let rig = Rig::new(true, None).await;
        storage::append_rows(&rig.env.folder().results, cards).expect("write results.jsonl");
        let live = Live::new(rig.env.parts(Ok(rig.env.fa_account())));
        rig.hub.set_live(Arc::clone(&live));
        (rig, live)
    }

    async fn board() -> (Rig, Arc<Live>) {
        Rig::board_with(vec![]).await
    }

    fn write_config(&self, extra: Value) {
        let mut config: serde_json::Map<String, Value> = KEYS.iter().map(|(key, value)| (key.to_string(), json!(value))).collect();
        config["telegram_api_id"] = json!(1234567);
        config.extend(extra.as_object().cloned().unwrap_or_default());
        std::fs::write(self.config_path(), Value::Object(config).to_string()).expect("write config.json");
    }

    fn config_path(&self) -> std::path::PathBuf {
        storage::config_path(self.env.dir.path())
    }

    fn config(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.config_path()).expect("config.json exists")).expect("config.json is JSON")
    }

    /// Signed in with these settings, and loaded as at start.
    async fn signed_in(extra: Value) -> Rig {
        let rig = Rig::new(true, None).await;
        rig.write_config(extra);
        rig.hub.load().await;
        rig
    }

    fn session(&self, index: usize) -> Arc<FakeSession> {
        Arc::clone(&lock(&self.sessions)[index])
    }

    async fn send(&self, request: Request<Body>) -> Response {
        self.app.clone().oneshot(request).await.expect("the router answers")
    }

    async fn get(&self, uri: &str) -> Response {
        self.send(Request::get(uri).header(header::HOST, HOST).body(Body::empty()).expect("a request")).await
    }

    async fn get_with(&self, uri: &str, name: header::HeaderName, value: &str) -> Response {
        self.send(Request::get(uri).header(header::HOST, HOST).header(name, value).body(Body::empty()).expect("a request")).await
    }

    async fn post_raw(&self, uri: &str, body: &str, token: &str) -> Response {
        let request = Request::post(uri).header(header::HOST, HOST).header("x-token", token).header(header::CONTENT_TYPE, "application/json");
        self.send(request.body(Body::from(body.to_owned())).expect("a request")).await
    }

    async fn post(&self, uri: &str, body: Value) -> Response {
        self.post_raw(uri, &body.to_string(), TOKEN).await
    }

    async fn post_json(&self, uri: &str, body: Value) -> Value {
        let response = self.post(uri, body).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        json_of(response).await
    }

    async fn hub_state(&self) -> Value {
        json_of(self.get("/api/hub").await).await
    }
}

async fn bytes_of(response: Response) -> Vec<u8> {
    to_bytes(response.into_body(), usize::MAX).await.expect("a whole body").to_vec()
}

async fn text_of(response: Response) -> String {
    String::from_utf8(bytes_of(response).await).expect("a text body")
}

async fn json_of(response: Response) -> Value {
    serde_json::from_slice(&bytes_of(response).await).expect("a JSON body")
}

async fn status_and_text(response: Response) -> (StatusCode, String) {
    (response.status(), text_of(response).await)
}

// --- the page and its guard ---------------------------------------------------------------------------

#[tokio::test]
async fn other_host_names_and_commands_without_the_page_token_are_refused() {
    let (rig, live) = Rig::board().await;
    let evil = rig.send(Request::get("/api/state").header(header::HOST, "evil.example:8621").body(Body::empty()).unwrap()).await;
    assert_eq!(status_and_text(evil).await, (StatusCode::FORBIDDEN, "Open the page at http://127.0.0.1:8621".into()));
    let localhost = rig.send(Request::get("/api/state").header(header::HOST, "localhost:8621").body(Body::empty()).unwrap()).await;
    assert_eq!(localhost.status(), StatusCode::OK);
    let response = rig.post_raw("/api/start", "{}", "wrong").await;
    assert_eq!(status_and_text(response).await, (StatusCode::FORBIDDEN, "Reload the page and try again.".into()));
    assert!(!live.is_running(false));
    assert_eq!(rig.post_raw("/api/hub/phone", r#"{"phone": "+39"}"#, "").await.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_unbuilt_page_says_how_to_build_it_and_a_built_one_carries_the_token_and_its_assets() {
    let rig = Rig::new(false, None).await;
    let (status, text) = status_and_text(rig.get("/").await).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(text.contains("npm run build"), "{text}");
    std::fs::write(rig.dist.path().join("index.html"), r#"<meta name="token" content="__TOKEN__">"#).unwrap();
    std::fs::create_dir(rig.dist.path().join("assets")).unwrap();
    std::fs::write(rig.dist.path().join("assets").join("app.js"), "run()").unwrap();
    assert_eq!(text_of(rig.get("/").await).await, r#"<meta name="token" content="t">"#);
    assert_eq!(text_of(rig.get("/assets/app.js").await).await, "run()");
}

#[tokio::test]
async fn the_fur_affinity_userscript_installs_from_its_own_address() {
    let rig = Rig::new(false, None).await;
    let response = rig.get("/fa-autofav.user.js").await;
    assert!(response.headers()[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/javascript"));
    assert!(text_of(response).await.contains("==UserScript=="));
}

#[tokio::test]
async fn the_page_input_is_checked() {
    let (rig, _live) = Rig::board().await;
    assert_eq!(rig.get("/api/state?after=soon").await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(rig.get("/thumb/abc").await.status(), StatusCode::NOT_FOUND);
    assert_eq!(status_and_text(rig.post_raw("/api/start", "workers=2", TOKEN).await).await, (StatusCode::BAD_REQUEST, "Send JSON.".into()));
    assert_eq!(status_and_text(rig.post("/api/start", json!([2])).await).await, (StatusCode::BAD_REQUEST, "Send a JSON object.".into()));
}

// --- the welcome screen -------------------------------------------------------------------------------

#[tokio::test]
async fn a_new_install_starts_by_asking_for_the_keys() {
    let rig = Rig::new(false, None).await;
    rig.hub.load().await;
    assert_eq!(rig.hub_state().await["step"], "keys");
}

#[tokio::test]
async fn keys_are_checked_on_e621_then_kept_private_and_the_saucenao_key_is_optional() {
    let rig = Rig::new(false, None).await;
    rig.hub.load().await;
    let keys = json!({"api_id": "1234567", "api_hash": " hash ", "e621_user": "ann", "e621_key": "key", "saucenao_key": ""});
    assert_eq!(rig.post_json("/api/hub/keys", keys.clone()).await["step"], "phone");
    let asked = rig.env.e621.received_requests().await.unwrap();
    assert!(asked.iter().any(|request| request.method.as_str() == "GET" && request.url.query() == Some("limit=1")));
    assert_eq!((rig.config()["telegram_api_hash"].clone(), rig.config()["saucenao_api_key"].clone()), (json!("hash"), json!("")));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(rig.config_path()).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let mut keys = keys;
    keys["saucenao_key"] = json!(" sauce ");
    rig.post_json("/api/hub/keys", keys).await;
    assert_eq!(rig.config()["saucenao_api_key"], "sauce");
    assert_eq!(lock(&rig.sessions).len(), 1); // the same Telegram keys need no new connection
}

#[tokio::test]
async fn e621_refusing_the_key_or_an_api_id_that_is_no_number_keeps_nothing() {
    let rig = Rig::new(false, None).await;
    rig.env.e621.reset().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(401)).mount(&rig.env.e621).await;
    let keys = json!({"api_id": "1234567", "api_hash": "hash", "e621_user": "ann", "e621_key": "wrong"});
    let (status, text) = status_and_text(rig.post("/api/hub/keys", keys).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(text.contains("refused"), "{text}");
    let (status, text) = status_and_text(rig.post("/api/hub/keys", json!({"api_id": "abc", "api_hash": "h", "e621_user": "a", "e621_key": "k"})).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(text.contains("number"), "{text}");
    assert!(!rig.config_path().exists());
}

#[tokio::test]
async fn phone_then_code_leads_to_the_chats_and_a_wrong_code_can_be_tried_again() {
    let rig = Rig::new(false, None).await;
    rig.write_config(json!({}));
    rig.hub.load().await;
    assert_eq!(rig.post_json("/api/hub/phone", json!({"phone": " +390000000000 "})).await["step"], "code");
    assert_eq!(*lock(&rig.session(0).codes), ["+390000000000"]);
    let (status, text) = status_and_text(rig.post("/api/hub/code", json!({"code": "00000"})).await).await;
    assert_eq!((status, text.contains("wrong")), (StatusCode::BAD_REQUEST, true), "{text}");
    assert_eq!(rig.hub_state().await["step"], "code");
    let state = rig.post_json("/api/hub/code", json!({"code": "12345"})).await;
    assert_eq!((state["step"].clone(), state["account"].clone()), (json!("chats"), json!("Ann")));
}

#[tokio::test]
async fn two_step_password() {
    let rig = Rig::new(false, Some("pw")).await;
    rig.write_config(json!({}));
    rig.hub.load().await;
    rig.post_json("/api/hub/phone", json!({"phone": "+39"})).await;
    assert_eq!(rig.post_json("/api/hub/code", json!({"code": "12345"})).await["step"], "password");
    let (status, text) = status_and_text(rig.post("/api/hub/password", json!({"password": "nope"})).await).await;
    assert_eq!((status, text), (StatusCode::BAD_REQUEST, "That password is wrong.".into()));
    assert_eq!(rig.post_json("/api/hub/password", json!({"password": "pw"})).await["step"], "chats");
}

#[tokio::test]
async fn a_refusal_reaches_the_page_as_text_and_a_mistyped_phone_can_be_entered_again() {
    let rig = Rig::new(false, None).await;
    rig.write_config(json!({}));
    rig.hub.load().await;
    let (status, text) = status_and_text(rig.post("/api/hub/phone", json!({"phone": ""})).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(text.contains("phone"), "{text}");
    let code = rig.post_json("/api/hub/phone", json!({"phone": "+39 123"})).await;
    assert_eq!((&code["step"], &code["code_sent_by"], &code["code_other_way"]), (&json!("code"), &json!("by SMS"), &json!(true)));
    let again = rig.post_json("/api/hub/code-again", json!({})).await;
    assert_eq!((&again["code_sent_by"], &again["code_other_way"]), (&json!("by a call"), &json!(false)));
    assert_eq!(rig.post_json("/api/hub/restart", json!({})).await["step"], "phone");
    assert_eq!(rig.post_json("/api/hub/phone", json!({"phone": "+39 456"})).await["step"], "code");
    assert_eq!(lock(&rig.session(0).codes).as_slice(), ["+39 123", "+39 456"]);
    assert_eq!(lock(&rig.sessions).len(), 1);
}

#[tokio::test]
async fn a_qr_code_signs_in_without_a_code_and_the_next_look_reads_the_account() {
    let rig = Rig::new(false, None).await;
    rig.write_config(json!({}));
    rig.hub.load().await;
    let qr = rig.post_json("/api/hub/qr", json!({})).await;
    assert_eq!(qr["step"], "qr");
    assert!(qr["qr"].as_str().is_some_and(|svg| svg.contains("<svg")), "{qr}");
    assert_eq!(rig.post_json("/api/hub/qr", json!({})).await["step"], "qr", "a second window asks again");
    *lock(&rig.session(0).state) = LoginState::Ready; // the phone scanned it
    let hub = json_of(rig.get("/api/hub").await).await;
    assert_eq!((&hub["step"], &hub["account"]), (&json!("chats"), &json!("Ann")));
}

#[tokio::test]
async fn a_new_login_opens_the_chat_chosen_before() {
    let rig = Rig::new(false, None).await;
    rig.write_config(json!({"chats": [{"id": "me", "name": "Saved Messages", "kind": "saved"}]}));
    rig.hub.load().await;
    rig.post_json("/api/hub/phone", json!({"phone": "+39 123"})).await;
    let state = rig.post_json("/api/hub/code", json!({"code": "12345"})).await;
    assert_eq!((&state["step"], &state["active"]), (&json!("ready"), &json!("me")));
    assert_eq!(rig.get("/api/state").await.status(), StatusCode::OK);
}

#[tokio::test]
async fn offline_says_so_and_retry_connects_with_a_new_telegram_client() {
    let rig = Rig::new(false, None).await;
    rig.write_config(json!({}));
    rig.offline.store(true, Ordering::SeqCst);
    rig.hub.load().await;
    let problem = rig.hub_state().await["problem"].as_str().unwrap_or_default().to_owned();
    assert!(problem.contains("could not be reached"), "{problem}");
    rig.offline.store(false, Ordering::SeqCst);
    let state = rig.post_json("/api/hub/retry", json!({})).await;
    assert_eq!((state["problem"].clone(), state["step"].clone()), (Value::Null, json!("phone")));
    rig.post_json("/api/hub/retry", json!({})).await;
    assert!(rig.session(0).closed.load(Ordering::SeqCst));
    assert_eq!(lock(&rig.sessions).len(), 2);
}

#[tokio::test]
async fn a_damaged_settings_file_is_shown_and_the_page_still_answers() {
    let rig = Rig::new(false, None).await;
    std::fs::write(rig.config_path(), "{not json").unwrap();
    rig.hub.load().await;
    let state = rig.hub_state().await;
    assert_eq!(state["step"], "keys");
    assert!(state["problem"].as_str().unwrap_or_default().contains("config.json"), "{state}");
}

#[tokio::test]
async fn the_board_asks_to_sign_in_first() {
    let rig = Rig::new(false, None).await;
    rig.hub.load().await;
    assert_eq!(status_and_text(rig.get("/api/state").await).await, (StatusCode::CONFLICT, "Sign in and choose a chat first.".into()));
    assert_eq!(rig.get("/thumb/1").await.status(), StatusCode::CONFLICT);
    assert_eq!(rig.get("/api/hub").await.status(), StatusCode::OK);
    assert!(json_of(rig.get("/api/hub/colors").await).await.is_object());
}

#[tokio::test]
async fn someone_who_used_the_program_before_goes_straight_to_saved_messages() {
    let rig = Rig::signed_in(json!({})).await;
    let state = rig.hub_state().await;
    assert_eq!((state["step"].clone(), state["active"].clone(), state["chats"][0]["id"].clone()), (json!("ready"), json!("me"), json!("me")));
    assert_eq!(json_of(rig.get("/api/state").await).await["chat"], "Saved Messages");
    assert_eq!(rig.hub.live().map(|live| live.folder.root.clone()), Some(rig.env.dir.path().to_owned()));
}

#[tokio::test]
async fn the_old_telegram_chat_line_becomes_the_chosen_chat() {
    let rig = Rig::signed_in(json!({"telegram_chat": "-10"})).await;
    assert_eq!(rig.hub_state().await["active"], -10);
    assert_eq!(rig.config()["chats"][0]["name"], "Art");
}

#[tokio::test]
async fn the_list_has_saved_messages_then_channels_groups_and_people_and_says_to_sign_in_when_out_of_reach() {
    let rig = Rig::signed_in(json!({})).await;
    let chats = json_of(rig.get("/api/hub/chats").await).await;
    let kinds: Vec<&str> = chats.as_array().unwrap().iter().filter_map(|chat| chat["kind"].as_str()).collect();
    assert_eq!(kinds, ["saved", "channel", "group", "user"]);
    assert_eq!(chats[0]["id"], "me");
    rig.session(0).offline_chats.store(true, Ordering::SeqCst);
    assert_eq!(status_and_text(rig.get("/api/hub/chats").await).await, (StatusCode::CONFLICT, "Sign in to Telegram first.".into()));
}

#[tokio::test]
async fn a_chosen_chats_profile_picture_is_fetched_once_and_others_have_none() {
    let rig = Rig::signed_in(json!({})).await;
    rig.post_json("/api/hub/choose", json!({"ids": [-10, -20], "delete_after": false})).await;
    let response = rig.get("/api/hub/chat/-10/photo").await;
    assert_eq!(response.headers()[header::CACHE_CONTROL], "private, max-age=3600");
    assert_eq!(bytes_of(response).await, b"jpeg");
    rig.get("/api/hub/chat/-10/photo").await;
    for other in ["-20", "5", "me"] {
        assert_eq!(rig.get(&format!("/api/hub/chat/{other}/photo")).await.status(), StatusCode::NOT_FOUND, "{other}");
    }
    assert_eq!(*lock(&rig.session(0).photo_requests), [-10, -20]);
}

#[tokio::test]
async fn reading_your_likes_is_off_until_you_turn_it_on_and_is_kept() {
    let rig = Rig::signed_in(json!({})).await;
    assert_eq!(rig.hub.state()["import_likes"], false);
    let state = rig.post_json("/api/hub/likes", json!({"on": true})).await;
    assert_eq!((state["import_likes"].clone(), rig.config()["import_likes"].clone()), (json!(true), json!(true)));
    let state = rig.post_json("/api/hub/likes", json!({"on": false})).await;
    assert_eq!((state["import_likes"].clone(), rig.config()["import_likes"].clone()), (json!(false), json!(false)));
}

#[tokio::test]
async fn choosing_keeps_the_chats_opens_the_first_and_deletes_skipped_pictures_only_with_favorites() {
    let rig = Rig::signed_in(json!({})).await;
    rig.post_json("/api/hub/choose", json!({"ids": [-10, -20, 999], "delete_after": false, "delete_skipped": true})).await;
    assert_eq!(rig.config()["delete_after_skip"], false);
    let state = rig.post_json("/api/hub/choose", json!({"ids": [-10, -20], "delete_after": true, "delete_skipped": true})).await;
    let ids: Vec<Value> = rig.config()["chats"].as_array().unwrap().iter().map(|chat| chat["id"].clone()).collect();
    assert_eq!(ids, [json!(-10), json!(-20)]);
    assert_eq!((state["delete_after"].clone(), state["delete_skipped"].clone(), state["active"].clone()), (json!(true), json!(true), json!(-10)));
    let live = rig.hub.live().unwrap();
    assert_eq!((live.chat, live.folder.root.clone()), (-10, rig.env.dir.path().join("chats").join("-10")));
    let (status, text) = status_and_text(rig.post("/api/hub/choose", json!({"ids": [999]})).await).await;
    assert_eq!((status, text), (StatusCode::BAD_REQUEST, "Pick at least one chat.".into()));
}

#[tokio::test]
async fn switching_chats_stops_the_check_of_the_one_left_and_a_chat_outside_the_list_cannot_be_opened() {
    let rig = Rig::signed_in(json!({})).await;
    rig.post_json("/api/hub/choose", json!({"ids": [-10, -20]})).await;
    rig.env.telegram.add(photo(1));
    rig.env.telegram.hang_history.store(true, Ordering::SeqCst);
    let left = rig.hub.live().unwrap();
    assert_eq!(rig.post_json("/api/start", json!({"workers": 2})).await["running"], true);
    rig.post_json("/api/hub/activate", json!({"id": -20})).await;
    assert!(!left.is_running(false));
    assert_eq!(rig.hub.live().unwrap().chat, -20);
    let (status, text) = status_and_text(rig.post("/api/hub/activate", json!({"id": 5})).await).await;
    assert_eq!((status, text), (StatusCode::BAD_REQUEST, "That chat is not in your list.".into()));
}

#[tokio::test]
async fn logging_out_signs_out_forgets_the_chats_but_not_the_keys_and_waits_for_a_new_phone() {
    let rig = Rig::signed_in(json!({})).await;
    let state = rig.post_json("/api/hub/logout", json!({})).await;
    assert_eq!(state["step"], "phone");
    assert!(rig.session(0).logged_out.load(Ordering::SeqCst));
    assert_eq!(lock(&rig.sessions).len(), 2); // ready for the next login
    let saved = rig.config();
    assert_eq!((saved.get("chats"), saved["e621_username"].clone()), (None, json!("ann")));
    assert!(rig.hub.live().is_none());
}

#[tokio::test]
async fn fur_affinity_and_x_sign_in_through_their_windows_and_stay_signed_in() {
    let rig = Rig::signed_in(json!({})).await;
    assert_eq!(rig.hub_state().await["fa"], false);
    let state = rig.post_json("/api/hub/fa", json!({})).await;
    assert_eq!(state["fa"], true);
    assert_eq!((rig.config()["fa_cookie_a"].clone(), rig.config()["fa_cookie_b"].clone()), (json!("fake-a"), json!("fake-b")));
    assert_eq!(rig.post_json("/api/hub/x", json!({})).await["x"], true);
    rig.post_json("/api/hub/retry", json!({})).await; // a new start keeps both
    let state = rig.hub_state().await;
    assert_eq!((state["fa"].clone(), state["x"].clone()), (json!(true), json!(true)));
}

#[tokio::test]
async fn disconnecting_bluesky_forgets_the_handle() {
    let rig = Rig::signed_in(json!({"bluesky_handle": "ann.example", "bluesky_app_password": "pw"})).await;
    assert_eq!(rig.hub_state().await["bluesky"], "ann.example");
    let state = rig.post_json("/api/hub/bluesky", json!({"handle": "", "password": ""})).await;
    assert_eq!(state["bluesky"], Value::Null);
    assert_eq!(json_of(rig.get("/api/state").await).await["bluesky"], false);
}

#[tokio::test]
async fn the_rule_sent_with_auto_favoriting_is_kept_for_the_next_start() {
    let rig = Rig::signed_in(json!({})).await;
    let rule = json!({"match": 0.9, "score": 80, "fa_ratio": 0.05, "fa_views": 100});
    let state = rig.post_json("/api/start", json!({"auto": true, "rule": rule})).await;
    assert_eq!(state["auto_rule"]["score"], 80);
    assert_eq!(rig.config()["auto_rule"]["score"], 80);
    rig.post_json("/api/hub/retry", json!({})).await;
    assert_eq!(rig.hub.live().unwrap().auto_rule().score, 80);
    let refused = rig.post("/api/start", json!({"auto": true, "rule": {"match": 3}})).await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
}

// --- the board ----------------------------------------------------------------------------------------

#[tokio::test]
async fn start_checks_its_input_then_runs_until_stopped() {
    let (rig, live) = Rig::board().await;
    for body in [json!({"workers": "4"}), json!({"workers": true}), json!({"workers": 0}), json!({"workers": 99}), json!({"misses": 1}), json!({"auto": "yes"})] {
        assert_eq!(rig.post("/api/start", body.clone()).await.status(), StatusCode::BAD_REQUEST, "{body}");
    }
    rig.env.telegram.add(photo(1));
    rig.env.telegram.hang_history.store(true, Ordering::SeqCst);
    assert_eq!(rig.post_json("/api/start", json!({"workers": 2})).await["running"], true);
    assert_eq!(status_and_text(rig.post("/api/start", json!({})).await).await, (StatusCode::CONFLICT, "A run is already going.".into()));
    assert_eq!(rig.post("/api/stop", json!({"auto": 1})).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(rig.post_json("/api/stop", json!({})).await["running"], false);
    assert!(!live.is_running(false));
}

#[tokio::test]
async fn find_rows_and_choices_reach_the_board() {
    let (rig, _live) = Rig::board_with(vec![card(7, Outcome::WouldFavorite, vec![found("42", None, MatchState::WouldFavorite)]), card(8, Outcome::NoMatch, vec![])]).await;
    assert_eq!(json_of(rig.get("/api/find?q=%2342").await).await["rows"][0]["message"], 7);
    assert_eq!(status_and_text(rig.get("/api/find?q=abc").await).await, (StatusCode::BAD_REQUEST, "Search for a number, like #123456.".into()));
    let rows = json_of(rig.get("/api/rows?outcomes=no_match,favorited").await).await;
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(1));
    let refused = rig.post("/api/choose", json!({"message": 7, "post": "42", "action": "undo"})).await;
    assert_eq!(status_and_text(refused).await, (StatusCode::BAD_REQUEST, "That choice doesn't fit this match any more. Reload the page.".into()));
    let state = rig.post_json("/api/choose", json!({"message": 7, "post": "42", "site": null, "action": "favorite"})).await;
    assert_eq!(state["rows"][0]["matches"][0]["state"], "favorited");
    for (uri, body) in [
        ("/api/keep", json!({"message": 7, "kept": "yes"})),
        ("/api/wrong", json!({"message": 7, "post": "42", "site": "x", "wrong": true})),
        ("/api/like", json!({"message": 7, "url": "https://bsky.app/profile/a/post/b", "liked": true})),
        ("/api/different", json!({"message": "7"})),
        ("/api/delete-duplicate", json!({"message": 7})),
        ("/api/show-in-telegram", json!({"message": true})),
    ] {
        assert_eq!(rig.post(uri, body.clone()).await.status(), StatusCode::BAD_REQUEST, "{uri} {body}");
    }
    assert_eq!(rig.post_json("/api/keep", json!({"message": 8, "kept": true})).await["rows"][0]["kept"], true);
}

#[tokio::test]
async fn fur_affinity_tabs_tell_the_userscript_where_to_report_and_its_reports_are_taken() {
    let (rig, _live) = Rig::board_with(vec![card(3, Outcome::WouldFavorite, vec![found("900", Some("furaffinity"), MatchState::WouldFavorite)])]).await;
    assert_eq!(rig.post("/api/open-fa", json!({"count": 0})).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(rig.post("/api/open-fa", json!({"count": true})).await.status(), StatusCode::BAD_REQUEST);
    rig.post_json("/api/open-fa", json!({})).await;
    assert_eq!(*lock(&rig.env.opened), ["https://www.furaffinity.net/view/900/#tg-fav=t&port=8621"]);
    assert_eq!(rig.post("/api/fa-skip", json!({"posts": ["9x"]})).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(rig.post("/api/fa-done", json!({})).await.status(), StatusCode::BAD_REQUEST);
    rig.post_json("/api/fa-done", json!({"post": "900"})).await;
    let state = json_of(rig.get("/api/state?after=0").await).await;
    assert_eq!(state["rows"][0]["matches"][0]["state"], "already");
    assert_eq!(rig.post_json("/api/fa-stop", json!({})).await["fa_left"], 0);
}

#[tokio::test]
async fn a_saved_video_plays_from_telegram_by_range_and_a_photo_does_not() {
    let (rig, _live) = Rig::board().await;
    rig.env.telegram.add(video(5));
    rig.env.telegram.add(photo(6));
    let whole = rig.get("/video/5").await;
    assert_eq!((whole.status(), whole.headers()[header::CONTENT_LENGTH].clone()), (StatusCode::OK, "3000".parse().unwrap()));
    assert_eq!(whole.headers()[header::ACCEPT_RANGES], "bytes");
    assert_eq!(bytes_of(whole).await.len(), 3000);
    let part = rig.get_with("/video/5", header::RANGE, "bytes=100-199").await;
    assert_eq!((part.status(), part.headers()[header::CONTENT_RANGE].clone()), (StatusCode::PARTIAL_CONTENT, "bytes 100-199/3000".parse().unwrap()));
    assert_eq!(bytes_of(part).await.first(), Some(&100));
    let outside = rig.get_with("/video/5", header::RANGE, "bytes=5000-").await;
    assert_eq!((outside.status(), outside.headers()[header::CONTENT_RANGE].clone()), (StatusCode::RANGE_NOT_SATISFIABLE, "bytes */3000".parse().unwrap()));
    assert_eq!(rig.get("/video/6").await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn pictures_and_texts_come_from_telegram_and_a_refusal_is_a_missing_picture() {
    let (rig, _live) = Rig::board().await;
    let mut message = photo(4);
    message.text = "see https://e621.net/posts/1".into();
    message.links = vec!["https://e621.net/posts/1".into(), "https://e621.net/posts/1".into()];
    rig.env.telegram.add(message);
    let thumb = rig.get("/thumb/4").await;
    assert_eq!((thumb.headers()[header::CONTENT_TYPE].clone(), thumb.headers()[header::CACHE_CONTROL].clone()), ("image/jpeg".parse().unwrap(), "max-age=86400".parse().unwrap()));
    assert!(rig.env.folder().thumbs.join("4.jpg").exists());
    assert_eq!(rig.get("/full/4").await.status(), StatusCode::OK);
    assert_eq!(json_of(rig.get("/text/4").await).await, json!({"text": "see https://e621.net/posts/1", "links": ["https://e621.net/posts/1"]}));
    assert_eq!(json_of(rig.get("/text/99").await).await, json!({"text": "", "links": []}));
    rig.env.telegram.fail_messages.store(true, Ordering::SeqCst);
    assert_eq!(rig.get("/full/9").await.status(), StatusCode::NOT_FOUND);
    assert_eq!(rig.get("/video/9").await.status(), StatusCode::NOT_FOUND);
    assert_eq!(rig.get("/text/4").await.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn e621_pictures_come_through_the_program_and_a_fur_affinity_picture_is_a_redirect() {
    let (rig, _live) = Rig::board().await;
    let image = rig.env.fx.uri();
    rig.env.e621_has(vec![json!({"id": 7, "stats": {"is_favorited": false, "score": {"total": 1}}, "sources": [],
        "files": {"preview": {"jpg": format!("{image}/p.jpg")}, "sample": {"jpg": format!("{image}/s.jpg")}, "original": {"url": null}}})]).await;
    Mock::given(method("GET")).and(path("/p.jpg")).respond_with(ResponseTemplate::new(200).insert_header("content-type", "image/png; x=1").set_body_bytes(b"small".to_vec())).mount(&rig.env.fx).await;
    Mock::given(method("GET")).and(path("/s.jpg")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"large".to_vec())).mount(&rig.env.fx).await;
    let small = rig.get("/e621/7").await;
    assert_eq!(small.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(bytes_of(small).await, b"small");
    assert_eq!(bytes_of(rig.get("/e621/7?size=large").await).await, b"large");
    assert_eq!(status_and_text(rig.get("/e621/8").await).await, (StatusCode::NOT_FOUND, "Deleted from e621".into()));
    let html = r#"<a href="/logout/">Log out</a> <a href="//d.furaffinity.net/art/ann/1/pic.png">Download</a>"#;
    Mock::given(method("GET")).and(path("/view/55/")).respond_with(ResponseTemplate::new(200).set_body_string(html)).mount(&rig.env.fa).await;
    let redirect = rig.get("/fa/55").await;
    assert_eq!((redirect.status(), redirect.headers()[header::LOCATION].clone()), (StatusCode::FOUND, "https://d.furaffinity.net/art/ann/1/pic.png".parse().unwrap()));
    assert_eq!(rig.get("/fa/abc").await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_zip_needs_a_selection_the_page_made_and_marks_the_misses_it_sent_as_downloaded() {
    let mut miss = card(5, Outcome::NoMatch, vec![]);
    miss.images = vec!["/thumb/5".into()];
    let (rig, _live) = Rig::board_with(vec![miss, card(6, Outcome::NoMatch, vec![])]).await;
    rig.env.telegram.add(photo(5));
    for skip in [json!("5"), json!([true]), json!([1.5])] {
        let (status, text) = status_and_text(rig.post("/api/zip-selection", json!({"skip": skip})).await).await;
        assert_eq!((status, text), (StatusCode::BAD_REQUEST, "skip must be a list of message numbers.".into()));
    }
    let gone = rig.get("/no-match.zip?selection=made-up").await;
    assert_eq!(status_and_text(gone).await, (StatusCode::BAD_REQUEST, "This selection is gone. Press Download again on the page.".into()));
    let selection = rig.post_json("/api/zip-selection", json!({"skip": [6]})).await["selection"].as_str().unwrap().to_owned();
    let response = rig.get(&format!("/no-match.zip?selection={selection}")).await;
    assert_eq!(response.headers()[header::CONTENT_DISPOSITION], "attachment; filename=\"no-match.zip\"");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes_of(response).await)).expect("a zip");
    assert_eq!((archive.len(), archive.by_index_raw(0).unwrap().name().unwrap().into_owned()), (1, "telegram_5.jpg".to_owned()));
    let results = rig.env.dir.path().join("results.jsonl");
    until(|| read_lines(&results).iter().any(|line| line["message"] == 5 && line["downloaded"] == true)).await;
}

#[tokio::test]
async fn the_x_window_likes_and_unlikes_a_tweet_and_lists_your_likes() {
    let browsers = Arc::new(FakeBrowsers::default());
    let window = Shell(Arc::clone(&browsers));
    assert_eq!(window.like("123", "unlike").await.unwrap(), "unliked");
    assert_eq!(*lock(&browsers.likes), [("https://x.com/i/status/123".to_owned(), false)]);
    *lock(&browsers.x_list) = Some(vec![vec!["1".into(), "2".into()], vec!["3".into()]]);
    let listed: Vec<String> = window.liked_tweets().collect::<Vec<_>>().await.into_iter().map(Result::unwrap).collect();
    assert_eq!(listed, ["1", "2", "3"]);
    let closed: Vec<_> = window.liked_tweets().collect::<Vec<_>>().await;
    let error = closed.last().and_then(|last| last.as_ref().err()).expect("the window says why it stopped");
    assert!(error.downcast_ref::<crate::furaffinity::Unavailable>().is_some(), "{error}");
}
