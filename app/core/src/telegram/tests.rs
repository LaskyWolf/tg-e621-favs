//! The client against a fake TDLib: login steps, id conversion, paging, flood waits, downloads.

use super::transport::{Done, Reply};
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

type Handler = Box<dyn Fn(&Value, &broadcast::Sender<Value>) -> Result<Value> + Send + Sync>;

/// A scripted TDLib: knows the login steps itself, and leaves every other request to `extra`.
struct Fake {
    state: Mutex<String>,
    after_parameters: &'static str,
    after_code: &'static str,
    sent: Mutex<Vec<Value>>,
    updates: broadcast::Sender<Value>,
    extra: Handler,
}

fn ok() -> Result<Value> {
    Ok(json!({"@type": "ok"}))
}

fn refused(message: &str) -> Result<Value> {
    Err(Error::Telegram { code: 400, message: message.into() })
}

impl Fake {
    fn go(&self, state: &str) {
        *self.state.lock().unwrap() = state.to_string();
        let _ = self.updates.send(json!({"@type": "updateAuthorizationState", "authorization_state": {"@type": state, "password_hint": "pet"}}));
    }

    fn handle(&self, request: &Value) -> Result<Value> {
        let text = |key: &str| request[key].as_str().unwrap_or_default().to_string();
        match request["@type"].as_str().unwrap_or_default() {
            "getAuthorizationState" => Ok(json!({"@type": *self.state.lock().unwrap()})),
            "setTdlibParameters" => {
                self.go(self.after_parameters);
                ok()
            }
            "setAuthenticationPhoneNumber" if text("phone_number") == "+391234" => {
                self.go("authorizationStateWaitCode");
                ok()
            }
            "setAuthenticationPhoneNumber" => refused("PHONE_NUMBER_INVALID"),
            "checkAuthenticationCode" if text("code") == "12345" => {
                self.go(self.after_code);
                ok()
            }
            "checkAuthenticationCode" => refused("PHONE_CODE_INVALID"),
            "checkAuthenticationPassword" if text("password") == "hunter2 " => {
                self.go("authorizationStateReady");
                ok()
            }
            "checkAuthenticationPassword" => refused("PASSWORD_HASH_INVALID"),
            "logOut" | "close" => {
                self.go("authorizationStateClosed");
                ok()
            }
            _ => (self.extra)(request, &self.updates),
        }
    }
}

impl Transport for Fake {
    fn send(&self, request: Value) -> Reply<'_> {
        self.sent.lock().unwrap().push(request.clone());
        let answer = self.handle(&request);
        Box::pin(async move { answer })
    }

    fn updates(&self) -> broadcast::Receiver<Value> {
        self.updates.subscribe()
    }

    fn shutdown(&self) -> Done<'_> {
        Box::pin(async {})
    }
}

/// A client whose TDLib is a `Fake` starting at `first` (then at the phone step when restarted).
struct Rig {
    client: TelegramClient,
    fakes: Arc<Mutex<Vec<Arc<Fake>>>>,
}

impl Rig {
    async fn new(first: &'static str, after_code: &'static str, extra: impl Fn(&Value, &broadcast::Sender<Value>) -> Result<Value> + Send + Sync + Clone + 'static) -> Rig {
        let fakes: Arc<Mutex<Vec<Arc<Fake>>>> = Arc::default();
        let (made, list) = (AtomicUsize::new(0), fakes.clone());
        let connector: Connector = Arc::new(move || {
            let after_parameters = if made.fetch_add(1, Ordering::SeqCst) == 0 { first } else { "authorizationStateWaitPhoneNumber" };
            let (updates, _) = broadcast::channel(64);
            let fake = Arc::new(Fake {
                state: Mutex::new("authorizationStateWaitTdlibParameters".into()),
                after_parameters,
                after_code,
                sent: Mutex::default(),
                updates,
                extra: Box::new(extra.clone()),
            });
            list.lock().unwrap().push(fake.clone());
            Ok(fake as Arc<dyn Transport>)
        });
        let settings = Settings { api_id: 12345, api_hash: "hash".into(), directory: PathBuf::from("/nowhere"), key: "ab12".into() };
        Rig { client: TelegramClient::with(settings, connector).await.unwrap(), fakes }
    }

