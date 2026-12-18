//! Everything before the board: the settings, the Telegram login and the choice of chats. The welcome screen of the
//! page talks to the `Hub`; once a chat is chosen, the Hub builds the `Live` of that chat and the board talks to it.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::bluesky;
use crate::chat;
use crate::e621::{E621, E621Account};
use crate::furaffinity::{self, Cookies};
use crate::likes::LikeWindow;
use crate::live::{FLUFFLE_CONTENT, FaBrowser, Live, OpenTab, Parts};
use crate::lookup::Services;
use crate::outcomes::AutoRule;
use crate::searches::{Fluffle, SauceNAO};
use crate::settings::{self, Chat, ChatId, Keys, Settings, SettingsError};
use crate::shared::{Limited, lock};
use crate::socials::Socials;
use crate::storage::{self, ChatFolder};
use crate::telegram::{self, ChatKind, LoginState, TelegramClient};

/// The cards' small pictures kept in memory.
const THUMBS_KEPT: usize = 3000;
const NO_FA: &str = "Sign in to Fur Affinity from Accounts in the left column.";
const NOT_CONNECTED: &str = "Telegram is not connected. Press Try again.";

/// A refusal the person can act on; the text is shown on the welcome screen as it is.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct HubError(pub String);

fn refused(text: impl Into<String>) -> HubError {
    HubError(text.into())
}

impl From<SettingsError> for HubError {
    fn from(error: SettingsError) -> Self {
        match error {
            SettingsError::Refused(text) => HubError(text),
            SettingsError::Io(error) => HubError(format!("config.json could not be saved: {error}")),
        }
    }
}

fn telegram_refusal(error: telegram::Error) -> HubError {
    HubError(error.to_string())
}

fn unreachable(error: impl std::fmt::Display) -> HubError {
    HubError(format!("Telegram could not be reached ({error}). Check the connection."))
}

/// The Telegram login and chat list the welcome screen needs, behind a trait so a test can fake TDLib.
#[async_trait]
pub trait Session: Send + Sync {
    fn login_state(&self) -> LoginState;
    /// Each step returns the next one; a wrong code or password is an error and the step stays.
    async fn send_phone(&self, phone: &str) -> telegram::Result<LoginState>;
    async fn send_code(&self, code: &str) -> telegram::Result<LoginState>;
    async fn send_code_another_way(&self) -> telegram::Result<LoginState>;
    async fn request_qr(&self) -> telegram::Result<LoginState>;
    async fn send_password(&self, password: &str) -> telegram::Result<LoginState>;
    async fn account(&self) -> telegram::Result<telegram::Account>;
    /// The chat number of Saved Messages.
    async fn me_chat(&self) -> telegram::Result<i64>;
    async fn chats(&self) -> telegram::Result<Vec<telegram::Chat>>;
    async fn chat_photo(&self, chat: i64) -> telegram::Result<Option<Vec<u8>>>;
    /// Logs this device out and ends the session.
    async fn log_out(&self) -> telegram::Result<()>;
    async fn close(&self);
    /// The same connection as the engine's Telegram.
    fn engine(&self) -> Arc<dyn chat::Telegram>;
}

/// Opens a Telegram session with the api_id and api_hash.
pub type Connect = Arc<dyn Fn(i32, String) -> BoxFuture<'static, telegram::Result<Arc<dyn Session>>> + Send + Sync>;

struct Client(Arc<TelegramClient>);

#[async_trait]
impl Session for Client {
    fn login_state(&self) -> LoginState {
        self.0.login_state()
    }

    async fn send_phone(&self, phone: &str) -> telegram::Result<LoginState> {
        self.0.send_phone(phone).await
    }

    async fn send_code(&self, code: &str) -> telegram::Result<LoginState> {
        self.0.send_code(code).await
    }

    async fn send_code_another_way(&self) -> telegram::Result<LoginState> {
        self.0.send_code_another_way().await
    }

    async fn request_qr(&self) -> telegram::Result<LoginState> {
        self.0.request_qr().await
    }

    async fn send_password(&self, password: &str) -> telegram::Result<LoginState> {
        self.0.send_password(password).await
    }

