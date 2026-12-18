//! What the engine asks of Telegram, behind a trait so a test can fake it; `Arc<TelegramClient>` is the real one.
//! Also the pictures of messages: the ones a card shows, and the copy kept of a message before it is deleted.
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result as AnyResult, anyhow};
use async_trait::async_trait;

use crate::pictures::{self, MAX_VIDEO_BYTES};
use crate::services::MAX_IMAGE_BYTES;
use crate::telegram::{self, Filter, History, Message, TelegramClient};

pub type Result<T> = std::result::Result<T, telegram::Error>;

/// Messages still to read, in the order they come.
#[async_trait]
pub trait Pages: Send {
    /// How many messages the list holds when known at once (videos, GIFs); 0 for a chat read forward.
    fn total(&self) -> usize;
    /// The next messages; empty once all were read.
    async fn next_page(&mut self) -> Result<Vec<Message>>;
}

#[async_trait]
pub trait Telegram: Send + Sync {
    /// The messages with these numbers, in the order asked; None for one Telegram no longer has.
    async fn messages(&self, chat: i64, ids: &[i64]) -> Result<Vec<Option<Message>>>;
    /// How many messages the chat holds, or how many match `filter`.
    async fn message_count(&self, chat: i64, filter: Option<Filter>) -> Result<i64>;
    /// The messages with a number above `min_id` (0: all), oldest first.
    async fn history(&self, chat: i64, min_id: i64) -> Result<Box<dyn Pages>>;
    /// The videos or GIFs of the chat, newest first.
    async fn history_of(&self, chat: i64, filter: Filter) -> Result<Box<dyn Pages>>;
    async fn delete_messages(&self, chat: i64, ids: &[i64]) -> Result<()>;
    /// Replies to a message and returns the number of the reply.
    async fn reply_to(&self, chat: i64, message: i64, text: &str) -> Result<i64>;
    async fn download_media(&self, message: &Message) -> Result<Option<Vec<u8>>>;
    /// Telegram's preview picture of a video; None when it made none.
    async fn download_thumbnail(&self, message: &Message) -> Result<Option<Vec<u8>>>;
    /// `length` bytes of the file from byte `start`, for a player that asks for a Range.
    async fn download_range(&self, message: &Message, start: u64, length: u64) -> Result<Option<Vec<u8>>>;

    /// JPEG bytes of a frame inside a video (see `pictures::video_frame`); None when it is too big or ffmpeg can't
    /// read it.
    async fn video_frame(&self, message: &Message) -> AnyResult<Option<Vec<u8>>> {
        with_video(self, message, |path, duration| async move { pictures::video_frame(&path, duration).await }).await.map(Option::flatten)
    }

    /// JPEG bytes of the frames at these shares of a video (see `pictures::frames_at`), the video downloaded once;
    /// empty when it is too big or can't be had.
    async fn video_frames(&self, message: &Message, shares: &[f64]) -> AnyResult<Vec<Option<Vec<u8>>>> {
        let shares = shares.to_vec();
        let frames = with_video(self, message, |path, duration| async move { pictures::frames_at(path.as_os_str(), duration, &shares).await }).await?;
        Ok(frames.unwrap_or_default())
    }
}

/// Runs `work` on the message's video saved in a folder of its own, with its length when Telegram knows it; None
/// when the video is too big or Telegram sent none.
async fn with_video<T, F, R>(telegram: &T, message: &Message, work: impl FnOnce(std::path::PathBuf, Option<f64>) -> F) -> AnyResult<Option<R>>
where
    T: Telegram + ?Sized,
    F: std::future::Future<Output = R>,
{
    let Some(file) = message.file.as_ref().filter(|file| file.size <= MAX_VIDEO_BYTES) else { return Ok(None) };
    let Some(video) = telegram.download_media(message).await? else { return Ok(None) };
    let folder = tempfile::tempdir()?;
    let path = folder.path().join(format!("video{}", file.ext()));
    std::fs::write(&path, video)?;
    let duration = Some(f64::from(file.duration)).filter(|seconds| *seconds > 0.0);
    Ok(Some(work(path, duration).await))
}

struct ClientPages {
    client: Arc<TelegramClient>,
    history: History,
}

#[async_trait]
impl Pages for ClientPages {
    fn total(&self) -> usize {
        self.history.total()
    }

    async fn next_page(&mut self) -> Result<Vec<Message>> {
        self.history.next_page(&self.client).await
    }
}

#[async_trait]
impl Telegram for Arc<TelegramClient> {
    async fn messages(&self, chat: i64, ids: &[i64]) -> Result<Vec<Option<Message>>> {
        TelegramClient::messages(self, chat, ids).await
    }

    async fn message_count(&self, chat: i64, filter: Option<Filter>) -> Result<i64> {
        TelegramClient::message_count(self, chat, filter).await
    }

    async fn history(&self, chat: i64, min_id: i64) -> Result<Box<dyn Pages>> {
        let history = TelegramClient::history(self, chat, min_id).await?;
        Ok(Box::new(ClientPages { client: Arc::clone(self), history }))
    }

