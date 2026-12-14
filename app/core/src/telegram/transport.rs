//! The only code that touches TDLib. Everything else talks to the `Transport` trait, so tests use a fake.
//!
//! TDLib's JSON interface: a request is an object with an "@type", and the answer carries back the "@extra" we put
//! in. Anything without an "@extra" is an update. int64 values are strings in the answers.

use super::error::Error;
// The link flags come from build.rs, but the crate must stay a dependency of the build; this marks it used.
use tdlib_rs as _;
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use tokio::sync::{broadcast, oneshot};

pub(super) type Reply<'a> = Pin<Box<dyn Future<Output = Result<Value, Error>> + Send + 'a>>;
pub(super) type Done<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// A running TDLib client.
pub(super) trait Transport: Send + Sync {
    /// Sends one request and waits for its answer. An answer of "@type" "error" is an `Err(Error::Telegram)`.
    fn send(&self, request: Value) -> Reply<'_>;
    /// The updates the client reacts to (see `WANTED`). Subscribe before the first request: a late subscriber misses what came earlier.
    fn updates(&self) -> broadcast::Receiver<Value>;
    /// Stops the thread that reads TDLib. Call it only once TDLib answered "close", or at the end of the program.
    fn shutdown(&self) -> Done<'_>;
}

/// The updates that leave the receiving thread; the rest of TDLib's stream (every chat's changes) is dropped there,
/// so a busy account cannot make the channel lag and lose a login step.
const WANTED: [&str; 4] = ["updateAuthorizationState", "updateConnectionState", "updateMessageSendSucceeded", "updateMessageSendFailed"];

pub(super) fn into_result(answer: Value) -> Result<Value, Error> {
    if answer["@type"] == "error" {
        let message = answer["message"].as_str().unwrap_or_default().to_string();
        return Err(Error::Telegram { code: answer["code"].as_i64().unwrap_or(0) as i32, message });
    }
    Ok(answer)
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

/// Hands one message of TDLib to whoever waits for it: an answer to its request, or a wanted update to the channel.
fn route(message: Value, pending: &Pending, updates: &broadcast::Sender<Value>) {
    if let Some(extra) = message["@extra"].as_u64() {
        let waiting = pending.lock().ok().and_then(|mut map| map.remove(&extra));
        if let Some(waiting) = waiting {
            let _ = waiting.send(message); // the request gave up (its future was dropped): nobody wants this answer
        }
    } else if message["@type"].as_str().is_some_and(|kind| WANTED.contains(&kind)) {
        let _ = updates.send(message); // no subscriber: nobody cares
    }
}

// TDLib's C interface, linked by the tdlib-rs build. The crate keeps these private, so they are declared here.
unsafe extern "C" {
    fn td_create_client_id() -> std::ffi::c_int;
    fn td_send(client_id: std::ffi::c_int, request: *const std::ffi::c_char);
    fn td_receive(timeout: std::ffi::c_double) -> *const std::ffi::c_char;
    fn td_execute(request: *const std::ffi::c_char) -> *const std::ffi::c_char;
}

/// TDLib's own log keeps errors only and goes to a file, not the terminal. Must run before the first client exists.
fn quiet_log(file: &std::path::Path) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let requests = [
            serde_json::json!({"@type": "setLogVerbosityLevel", "new_verbosity_level": 1}),
            serde_json::json!({"@type": "setLogStream", "log_stream": {"@type": "logStreamFile", "path": file, "max_file_size": 10_000_000, "redirect_stderr": false}}),
        ];
        for request in requests {
            if let Ok(request) = std::ffi::CString::new(request.to_string()) {
                // SAFETY: a valid C string; TDLib owns the returned pointer.
                unsafe { td_execute(request.as_ptr()) };
            }
        }
    });
}

/// TDLib itself. Only one may run at a time: each has a thread calling `td_receive`, which serves every client of the process.
pub(super) struct Tdlib {
    client_id: i32,
    next: AtomicU64,
    pending: Pending,
    updates: broadcast::Sender<Value>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Tdlib {
    pub(super) fn open(log_file: &std::path::Path) -> Arc<Tdlib> {
        quiet_log(log_file);
        let pending = Pending::default();
        let (updates, _) = broadcast::channel(256);
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (pending, updates, stop) = (pending.clone(), updates.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    // SAFETY: the pointer is valid until the next td_receive call of this thread.
                    let text = unsafe { td_receive(2.0).as_ref().map(|text| std::ffi::CStr::from_ptr(text).to_string_lossy().into_owned()) };
                    let Some(text) = text else { continue };
                    match serde_json::from_str(&text) {
                        Ok(message) => route(message, &pending, &updates),
                        Err(error) => eprintln!("[developer] TDLib sent something that is not JSON ({error})"),
                    }
                }
            })
        };
        // SAFETY: plain call; the id is only used with td_send.
        let client_id = unsafe { td_create_client_id() };
        Arc::new(Tdlib { client_id, next: AtomicU64::new(1), pending, updates, stop, thread: Mutex::new(Some(thread)) })
    }
}

impl Transport for Tdlib {
    fn send(&self, mut request: Value) -> Reply<'_> {
        Box::pin(async move {
            let extra = self.next.fetch_add(1, Ordering::Relaxed);
            request["@extra"] = extra.into();
            let text = std::ffi::CString::new(request.to_string()).map_err(|_| Error::other("A request held a zero byte."))?;
            let (answer, waiting) = oneshot::channel();
            self.pending.lock().map_err(|_| Error::other("TDLib's request list is broken."))?.insert(extra, answer);
            // SAFETY: a valid C string; TDLib copies it before td_send returns.
            unsafe { td_send(self.client_id, text.as_ptr()) };
            into_result(waiting.await.map_err(|_| Error::other("Telegram's library stopped before it answered."))?)
        })
    }

    fn updates(&self) -> broadcast::Receiver<Value> {
        self.updates.subscribe()
    }

    fn shutdown(&self) -> Done<'_> {
        Box::pin(async move {
            self.stop.store(true, Ordering::Release);
            let thread = self.thread.lock().ok().and_then(|mut slot| slot.take());
            if let Some(thread) = thread {
                // td_receive blocks for up to 2 seconds; join() would hold a runtime thread that long.
                let _ = tokio::task::spawn_blocking(move || thread.join()).await;
            }
            if let Ok(mut map) = self.pending.lock() {
                map.clear(); // requests still waiting get "stopped" instead of waiting for ever
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_go_to_their_request_and_only_wanted_updates_to_the_channel() {
        let pending = Pending::default();
        let (updates, mut seen) = broadcast::channel(8);
        let (answer, mut waiting) = oneshot::channel();
        pending.lock().unwrap().insert(7, answer);
        route(json!({"@type": "ok", "@extra": 7}), &pending, &updates);
        assert_eq!(waiting.try_recv().unwrap()["@type"], "ok");
        route(json!({"@type": "updateNewChat"}), &pending, &updates);
        route(json!({"@type": "updateAuthorizationState"}), &pending, &updates);
        route(json!({"@type": "ok", "@extra": 99}), &pending, &updates); // nobody waits for it
        assert_eq!(seen.try_recv().unwrap()["@type"], "updateAuthorizationState");
        assert!(seen.try_recv().is_err());
    }

    #[test]
    fn error_answers_become_errors() {
        let error = into_result(json!({"@type": "error", "code": 400, "message": "PHONE_CODE_INVALID"})).unwrap_err();
        assert_eq!(error, Error::Telegram { code: 400, message: "PHONE_CODE_INVALID".into() });
        assert!(into_result(json!({"@type": "ok"})).is_ok());
    }
}