    async fn account(&self) -> telegram::Result<telegram::Account> {
        self.0.account().await
    }

    async fn me_chat(&self) -> telegram::Result<i64> {
        Ok(self.0.me_chat().await?.id)
    }

    async fn chats(&self) -> telegram::Result<Vec<telegram::Chat>> {
        self.0.chats().await
    }

    async fn chat_photo(&self, chat: i64) -> telegram::Result<Option<Vec<u8>>> {
        self.0.chat_photo(chat).await
    }

    async fn log_out(&self) -> telegram::Result<()> {
        self.0.sign_out().await
    }

    async fn close(&self) {
        self.0.shut_down().await;
    }

    fn engine(&self) -> Arc<dyn chat::Telegram> {
        chat::shared(Arc::clone(&self.0))
    }
}

/// TDLib, with its files in `data`.
pub fn tdlib(data: PathBuf) -> Connect {
    Arc::new(move |api_id, api_hash| {
        let data = data.clone();
        Box::pin(async move {
            let client = TelegramClient::start(api_id, &api_hash, &data).await?;
            Ok(Arc::new(Client(Arc::new(client))) as Arc<dyn Session>)
        })
    })
}

/// The windows that need a real browser: the X and Fur Affinity windows the board uses, and their sign-in.
#[async_trait]
pub trait Windows: LikeWindow + FaBrowser {
    async fn fa_sign_in(&self) -> anyhow::Result<Cookies>;
    async fn x_sign_in(&self) -> anyhow::Result<()>;
}

#[derive(Default)]
struct Inner {
    settings: Settings,
    session: Option<Arc<dyn Session>>,
    account: Option<String>,
    active: Option<ChatId>,
    /// Why Telegram could not be reached, shown with a Try again button.
    problem: Option<String>,
    /// chat → its profile picture, or None; kept for the session since a picture rarely changes.
    photos: HashMap<i64, Option<Vec<u8>>>,
    live: Option<Arc<Live>>,
    /// The page asked for another number while Telegram waits for a code: show the phone step.
    new_number: bool,
}

pub struct Hub {
    data: PathBuf,
    http: reqwest::Client,
    e621: String,
    connect: Connect,
    windows: Arc<dyn Windows>,
    open_tab: OpenTab,
    inner: Mutex<Inner>,
    /// One Telegram step at a time; the state stays readable meanwhile.
    steps: tokio::sync::Mutex<()>,
}

/// The kind of failure of a request that got no answer, as the welcome screen names it.
fn no_answer(error: &anyhow::Error) -> &'static str {
    match error.chain().find_map(|cause| cause.downcast_ref::<reqwest::Error>()) {
        Some(error) if error.is_timeout() => "TimeoutException",
        Some(error) if error.is_connect() => "ConnectError",
        Some(error) if error.is_status() => "HTTPStatusError",
        _ => "TransportError",
    }
}

/// The Fur Affinity login kept by the sign-in window, or why there is none.
fn saved_fa(settings: &Settings) -> Result<furaffinity::Account, String> {
    match (settings.get_str("fa_cookie_a"), settings.get_str("fa_cookie_b")) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => {
            furaffinity::Account::new(&Cookies { a: a.to_owned(), b: b.to_owned() }).map_err(|error| format!("{error:#}"))
        }
        _ => Err(NO_FA.into()),
    }
}

fn chat_of(chat: telegram::Chat) -> Chat {
    let kind = match chat.kind {
        ChatKind::Saved => return Chat::saved(),
        ChatKind::Channel => "channel",
        ChatKind::Group => "group",
        ChatKind::User => "user",
    };
    Chat { id: ChatId::Peer(chat.id), name: chat.name, kind: kind.into() }
}

impl Hub {
    pub fn new(data: PathBuf, http: reqwest::Client, connect: Connect, windows: Arc<dyn Windows>, open_tab: OpenTab) -> Self {
        Self::with_e621(data, http, connect, windows, open_tab, E621)
    }

