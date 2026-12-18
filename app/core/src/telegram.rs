//! Telegram through TDLib, Telegram's own client library.
//!
//! Ids. Telegram's chat ids are the same here as in Telethon: a user's number, `-group`, `-100channel`. Saved Messages
//! is the chat with your own user number (the page and config.json say "me"; `me_chat()` gives the number).
//! Message ids differ: TDLib counts `server number << 20`. This module only shows the plain server number, which is what
//! the page, results.jsonl and position.txt hold, and converts at the edge (`plain_id`, `tdlib_id`).
//!
//! One `TelegramClient` at a time per process: TDLib's receive call serves the whole process.
//! Call `close()` before the program ends, otherwise TDLib's threads may crash it while it exits.

mod error;
mod login;
mod message;
mod start;
mod transport;

#[cfg(test)]
mod tests;

pub use error::{Error, friendly_error};
pub use login::{Connection, LoginState};
pub use message::{FileInfo, Kind, Message, iso_date, plain_id, tdlib_id};

use error::{FLOOD_LIMIT, retry_after};
use login::Status;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use tokio::time::timeout;
use start::{connect, prepare, wait_for};
use transport::{Tdlib, Transport};

pub type Result<T> = std::result::Result<T, Error>;

/// Telegram's list of chats shown at most this many, like the Python program.
pub const MAX_CHATS: usize = 500;
/// TDLib answers at most this many messages at once.
const PAGE: usize = 100;
const CHAT_LISTS: [&str; 2] = ["chatListMain", "chatListArchive"];
const LOGIN_WAIT: Duration = Duration::from_secs(30);
const CLOSE_WAIT: Duration = Duration::from_secs(10);
const SEND_WAIT: Duration = Duration::from_secs(30);
/// A request that Telegram answers with a wait is repeated this many times (Telethon's `request_retries` was 10).
const FLOOD_TRIES: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatKind {
    Saved,
    Channel,
    Group,
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Chat {
    pub id: i64,
    pub name: String,
    pub kind: ChatKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    /// First and last name, or "your account" when it has none.
    pub name: String,
}

/// Which messages to list: Telegram's own filters, for the videos and GIFs found without reading the whole chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Video,
    Gif,
    /// Round video messages.
    VideoNote,
    /// Every file sent as a document; the videos and GIFs among them are picked by their type.
    Document,
}

impl Filter {
    fn json(self) -> Value {
        json!({"@type": match self {
            Filter::Video => "searchMessagesFilterVideo",
            Filter::Gif => "searchMessagesFilterAnimation",
            Filter::VideoNote => "searchMessagesFilterVideoNote",
            Filter::Document => "searchMessagesFilterDocument",
        }})
    }
}

/// Messages of a chat still to read.
pub enum History {
    /// Numbers listed up front, read in batches (videos, GIFs).
    Listed { chat_id: i64, ids: Vec<i64>, next: usize },
    /// Read forward a page at a time from `after`, a TDLib number, as Telegram adds them: nothing is listed first, so
    /// checking starts at once however many messages wait.
    Forward { chat_id: i64, after: i64, ended: bool },
}

/// Empty pages in a row before a forward read ends: TDLib may answer short while it loads from the server.
const EMPTY_PAGES: usize = 3;

impl History {
    /// How many messages the list holds; 0 when read forward, where it is not known in advance.
    pub fn total(&self) -> usize {
        match self {
            History::Listed { ids, .. } => ids.len(),
            History::Forward { .. } => 0,
        }
    }

