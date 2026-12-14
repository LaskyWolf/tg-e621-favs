//! The pictures and videos the cards show, from Telegram, e621, Fluffle and Fur Affinity.
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use super::Live;
use crate::chat;
use crate::furaffinity;
use crate::lookup::THUMB_SIDE;
use crate::pictures::{self, Kind};
use crate::services::LimitReached;
use crate::shared::{Limited, lock};
use crate::telegram::Message;

pub const FULL_SIDE: u32 = 1600;
/// After Fur Affinity fails to give a picture, the page's other Fur Affinity pictures fail at once for this long
/// instead of each waiting its turn to fail the same way.
const FA_IMAGE_PAUSE: Duration = Duration::from_secs(300);
const FA_IMAGE_DOWN: &str = "Fur Affinity isn't answering. Reload in a few minutes, or log in there again and restart.";
/// Where Fluffle keeps its thumbnails.
pub const FLUFFLE_CONTENT: &str = "https://content.fluffle.xyz";
/// Bytes of a video asked of Telegram at once.
const VIDEO_CHUNK: u64 = 1024 * 1024;
const CACHE_SIZE: usize = 500;

/// Why a picture can't be shown: `NotFound` for 404, `Unavailable` for 503. The text is the body of the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PictureError {
    NotFound(String),
    Unavailable(String),
    /// A Range outside the file; the text is the `Content-Range` header to send with the 416.
    RangeNotSatisfiable(String),
}

/// A picture to send: `bytes` of type `content_type`. Cache for a day (`Cache-Control: max-age=86400`).
#[derive(Debug, Clone)]
pub struct Image {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

/// A saved video or GIF. `status` is 200, or 206 with `content_range` for a part. `body` yields `length` bytes in all.
pub struct Video {
    pub status: u16,
    pub content_type: String,
    pub content_range: Option<String>,
    pub length: u64,
    pub body: BoxStream<'static, Result<Vec<u8>>>,
}

pub(crate) struct Caches {
    full: Limited<i64, Vec<u8>>,
    sent: Limited<i64, Arc<Vec<u8>>>,
    reading: HashMap<i64, Arc<OnceCell<Arc<Vec<u8>>>>>,
    e621: Limited<String, Image>,
    fluffle: Limited<String, Image>,
    fa_images: HashMap<String, Option<String>>,
    /// The moving file of each e621 post the viewer played, None for a still one.
    moving: HashMap<String, Option<crate::e621::Moving>>,
    fa_down_until: Option<Instant>,
    fa_turn: Arc<tokio::sync::Mutex<()>>,
}

impl Default for Caches {
    fn default() -> Self {
        Self {
            full: Limited::new(CACHE_SIZE),
            sent: Limited::new(100),
            reading: HashMap::new(),
            e621: Limited::new(CACHE_SIZE),
            fluffle: Limited::new(CACHE_SIZE),
            fa_images: HashMap::new(),
            moving: HashMap::new(),
            fa_down_until: None,
            fa_turn: Arc::default(),
        }
    }
}

fn jpeg(bytes: Vec<u8>) -> Image {
    Image { bytes, content_type: "image/jpeg".into() }
}

/// (start, stop) of the part of a file of `size` bytes that a `Range` header asks for; None for no header or one this
/// program doesn't understand, such as several ranges, which gets the whole file.
fn byte_range(header: &str, size: u64) -> Option<(u64, u64)> {
    let spec = header.strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (from, to) = spec.split_once('-')?;
    match (from.trim(), to.trim()) {
        ("", last) => {
            let last: u64 = last.parse().ok()?;
            Some((size.saturating_sub(last), size))
        }
        (first, "") => Some((first.parse().ok()?, size)),
        (first, last) => Some((first.parse().ok()?, last.parse::<u64>().ok()?.saturating_add(1).min(size))),
    }
}

impl Live {
    /// The picture of a Telegram message as it was sent, or the copy kept after it was deleted.
    async fn read_original(&self, message: i64) -> Result<Arc<Vec<u8>>, PictureError> {
        let kept = self.folder.kept.join(format!("{message}.jpg"));
        if let Ok(bytes) = std::fs::read(&kept) {
            return Ok(Arc::new(bytes));
        }
        let missing = || PictureError::NotFound("Telegram didn't send this picture.".into());
        let found = self.telegram.messages(self.chat, &[message]).await.map_err(|_| missing())?;
        let Some(found) = found.into_iter().next().flatten() else { return Err(PictureError::NotFound(String::new())) };
        let picture = chat::message_picture(&*self.telegram, &found).await.map_err(|_| missing())?;
        picture.map(Arc::new).ok_or_else(|| PictureError::NotFound(String::new()))
    }

