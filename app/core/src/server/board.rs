//! The board's buttons: starting and stopping jobs, and the choices made on each card.
//! Each route checks what the page sent and calls the `Live` method of the same name.
use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Map, Value, json};

use super::{App, bad, object, whole};
use crate::live::{ChooseRequest, StartRequest, State as Board};
use crate::types::MatchState;

type Answer = Result<Json<Board>, Response>;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/find", get(find))
        .route("/api/rows", get(tab_rows))
        .route("/api/start", post(start))
        .route("/api/stop", post(stop))
        .route("/api/choose", post(choose))
        .route("/api/open-fa", post(open_fa))
        .route("/api/fa-done", post(|app: State<App>, body: Bytes| fa_mark(app, body, MatchState::Already)))
        .route("/api/fa-skip", post(|app: State<App>, body: Bytes| fa_mark(app, body, MatchState::Skipped)))
        .route("/api/fa-gone", post(|app: State<App>, body: Bytes| fa_mark(app, body, MatchState::Gone)))
        .route("/api/fa-favorite", post(fa_favorite))
        .route("/api/fa-stop", post(fa_stop))
        .route("/api/delete-duplicate", post(delete_duplicate))
        .route("/api/different", post(different))
        .route("/api/same", post(same))
        .route("/api/keep", post(keep))
        .route("/api/undo-delete", post(undo_delete))
        .route("/api/wrong", post(wrong))
        .route("/api/versions", get(versions))
        .route("/api/version", post(pick_version))
        .route("/api/delete-unmatched", post(delete_unmatched))
        .route("/api/like", post(like))
        .route("/api/show-in-telegram", post(show_in_telegram))
}

fn query<'a>(query: &'a [(String, String)], key: &str) -> &'a str {
    query.iter().find(|(name, _)| name == key).map_or("", |(_, value)| value)
}

/// Up to 50 cards whose message number, or one of whose post numbers, is ?q= (a leading # is fine).
async fn find(State(app): State<App>, Query(asked): Query<Vec<(String, String)>>) -> Result<Json<Value>, Response> {
    let rows = app.live()?.find(query(&asked, "q")).map_err(IntoResponse::into_response)?;
    Ok(Json(json!({"rows": rows})))
}

/// Every card with one of the outcomes in ?outcomes= (comma-separated), or every card for "all", oldest change first.
async fn tab_rows(State(app): State<App>, Query(asked): Query<Vec<(String, String)>>) -> Result<Json<Value>, Response> {
    Ok(Json(json!({"rows": app.live()?.rows_of_outcomes(query(&asked, "outcomes"))})))
}

async fn start(State(app): State<App>, body: Bytes) -> Answer {
    let request = StartRequest::from_body(&object(&body)?).map_err(IntoResponse::into_response)?;
    let live = app.live()?;
    let answer = live.start(&request);
    // The rule sent with auto-favoriting stays for the next start.
    if request.rule.is_some()
        && (request.auto || request.nuke)
        && let Err(error) = app.hub.keep_rule(&live.auto_rule())
    {
        live.notice(error.0);
    }
    answer.map(Json).map_err(IntoResponse::into_response)
}

/// Stops the check, or with {"auto": true} the auto-favoriting.
async fn stop(State(app): State<App>, body: Bytes) -> Answer {
    let auto = match object(&body)?.get("auto") {
        None => false,
        Some(Value::Bool(auto)) => *auto,
        Some(_) => return Err(bad("auto must be true or false.")),
    };
    Ok(Json(app.live()?.stop_job(auto).await))
}

async fn choose(State(app): State<App>, body: Bytes) -> Answer {
    let request = ChooseRequest::from_body(&object(&body)?).map_err(IntoResponse::into_response)?;
    app.live()?.choose(&request).await.map(Json).map_err(IntoResponse::into_response)
}

async fn open_fa(State(app): State<App>, body: Bytes) -> Answer {
    let data = object(&body)?;
    let count = match data.get("count") {
        None => 10,
        some => whole(some).ok_or_else(|| bad("count must be 1 to 20."))?,
    };
    app.live()?.open_fa(count, &app.tab()).map(Json).map_err(IntoResponse::into_response)
}

/// The Fur Affinity post numbers a request names: one as "post", or several as "posts".
fn fa_posts(data: &Map<String, Value>) -> Result<Vec<String>, Response> {
    let posts = match data.get("posts") {
        Some(posts) => posts.as_array().cloned().unwrap_or_else(|| vec![Value::Null]),
        None => vec![data.get("post").cloned().unwrap_or(Value::Null)],
    };
    posts
        .iter()
        .map(|post| post.as_str().filter(|post| !post.is_empty() && post.bytes().all(|byte| byte.is_ascii_digit())).map(str::to_owned))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| bad("post must be a Fur Affinity post number."))
}

/// What the browser script reports for a Fur Affinity post: favorited there, skipped, or gone from the site.
async fn fa_mark(State(app): State<App>, body: Bytes, state: MatchState) -> Answer {
    let posts = fa_posts(&object(&body)?)?;
    Ok(Json(app.live()?.fa_report(&posts, state).await))
}

async fn fa_favorite(State(app): State<App>, body: Bytes) -> Answer {
    let posts = fa_posts(&object(&body)?)?;
    Ok(Json(app.live()?.fa_favorite(&posts, &app.tab())))
}