    /// The next messages (at most 100), oldest first when read forward; empty once all were read. Messages deleted
    /// since the list was made are skipped.
    pub async fn next_page(&mut self, client: &TelegramClient) -> Result<Vec<Message>> {
        match self {
            History::Listed { chat_id, ids, next } => {
                while *next < ids.len() {
                    let end = (*next + PAGE).min(ids.len());
                    let page = client.messages(*chat_id, &ids[*next..end]).await?;
                    *next = end;
                    let page: Vec<Message> = page.into_iter().flatten().collect();
                    if !page.is_empty() {
                        return Ok(page);
                    }
                }
                Ok(Vec::new())
            }
            History::Forward { chat_id, after, ended } => {
                let mut empty = 0;
                while !*ended {
                    // A negative offset reads newer messages; the page also holds `after` itself or the one before it.
                    let from = (*after).max(tdlib_id(1));
                    let request = json!({"@type": "getChatHistory", "chat_id": *chat_id, "from_message_id": from,
                                         "offset": 1 - PAGE as i64, "limit": PAGE, "only_local": false});
                    let page = client.call(request).await?;
                    let newer: Vec<&Value> = page["messages"].as_array().into_iter().flatten()
                        .filter(|message| message["id"].as_i64().is_some_and(|id| id > *after)).collect();
                    let Some(newest) = newer.iter().filter_map(|message| message["id"].as_i64()).max() else {
                        empty += 1;
                        *ended = empty >= EMPTY_PAGES;
                        continue;
                    };
                    *after = newest;
                    let mut found: Vec<Message> = newer.into_iter().filter_map(Message::from_json).collect();
                    found.sort_by_key(|message| message.id);
                    if !found.is_empty() {
                        return Ok(found);
                    }
                }
                Ok(Vec::new())
            }
        }
    }
}

struct Settings {
    api_id: i32,
    api_hash: String,
    directory: PathBuf,
    key: String,
}

type Connector = Arc<dyn Fn() -> Result<Arc<dyn Transport>> + Send + Sync>;

pub struct TelegramClient {
    settings: Settings,
    connector: Connector,
    transport: Arc<dyn Transport>,
    status: watch::Receiver<Status>,
    watcher: tokio::task::JoinHandle<()>,
    /// Chats TDLib was asked to load: it only answers for chats it knows.
    loaded: Mutex<HashSet<i64>>,
    account: Mutex<Option<Account>>,
    /// How many reads are using each downloaded file, so the last one deletes it and none loses it under its feet.
    readers: Mutex<HashMap<i32, usize>>,
}

impl TelegramClient {
    /// Opens TDLib with its database in `<data_dir>/telegram` and waits until it knows where the login stands
    /// (`login_state()`). The database key is kept in `<data_dir>/telegram.key`, readable by this user only, like
    /// the Telethon session file was.
    pub async fn start(api_id: i32, api_hash: &str, data_dir: &Path) -> Result<TelegramClient> {
        let directory = data_dir.join("telegram");
        let key = prepare(&directory, &data_dir.join("telegram.key")).map_err(|error| Error::other(format!("Cannot prepare {}: {error}", directory.display())))?;
        let log = data_dir.join("telegram.log");
        let connector: Connector = Arc::new(move || Ok(Tdlib::open(&log) as Arc<dyn Transport>));
        TelegramClient::with(Settings { api_id, api_hash: api_hash.trim().to_string(), directory, key }, connector).await
    }

    async fn with(settings: Settings, connector: Connector) -> Result<TelegramClient> {
        let (transport, status, watcher) = connect(&settings, &connector).await?;
        Ok(TelegramClient { settings, connector, transport, status, watcher, loaded: Mutex::default(), account: Mutex::default(), readers: Mutex::default() })
    }

    // --- login ------------------------------------------------------------------------------------

    pub fn login_state(&self) -> LoginState {
        self.status.borrow().login.clone()
    }

    /// Whether Telegram can be reached: `WaitingForNetwork` is the "check the connection" case.
    pub fn connection(&self) -> Connection {
        self.status.borrow().connection
    }

    /// Asks Telegram to send the code. Returns the next step: `Code`.
    pub async fn send_phone(&self, phone: &str) -> Result<LoginState> {
        let phone = phone.trim();
        if phone.is_empty() {
            return Err(Error::other("Enter your phone number, with the country code."));
        }
        self.step("phone", json!({"@type": "setAuthenticationPhoneNumber", "phone_number": phone, "settings": null})).await
    }

    /// Signs in by scanning a QR code with the Telegram app instead of typing a code. Returns the `Qr` step.
    pub async fn request_qr(&self) -> Result<LoginState> {
        self.step("phone", json!({"@type": "requestQrCodeAuthentication", "other_user_ids": []})).await
    }

    /// Asks Telegram to send the login code another way (SMS, a call). Returns the new `Code` step.
    pub async fn send_code_another_way(&self) -> Result<LoginState> {
        self.step("code", json!({"@type": "resendAuthenticationCode", "reason": null})).await
    }

    /// Returns the next step: `Password` when two-step verification is on, else `Ready`.
    pub async fn send_code(&self, code: &str) -> Result<LoginState> {
        self.step("code", json!({"@type": "checkAuthenticationCode", "code": code.trim()})).await
    }