    /// The message's picture, read once even when its small and large copies are asked for together.
    async fn original(&self, message: i64) -> Result<Arc<Vec<u8>>, PictureError> {
        let cell = {
            let mut caches = lock(&self.caches);
            if let Some(found) = caches.sent.get(&message) {
                return Ok(Arc::clone(found));
            }
            Arc::clone(caches.reading.entry(message).or_default())
        };
        let bytes = cell.get_or_try_init(|| self.read_original(message)).await.cloned()?;
        let mut caches = lock(&self.caches);
        caches.reading.remove(&message);
        caches.sent.insert(message, Arc::clone(&bytes));
        Ok(bytes)
    }

    async fn telegram_image(&self, message: i64, side: u32) -> Result<Vec<u8>, PictureError> {
        let original = self.original(message).await?;
        pictures::preview_later(original.to_vec(), side, Kind::Jpeg).await.map_err(|_| PictureError::NotFound("Telegram didn't send this picture.".into()))
    }

    /// A card's small picture: from memory, from disk, or else from Telegram, and then kept on disk.
    pub async fn thumb(&self, message: i64) -> Result<Image, PictureError> {
        let saved = self.folder.thumbs.join(format!("{message}.jpg"));
        if let Ok(bytes) = std::fs::read(&saved) {
            return Ok(jpeg(bytes));
        }
        let cached = lock(&self.services.thumbs).get(&message).cloned();
        let bytes = match cached {
            Some(bytes) => bytes,
            None => {
                let bytes = self.telegram_image(message, THUMB_SIDE).await?;
                lock(&self.services.thumbs).insert(message, bytes.clone());
                bytes
            }
        };
        self.save_thumb(&saved, &bytes);
        Ok(jpeg(bytes))
    }