    async fn history_of(&self, chat: i64, filter: Filter) -> Result<Box<dyn Pages>> {
        let history = TelegramClient::history_of(self, chat, filter).await?;
        Ok(Box::new(ClientPages { client: Arc::clone(self), history }))
    }

    async fn delete_messages(&self, chat: i64, ids: &[i64]) -> Result<()> {
        TelegramClient::delete_messages(self, chat, ids).await
    }

    async fn reply_to(&self, chat: i64, message: i64, text: &str) -> Result<i64> {
        TelegramClient::reply_to(self, chat, message, text).await
    }

    async fn download_media(&self, message: &Message) -> Result<Option<Vec<u8>>> {
        TelegramClient::download_media(self, message).await
    }

    async fn download_thumbnail(&self, message: &Message) -> Result<Option<Vec<u8>>> {
        TelegramClient::download_thumbnail(self, message).await
    }

    async fn download_range(&self, message: &Message, start: u64, length: u64) -> Result<Option<Vec<u8>>> {
        TelegramClient::download_range(self, message, start, length).await
    }
}

/// The real Telegram as the engine's trait object.
pub fn shared(client: Arc<TelegramClient>) -> Arc<dyn Telegram> {
    Arc::new(client)
}

/// An image file or photo small enough to download and search.
pub fn is_image(message: &Message) -> bool {
    message.is_image() && message.file.as_ref().is_some_and(|file| file.size <= MAX_IMAGE_BYTES as u64)
}

/// Whether Telegram stopped answering (a stopped library, a timeout, or a connection that was lost), which ends a job
/// at once: pressing the button again goes on from where it stopped.
pub fn lost_telegram(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        matches!(cause.downcast_ref::<telegram::Error>(), Some(telegram::Error::Other(_)))
            || cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
                use std::io::ErrorKind::*;
                matches!(io.kind(), ConnectionAborted | ConnectionRefused | ConnectionReset | NotConnected | BrokenPipe | TimedOut)
            })
    })
}

/// A video's preview picture or, when Telegram made none (a webm sent as a file, for example), a frame inside it. None when neither can be had.
pub async fn video_picture(telegram: &dyn Telegram, message: &Message) -> AnyResult<Option<Vec<u8>>> {
    match telegram.download_thumbnail(message).await? {
        Some(picture) if !picture.is_empty() => Ok(Some(picture)),
        _ => Ok(telegram.video_frames(message, &[pictures::MIDDLE]).await?.into_iter().next().flatten()),
    }
}

/// The message's picture: a video's picture (see `video_picture`), or the image itself. None without one.
pub async fn message_picture(telegram: &dyn Telegram, message: &Message) -> AnyResult<Option<Vec<u8>>> {
    if message.is_video() {
        return video_picture(telegram, message).await;
    }
    if is_image(message) {
        return Ok(telegram.download_media(message).await?);
    }
    Ok(None)
}

/// Deletes a message from Telegram, first keeping a copy of its picture in `kept` for its card and, for an image, the
/// original file in `kept/originals`. If a copy can't be kept, the error is returned and the message stays. An image
/// whose original is kept goes even when its card copy can't be made, so its card shows no picture. False when
/// Telegram no longer had it.
pub async fn clear_message(telegram: &dyn Telegram, chat: i64, number: i64, kept: &Path) -> AnyResult<bool> {
    clear_messages(telegram, chat, &[number], kept).await?.into_iter().next().map_or(Ok(false), |(_, result)| result)
}

/// `clear_message` for several messages, read and deleted with one request each: (number, its result) for each.
pub async fn clear_messages(telegram: &dyn Telegram, chat: i64, numbers: &[i64], kept: &Path) -> AnyResult<Vec<(i64, AnyResult<bool>)>> {
    let found = telegram.messages(chat, numbers).await?;
    let (mut results, mut going) = (vec![], vec![]);
    for (&number, message) in numbers.iter().zip(found) {
        let Some(message) = message else {
            results.push((number, Ok(false)));
            continue;
        };
        match keep_copy(telegram, &message, kept).await {
            Ok(()) => going.push(number),
            Err(error) => results.push((number, Err(error))),
        }
    }
    if !going.is_empty() {
        match telegram.delete_messages(chat, &going).await {
            Ok(()) => results.extend(going.into_iter().map(|number| (number, Ok(true)))),
            Err(error) => results.extend(going.into_iter().map(|number| (number, Err(anyhow!("{error}"))))),
        }
    }
    Ok(results)
}

async fn keep_copy(telegram: &dyn Telegram, message: &Message, kept: &Path) -> AnyResult<()> {
    if let Some(picture) = message_picture(telegram, message).await? {
        let ext = message.file.as_ref().map(|file| file.ext()).ok_or_else(|| anyhow!("message {} has no file", message.id))?;
        pictures::keep_picture(kept, message.id, picture, message.is_video(), &ext).await?;
    }
    Ok(())
}
