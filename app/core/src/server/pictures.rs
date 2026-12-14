//! The pictures and videos the cards show (backend/picture_routes.py) and the zip downloads (backend/downloads.py).
use axum::Json;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::json;
use tokio_util::io::ReaderStream;

use super::{App, bad, header_text, object};
use crate::downloads::{self, Downloads, TelegramFile, TelegramFiles, ZipKind};
use crate::live::{Image, Live, PictureError};

/// Bytes of a zip held between the writer and the download, so writing waits for a slow browser.
const ZIP_BUFFER: usize = 256 * 1024;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/thumb/{message}", get(thumb))
        .route("/text/{message}", get(message_text))
        .route("/full/{message}", get(full))
        .route("/video/{message}", get(video))
        .route("/e621/{post}", get(e621_preview))
        .route("/e621/{post}/moving", get(e621_moving))
        .route("/e621/{post}/gif", get(e621_gif))
        .route("/fa/{post}", get(fa_image))
        .route("/fluffle/{*path}", get(fluffle_thumb))
        .route("/api/zip-selection", post(zip_selection))
        .route("/twitter.zip", get(|app: State<App>, query: Query<Vec<(String, String)>>| zip(app, query, ZipKind::Twitter)))
        .route("/no-match.zip", get(|app: State<App>, query: Query<Vec<(String, String)>>| zip(app, query, ZipKind::NoMatch)))
}

/// The whole number in a part of the address, or 404 Not Found.
fn number(text: &str) -> Result<i64, Response> {
    text.parse().map_err(|_| PictureError::NotFound(String::new()).into_response())
}

fn image(found: Result<Image, PictureError>) -> Response {
    match found {
        Ok(image) => ([(header::CONTENT_TYPE, image.content_type), (header::CACHE_CONTROL, "max-age=86400".to_owned())], image.bytes).into_response(),
        Err(error) => error.into_response(),
    }
}

/// A card's small picture: from memory, from disk, or else from Telegram, and then kept on disk.
async fn thumb(State(app): State<App>, Path(message): Path<String>) -> Result<Response, Response> {
    let message = number(&message)?;
    Ok(image(app.live()?.thumb(message).await))
}

async fn full(State(app): State<App>, Path(message): Path<String>) -> Result<Response, Response> {
    let message = number(&message)?;
    Ok(image(app.live()?.full(message).await))
}

/// The text and links of a saved message, asked of Telegram; empty once the message was deleted there.
async fn message_text(State(app): State<App>, Path(message): Path<String>) -> Result<Response, Response> {
    let message = number(&message)?;
    Ok(match app.live()?.message_text(message).await {
        Ok(text) => Json(text).into_response(),
        Err(error) => error.into_response(),
    })
}

/// A saved video or GIF, streamed from Telegram so the page can play it. A Range request gets only the part asked
/// for, so the player can jump ahead. Telegram failing half-way cuts the connection: the player sees the end.
async fn video(State(app): State<App>, Path(message): Path<String>, headers: HeaderMap) -> Result<Response, Response> {
    let message = number(&message)?;
    let video = app.live()?.video(message, header_text(&headers, header::RANGE)).await.map_err(IntoResponse::into_response)?;
    let mut answer = Response::builder()
        .status(video.status)
        .header(header::CONTENT_TYPE, video.content_type)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, video.length);
    if let Some(range) = video.content_range {
        answer = answer.header(header::CONTENT_RANGE, range);
    }
    answer.body(Body::from_stream(video.body)).map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response())
}

async fn e621_preview(State(app): State<App>, Path(post): Path<String>, Query(query): Query<Vec<(String, String)>>) -> Result<Response, Response> {
    let large = query.iter().any(|(key, value)| key == "size" && value == "large");
    Ok(image(app.live()?.e621_preview(&post, large).await))
}

/// What an e621 post plays: `{"video": {"url"}}`, `{"gif": {"url", "seconds"}}`, or null for a still picture.
async fn e621_moving(State(app): State<App>, Path(post): Path<String>) -> Result<Response, Response> {
    Ok(match app.live()?.e621_moving(&post).await {
        Ok(moving) => Json(moving).into_response(),
        Err(error) => error.into_response(),
    })
}

async fn e621_gif(State(app): State<App>, Path(post): Path<String>) -> Result<Response, Response> {
    Ok(image(app.live()?.e621_gif(&post).await))
}

/// A Fluffle thumbnail, fetched here so the browser's blockers can't stop it.
async fn fluffle_thumb(State(app): State<App>, Path(path): Path<String>) -> Result<Response, Response> {
    Ok(image(app.live()?.fluffle_thumb(&path).await))
}

/// Sends the browser to the picture of a Fur Affinity submission.
async fn fa_image(State(app): State<App>, Path(post): Path<String>) -> Result<Response, Response> {
    let url = app.live()?.fa_image(&post).await.map_err(IntoResponse::into_response)?;
    Ok((StatusCode::FOUND, [(header::LOCATION, url)]).into_response())
}

// --- zips ----------------------------------------------------------------------------------------------

/// The messages to leave out of a download, kept under a token: a list that long can't go in an address.
async fn zip_selection(State(app): State<App>, body: Bytes) -> Result<Json<serde_json::Value>, Response> {
    let data = object(&body)?;
    let selection = app.selections.create(data.get("skip")).map_err(|refusal| bad(refusal.to_string()))?;
    Ok(Json(json!({"selection": selection})))
}

impl TelegramFiles for Live {
    async fn file(&self, message: i64, video_too: bool) -> anyhow::Result<Option<TelegramFile>> {
        let found = self.telegram.messages(self.chat, &[message]).await?.into_iter().next().flatten();
        let Some(found) = found.filter(|found| downloads::holds(Some(found), video_too)) else { return Ok(None) };
        let ext = found.file.as_ref().map(|file| file.ext()).filter(|ext| !ext.is_empty()).unwrap_or_else(|| ".jpg".into());
        Ok(self.telegram.download_media(&found).await?.map(|content| TelegramFile { ext, content }))
    }
}

/// Every row of the kind except the messages left out, as one zip sent while it is made. Only for a ?selection= the
/// page asked for with its token: a plain address could be opened by any other site, and the no-match zip marks
/// its rows downloaded once the whole zip was sent.
async fn zip(State(app): State<App>, Query(query): Query<Vec<(String, String)>>, kind: ZipKind) -> Result<Response, Response> {
    let token = query.iter().find(|(key, _)| key == "selection").map_or("", |(_, value)| value.as_str());
    let skip = app.selections.get(token).ok_or_else(|| bad("This selection is gone. Press Download again on the page."))?;
    let live = app.live()?;
    let rows: Vec<_> = downloads::rows_for(kind, live.board().rows.values(), &skip).into_iter().cloned().collect();
    let (mut writer, reader) = tokio::io::duplex(ZIP_BUFFER);
    tokio::spawn(async move {
        let rows: Vec<_> = rows.iter().collect();
        let downloads = Downloads { socials: &live.services.socials, telegram: &*live };
        match downloads::write_zip(&mut writer, kind, &rows, &downloads).await {
            Ok(downloaded) if kind.marks_downloaded() => downloaded.into_iter().for_each(|message| live.record_downloaded(message)),
            Ok(_) => {}
            Err(error) => eprintln!("[developer] {} stopped before it was whole: {error}", kind.file_name()),
        }
    });
    let disposition = format!("attachment; filename=\"{}\"", kind.file_name());
    Ok(([(header::CONTENT_TYPE, "application/zip".to_owned()), (header::CONTENT_DISPOSITION, disposition)], Body::from_stream(ReaderStream::new(reader))).into_response())
}