    /// A hub that checks e621 keys at `e621` (no trailing slash).
    pub fn with_e621(data: PathBuf, http: reqwest::Client, connect: Connect, windows: Arc<dyn Windows>, open_tab: OpenTab, e621: &str) -> Self {
        Self { data, http, e621: e621.to_owned(), connect, windows, open_tab, inner: Mutex::default(), steps: tokio::sync::Mutex::new(()) }
    }

    fn save(&self, inner: &Inner) -> Result<(), HubError> {
        Ok(inner.settings.save(&storage::config_path(&self.data))?)
    }

    /// The board of the open chat; None on the welcome screen.
    pub fn live(&self) -> Option<Arc<Live>> {
        lock(&self.inner).live.clone()
    }

    /// Opens a board built by a test, as choosing its chat would.
    #[cfg(test)]
    pub(crate) fn set_live(&self, live: Arc<Live>) {
        lock(&self.inner).live = Some(live);
    }

    fn session(&self) -> Result<Arc<dyn Session>, HubError> {
        lock(&self.inner).session.clone().ok_or_else(|| refused(NOT_CONNECTED))
    }

    /// What `/api/hub` answers: the welcome screen's step and what it shows.
    pub fn state(&self) -> Value {
        let inner = lock(&self.inner);
        let settings = &inner.settings;
        let chats = settings.get("chats").cloned().unwrap_or_else(|| json!([]));
        let step = if !settings.has_keys() {
            "keys"
        } else {
            match inner.session.as_ref().map(|session| session.login_state()) {
                Some(LoginState::Code { .. } | LoginState::Qr { .. } | LoginState::Password { .. }) if inner.new_number => "phone",
                Some(LoginState::Code { .. }) => "code",
                Some(LoginState::Qr { .. }) => "qr",
                Some(LoginState::Password { .. }) => "password",
                _ if inner.account.is_none() => "phone",
                _ if chats.as_array().is_none_or(Vec::is_empty) => "chats",
                _ => "ready",
            }
        };
        let login = inner.session.as_ref().map(|session| session.login_state());
        let (code_sent_by, code_other_way) = match &login {
            Some(LoginState::Code { sent_by, other_way }) => (Some(sent_by.clone()), *other_way),
            _ => (None, false),
        };
        let qr = match &login {
            Some(LoginState::Qr { link }) if !link.is_empty() => qr_svg(link),
            _ => None,
        };
        json!({
            "step": step,
            "code_sent_by": code_sent_by,
            "code_other_way": code_other_way,
            "qr": qr,
            "problem": inner.problem,
            "account": inner.account,
            "chats": chats,
            "active": inner.active,
            "delete_after": settings.delete_after(),
            "delete_skipped": settings.delete_skipped(),
            "e621_user": settings.e621_user(),
            "bluesky": settings.bluesky_handle(),
            "x": settings.get("x_signed_in") == Some(&Value::Bool(true)),
            "import_likes": settings.import_likes(),
            "fa": inner.live.as_ref().is_some_and(|live| live.has_fa()),
        })
    }

    // --- start and stop ----------------------------------------------------------------------------

    /// Reads the settings and, when a login is saved, connects and opens the last chat: someone who used the program
    /// before goes straight to the board. What goes wrong is shown on the welcome screen.
    pub async fn load(&self) {
        let _step = self.steps.lock().await;
        self.load_now().await;
    }

    async fn load_now(&self) {
        let read = Settings::read(&storage::config_path(&self.data));
        {
            let mut inner = lock(&self.inner);
            inner.problem = None;
            match read {
                Ok(settings) => inner.settings = settings,
                Err(error) => {
                    inner.problem = Some(error.to_string());
                    return;
                }
            }
            if !inner.settings.has_keys() {
                return;
            }
        }
        if let Err(error) = self.sign_back_in().await {
            lock(&self.inner).problem = Some(error.0);
        }
    }

    async fn sign_back_in(&self) -> Result<(), HubError> {
        let session = self.open_session().await?;
        if session.login_state() != LoginState::Ready {
            return Ok(());
        }
        if lock(&self.inner).settings.chats()?.is_empty() {
            self.adopt_old_choice(&*session).await?;
        }
        self.signed_in(&*session).await
    }