    fn sent(&self, index: usize) -> Vec<Value> {
        self.fakes.lock().unwrap()[index].sent.lock().unwrap().clone()
    }

    fn requests(&self, kind: &str) -> Vec<Value> {
        let newest = self.fakes.lock().unwrap().len() - 1;
        self.sent(newest).into_iter().filter(|request| request["@type"] == kind).collect()
    }
}

const READY: &str = "authorizationStateReady";
const PHONE: &str = "authorizationStateWaitPhoneNumber";
const CHAT: i64 = -1001;

fn nothing(request: &Value, _: &broadcast::Sender<Value>) -> Result<Value> {
    match request["@type"].as_str() {
        Some("getChat" | "createPrivateChat") => Ok(json!({"@type": "chat"})),
        other => panic!("unexpected request {other:?}"),
    }
}

fn text_message(plain: i64) -> Value {
    json!({"@type": "message", "id": plain << 20, "chat_id": CHAT, "date": 1_700_000_000, "content": {"@type": "messageText", "text": {"text": format!("m{plain}")}}})
}

#[tokio::test]
async fn start_gives_the_parameters_and_waits_for_the_phone_step() {
    let rig = Rig::new(PHONE, READY, nothing).await;
    assert_eq!(rig.client.login_state(), LoginState::Phone);
    let parameters = &rig.requests("setTdlibParameters")[0];
    assert_eq!((parameters["api_id"].clone(), parameters["api_hash"].as_str()), (json!(12345), Some("hash")));
    assert_eq!(parameters["database_encryption_key"], "ab12");
    assert_eq!(parameters["database_directory"], "/nowhere");
}

#[tokio::test]
async fn a_saved_login_goes_straight_to_ready() {
    let rig = Rig::new(READY, READY, nothing).await;
    assert_eq!(rig.client.login_state(), LoginState::Ready);
}

#[tokio::test]
async fn login_goes_phone_then_code_then_password() {
    let rig = Rig::new(PHONE, "authorizationStateWaitPassword", nothing).await;
    let client = &rig.client;
    assert!(client.send_phone("  ").await.unwrap_err().to_string().contains("Enter your phone number"));
    assert!(client.send_code("12345").await.unwrap_err().to_string().contains("not waiting for the code"));
    assert!(matches!(client.send_phone(" +391234 ").await.unwrap(), LoginState::Code { .. }));
    assert_eq!(rig.requests("setAuthenticationPhoneNumber")[0]["phone_number"], "+391234");

    let wrong = client.send_code("00000").await.unwrap_err();
    assert_eq!(wrong.to_string(), "That code is wrong. Check the Telegram app and try again.");
    assert!(matches!(client.login_state(), LoginState::Code { .. }));
    assert_eq!(client.send_code(" 12345 ").await.unwrap(), LoginState::Password { hint: "pet".into() });
    assert_eq!(rig.requests("checkAuthenticationCode").last().unwrap()["code"], "12345");

    assert_eq!(client.send_password("wrong").await.unwrap_err().to_string(), "That password is wrong.");
    assert_eq!(client.send_password("hunter2 ").await.unwrap(), LoginState::Ready);
    assert_eq!(rig.requests("checkAuthenticationPassword").last().unwrap()["password"], "hunter2 ");
}

#[tokio::test]
async fn a_number_without_an_account_says_so() {
    let rig = Rig::new(PHONE, "authorizationStateWaitRegistration", nothing).await;
    rig.client.send_phone("+391234").await.unwrap();
    let error = rig.client.send_code("12345").await.unwrap_err();
    assert!(error.to_string().contains("no Telegram account"), "{error}");
}

#[tokio::test]
async fn log_out_comes_back_to_the_phone_step_and_a_new_number_replaces_a_mistyped_one() {
    let mut rig = Rig::new(READY, READY, nothing).await;
    rig.client.log_out().await.unwrap();
    assert_eq!(rig.client.login_state(), LoginState::Phone);
    assert_eq!(rig.fakes.lock().unwrap().len(), 2);
    assert_eq!(rig.sent(0).last().unwrap()["@type"], "logOut");
    rig.client.send_phone("+391234").await.unwrap();
    assert!(matches!(rig.client.send_phone("+391234").await.unwrap(), LoginState::Code { .. })); // asked again from the code step
    assert_eq!(rig.sent(1).iter().filter(|sent| sent["@type"] == "setAuthenticationPhoneNumber").count(), 2);
}