async fn fa_stop(State(app): State<App>) -> Answer {
    Ok(Json(app.live()?.fa_stop()))
}

/// The card's message number, or 400 with `refusal`.
fn message(data: &Map<String, Value>, refusal: &str) -> Result<i64, Response> {
    whole(data.get("message")).ok_or_else(|| bad(refusal))
}

async fn delete_duplicate(State(app): State<App>, body: Bytes) -> Answer {
    let message = message(&object(&body)?, "Only a duplicate still in Telegram can be deleted here. Reload the page.")?;
    app.live()?.delete_duplicate(message).await.map(Json).map_err(IntoResponse::into_response)
}

const NOT_A_LOOK_ALIKE: &str = "Only a look-alike can be marked like that. Reload the page.";

async fn different(State(app): State<App>, body: Bytes) -> Answer {
    let message = message(&object(&body)?, NOT_A_LOOK_ALIKE)?;
    app.live()?.different(message).map(Json).map_err(IntoResponse::into_response)
}

async fn same(State(app): State<App>, body: Bytes) -> Answer {
    let message = message(&object(&body)?, NOT_A_LOOK_ALIKE)?;
    app.live()?.same(message).map(Json).map_err(IntoResponse::into_response)
}

/// Takes back the deletes from Telegram still waiting: their messages stay, their cards kept in Telegram.
async fn undo_delete(State(app): State<App>) -> Answer {
    Ok(Json(app.live()?.undo_delete()))
}

/// Keeps a card's message in Telegram ("kept": true), or puts the card back where it was ("kept": false).
async fn keep(State(app): State<App>, body: Bytes) -> Answer {
    const REFUSAL: &str = "Only a card still in Telegram can be kept. Reload the page.";
    let data = object(&body)?;
    let message = message(&data, REFUSAL)?;
    let kept = data.get("kept").and_then(Value::as_bool).ok_or_else(|| bad(REFUSAL))?;
    app.live()?.keep(message, kept).map(Json).map_err(IntoResponse::into_response)
}

/// The other e621 versions of the post a card found (?message=N), whose match you called wrong.
async fn versions(State(app): State<App>, Query(asked): Query<Vec<(String, String)>>) -> Result<Json<Value>, Response> {
    let message = query(&asked, "message").parse::<i64>().map_err(|_| bad("message must be a number.").into_response())?;
    let posts = app.live()?.versions(message).await.map_err(IntoResponse::into_response)?;
    Ok(Json(json!({"posts": posts})))
}

/// Makes the version you picked ("post") the card's match and favorites it.
async fn pick_version(State(app): State<App>, body: Bytes) -> Answer {
    const REFUSAL: &str = "That card isn't on the page any more. Reload the page.";
    let data = object(&body)?;
    let message = message(&data, REFUSAL)?;
    let post = data.get("post").and_then(Value::as_str).ok_or_else(|| bad(REFUSAL))?;
    app.live()?.pick_version(message, post).await.map(Json).map_err(IntoResponse::into_response)
}

/// Deletes the messages of a card whose e621 match you called wrong, favoriting nothing.
async fn delete_unmatched(State(app): State<App>, body: Bytes) -> Answer {
    let message = message(&object(&body)?, "That card isn't on the page any more. Reload the page.")?;
    app.live()?.delete_unmatched(message).await.map(Json).map_err(IntoResponse::into_response)
}

/// Says a card's match isn't your picture ("wrong": true), or is ("wrong": false); with "only": true, for that
/// message alone.
async fn wrong(State(app): State<App>, body: Bytes) -> Answer {
    const REFUSAL: &str = "That match isn't on this card any more. Reload the page.";
    let data = object(&body)?;
    let message = message(&data, REFUSAL)?;
    let wrong = data.get("wrong").and_then(Value::as_bool).ok_or_else(|| bad(REFUSAL))?;
    let post = data.get("post").and_then(Value::as_str).ok_or_else(|| bad(REFUSAL))?;
    let site = match data.get("site") {
        None | Some(Value::Null) => None,
        Some(Value::String(site)) => Some(site.clone()),
        Some(_) => return Err(bad(REFUSAL)),
    };
    let only = data.get("only") == Some(&Value::Bool(true));
    app.live()?.mark_wrong(message, post, site, wrong, only).await.map(Json).map_err(IntoResponse::into_response)
}

/// Likes ("liked": true) or unlikes a Bluesky post or tweet a card found, which "url" names.
async fn like(State(app): State<App>, body: Bytes) -> Answer {
    const REFUSAL: &str = "That post isn't on this card any more. Reload the page.";
    let data = object(&body)?;
    let message = message(&data, REFUSAL)?;
    let liked = data.get("liked").and_then(Value::as_bool).ok_or_else(|| bad(REFUSAL))?;
    let url = data.get("url").and_then(Value::as_str).ok_or_else(|| bad(REFUSAL))?;
    app.live()?.like(message, url, liked).await.map(Json).map_err(IntoResponse::into_response)
}

async fn show_in_telegram(State(app): State<App>, body: Bytes) -> Answer {
    let message = message(&object(&body)?, "message must be a message number.")?;
    app.live()?.show(message).await.map(Json).map_err(IntoResponse::into_response)
}