    /// Every way into a signed-in Telegram ends here: reads the account and opens the board of the chat chosen
    /// before, if any. With none chosen the welcome screen asks for them.
    async fn signed_in(&self, session: &dyn Session) -> Result<(), HubError> {
        self.remember_account(session).await?;
        let wanted = lock(&self.inner).settings.startup_chat()?;
        if let Some(wanted) = wanted {
            self.activate_now(&wanted).await?;
        }
        Ok(())
    }

    /// Before the welcome screen the chat was one line of config.json: telegram_chat, empty for Saved Messages.
    async fn adopt_old_choice(&self, session: &dyn Session) -> Result<(), HubError> {
        let wanted = match lock(&self.inner).settings.get("telegram_chat") {
            Some(Value::String(text)) => text.trim().to_owned(),
            Some(Value::Number(number)) => number.to_string(),
            _ => String::new(),
        };
        let chosen = if wanted.is_empty() || wanted == "me" {
            Chat::saved()
        } else {
            let chats = session.chats().await.map_err(unreachable)?;
            chats
                .into_iter()
                .map(chat_of)
                .find(|chat| chat.name == wanted || matches!(chat.id, ChatId::Peer(id) if id.to_string() == wanted))
                .ok_or_else(|| refused(format!("telegram_chat in config.json: none of your chats is {wanted:?}. Use its number or exact title.")))?
        };
        let mut inner = lock(&self.inner);
        inner.settings.set("chats", json!([chosen]));
        self.save(&inner)
    }

    async fn open_session(&self) -> Result<Arc<dyn Session>, HubError> {
        let (api_id, api_hash) = {
            let inner = lock(&self.inner);
            let api_id = inner.settings.get("telegram_api_id").and_then(|id| id.as_i64().or_else(|| id.as_str()?.trim().parse().ok()));
            (api_id, inner.settings.get_str("telegram_api_hash").unwrap_or_default().to_owned())
        };
        let api_id = api_id.and_then(|id| i32::try_from(id).ok()).ok_or_else(|| refused("The Telegram api_id is a number, like 1234567."))?;
        let session = (self.connect)(api_id, api_hash).await.map_err(unreachable)?;
        lock(&self.inner).session = Some(Arc::clone(&session));
        Ok(session)
    }

    /// Ends the Telegram session, if there is one.
    async fn drop_session(&self) {
        let session = {
            let mut inner = lock(&self.inner);
            inner.account = None;
            inner.photos.clear();
            inner.session.take()
        };
        if let Some(session) = session {
            session.close().await;
        }
    }

    async fn remember_account(&self, session: &dyn Session) -> Result<(), HubError> {
        let account = session.account().await.map_err(unreachable)?;
        lock(&self.inner).account = Some(account.name);
        Ok(())
    }

    /// Tries Telegram again after a problem such as being offline.
    pub async fn retry(&self) {
        let _step = self.steps.lock().await;
        self.stop_live().await;
        self.drop_session().await;
        self.load_now().await;
    }

    /// Back to asking for the phone number, for example after a mistyped one. TDLib keeps waiting for the code
    /// until a new number arrives.
    pub async fn start_over(&self) {
        let _step = self.steps.lock().await;
        lock(&self.inner).new_number = true;
    }

    /// Stops the board and Telegram: the program is quitting.
    pub async fn close(&self) {
        self.stop_live().await;
        self.drop_session().await;
    }

    async fn stop_live(&self) {
        let live = lock(&self.inner).live.take();
        if let Some(live) = live {
            live.shutdown().await;
        }
    }

    // --- the welcome screen's steps ----------------------------------------------------------------

    /// Checks and keeps the accounts' keys. An empty SauceNAO key, the optional one, turns SauceNAO off.
    pub async fn save_keys(&self, api_id: &str, api_hash: &str, e621_user: &str, e621_key: &str, saucenao_key: &str) -> Result<(), HubError> {
        let _step = self.steps.lock().await;
        let keys = Keys::new(api_id, api_hash, e621_user, e621_key)?;
        settings::check_e621(&self.http, &self.e621, &keys.e621_user, &keys.e621_key).await?;
        let reconnect = {
            let mut inner = lock(&self.inner);
            let changed = inner.settings.set_keys(&keys, saucenao_key);
            self.save(&inner)?;
            changed || inner.session.is_none()
        };
        if reconnect {
            self.stop_live().await;
            self.drop_session().await;
            let session = self.open_session().await?;
            lock(&self.inner).problem = None;
            if session.login_state() == LoginState::Ready {
                self.signed_in(&*session).await?;
            }
        }
        Ok(())
    }