#[tokio::test]
async fn account_is_a_name_or_a_fallback_and_is_asked_once() {
    let me = |first: &'static str| {
        move |request: &Value, _: &broadcast::Sender<Value>| match request["@type"].as_str() {
            Some("getMe") => Ok(json!({"@type": "user", "id": 100, "first_name": first, "last_name": ""})),
            _ => nothing(request, &broadcast::channel(1).0),
        }
    };
    let rig = Rig::new(READY, READY, me("Ada")).await;
    assert_eq!(rig.client.account().await.unwrap(), Account { id: 100, name: "Ada".into() });
    rig.client.account().await.unwrap();
    assert_eq!(rig.requests("getMe").len(), 1);
    let nameless = Rig::new(READY, READY, me("")).await;
    assert_eq!(nameless.client.account().await.unwrap().name, "your account");
}

#[tokio::test]
async fn a_wait_telegram_asks_for_is_slept_through_but_a_long_one_is_not() {
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = asked.clone();
    let rig = Rig::new(READY, READY, move |request: &Value, _: &broadcast::Sender<Value>| match request["@type"].as_str() {
        Some("getMe") if counter.fetch_add(1, Ordering::SeqCst) == 0 => refused("FLOOD_WAIT_0"),
        Some("getMe") => Ok(json!({"@type": "user", "id": 1, "first_name": "Ada", "last_name": "L"})),
        _ => refused("Too Many Requests: retry after 99999"),
    })
    .await;
    assert_eq!(rig.client.account().await.unwrap().name, "Ada L");
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    let error = rig.client.call(json!({"@type": "getMe2"})).await.unwrap_err();
    assert_eq!(rig.requests("getMe2").len(), 1);
    assert!(error.to_string().contains("99999 seconds"));
}

fn history_script(missing: &'static [i64]) -> impl Fn(&Value, &broadcast::Sender<Value>) -> Result<Value> + Send + Sync + Clone {
    move |request, updates| match request["@type"].as_str() {
        // As TDLib: newest first, from the first message at or below `from` (0: the newest), moved newer by a negative
        // offset. Gone messages are simply not there.
        Some("getChatHistory") => {
            let (from, offset, limit) = (request["from_message_id"].as_i64().unwrap(), request["offset"].as_i64().unwrap(), request["limit"].as_i64().unwrap());
            let newest_first: Vec<i64> = (1..=250).rev().filter(|id| !missing.contains(id)).collect();
            let at = if from == 0 { 0 } else { newest_first.iter().position(|id| id << 20 <= from).unwrap_or(newest_first.len()) as i64 };
            let start = (at + offset).max(0) as usize;
            let page: Vec<Value> = newest_first.iter().skip(start).take(limit as usize).map(|id| text_message(*id)).collect();
            Ok(json!({"@type": "messages", "total_count": page.len(), "messages": page}))
        }
        Some("searchChatMessages") if request["filter"].is_null() => {
            Ok(json!({"@type": "foundChatMessages", "total_count": 250 - missing.len(), "messages": [text_message(250)], "next_from_message_id": 0}))
        }
        Some("getMessages") => {
            let wanted = request["message_ids"].as_array().unwrap();
            assert!(wanted.len() <= 100);
            let found: Vec<Value> = wanted.iter().map(|id| id.as_i64().unwrap() >> 20).map(|id| if missing.contains(&id) { Value::Null } else { text_message(id) }).collect();
            Ok(json!({"@type": "messages", "messages": found}))
        }
        _ => nothing(request, updates),
    }
}

async fn read_all(history: &mut History, client: &TelegramClient) -> Vec<i64> {
    let mut ids = Vec::new();
    loop {
        let page = history.next_page(client).await.unwrap();
        if page.is_empty() {
            return ids;
        }
        ids.extend(page.iter().map(|message| message.id));
    }
}