    /// Keeps a card's small picture on disk. One that can't be written is asked of Telegram again later.
    fn save_thumb(&self, path: &std::path::Path, image: &[u8]) {
        let part = path.with_extension("part");
        let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&part, image)).and_then(|()| std::fs::rename(&part, path));
        if let Err(error) = written {
            eprintln!("[developer] could not keep the small picture of message {}: {error}", path.display());
        }
    }

    /// A card's large picture, 1600 pixels at most.
    pub async fn full(&self, message: i64) -> Result<Image, PictureError> {
        if let Some(bytes) = lock(&self.caches).full.get(&message).cloned() {
            return Ok(jpeg(bytes));
        }
        let bytes = self.telegram_image(message, FULL_SIDE).await?;
        lock(&self.caches).full.insert(message, bytes.clone());
        Ok(jpeg(bytes))
    }

    /// `{"text", "links"}` of a saved message; empty once the message was deleted there.
    pub async fn message_text(&self, message: i64) -> Result<Value, PictureError> {
        let found = self.telegram.messages(self.chat, &[message]).await.map_err(|_| PictureError::Unavailable("Telegram didn't send the message's text. Try again later.".into()))?;
        Ok(match found.into_iter().next().flatten() {
            Some(found) => {
                let mut links = found.links;
                let mut seen = std::collections::HashSet::new();
                links.retain(|link| seen.insert(link.clone()));
                json!({"text": found.text, "links": links})
            }
            None => json!({"text": "", "links": []}),
        })
    }

    /// A saved video or GIF, streamed from Telegram so the page can play it. `range` is the request's Range header:
    /// a part gets only what it asks for, so the player can jump ahead.
    pub async fn video(&self, message: i64, range: Option<&str>) -> Result<Video, PictureError> {
        let gone = || PictureError::NotFound(String::new());
        let found = self.telegram.messages(self.chat, &[message]).await.map_err(|_| gone())?;
        let found = found.into_iter().next().flatten().filter(Message::is_video).ok_or_else(gone)?;
        let file = found.file.clone().ok_or_else(gone)?;
        let size = file.size;
        let part = range.and_then(|header| byte_range(header, size));
        let (start, stop) = part.unwrap_or((0, size));
        if range.is_some() && part.is_some() && start >= stop {
            return Err(PictureError::RangeNotSatisfiable(format!("bytes */{size}")));
        }
        let telegram = Arc::clone(&self.telegram);
        let body = stream::unfold((start, telegram, found), move |(at, telegram, found)| async move {
            if at >= stop {
                return None;
            }
            let length = VIDEO_CHUNK.min(stop - at);
            let chunk = match telegram.download_range(&found, at, length).await {
                Ok(Some(bytes)) if !bytes.is_empty() => Ok(bytes),
                Ok(_) => return None,
                Err(error) => Err(error.into()),
            };
            let next = at + chunk.as_ref().map_or(stop, |bytes: &Vec<u8>| bytes.len() as u64);
            Some((chunk, (next, telegram, found)))
        })
        .boxed();
        let content_type = if file.mime_type.is_empty() { "video/mp4".to_owned() } else { file.mime_type };
        Ok(Video {
            status: if part.is_some() { 206 } else { 200 },
            content_type,
            content_range: part.map(|_| format!("bytes {start}-{}/{size}", stop - 1)),
            length: stop - start,
            body,
        })
    }

    /// The e621 post's small picture, or its large one.
    pub async fn e621_preview(&self, post: &str, large: bool) -> Result<Image, PictureError> {
        if post.is_empty() || !post.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(PictureError::NotFound(String::new()));
        }
        let down = || PictureError::Unavailable("e621 isn't answering. Reload the page later.".into());
        if lock(&self.previews).get(post).is_none() {
            let asked = [post.to_owned()];
            let found = self.services.e621.posts(&asked).await.map_err(|error| {
                if error.downcast_ref::<LimitReached>().is_none() {
                    eprintln!("[developer] e621 gave no preview of post {post}: {error:#}");
                }
                down()
            })?;
            self.remember_previews(&asked, &found);
        }
        let urls = lock(&self.previews).get(post).cloned().flatten().ok_or_else(|| PictureError::NotFound("Deleted from e621".into()))?;
        let url = if large { urls.large } else { urls.preview }.ok_or_else(|| PictureError::NotFound("e621 has no picture for this post".into()))?;
        if let Some(image) = lock(&self.caches).e621.get(&url).cloned() {
            return Ok(image);
        }
        // Fetched here rather than redirected: e621's image servers refuse a picture another site's page asks for
        // without a Referer, and the page sends none.
        let image = self.fetch_image(&url).await.map_err(|_| down())?;
        lock(&self.caches).e621.insert(url, image.clone());
        Ok(image)
    }

    /// The video or GIF of an e621 post, for the viewer to play beside yours; None for a still picture.
    pub async fn e621_moving(&self, post: &str) -> Result<Option<crate::e621::Moving>, PictureError> {
        if post.is_empty() || !post.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(PictureError::NotFound(String::new()));
        }
        if let Some(known) = lock(&self.caches).moving.get(post) {
            return Ok(known.clone());
        }
        let asked = [post.to_owned()];
        let found = self.services.e621.posts(&asked).await.map_err(|error| {
            eprintln!("[developer] e621 gave no file of post {post}: {error:#}");
            PictureError::Unavailable("e621 isn't answering. Reload the page later.".into())
        })?;
        let moving = found.get(post).and_then(|files| files.moving.clone());
        lock(&self.caches).moving.insert(post.to_owned(), moving.clone());
        Ok(moving)
    }

    /// The GIF of an e621 post, fetched here: e621 lets only its own site read it, and the viewer reads it to play it
    /// in step with yours. Not kept, since a GIF can weigh tens of megabytes.
    pub async fn e621_gif(&self, post: &str) -> Result<Image, PictureError> {
        let Some(crate::e621::Moving::Gif { url, .. }) = self.e621_moving(post).await? else {
            return Err(PictureError::NotFound("This post is no GIF".into()));
        };
        self.fetch_image(&url).await.map_err(|_| PictureError::Unavailable("e621 isn't answering. Reload the page later.".into()))
    }

    async fn fetch_image(&self, url: &str) -> Result<Image> {
        let response = self.services.http.get(url).send().await?.error_for_status()?;
        let content_type = response.headers().get("content-type").and_then(|value| value.to_str().ok()).unwrap_or("image/jpeg").split(';').next().unwrap_or("image/jpeg").trim().to_owned();
        Ok(Image { bytes: response.bytes().await?.to_vec(), content_type })
    }

    /// A Fluffle thumbnail, fetched here so the browser's blockers can't stop it. Only Fluffle's own host.
    pub async fn fluffle_thumb(&self, path: &str) -> Result<Image, PictureError> {
        let plain = !path.is_empty() && path.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'/' | b'.' | b'-'));
        if !plain || path.contains("..") {
            return Err(PictureError::NotFound(String::new()));
        }
        if let Some(image) = lock(&self.caches).fluffle.get(&path.to_owned()).cloned() {
            return Ok(image);
        }
        let image = self.fetch_image(&format!("{}/{path}", self.fluffle_content)).await.map_err(|_| PictureError::NotFound(String::new()))?;
        lock(&self.caches).fluffle.insert(path.to_owned(), image.clone());
        Ok(image)
    }

    /// The address of a Fur Affinity submission's picture, which the route redirects to.
    pub async fn fa_image(&self, post: &str) -> Result<String, PictureError> {
        if post.is_empty() || !post.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(PictureError::NotFound(String::new()));
        }
        let (Some(account), _) = self.fa() else {
            return Err(PictureError::NotFound("No Fur Affinity login. Log in there, then restart this program.".into()));
        };
        if !lock(&self.caches).fa_images.contains_key(post) {
            self.read_fa_image(&account, post).await?;
        }
        lock(&self.caches).fa_images.get(post).cloned().flatten().ok_or_else(|| PictureError::NotFound("Fur Affinity has no picture for this submission".into()))
    }

    async fn read_fa_image(&self, account: &furaffinity::Account, post: &str) -> Result<(), PictureError> {
        // One page at a time; those waiting see a failure at once.
        let turn = Arc::clone(&lock(&self.caches).fa_turn);
        let _turn = turn.lock().await;
        let down = || PictureError::Unavailable(FA_IMAGE_DOWN.into());
        {
            let caches = lock(&self.caches);
            if caches.fa_down_until.is_some_and(|until| Instant::now() < until) {
                return Err(down());
            }
            if caches.fa_images.contains_key(post) {
                return Ok(());
            }
        }
        match account.image_url(post).await {
            Ok(url) => {
                lock(&self.caches).fa_images.insert(post.to_owned(), url);
                Ok(())
            }
            Err(error) => {
                eprintln!("[developer] Fur Affinity gave no picture for post {post}: {error:#}");
                lock(&self.caches).fa_down_until = Some(Instant::now() + FA_IMAGE_PAUSE);
                Err(down())
            }
        }
    }
}