    /// Checks a Bluesky handle and app password and keeps them; both empty disconnects.
    pub async fn connect_bluesky(&self, handle: &str, password: &str) -> Result<(), HubError> {
        let login = settings::bluesky_login(handle, password);
        let account = match &login {
            Some((handle, password)) => {
                let account = bluesky::Account::new(self.http.clone(), handle, password);
                account.verify_login().await.map_err(|error| match error.downcast_ref::<bluesky::Unavailable>() {
                    Some(refusal) => refused(refusal.0.clone()),
                    None => refused(format!("Bluesky did not answer ({}). Try again in a moment.", no_answer(&error))),
                })?;
                Some(account)
            }
            None => None,
        };
        let live = {
            let mut inner = lock(&self.inner);
            inner.settings.set_bluesky(login.as_ref());
            self.save(&inner)?;
            inner.live.clone()
        };
        if let Some(live) = live {
            live.set_bluesky(account);
        }
        Ok(())
    }

    /// Opens the Fur Affinity window to sign in, then keeps the login and starts using it.
    pub async fn connect_fa(&self) -> Result<(), HubError> {
        let cookies = self.windows.fa_sign_in().await.map_err(|error| refused(format!("{error:#}")))?;
        let (live, login) = {
            let mut inner = lock(&self.inner);
            inner.settings.set("fa_cookie_a", cookies.a.as_str());
            inner.settings.set("fa_cookie_b", cookies.b.as_str());
            self.save(&inner)?;
            (inner.live.clone(), saved_fa(&inner.settings))
        };
        if let Some(live) = live {
            live.refresh_fa(login);
        }
        Ok(())
    }

    /// Opens the X window to sign in; the login stays in the window's own folder.
    pub async fn connect_x(&self) -> Result<(), HubError> {
        self.windows.x_sign_in().await.map_err(|error| refused(format!("{error:#}")))?;
        let mut inner = lock(&self.inner);
        inner.settings.set("x_signed_in", true);
        if let Some(live) = &inner.live {
            live.set_x(true);
        }
        self.save(&inner)
    }

    /// Turns on or off the reading of your Bluesky and X likes by Start check, and keeps the choice.
    pub fn set_import_likes(&self, on: bool) -> Result<(), HubError> {
        let mut inner = lock(&self.inner);
        inner.settings.set("import_likes", on);
        if let Some(live) = &inner.live {
            live.set_import_likes(on);
        }
        self.save(&inner)
    }

    pub async fn send_phone(&self, phone: &str) -> Result<(), HubError> {
        let _step = self.steps.lock().await;
        let phone = phone.trim();
        if phone.is_empty() {
            return Err(refused("Enter your phone number, with the country code."));
        }
        self.session()?.send_phone(phone).await.map_err(telegram_refusal)?;
        lock(&self.inner).new_number = false;
        Ok(())
    }

    pub async fn send_code(&self, code: &str) -> Result<(), HubError> {
        let _step = self.steps.lock().await;
        let session = self.session()?;
        if session.send_code(code).await.map_err(telegram_refusal)? == LoginState::Ready {
            self.signed_in(&*session).await?;
        }
        Ok(())
    }

    pub async fn send_code_another_way(&self) -> Result<(), HubError> {
        let _step = self.steps.lock().await;
        self.session()?.send_code_another_way().await.map_err(telegram_refusal)?;
        Ok(())
    }

    /// Switches the sign-in to a QR code scanned with the Telegram app.
    pub async fn request_qr(&self) -> Result<(), HubError> {
        let _step = self.steps.lock().await;
        let session = self.session()?;
        // Another window may have asked already: Telegram refuses a second request while it shows the code.
        if !matches!(session.login_state(), LoginState::Qr { .. }) {
            session.request_qr().await.map_err(telegram_refusal)?;
        }
        lock(&self.inner).new_number = false;
        Ok(())
    }