#[tokio::test]
async fn history_reads_forward_from_min_id_oldest_first_without_listing_first() {
    let rig = Rig::new(READY, READY, history_script(&[120])).await;
    let mut history = rig.client.history(CHAT, 100).await.unwrap();
    assert!(rig.requests("getChatHistory").is_empty(), "nothing is read before the first page");
    let first = history.next_page(&rig.client).await.unwrap();
    // 99 newer asked from 100, and 120 is gone: 101 to 200, oldest first, plain numbers, nothing at or below min_id
    let ids: Vec<i64> = first.iter().map(|message| message.id).collect();
    assert_eq!((ids.first(), ids.last(), ids.len()), (Some(&101), Some(&200), 99));
    assert!(!ids.contains(&120) && ids.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(read_all(&mut history, &rig.client).await, (201..=250).collect::<Vec<_>>());
    assert!(history.next_page(&rig.client).await.unwrap().is_empty());
    assert_eq!(first[0].text, "m101");
    assert_eq!(first[0].iso_date().as_deref(), Some("2023-11-14T22:13:20+00:00"));
}

#[tokio::test]
async fn history_from_the_start_and_of_an_up_to_date_position() {
    let rig = Rig::new(READY, READY, history_script(&[])).await;
    assert_eq!(read_all(&mut rig.client.history(CHAT, 0).await.unwrap(), &rig.client).await, (1..=250).collect::<Vec<_>>());
    assert!(read_all(&mut rig.client.history(CHAT, 250).await.unwrap(), &rig.client).await.is_empty());
}

#[tokio::test]
async fn the_whole_chat_is_counted_by_an_empty_search() {
    let rig = Rig::new(READY, READY, history_script(&[5])).await;
    assert_eq!(rig.client.message_count(CHAT, None).await.unwrap(), 249);
    assert!(rig.requests("getChatMessageCount").is_empty());
}

#[tokio::test]
async fn an_empty_answer_while_tdlib_loads_does_not_end_the_reading() {
    let empties = Arc::new(AtomicUsize::new(0));
    let script = history_script(&[]);
    let rig = Rig::new(READY, READY, {
        let empties = Arc::clone(&empties);
        move |request: &Value, updates: &broadcast::Sender<Value>| {
            if request["@type"] == "getChatHistory" && empties.fetch_add(1, Ordering::SeqCst) < 2 {
                return Ok(json!({"@type": "messages", "total_count": 0, "messages": []}));
            }
            script(request, updates)
        }
    })
    .await;
    assert_eq!(read_all(&mut rig.client.history(CHAT, 200).await.unwrap(), &rig.client).await, (201..=250).collect::<Vec<_>>());
}

#[tokio::test]
async fn messages_come_back_in_the_order_asked_with_none_for_gone_ones() {
    let rig = Rig::new(READY, READY, history_script(&[5])).await;
    let found = rig.client.messages(CHAT, &[9, 5, 2]).await.unwrap();
    assert_eq!(found.iter().map(|message| message.as_ref().map(|m| m.id)).collect::<Vec<_>>(), [Some(9), None, Some(2)]);
    assert_eq!(rig.requests("getMessages")[0]["message_ids"], json!([9 << 20, 5 << 20, 2 << 20]));
}

#[tokio::test]
async fn filtered_listing_pages_until_telegram_has_no_more() {
    let rig = Rig::new(READY, READY, |request: &Value, updates: &broadcast::Sender<Value>| match request["@type"].as_str() {
        Some("searchChatMessages") => {
            let (messages, next) = if request["from_message_id"] == 0 { (vec![9, 8], 8 << 20) } else { (vec![7], 0) };
            let messages: Vec<Value> = messages.into_iter().map(text_message).collect();
            Ok(json!({"@type": "foundChatMessages", "messages": messages, "next_from_message_id": next}))
        }
        Some("getChatMessageCount") => Ok(json!({"@type": "count", "count": 3})),
        _ => nothing(request, updates),
    })
    .await;
    let videos = rig.client.history_of(CHAT, Filter::Video).await.unwrap();
    assert_eq!(videos.total(), 3);
    assert_eq!(rig.requests("searchChatMessages")[0]["filter"]["@type"], "searchMessagesFilterVideo");
    assert_eq!(rig.client.message_count(CHAT, Some(Filter::Gif)).await.unwrap(), 3);
    assert_eq!(rig.requests("getChatMessageCount")[0]["filter"]["@type"], "searchMessagesFilterAnimation");
}

#[tokio::test]
async fn deleting_sends_tdlib_ids_for_everybody() {
    let rig = Rig::new(READY, READY, |request: &Value, updates: &broadcast::Sender<Value>| match request["@type"].as_str() {
        Some("deleteMessages") => ok(),
        _ => nothing(request, updates),
    })
    .await;
    rig.client.delete_messages(CHAT, &[5, 6]).await.unwrap();
    let request = &rig.requests("deleteMessages")[0];
    assert_eq!((request["message_ids"].clone(), request["revoke"].clone()), (json!([5 << 20, 6 << 20]), json!(true)));
}

#[tokio::test]
async fn a_reply_returns_the_number_telegram_gave_it_or_its_error() {
    let rig = Rig::new(READY, READY, |request: &Value, updates: &broadcast::Sender<Value>| match request["@type"].as_str() {
        Some("sendMessage") => {
            let failing = request["input_message_content"]["text"]["text"] == "fail";
            let update = if failing {
                json!({"@type": "updateMessageSendFailed", "old_message_id": 999, "error": {"code": 400, "message": "CHAT_WRITE_FORBIDDEN"}})
            } else {
                json!({"@type": "updateMessageSendSucceeded", "old_message_id": 999, "message": {"id": 42 << 20}})
            };
            updates.send(json!({"@type": "updateMessageSendSucceeded", "old_message_id": 1, "message": {"id": 1}})).unwrap(); // someone else's
            updates.send(update).unwrap();
            Ok(json!({"@type": "message", "id": 999}))
        }
        _ => nothing(request, updates),
    })
    .await;
    assert_eq!(rig.client.reply_to(CHAT, 7, "found").await.unwrap(), 42);
    assert_eq!(rig.requests("sendMessage")[0]["reply_to"]["message_id"], 7 << 20);
    let error = rig.client.reply_to(CHAT, 7, "fail").await.unwrap_err();
    assert_eq!(error.code(), Some("CHAT_WRITE_FORBIDDEN"));
}

#[tokio::test]
async fn chats_are_saved_first_then_channels_groups_and_people() {
    let rig = Rig::new(READY, READY, |request: &Value, updates: &broadcast::Sender<Value>| {
        let private = |user: i64| json!({"@type": "chatTypePrivate", "user_id": user});
        match request["@type"].as_str() {
            Some("getMe") => Ok(json!({"@type": "user", "id": 100, "first_name": "Ada", "last_name": ""})),
            Some("loadChats") if request["limit"] == 100 => Err(Error::Telegram { code: 404, message: "Not Found".into() }),
            Some("getChats") if request["chat_list"]["@type"] == "chatListMain" => Ok(json!({"@type": "chats", "chat_ids": [100, 5, -1001, -2, -1002, 7]})),
            Some("getChats") => Ok(json!({"@type": "chats", "chat_ids": [-1003, 5]})),
            Some("getChat") => {
                let (id, title) = (request["chat_id"].as_i64().unwrap(), format!("chat {}", request["chat_id"]));
                let kind = match id {
                    5 => private(5),
                    7 => json!({"@type": "chatTypeSecret"}),
                    -2 => json!({"@type": "chatTypeBasicGroup"}),
                    -1002 => json!({"@type": "chatTypeSupergroup", "is_channel": false}),
                    _ => json!({"@type": "chatTypeSupergroup", "is_channel": true}),
                };
                Ok(json!({"@type": "chat", "id": id, "title": if id == 5 { "" } else { &title }, "type": kind}))
            }
            _ => nothing(request, updates),
        }
    })
    .await;
    let chats = rig.client.chats().await.unwrap();
    let shown: Vec<(i64, &str, ChatKind)> = chats.iter().map(|chat| (chat.id, chat.name.as_str(), chat.kind)).collect();
    assert_eq!(shown, [(100, "Saved Messages", ChatKind::Saved), (-1001, "chat -1001", ChatKind::Channel), (-1003, "chat -1003", ChatKind::Channel),
                       (-2, "chat -2", ChatKind::Group), (-1002, "chat -1002", ChatKind::Group), (5, "(no name)", ChatKind::User)]);
}

fn scratch(name: &str, bytes: &[u8]) -> String {
    let path = std::env::temp_dir().join(format!("tg-test-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

#[tokio::test]
async fn downloads_read_the_file_then_remove_tdlibs_copy() {
    let path = scratch("media", b"0123456789");
    let rig = Rig::new(READY, READY, move |request: &Value, updates: &broadcast::Sender<Value>| match request["@type"].as_str() {
        Some("downloadFile") => Ok(json!({"@type": "file", "local": {"path": path}})),
        Some("deleteFile") => ok(),
        Some("getChat") if request["chat_id"] == CHAT => Ok(json!({"@type": "chat", "photo": {"big": {"id": 11}}})),
        Some("getChat") => Ok(json!({"@type": "chat", "photo": null})),
        _ => nothing(request, updates),
    })
    .await;
    let message = Message::from_json(&json!({"id": 1 << 20, "content": {"@type": "messageVideo", "video": {"mime_type": "video/mp4",
        "thumbnail": {"file": {"id": 4}}, "video": {"id": 3, "size": 10, "remote": {"unique_id": "u"}}}}})).unwrap();
    assert_eq!(rig.client.download_media(&message).await.unwrap().unwrap(), b"0123456789");
    assert_eq!(rig.client.download_range(&message, 2, 4).await.unwrap().unwrap(), b"2345");
    assert_eq!(rig.client.download_range(&message, 8, 100).await.unwrap().unwrap(), b"89");
    assert!(rig.client.download_thumbnail(&message).await.unwrap().is_some());
    assert_eq!(rig.requests("deleteFile")[0]["file_id"], 3);
    assert_eq!(rig.requests("downloadFile").last().unwrap()["file_id"], 4);
    let text = Message::from_json(&text_message(1)).unwrap();
    assert!(rig.client.download_media(&text).await.unwrap().is_none());
    assert!(rig.client.download_thumbnail(&text).await.unwrap().is_none());
    assert_eq!(rig.client.chat_photo(CHAT).await.unwrap().unwrap(), b"0123456789");
    assert_eq!(rig.requests("downloadFile").last().unwrap()["file_id"], 11);
    assert!(rig.client.chat_photo(-1002).await.unwrap().is_none());
}

#[tokio::test]
async fn a_picture_that_cannot_be_read_is_an_error_not_an_empty_picture() {
    let rig = Rig::new(READY, READY, |request: &Value, updates: &broadcast::Sender<Value>| match request["@type"].as_str() {
        Some("downloadFile") => Ok(json!({"@type": "file", "local": {"path": ""}})),
        Some("deleteFile") => ok(),
        _ => nothing(request, updates),
    })
    .await;
    let error = rig.client.fetch(3, 0, 0).await.unwrap_err();
    assert_eq!(error.to_string(), "Telegram did not give the file.");
}

#[tokio::test]
async fn the_database_key_is_made_once_and_kept_private() {
    let folder = std::env::temp_dir().join(format!("tg-test-{}-data", std::process::id()));
    let (directory, key_file) = (folder.join("telegram"), folder.join("telegram.key"));
    let key = prepare(&directory, &key_file).unwrap();
    assert_eq!(key.len(), 64);
    assert_eq!(prepare(&directory, &key_file).unwrap(), key);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(&directory).unwrap().permissions().mode() & 0o777, 0o700);
    }
    std::fs::remove_dir_all(folder).unwrap();
}

/// The one test that runs the real TDLib. It needs no account.
#[tokio::test]
async fn tdlib_answers_with_its_version() {
    assert!(library_version().await.unwrap().starts_with("1."));
}

#[tokio::test]
async fn a_saved_chat_opens_on_a_new_telegram_database() {
    // A new TDLib database knows no group until its chat lists are loaded: getChat answers "Chat not found" until then.
    let listed = Arc::new(AtomicUsize::new(0));
    let seen = listed.clone();
    let rig = Rig::new(READY, READY, move |request: &Value, updates: &broadcast::Sender<Value>| match request["@type"].as_str() {
        Some("loadChats") => {
            seen.fetch_add(1, Ordering::SeqCst);
            Err(Error::Telegram { code: 404, message: "Not Found".into() })
        }
        Some("getChat") if seen.load(Ordering::SeqCst) == 0 => Err(Error::Telegram { code: 400, message: "Chat not found".into() }),
        Some("getChat") => Ok(json!({"@type": "chat", "photo": null})),
        _ => nothing(request, updates),
    })
    .await;
    assert_eq!(rig.client.chat_photo(CHAT).await.unwrap(), None);
    assert_eq!(listed.load(Ordering::SeqCst), 2, "main list and archive");
}