    /// The password is sent exactly as typed: it may start or end with spaces.
    pub async fn send_password(&self, password: &str) -> Result<LoginState> {
        self.step("password", json!({"@type": "checkAuthenticationPassword", "password": password})).await
    }

    /// One login step: sends the request, then waits for the state to move on. A wrong code or password is an error
    /// and the state stays where it was.
    async fn step(&self, expected: &str, request: Value) -> Result<LoginState> {
        let (before, seen) = {
            let status = self.status.borrow();
            (status.login.clone(), status.login_updates)
        };
        // TDLib takes a new phone number (or a QR request) while it waits for the code, the QR scan or the password:
        // that is how a mistyped number is corrected.
        let new_number = expected == "phone" && matches!(before, LoginState::Code { .. } | LoginState::Qr { .. } | LoginState::Password { .. });
        if before.step() != expected && !new_number {
            return Err(Error::other(format!("Telegram is not waiting for the {expected} now.")));
        }
        self.transport.send(request).await?; // not `call`: a wait Telegram asks for goes to the person, not to sleep
        let now = wait_for(&self.status, LOGIN_WAIT, |status| status.login_updates > seen).await?.login;
        match now {
            LoginState::Registration => Err(Error::other("This phone number has no Telegram account yet. Create it in the Telegram app first.")),
            LoginState::Unsupported => Err(Error::other("Telegram asked for a login step this program cannot do (an e-mail confirmation).")),
            state => Ok(state),
        }
    }

    /// Logs this device out of Telegram, forgets the session and reopens TDLib at the phone step.
    pub async fn log_out(&mut self) -> Result<()> {
        self.sign_out().await?;
        self.reopen().await
    }

    /// Logs this device out of Telegram and ends TDLib, for a client that is shared: the next login needs a new one.
    pub async fn sign_out(&self) -> Result<()> {
        self.transport.send(json!({"@type": "logOut"})).await?;
        wait_for(&self.status, CLOSE_WAIT, |status| status.login == LoginState::Closed).await?;
        self.stop().await;
        Ok(())
    }

    /// Ends TDLib cleanly, for a client that is shared: nothing works afterwards.
    pub async fn shut_down(&self) {
        self.stop().await;
    }

    /// Ends TDLib cleanly. Takes `self`: nothing works afterwards.
    pub async fn close(self) {
        self.stop().await;
    }

    async fn stop(&self) {
        if self.login_state() != LoginState::Closed {
            // A request, not a drop: TDLib flushes its database before it answers "closed".
            let _ = timeout(CLOSE_WAIT, self.transport.send(json!({"@type": "close"}))).await;
            let _ = wait_for(&self.status, CLOSE_WAIT, |status| status.login == LoginState::Closed).await;
        }
        self.watcher.abort();
        self.transport.shutdown().await;
    }

    async fn reopen(&mut self) -> Result<()> {
        let (transport, status, watcher) = connect(&self.settings, &self.connector).await?;
        (self.transport, self.status, self.watcher) = (transport, status, watcher);
        self.loaded.lock().map_err(poisoned)?.clear();
        *self.account.lock().map_err(poisoned)? = None;
        Ok(())
    }

    // --- account and chats ------------------------------------------------------------------------

    /// The logged-in account. Needs the `Ready` step.
    pub async fn account(&self) -> Result<Account> {
        if let Some(account) = self.account.lock().map_err(poisoned)?.clone() {
            return Ok(account);
        }
        let me = self.call(json!({"@type": "getMe"})).await?;
        let name = format!("{} {}", me["first_name"].as_str().unwrap_or_default(), me["last_name"].as_str().unwrap_or_default());
        let account = Account { id: me["id"].as_i64().unwrap_or(0), name: Some(name.trim()).filter(|name| !name.is_empty()).unwrap_or("your account").to_string() };
        *self.account.lock().map_err(poisoned)? = Some(account.clone());
        Ok(account)
    }

    /// Saved Messages: your own chat.
    pub async fn me_chat(&self) -> Result<Chat> {
        let id = self.account().await?.id;
        self.ensure(id).await?;
        Ok(Chat { id, name: "Saved Messages".into(), kind: ChatKind::Saved })
    }