    /// A QR scan finishes the sign-in on Telegram's side, with no request from the page: the first `/api/hub`
    /// after it finishes the sign-in here.
    /// A failure shows on the welcome screen as the problem, as at start.
    pub async fn catch_up(&self) {
        let session = {
            let inner = lock(&self.inner);
            match &inner.session {
                Some(session) if inner.account.is_none() && session.login_state() == LoginState::Ready => session.clone(),
                _ => return,
            }
        };
        // A busy step lock means a login or the start is finishing the sign-in already: the page asks again soon.
        let Ok(_step) = self.steps.try_lock() else { return };
        if lock(&self.inner).account.is_some() {
            return; // finished while this waited for the lock
        }
        if let Err(error) = self.signed_in(&*session).await {
            lock(&self.inner).problem = Some(error.0);
        }
    }

    pub async fn send_password(&self, password: &str) -> Result<(), HubError> {
        let _step = self.steps.lock().await;
        let session = self.session()?;
        if session.send_password(password).await.map_err(telegram_refusal)? == LoginState::Ready {
            self.signed_in(&*session).await?;
        }
        Ok(())
    }

    /// Every chat the account is in, Saved Messages first, then channels, groups and people.
    pub async fn chats(&self) -> Result<Vec<Chat>, HubError> {
        let found = self.session()?.chats().await.map_err(telegram_refusal)?;
        Ok(found.into_iter().map(chat_of).collect())
    }

    /// The Telegram profile picture of one of the chosen chats as JPEG bytes, or None when it has none, the chat is
    /// not chosen, or Telegram can't send it.
    pub async fn chat_photo(&self, chat: i64) -> Option<Vec<u8>> {
        let (chosen, cached, session) = {
            let inner = lock(&self.inner);
            let chosen = inner.settings.chats().unwrap_or_default().iter().any(|found| found.id == ChatId::Peer(chat));
            (chosen, inner.photos.get(&chat).cloned(), inner.session.clone())
        };
        if !chosen {
            return None;
        }
        if let Some(photo) = cached {
            return photo;
        }
        let photo = match session?.chat_photo(chat).await {
            Ok(photo) => photo,
            Err(error) => {
                eprintln!("[developer] Telegram sent no profile picture of a chosen chat: {error}");
                return None;
            }
        };
        lock(&self.inner).photos.insert(chat, photo.clone());
        photo
    }

    /// Keeps these chats as the ones to check and opens the one already open, or else the first.
    pub async fn choose(&self, ids: &[Value], delete_after: bool, delete_skipped: bool) -> Result<(), HubError> {
        let _step = self.steps.lock().await;
        let available: Vec<Chat> = self.session()?.chats().await.map_err(telegram_refusal)?.into_iter().map(chat_of).collect();
        let ids: Vec<ChatId> = ids.iter().filter_map(|id| serde_json::from_value(id.clone()).ok()).collect();
        let (keep, live, flags) = {
            let mut inner = lock(&self.inner);
            let flags = inner.settings.choose_chats(&available, &ids, delete_after, delete_skipped)?;
            self.save(&inner)?;
            let chosen = inner.settings.chats()?;
            let keep = inner.active.clone().filter(|active| chosen.iter().any(|chat| &chat.id == active)).or_else(|| chosen.first().map(|chat| chat.id.clone()));
            (keep, inner.live.clone(), flags)
        };
        if let Some(live) = live {
            live.set_delete(flags.0, flags.1);
        }
        match keep {
            Some(keep) => self.activate_now(&keep).await,
            None => Ok(()),
        }
    }

    /// Opens the board of one of the chosen chats; a check still going in the previous one is stopped.
    pub async fn activate(&self, id: &Value) -> Result<(), HubError> {
        let _step = self.steps.lock().await;
        let id: ChatId = serde_json::from_value(id.clone()).map_err(|_| refused("That chat is not in your list."))?;
        self.activate_now(&id).await
    }

