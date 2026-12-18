//! The local web server of the page: the built web app, the welcome screen's steps (`Hub`), and the board's routes,
//! which act on the `Live` of the chat being checked.
mod board;
mod pictures;
mod windows;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Json;
use serde_json::{Map, Value};
use tower_http::services::ServeDir;

use crate::downloads::Selections;
use crate::hub::{self, Hub, HubError};
use crate::live::{Live, PictureError, Refusal};
use crate::settings;

pub use windows::{Browsers, open_in_browser};

/// What the page can open before a chat is chosen.
const OPEN_PATHS: [&str; 2] = ["/", "/fa-autofav.user.js"];
const OPEN_PREFIXES: [&str; 2] = ["/assets", "/api/hub"];
const USERSCRIPT: &str = include_str!("../../../fa-autofav.user.js");

#[derive(Clone)]
pub(crate) struct App {
    hub: Arc<Hub>,
    token: Arc<str>,
    port: u16,
    web_dist: Arc<PathBuf>,
    selections: Arc<Selections>,
}

impl App {
    pub(crate) fn new(hub: Arc<Hub>, token: &str, port: u16, web_dist: PathBuf) -> Self {
        Self { hub, token: token.into(), port, web_dist: Arc::new(web_dist), selections: Arc::default() }
    }

    /// The board of the open chat, or 409 on the welcome screen.
    fn live(&self) -> Result<Arc<Live>, Response> {
        self.hub.live().ok_or_else(|| (StatusCode::CONFLICT, "Sign in and choose a chat first.").into_response())
    }

    /// The end of the Fur Affinity addresses the program opens: tells the userscript where to report.
    fn tab(&self) -> String {
        format!("#tg-fav={}&port={}", self.token, self.port)
    }
}

/// Serves the page on `listener` until Ctrl+C, then stops the board and Telegram. `data_dir` holds config.json, the
/// Telegram login and every chat's files; `web_dist` is the built page (web/dist).
/// Serves until Ctrl+C or `stop`, then closes Telegram: TDLib must be closed before the process ends, or its C++ side
/// is torn down under the thread still reading from it.
pub async fn serve<B: Browsers>(
    listener: tokio::net::TcpListener,
    data_dir: PathBuf,
    web_dist: PathBuf,
    browsers: Arc<B>,
    stop: impl Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let port = listener.local_addr()?.port();
    let windows = Arc::new(windows::Shell(browsers));
    let hub = Arc::new(Hub::new(data_dir.clone(), crate::services::http_client()?, hub::tdlib(data_dir), windows, Arc::new(open_in_browser)));
    hub.load().await;
    let app = router(App::new(Arc::clone(&hub), &random_token()?, port, web_dist));
    let served = axum::serve(listener, app).with_graceful_shutdown(async {
        let ctrl_c = async {
            if let Err(error) = tokio::signal::ctrl_c().await {
                eprintln!("[developer] Ctrl+C can't stop the page: {error}");
                std::future::pending::<()>().await;
            }
        };
        tokio::select! { () = ctrl_c => {}, () = stop => {} }
    });
    let result = served.await;
    hub.close().await;
    Ok(result?)
}