    /// Every chat the account is in (the archive too), Saved Messages first, then channels, groups and people, each
    /// in Telegram's own order. At most `MAX_CHATS` besides Saved Messages.
    pub async fn chats(&self) -> Result<Vec<Chat>> {
        let saved = self.me_chat().await?;
        self.load_chat_lists().await?;
        let mut ids: Vec<i64> = Vec::new();
        for list in CHAT_LISTS {
            let list = json!({"@type": list});
            let known = self.call(json!({"@type": "getChats", "chat_list": list, "limit": MAX_CHATS})).await?;
            ids.extend(known["chat_ids"].as_array().into_iter().flatten().filter_map(Value::as_i64));
        }
        let mut seen = HashSet::from([saved.id]);
        let mut found = Vec::new();
        for id in ids.into_iter().filter(|id| seen.insert(*id)).take(MAX_CHATS) {
            let chat = self.call(json!({"@type": "getChat", "chat_id": id})).await?;
            let kind = match chat["type"]["@type"].as_str() {
                Some("chatTypePrivate") => ChatKind::User,
                Some("chatTypeBasicGroup") => ChatKind::Group,
                Some("chatTypeSupergroup") if chat["type"]["is_channel"] == true => ChatKind::Channel,
                Some("chatTypeSupergroup") => ChatKind::Group,
                _ => continue, // secret chats are not in Telethon's list either
            };
            let name = chat["title"].as_str().filter(|title| !title.is_empty()).unwrap_or("(no name)");
            found.push(Chat { id, name: name.to_string(), kind });
        }
        let rank = |chat: &Chat| match chat.kind {
            ChatKind::Saved => 0,
            ChatKind::Channel => 1,
            ChatKind::Group => 2,
            ChatKind::User => 3,
        };
        found.insert(0, saved);
        found.sort_by_key(rank); // stable: Telegram's order stays inside each kind
        Ok(found)
    }

    /// The chat's profile picture (JPEG bytes), or None when it has none. Saved Messages shows your own.
    pub async fn chat_photo(&self, chat_id: i64) -> Result<Option<Vec<u8>>> {
        self.ensure(chat_id).await?;
        let chat = self.call(json!({"@type": "getChat", "chat_id": chat_id})).await?;
        let Some(file) = chat["photo"]["big"]["id"].as_i64().and_then(|id| i32::try_from(id).ok()) else { return Ok(None) };
        self.fetch(file, 0, 0).await.map(Some)
    }

    // --- messages ---------------------------------------------------------------------------------

    /// How many messages the chat holds, or how many match `filter`. The whole count comes from an empty search,
    /// the one TDLib request that answers it (`getChatMessageCount` refuses an empty filter).
    pub async fn message_count(&self, chat_id: i64, filter: Option<Filter>) -> Result<i64> {
        self.ensure(chat_id).await?;
        let count = match filter {
            Some(filter) => self.call(json!({"@type": "getChatMessageCount", "chat_id": chat_id, "topic_id": null, "filter": filter.json(), "return_local": false})).await?["count"].as_i64(),
            None => self.call(json!({"@type": "searchChatMessages", "chat_id": chat_id, "topic_id": null, "query": "", "sender_id": null,
                                     "from_message_id": 0, "offset": 0, "limit": 1, "filter": null})).await?["total_count"].as_i64(),
        };
        Ok(count.unwrap_or(0))
    }

    /// The chat's messages with a number above `min_id` (0: all), oldest first, read forward as checking goes.
    pub async fn history(&self, chat_id: i64, min_id: i64) -> Result<History> {
        self.ensure(chat_id).await?;
        Ok(History::Forward { chat_id, after: tdlib_id(min_id.max(0)), ended: false })
    }

    /// The videos or GIFs of the chat, newest first (the order Telegram lists them).
    pub async fn history_of(&self, chat_id: i64, filter: Filter) -> Result<History> {
        self.ensure(chat_id).await?;
        let (mut ids, mut from) = (Vec::new(), 0);
        loop {
            let request = json!({"@type": "searchChatMessages", "chat_id": chat_id, "topic_id": null, "query": "", "sender_id": null,
                                 "from_message_id": from, "offset": 0, "limit": PAGE, "filter": filter.json()});
            let found = self.call(request).await?;
            let sent: Vec<i64> = found["messages"].as_array().into_iter().flatten().filter_map(|message| message["id"].as_i64()).collect();
            ids.extend(sent.iter().map(|id| plain_id(*id)));
            from = found["next_from_message_id"].as_i64().unwrap_or(0);
            if sent.is_empty() || from == 0 {
                break;
            }
        }
        Ok(History::Listed { chat_id, ids, next: 0 })
    }

