//! Posts you liked on Bluesky or X, checked like Telegram messages: each becomes a card with a number of its own.
use std::collections::VecDeque;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use sha1::{Digest, Sha1};

use crate::bluesky::{self, Account, LikedPost};

pub const SITES: [&str; 2] = ["bluesky", "x"];

/// The X window, which the program opens as a separate window signed in as you, so a test can replace it.
#[async_trait]
pub trait LikeWindow: Send + Sync {
    /// The numbers of the tweets on your Likes page, newest first, as the window scrolls it. Dropping the stream
    /// closes the window. An error is `furaffinity::Unavailable` with the reason.
    fn liked_tweets(&self) -> BoxStream<'static, Result<String>>;
    /// Likes or unlikes (`action` "like" or "unlike") a tweet; the window's answer: "liked", "already", "gone" or
    /// "unliked".
    async fn like(&self, tweet: &str, action: &str) -> Result<String>;
}

/// What liking or unliking a tweet in the X window did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LikeOutcome {
    /// The tweet does not exist (any more).
    Gone,
    Liked,
    Unliked,
    /// It was liked before the window opened.
    Already,
}

impl LikeOutcome {
    /// The window's answer as `LikeWindow::like` gives it.
    pub fn as_str(self) -> &'static str {
        match self {
            LikeOutcome::Gone => "gone",
            LikeOutcome::Liked => "liked",
            LikeOutcome::Unliked => "unliked",
            LikeOutcome::Already => "already",
        }
    }
}

/// A card number for a liked post: negative, so it never meets a Telegram message number, and the same post always
/// gets the same one (52 bits, which the page's numbers hold exactly).
pub fn like_number(link: &str) -> i64 {
    let digest = Sha1::digest(link.as_bytes());
    let mut seven = [0u8; 8];
    seven[1..].copy_from_slice(&digest[..7]);
    -((u64::from_be_bytes(seven) >> 4) as i64)
}

/// A date as Python's `datetime.isoformat()` wrote it, so old and new rows read alike.
pub fn iso(date: DateTime<Utc>) -> String {
    let format = if date.timestamp_subsec_micros() == 0 { SecondsFormat::Secs } else { SecondsFormat::Micros };
    date.to_rfc3339_opts(format, false)
}

/// A liked post in the shape the check reads a Telegram message: its link is the text, and the pictures Bluesky listed
/// (`images`) are downloaded by the check. A post without pictures makes no card.
#[derive(Debug, Clone, PartialEq)]
pub struct Liked {
    pub site: String,
    pub link: String,
    pub date: String,
    pub images: Vec<String>,
}

impl Liked {
    pub fn new(site: &str, link: &str, date: DateTime<Utc>, images: Vec<String>) -> Self {
        Self { site: site.to_owned(), link: link.to_owned(), date: iso(date), images }
    }

    pub fn id(&self) -> i64 {
        like_number(&self.link)
    }
}

struct BlueskyLikes {
    account: Arc<Account>,
    cursor: Option<String>,
    buffer: VecDeque<LikedPost>,
    finished: bool,
}

fn bluesky_likes(account: Arc<Account>) -> BoxStream<'static, Result<Liked>> {
    let start = BlueskyLikes { account, cursor: None, buffer: VecDeque::new(), finished: false };
    stream::unfold(start, |mut state| async move {
        loop {
            if let Some(post) = state.buffer.pop_front() {
                let date = post
                    .liked_at
                    .as_deref()
                    .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                    .map_or_else(Utc::now, |at| at.with_timezone(&Utc));
                return Some((Ok(Liked::new("bluesky", &post.link, date, post.images)), state));
            }
            if state.finished {
                return None;
            }
            match state.account.liked_page(state.cursor.as_deref()).await {
                Ok(page) => {
                    state.finished = page.cursor.is_none();
                    state.cursor = page.cursor;
                    state.buffer.extend(page.posts);
                }
                Err(error) => {
                    state.finished = true;
                    return Some((Err(error), state));
                }
            }
        }
    })
    .boxed()
}

/// The posts liked on `site`, newest first; an error is `Unavailable` when that account isn't connected.
pub fn liked_posts(site: &str, bluesky: Option<Arc<Account>>, window: &Arc<dyn LikeWindow>) -> BoxStream<'static, Result<Liked>> {
    if site == "bluesky" {
        return match bluesky {
            Some(account) => bluesky_likes(account),
            None => stream::once(async {
                Err(bluesky::Unavailable("Connect Bluesky from Accounts in the left column first.".into()).into())
            })
            .boxed(),
        };
    }
    let now = Utc::now();
    // X doesn't say when a like was made: the import's own time, in X's order, keeps the order.
    window
        .liked_tweets()
        .enumerate()
        .map(move |(place, tweet)| {
            let date = now - Duration::seconds(place as i64);
            tweet.map(|tweet| Liked::new("x", &format!("https://x.com/i/status/{tweet}"), date, vec![]))
        })
        .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_liked_post_always_gets_the_same_negative_number_that_the_page_can_hold() {
        let number = like_number("https://x.com/i/status/1");
        assert_eq!(number, like_number("https://x.com/i/status/1"));
        assert_ne!(number, like_number("https://x.com/i/status/2"));
        assert!(-(1i64 << 53) < number && number < 0);
    }

    #[test]
    fn the_number_matches_the_one_the_python_program_gave() {
        // int(hashlib.sha1(b"https://x.com/i/status/1").hexdigest()[:13], 16)
        let digest = Sha1::digest(b"https://x.com/i/status/1");
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(-like_number("https://x.com/i/status/1"), i64::from_str_radix(&hex[..13], 16).unwrap());
    }

    #[test]
    fn dates_are_written_like_pythons_isoformat() {
        let date = DateTime::parse_from_rfc3339("2024-05-01T12:34:56Z").unwrap().with_timezone(&Utc);
        assert_eq!(iso(date), "2024-05-01T12:34:56+00:00");
        let date = DateTime::parse_from_rfc3339("2024-05-01T12:34:56.5Z").unwrap().with_timezone(&Utc);
        assert_eq!(iso(date), "2024-05-01T12:34:56.500000+00:00");
    }
}