fn random_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no random numbers: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(crate) fn router(app: App) -> Router {
    let assets = ServeDir::new(app.web_dist.join("assets"));
    Router::new()
        .route("/", get(index))
        .route("/fa-autofav.user.js", get(userscript))
        .route("/api/state", get(state))
        .merge(hub_routes())
        .merge(board::routes())
        .merge(pictures::routes())
        .nest_service("/assets", assets)
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

/// Same length and bytes, compared in constant time so the token can't be guessed a byte at a time.
fn same_token(sent: &[u8], token: &[u8]) -> bool {
    sent.len() == token.len() && sent.iter().zip(token).fold(0, |differ, (a, b)| differ | (a ^ b)) == 0
}

/// Only this computer's browser, through this page: blocks DNS rebinding and other sites posting to localhost, since
/// they can't read the token or send a custom header.
async fn guard(State(app): State<App>, request: Request, next: Next) -> Response {
    let host = request.headers().get(header::HOST).and_then(|host| host.to_str().ok()).unwrap_or_default();
    if host != format!("127.0.0.1:{}", app.port) && host != format!("localhost:{}", app.port) {
        return (StatusCode::FORBIDDEN, format!("Open the page at http://127.0.0.1:{}", app.port)).into_response();
    }
    let sent = request.headers().get("x-token").map(|token| token.as_bytes()).unwrap_or_default();
    if request.method() == Method::POST && !same_token(sent, app.token.as_bytes()) {
        return (StatusCode::FORBIDDEN, "Reload the page and try again.").into_response();
    }
    let path = request.uri().path();
    let open = OPEN_PATHS.contains(&path) || OPEN_PREFIXES.iter().any(|prefix| path.starts_with(prefix));
    if !open && app.hub.live().is_none() {
        return (StatusCode::CONFLICT, "Sign in and choose a chat first.").into_response();
    }
    next.run(request).await
}

async fn index(State(app): State<App>) -> Response {
    match std::fs::read_to_string(app.web_dist.join("index.html")) {
        Ok(page) => ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], page.replace("__TOKEN__", &app.token)).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "The page isn't built yet. Run: cd web && npm install && npm run build").into_response(),
    }
}

/// A .user.js address is what makes Violentmonkey offer to install it.
async fn userscript() -> Response {
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], USERSCRIPT).into_response()
}

async fn state(State(app): State<App>, Query(query): Query<Vec<(String, String)>>) -> Result<Response, Response> {
    let after = match query.iter().find(|(key, _)| key == "after") {
        None => 0,
        Some((_, after)) => after.parse::<i64>().map_err(|_| bad("after must be a number"))?,
    };
    let live = app.live()?;
    live.fill_fa_tabs(None); // the page asks often, so a silent Fur Affinity tab gives its place up in time
    Ok(Json(live.state(after)).into_response())
}

// --- what the page sends -----------------------------------------------------------------------------

fn bad(text: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, text.into()).into_response()
}

/// The JSON object a request sends, or 400.
fn object(body: &Bytes) -> Result<Map<String, Value>, Response> {
    settings::parse_body(body).map_err(bad)
}

/// A whole number of the page (not true or false, not 1.5).
fn whole(value: Option<&Value>) -> Option<i64> {
    value.filter(|value| settings::is_whole(value))?.as_i64()
}

/// A field as text, the way Python's `str()` read it from a form: numbers too, missing ones empty.
fn text(data: &Map<String, Value>, key: &str) -> String {
    match data.get(key) {
        None => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, self.text().to_owned()).into_response()
    }
}

impl IntoResponse for PictureError {
    fn into_response(self) -> Response {
        match self {
            PictureError::NotFound(text) if text.is_empty() => (StatusCode::NOT_FOUND, "404: Not Found").into_response(),
            PictureError::NotFound(text) => (StatusCode::NOT_FOUND, text).into_response(),
            PictureError::Unavailable(text) => (StatusCode::SERVICE_UNAVAILABLE, text).into_response(),
            PictureError::RangeNotSatisfiable(range) => (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, range)]).into_response(),
        }
    }
}

impl IntoResponse for HubError {
    fn into_response(self) -> Response {
        bad(self.0)
    }
}

// --- the welcome screen --------------------------------------------------------------------------------