    async fn activate_now(&self, id: &ChatId) -> Result<(), HubError> {
        let (chat, settings) = {
            let inner = lock(&self.inner);
            (inner.settings.chats()?.into_iter().find(|chat| &chat.id == id), inner.settings.clone())
        };
        let chat = chat.ok_or_else(|| refused("That chat is not in your list."))?;
        self.stop_live().await;
        let session = self.session()?;
        let (number, folder) = match chat.id {
            ChatId::Peer(number) => (number, ChatFolder::of_chat(&self.data, number)),
            ChatId::Me(_) => (session.me_chat().await.map_err(telegram_refusal)?, ChatFolder::new(&self.data)),
        };
        let live = Live::new(self.parts(&settings, &*session, number, chat.name.clone(), folder));
        if let Err(error) = live.open().await {
            live.shutdown().await;
            return Err(refused(format!("{} could not be opened: {error:#}", chat.name)));
        }
        let mut inner = lock(&self.inner);
        inner.live = Some(live);
        inner.active = Some(chat.id.clone());
        inner.settings.set_active_chat(&chat.id);
        self.save(&inner)
    }

    fn parts(&self, settings: &Settings, session: &dyn Session, chat: i64, chat_name: String, folder: ChatFolder) -> Parts {
        let telegram = session.engine();
        let http = self.http.clone();
        let services = Services {
            socials: Socials::new(http.clone()),
            fluffle: Fluffle::default(),
            sauce: SauceNAO::new(settings.get_str("saucenao_api_key")),
            e621: E621Account::new(http.clone(), settings.e621_user().unwrap_or_default(), settings.get_str("e621_api_key").unwrap_or_default()),
            telegram: Arc::clone(&telegram),
            thumbs: Arc::new(Mutex::new(Limited::new(THUMBS_KEPT))),
            http: http.clone(),
        };
        Parts {
            telegram,
            services: Arc::new(services),
            bluesky: bluesky::account_from(&http, settings.bluesky_handle(), settings.get_str("bluesky_app_password")),
            x: settings.get("x_signed_in") == Some(&Value::Bool(true)),
            import_likes: settings.import_likes(),
            fa: saved_fa(settings),
            window: Arc::clone(&self.windows) as Arc<dyn LikeWindow>,
            fa_browser: Arc::clone(&self.windows) as Arc<dyn FaBrowser>,
            open_tab: Arc::clone(&self.open_tab),
            folder,
            previews: storage::previews_path(&self.data),
            fluffle_content: FLUFFLE_CONTENT.into(),
            chat,
            chat_name,
            delete_after: settings.delete_after(),
            delete_skipped: settings.delete_skipped(),
            rule: settings.auto_rule().unwrap_or_default(),
        }
    }

    /// Logs out of Telegram and forgets the chats, not the keys; then waits for a new phone number.
    pub async fn log_out(&self) -> Result<(), HubError> {
        let _step = self.steps.lock().await;
        self.stop_live().await;
        if let Ok(session) = self.session() {
            session.log_out().await.map_err(telegram_refusal)?;
        }
        {
            let mut inner = lock(&self.inner);
            inner.session = None;
            inner.account = None;
            inner.active = None;
            inner.photos.clear();
            inner.settings.forget_chats();
            self.save(&inner)?;
        }
        let opened = self.open_session().await;
        lock(&self.inner).problem = opened.err().map(|error| error.0);
        Ok(())
    }

    /// Keeps the automatic-favorite rule in the settings for the next start.
    pub fn keep_rule(&self, rule: &AutoRule) -> Result<(), HubError> {
        let mut inner = lock(&self.inner);
        inner.settings.set_auto_rule(rule);
        self.save(&inner)
    }
}

/// The QR code of a `tg://login` link, as an SVG picture.
fn qr_svg(link: &str) -> Option<String> {
    use qrcode::render::svg;
    match qrcode::QrCode::new(link) {
        Ok(code) => Some(code.render::<svg::Color>().min_dimensions(220, 220).quiet_zone(true).build()),
        Err(error) => {
            eprintln!("[developer] The Telegram login link could not become a QR code: {error}");
            None
        }
    }
}