    /// The messages with these numbers, in the order asked; None for one Telegram no longer has.
    pub async fn messages(&self, chat_id: i64, ids: &[i64]) -> Result<Vec<Option<Message>>> {
        self.ensure(chat_id).await?;
        let mut found: HashMap<i64, Message> = HashMap::new();
        for chunk in ids.chunks(PAGE) {
            let wanted: Vec<i64> = chunk.iter().map(|id| tdlib_id(*id)).collect();
            let answer = self.call(json!({"@type": "getMessages", "chat_id": chat_id, "message_ids": wanted})).await?;
            found.extend(answer["messages"].as_array().into_iter().flatten().filter_map(Message::from_json).map(|message| (message.id, message)));
        }
        Ok(ids.iter().map(|id| found.get(id).cloned()).collect())
    }

    /// Deletes messages from Telegram for everybody, as far as Telegram allows.
    pub async fn delete_messages(&self, chat_id: i64, ids: &[i64]) -> Result<()> {
        self.ensure(chat_id).await?;
        for chunk in ids.chunks(PAGE) {
            let wanted: Vec<i64> = chunk.iter().map(|id| tdlib_id(*id)).collect();
            self.call(json!({"@type": "deleteMessages", "chat_id": chat_id, "message_ids": wanted, "revoke": true})).await?;
        }
        Ok(())
    }

    /// Replies to a message with `text` and returns the sent message's number, once Telegram has accepted it.
    pub async fn reply_to(&self, chat_id: i64, message_id: i64, text: &str) -> Result<i64> {
        self.ensure(chat_id).await?;
        let mut updates = self.transport.updates(); // before sending: the answer can come at once
        let request = json!({"@type": "sendMessage", "chat_id": chat_id, "reply_to": {"@type": "inputMessageReplyToMessage", "message_id": tdlib_id(message_id)},
                             "input_message_content": {"@type": "inputMessageText", "text": {"@type": "formattedText", "text": text}}});
        let temporary = self.call(request).await?["id"].as_i64().unwrap_or(0);
        let answer = async {
            loop {
                match updates.recv().await {
                    Ok(update) if update["old_message_id"].as_i64() == Some(temporary) => return Ok(update),
                    Err(broadcast::error::RecvError::Closed) => return Err(Error::other("Telegram's library stopped before it sent the reply.")),
                    _ => {}
                }
            }
        };
        let update = timeout(SEND_WAIT, answer).await.map_err(|_| Error::other("Telegram did not confirm the reply in time."))??;
        if update["@type"] == "updateMessageSendFailed" {
            let message = update["error"]["message"].as_str().unwrap_or_default().to_string();
            return Err(Error::Telegram { code: update["error"]["code"].as_i64().unwrap_or(0) as i32, message });
        }
        Ok(plain_id(update["message"]["id"].as_i64().unwrap_or(0)))
    }

    // --- files ------------------------------------------------------------------------------------

    /// The message's photo, file or link-preview picture as bytes; None when it has none.
    pub async fn download_media(&self, message: &Message) -> Result<Option<Vec<u8>>> {
        match &message.file {
            Some(file) => self.fetch(file.file_id, 0, 0).await.map(Some),
            None => Ok(None),
        }
    }

    /// Telegram's preview picture of a video; None when Telegram made none (a webm sent as a file, for example).
    pub async fn download_thumbnail(&self, message: &Message) -> Result<Option<Vec<u8>>> {
        match message.file.as_ref().and_then(|file| file.thumbnail_id) {
            Some(id) => self.fetch(id, 0, 0).await.map(Some),
            None => Ok(None),
        }
    }

    /// `length` bytes of the file from byte `start` (fewer at the end of the file), for a player that asks for a Range.
    pub async fn download_range(&self, message: &Message, start: u64, length: u64) -> Result<Option<Vec<u8>>> {
        match &message.file {
            Some(file) => self.fetch(file.file_id, start, length).await.map(Some),
            None => Ok(None),
        }
    }