fn hub_routes() -> Router<App> {
    Router::new()
        .route("/api/hub", get(hub_state))
        .route("/api/hub/chats", get(hub_chats))
        .route("/api/hub/colors", get(|| async { Json(settings::desktop_colors()) }))
        .route("/api/hub/chat/{id}/photo", get(chat_photo))
        .route("/api/hub/keys", post(hub_step))
        .route("/api/hub/bluesky", post(hub_step))
        .route("/api/hub/fa", post(hub_step))
        .route("/api/hub/x", post(hub_step))
        .route("/api/hub/likes", post(hub_step))
        .route("/api/hub/phone", post(hub_step))
        .route("/api/hub/code", post(hub_step))
        .route("/api/hub/code-again", post(hub_step))
        .route("/api/hub/qr", post(hub_step))
        .route("/api/hub/password", post(hub_step))
        .route("/api/hub/choose", post(hub_step))
        .route("/api/hub/activate", post(hub_step))
        .route("/api/hub/restart", post(start_over))
        .route("/api/hub/retry", post(retry))
        .route("/api/hub/logout", post(log_out))
}

async fn hub_state(State(app): State<App>) -> Json<Value> {
    app.hub.catch_up().await;
    Json(app.hub.state())
}

async fn hub_chats(State(app): State<App>) -> Response {
    match app.hub.chats().await {
        Ok(chats) => Json(chats).into_response(),
        Err(error) => {
            eprintln!("[developer] The chat list could not be read: {error}");
            (StatusCode::CONFLICT, "Sign in to Telegram first.").into_response()
        }
    }
}

async fn chat_photo(State(app): State<App>, Path(id): Path<String>) -> Response {
    let photo = match id.parse::<i64>() {
        Ok(chat) => app.hub.chat_photo(chat).await,
        Err(_) => None,
    };
    match photo {
        Some(photo) => ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "private, max-age=3600")], photo).into_response(),
        None => (StatusCode::NOT_FOUND, "404: Not Found").into_response(),
    }
}

/// One step of the welcome screen; the answer is the hub's new state, or the refusal as text.
async fn hub_step(State(app): State<App>, uri: axum::http::Uri, body: Bytes) -> Result<Json<Value>, Response> {
    let data = object(&body)?;
    let hub = &app.hub;
    let done = match uri.path().trim_start_matches("/api/hub/") {
        "keys" => {
            let field = |key| text(&data, key);
            hub.save_keys(&field("api_id"), &field("api_hash"), &field("e621_user"), &field("e621_key"), &field("saucenao_key")).await
        }
        "bluesky" => hub.connect_bluesky(&text(&data, "handle"), &text(&data, "password")).await,
        "fa" => hub.connect_fa().await,
        "x" => hub.connect_x().await,
        "likes" => hub.set_import_likes(data.get("on") == Some(&Value::Bool(true))),
        "phone" => hub.send_phone(&text(&data, "phone")).await,
        "code" => hub.send_code(&text(&data, "code")).await,
        "code-again" => hub.send_code_another_way().await,
        "qr" => hub.request_qr().await,
        "password" => hub.send_password(&text(&data, "password")).await,
        "choose" => {
            let ids = data.get("ids").and_then(Value::as_array).cloned().unwrap_or_default();
            let flag = |key| data.get(key) == Some(&Value::Bool(true));
            hub.choose(&ids, flag("delete_after"), flag("delete_skipped")).await
        }
        "activate" => hub.activate(data.get("id").unwrap_or(&Value::Null)).await,
        _ => return Err(StatusCode::NOT_FOUND.into_response()),
    };
    done.map_err(IntoResponse::into_response)?;
    Ok(Json(hub.state()))
}

async fn start_over(State(app): State<App>) -> Json<Value> {
    app.hub.start_over().await;
    Json(app.hub.state())
}

async fn retry(State(app): State<App>) -> Json<Value> {
    app.hub.retry().await;
    Json(app.hub.state())
}

async fn log_out(State(app): State<App>) -> Result<Json<Value>, Response> {
    app.hub.log_out().await.map_err(IntoResponse::into_response)?;
    Ok(Json(app.hub.state()))
}

/// The value of a header as text, for the routes that read one.
fn header_text(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}