    /// Downloads a file (`length` 0: all of it from `start`) into memory. TDLib keeps the file in its own folder; once
    /// the last reader is done the copy is deleted, so the data folder does not grow with every picture checked.
    async fn fetch(&self, file_id: i32, start: u64, length: u64) -> Result<Vec<u8>> {
        *self.readers.lock().map_err(poisoned)?.entry(file_id).or_insert(0) += 1;
        let bytes = self.read_file(file_id, start, length).await;
        let last = {
            let mut readers = self.readers.lock().map_err(poisoned)?;
            let count = readers.entry(file_id).or_insert(1);
            *count -= 1;
            let last = *count == 0;
            if last {
                readers.remove(&file_id);
            }
            last
        };
        if last && let Err(error) = self.call(json!({"@type": "deleteFile", "file_id": file_id})).await {
            eprintln!("[developer] could not remove the downloaded copy of Telegram file {file_id}: {error}");
        }
        bytes
    }

    async fn read_file(&self, file_id: i32, start: u64, length: u64) -> Result<Vec<u8>> {
        let file = self.call(json!({"@type": "downloadFile", "file_id": file_id, "priority": 1, "offset": start, "limit": length, "synchronous": true})).await?;
        let path = file["local"]["path"].as_str().filter(|path| !path.is_empty()).ok_or_else(|| Error::other("Telegram did not give the file."))?;
        let unreadable = |error: std::io::Error| Error::other(format!("Cannot read the downloaded file {path}: {error}"));
        if start == 0 && length == 0 {
            return tokio::fs::read(path).await.map_err(unreadable);
        }
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let mut opened = tokio::fs::File::open(path).await.map_err(unreadable)?;
        opened.seek(std::io::SeekFrom::Start(start)).await.map_err(unreadable)?;
        let mut bytes = Vec::new();
        opened.take(if length == 0 { u64::MAX } else { length }).read_to_end(&mut bytes).await.map_err(unreadable)?;
        Ok(bytes)
    }

    // --- plumbing ---------------------------------------------------------------------------------

    /// A request that sleeps through the waits Telegram asks for (up to an hour, like Telethon's
    /// `flood_sleep_threshold`) instead of failing.
    async fn call(&self, request: Value) -> Result<Value> {
        let mut tries = 0;
        loop {
            let error = match self.transport.send(request.clone()).await {
                Ok(answer) => return Ok(answer),
                Err(error) => error,
            };
            match error.code().and_then(retry_after).filter(|seconds| *seconds <= FLOOD_LIMIT) {
                Some(seconds) if tries < FLOOD_TRIES => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_secs(seconds)).await;
                }
                _ => return Err(error),
            }
        }
    }

    /// Brings the account's chats (the archive too, up to `MAX_CHATS` each) into TDLib's memory.
    async fn load_chat_lists(&self) -> Result<()> {
        for list in CHAT_LISTS {
            let list = json!({"@type": list});
            // Each loadChats brings up to 100 more; 404 says all are there.
            for _ in 0..=MAX_CHATS / PAGE {
                match self.call(json!({"@type": "loadChats", "chat_list": list, "limit": PAGE})).await {
                    Err(Error::Telegram { code: 404, .. }) => break,
                    other => other.map(|_| ())?,
                }
            }
        }
        Ok(())
    }

    /// Makes TDLib load a chat, once: it answers only for chats it knows.
    async fn ensure(&self, chat_id: i64) -> Result<()> {
        if self.loaded.lock().map_err(poisoned)?.contains(&chat_id) {
            return Ok(());
        }
        // A user's number is also the id of the private chat with them, which may be new to this session.
        let request = if chat_id > 0 { json!({"@type": "createPrivateChat", "user_id": chat_id, "force": false}) } else { json!({"@type": "getChat", "chat_id": chat_id}) };
        match self.call(request.clone()).await {
            // A new TDLib database knows a group only after its chat lists are loaded.
            Err(error) if error.code() == Some("Chat not found") => {
                self.load_chat_lists().await?;
                self.call(request).await?;
            }
            other => other.map(|_| ())?,
        }
        self.loaded.lock().map_err(poisoned)?.insert(chat_id);
        Ok(())
    }
}

fn poisoned<T>(_: std::sync::PoisonError<T>) -> Error {
    Error::other("An earlier Telegram request crashed; restart the program.")
}

pub use start::library_version;
