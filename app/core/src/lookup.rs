//! What one message leads to: the posts it links, and where its pictures are found.
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use indexmap::IndexMap;
use reqwest::Client;

use crate::chat::{self, Telegram};
use crate::e621::E621Account;
use crate::furaffinity::fa_post_id;
use crate::likes::Liked;
use crate::links::{bsky_post, e621_post_id, tweet_id};
use crate::pictures::{self, Kind, PREVIEW_SIDE};
use crate::searches::{self, Fluffle, SauceNAO};
use crate::services::patiently;
use crate::shared::{Limited, lock};
use crate::socials::{Socials, TweetUnavailable};
use crate::telegram::{Kind as MessageKind, Message};
use crate::types::{Match, Tweet, Via};
use crate::e621;
use crate::versions::{self, Pick};

pub const THUMB_SIDE: u32 = 240;
/// More versions of a video than this, all as long and shaped as it, are left for you to tell apart: comparing
/// frames reads a part of each version from e621.
const MAX_VERSIONS_BY_FRAMES: usize = 6;

/// Small JPEGs of the Telegram pictures checked, so the page can show one without downloading it again.
pub type Thumbs = Arc<Mutex<Limited<i64, Vec<u8>>>>;

/// Fluffle's platform names, as people write them.
fn platform_name(platform: &str) -> &str {
    match platform {
        "furAffinity" => "Fur Affinity",
        "twitter" => "Twitter",
        "bluesky" => "Bluesky",
        "deviantArt" => "DeviantArt",
        "inkbunny" => "Inkbunny",
        "weasyl" => "Weasyl",
        "furryNetwork" => "Furry Network",
        other => other,
    }
}

/// What a lookup talks to.
pub struct Services {
    pub http: Client,
    pub socials: Socials,
    pub fluffle: Fluffle,
    pub sauce: SauceNAO,
    pub e621: E621Account,
    pub telegram: Arc<dyn Telegram>,
    pub thumbs: Thumbs,
}

/// Something to check: a Telegram message, or a post you liked on Bluesky or X.
#[derive(Debug, Clone)]
pub enum Item {
    Chat(Message),
    Liked(Liked),
}

impl Item {
    pub fn id(&self) -> i64 {
        match self {
            Item::Chat(message) => message.id,
            Item::Liked(liked) => liked.id(),
        }
    }

    pub fn date(&self) -> Option<String> {
        match self {
            Item::Chat(message) => message.iso_date(),
            Item::Liked(liked) => Some(liked.date.clone()),
        }
    }

    fn links(&self) -> Vec<String> {
        match self {
            Item::Chat(message) => message.links.clone(),
            Item::Liked(liked) => vec![liked.link.clone()],
        }
    }

    fn message(&self) -> Option<&Message> {
        match self {
            Item::Chat(message) => Some(message),
            Item::Liked(_) => None,
        }
    }

    fn is_video(&self) -> bool {
        self.message().is_some_and(Message::is_video)
    }
}

fn source_of(item: &Item, posts: &[String], tweets: &[String], fa_posts: &[String]) -> &'static str {
    if !tweets.is_empty() {
        return "tweet";
    }
    if !posts.is_empty() {
        return "e621 link";
    }
    if !fa_posts.is_empty() {
        return "furaffinity link";
    }
    match item {
        Item::Liked(liked) => if liked.site == "bluesky" { "bluesky" } else { "tweet" },
        Item::Chat(message) => match message.kind {
            MessageKind::LinkPreview => "link preview",
            MessageKind::Video => "video",
            MessageKind::Gif => "gif",
            MessageKind::Photo => "photo",
            _ => "image file",
        },
    }
}

/// The posts the links lead to, each once, in the order they come.
fn posts_in(urls: &[String], post_of: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut posts: Vec<String> = vec![];
    for post in urls.iter().filter_map(|url| post_of(url)) {
        if !posts.contains(&post) {
            posts.push(post);
        }
    }
    posts
}

/// Where a Fluffle or SauceNAO result found the image, for an image found nowhere else.
fn found_elsewhere(row: &searches::Row) -> Tweet {
    Tweet {
        url: row.url.clone(),
        via: row.via.unwrap_or(Via::Fluffle),
        score: row.distance,
        trusted: searches::fluffle_trusted(row),
        thumb: row.thumbnail.as_ref().and_then(|thumbnail| thumbnail.url.clone()),
        like: None,
    }
}

/// What a message leads to.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub source: &'static str,
    /// A video or GIF: only a frame of it was searched.
    pub moving: bool,
    /// How many seconds a video or GIF lasts, when Telegram says.
    pub seconds: Option<u32>,
    pub images: Vec<String>,
    pub matches: Vec<Match>,
    pub closest: Option<Match>,
    pub missed: i64,
    pub notes: Vec<String>,
    pub tweets: Vec<Tweet>,
    /// Telegram's number for the picture, the same in every message that forwards it.
    pub file: Option<String>,
    pub looks: Vec<String>,
}

struct Lookup<'a> {
    item: &'a Item,
    services: &'a Services,
    thumb: String,
    posts: Vec<String>,
    fa_posts: Vec<String>,
    tweets: Vec<String>,
    /// (url the page shows, image bytes)
    photos: Vec<(String, Vec<u8>)>,
    /// A video's preview picture, searched after the photos.
    still: Option<Vec<u8>>,
    /// Telegram made no preview, so the still is already a frame of the video.
    still_is_frame: bool,
    matches: Vec<Match>,
    notes: Vec<String>,
    missed: i64,
    closest: Option<Match>,
    /// Tweet number or Bluesky post → where the image is, for images found nowhere else.
    tweets_found: IndexMap<String, Tweet>,
}

impl<'a> Lookup<'a> {
    fn new(item: &'a Item, services: &'a Services) -> Self {
        let urls = item.links();
        let posts = posts_in(&urls, e621_post_id);
        let fa_posts = posts_in(&urls, fa_post_id);
        let tweets = posts_in(&urls, tweet_id);
        let link = |post: &String, site| {
            let mut found = searches::new_match(post.clone(), Via::Link, 0.0, true, site);
            found.score = None;
            found
        };
        let matches = posts.iter().map(|post| link(post, None)).chain(fa_posts.iter().map(|post| link(post, Some("furaffinity")))).collect();
        Self {
            item,
            services,
            thumb: format!("/thumb/{}", item.id()),
            posts,
            fa_posts,
            tweets,
            photos: vec![],
            still: None,
            still_is_frame: false,
            matches,
            notes: vec![],
            missed: 0,
            closest: None,
            tweets_found: IndexMap::new(),
        }
    }

    /// Reads the pictures to search; false when the message has neither an image nor a link we understand.
    async fn gather(&mut self) -> Result<bool> {
        let unread = self.read_tweets().await?;
        self.read_listed().await?;
        self.read_telegram_or_miss(unread).await?;
        if self.item.is_video() && self.no_links() {
            self.read_still().await?;
        }
        Ok(self.anything_to_search())
    }

    fn no_links(&self) -> bool {
        self.posts.is_empty() && self.fa_posts.is_empty() && self.tweets.is_empty()
    }

    fn anything_to_search(&self) -> bool {
        if matches!(self.item, Item::Liked(_)) && self.photos.is_empty() {
            return false;
        }
        !(self.no_links() && self.photos.is_empty() && self.still.is_none())
    }

    /// Reads Telegram's picture when it adds something; `unread` tweets it doesn't stand in for are missed.
    async fn read_telegram_or_miss(&mut self, unread: bool) -> Result<()> {
        if self.wants_telegram_picture(unread) {
            self.read_telegram_picture().await?;
            if unread {
                self.notes.push("used Telegram's preview instead".into());
            }
        } else if unread {
            self.missed += 1;
        }
        Ok(())
    }

    /// Downloads the pictures a liked post listed.
    async fn read_listed(&mut self) -> Result<()> {
        let Item::Liked(liked) = self.item else { return Ok(()) };
        for url in &liked.images {
            let http = &self.services.http;
            let response = patiently(|| http.get(url).send(), true, None).await?.error_for_status()?;
            self.photos.push((url.clone(), response.bytes().await?.to_vec()));
        }
        Ok(())
    }

    /// Adds the photos of the linked tweets; true when X didn't give some: refused, deleted, or only a video.
    async fn read_tweets(&mut self) -> Result<bool> {
        let mut unread = false;
        for tweet in &self.tweets {
            match self.services.socials.tweet_photos(tweet, None).await {
                Ok(found) => {
                    unread = unread || found.is_empty();
                    self.photos.extend(found.into_iter().map(|(url, content)| (format!("{}?name=small", url.split('?').next().unwrap_or(&url)), content)));
                }
                Err(error) if error.is::<TweetUnavailable>() => {
                    unread = true;
                    self.notes.push("X refused the tweet (private or age-restricted)".into());
                }
                Err(error) => return Err(error),
            }
        }
        Ok(unread)
    }

    fn wants_telegram_picture(&self, unread: bool) -> bool {
        let Some(message) = self.item.message().filter(|message| chat::is_image(message)) else { return false };
        // The preview of a link we already understand adds nothing, and can be a collage of its photos.
        // When X doesn't give the tweet's photos, Telegram's preview is the only copy of its image we can get.
        let is_preview = message.kind == MessageKind::LinkPreview;
        unread || !(is_preview && (!self.posts.is_empty() || !self.tweets.is_empty()))
    }

    async fn read_telegram_picture(&mut self) -> Result<()> {
        let Some(message) = self.item.message() else { return Ok(()) };
        let image = self.services.telegram.download_media(message).await?.ok_or_else(|| anyhow!("Telegram sent no picture for message {}", message.id))?;
        let small = pictures::preview_later(image.clone(), THUMB_SIDE, Kind::Jpeg).await?;
        lock(&self.services.thumbs).insert(message.id, small);
        self.photos.push((self.thumb.clone(), image));
        Ok(())
    }

    async fn read_still(&mut self) -> Result<()> {
        let Some(message) = self.item.message() else { return Ok(()) };
        let telegram = &self.services.telegram;
        self.still = telegram.download_thumbnail(message).await?.filter(|picture| !picture.is_empty());
        if self.still.is_none() {
            // no preview, as for a webm sent as a file: its middle frame stands in for it, the same at every check so
            // its look finds its copies
            self.still = telegram.video_frames(message, &[pictures::MIDDLE]).await?.into_iter().next().flatten();
            self.still_is_frame = self.still.is_some();
        }
        if let Some(still) = &self.still {
            let small = pictures::preview_later(still.clone(), THUMB_SIDE, Kind::Jpeg).await?;
            lock(&self.services.thumbs).insert(message.id, small);
        }
        Ok(())
    }

    async fn search_all(&mut self) -> Result<()> {
        let linked = !(self.posts.is_empty() && self.fa_posts.is_empty());
        for (url, image) in std::mem::take(&mut self.photos) {
            // Telegram's picture of a linked e621 or Fur Affinity post is that post: it is searched to find an
            // e621 copy of a Fur Affinity submission, but finding none leaves nothing missing.
            let last = !(url == self.thumb && linked);
            self.search(&image, last).await?;
            self.photos.push((url, image));
        }
        if let Some(still) = self.still.clone() {
            self.search_video(&still).await?;
        }
        if self.missed > 0
            && let Some(off) = self.services.sauce.off()
        {
            self.notes.push(format!("SauceNAO not used: {off}"));
        }
        Ok(())
    }

    async fn search_video(&mut self, still: &[u8]) -> Result<()> {
        if self.still_is_frame {
            self.search(still, true).await?;
            return Ok(());
        }
        // SauceNAO's daily searches go to one picture of a video, not two: the preview only goes to Fluffle.
        if self.search_with(still, false, false).await? {
            return Ok(());
        }
        // The preview is often a title card or a blurred first frame; a frame inside the video is likelier to
        // look like the post's own preview, and another one is tried on each Check again.
        let frame = match self.item.message() {
            Some(message) => self.services.telegram.video_frame(message).await?,
            None => None,
        };
        match frame {
            Some(frame) => {
                self.search(&frame, true).await?;
            }
            None => {
                self.notes.push("the video itself could not be searched (too big, or ffmpeg is missing)".into());
                self.search(still, true).await?;
            }
        }
        Ok(())
    }

    /// Searches one image; true when it led to a match. A miss is only counted when it is the `last` try.
    async fn search(&mut self, image: &[u8], last: bool) -> Result<bool> {
        self.search_with(image, last, true).await
    }

    /// `sauce`: whether SauceNAO may search it too when Fluffle has no trusted match.
    async fn search_with(&mut self, image: &[u8], last: bool, sauce: bool) -> Result<bool> {
        let small = pictures::preview_later(image.to_vec(), PREVIEW_SIDE, Kind::Png).await?;
        let sauce = sauce.then_some(&self.services.sauce);
        let (found, near, elsewhere) = searches::find_post(&self.services.http, &self.services.fluffle, sauce, &small).await?;
        if let Some(mut found) = found {
            if found.site.is_none() {
                if self.item.message().is_some_and(Message::is_moving) {
                    self.check_video(&mut found).await;
                } else {
                    self.check_version(image, &mut found).await;
                }
            }
            self.matches.push(found);
            return Ok(true);
        }
        // Not on e621: Fur Affinity is the next place to favorite it. A linked submission is already a match, and
        // the preview of a link Fur Affinity hides from guests is its logo.
        if self.posts.is_empty() && self.fa_posts.is_empty() {
            let fa = elsewhere.iter().find(|row| fa_post_id(&row.url).is_some()).and_then(searches::fa_match);
            if let Some(fa) = fa {
                self.matches.push(fa);
                return Ok(true);
            }
        }
        if last {
            self.miss(near, &elsewhere);
        }
        Ok(false)
    }

    /// Compares the picture with every version of the drawing e621 links to the post found, and takes the one it
    /// is when that is clear; otherwise the match waits for you. Anything that fails leaves the match as found.
    async fn check_version(&mut self, image: &[u8], found: &mut Match) {
        let Ok(family) = self.services.e621.family(&found.post).await else { return };
        let mut apart = vec![];
        for version in family {
            let Some(url) = version.preview else { continue };
            let Some(preview) = self.download(&url).await else { continue };
            if let Some(distance) = pictures::distance_later(image.to_vec(), preview).await {
                apart.push((version.post, distance));
            }
        }
        match versions::pick(&found.post, &apart) {
            Pick::Keep => {}
            Pick::Other(post) => {
                self.notes.push(format!("e621 has other versions of this drawing: #{post} is the one like your picture, not #{}", found.post));
                found.post = post;
                found.thumb = None;
            }
            Pick::Unsure => {
                self.notes.push("e621 has other versions of this drawing very like your picture: check this is the right one".into());
                found.trusted = false;
                found.close_versions = Some(true);
            }
        }
    }

    /// For a video or GIF: compares the post found, and the other versions e621 links to it, with the message by
    /// length, shape and kind, then by frames when more than one fits. A post that can't be it isn't trusted, and one
    /// clearly nearer takes its place. Anything that fails leaves the match as found.
    async fn check_video(&mut self, found: &mut Match) {
        let Some(message) = self.item.message() else { return };
        let Some(file) = message.file.clone() else { return };
        let fit_of = |motion: &e621::Motion| versions::fit(file.duration, file.width, file.height, motion);
        let Ok(Some(post)) = self.services.e621.post(&found.post).await else { return };
        let fit = fit_of(&e621::motion_of(&post));
        let family = self.services.e621.family(&found.post).await.unwrap_or_default();
        let fitting: Vec<&e621::Version> = family.iter().filter(|version| !fit_of(&version.motion).fails()).collect();
        found.fit = Some(fit.clone());
        let pick = match fitting.as_slice() {
            // e621 links no other version: the post found stands, unless it can't be the video
            _ if family.is_empty() => if fit.fails() { Pick::Unsure } else { Pick::Keep },
            [] => Pick::Unsure,
            [only] => if only.post == found.post { Pick::Keep } else { Pick::Other(only.post.clone()) },
            several if several.len() <= MAX_VERSIONS_BY_FRAMES => self.nearest_by_frames(message, found, several).await,
            _ => Pick::Unsure,
        };
        match pick {
            Pick::Keep => {}
            Pick::Other(other) => {
                self.notes.push(format!("e621 has other versions of this video: #{other} is the one like yours, not #{}", found.post));
                found.fit = family.iter().find(|version| version.post == other).map(|version| fit_of(&version.motion));
                found.post = other;
                found.thumb = None;
            }
            Pick::Unsure => {
                self.notes.push(match fit.fails() {
                    true if !fit.moving => "e621's post is a still picture, not a video: check it is the right one".into(),
                    true => "e621's post lasts or is shaped otherwise than your video: check it is the right one".to_owned(),
                    false => "e621 has other versions of this video very like yours: check this is the right one".to_owned(),
                });
                found.trusted = false;
                found.close_versions = Some(true);
            }
        }
    }

    /// The version whose frames are nearest the message's, at the same points of each (see `pictures::FRAME_POINTS`).
    /// The message's video is downloaded once; each version's frames are read from e621 without downloading it whole.
    async fn nearest_by_frames(&self, message: &Message, found: &Match, versions: &[&e621::Version]) -> Pick {
        let Ok(mine) = self.services.telegram.video_frames(message, &pictures::FRAME_POINTS).await else { return Pick::Unsure };
        if mine.iter().all(Option::is_none) {
            return Pick::Unsure;
        }
        let mut apart = vec![];
        for version in versions {
            let Some(url) = &version.motion.frames_from else { continue };
            let theirs = pictures::frames_at(std::ffi::OsStr::new(url), version.motion.seconds, &pictures::FRAME_POINTS).await;
            let mut distances = vec![];
            for (one, other) in mine.iter().zip(theirs) {
                if let (Some(one), Some(other)) = (one, other)
                    && let Some(distance) = pictures::distance_later(one.clone(), other).await
                {
                    distances.push(distance);
                }
            }
            if !distances.is_empty() {
                apart.push((version.post.clone(), distances.iter().sum::<f64>() / distances.len() as f64));
            }
        }
        versions::pick(&found.post, &apart)
    }

    async fn download(&self, url: &str) -> Option<Vec<u8>> {
        let response = self.services.http.get(url).send().await.ok()?.error_for_status().ok()?;
        Some(response.bytes().await.ok()?.to_vec())
    }

    fn miss(&mut self, near: Option<Match>, elsewhere: &[searches::Row]) {
        self.missed += 1;
        if self.closest.is_none() {
            self.closest = near;
        }
        if !elsewhere.is_empty() {
            let mut sites: Vec<&str> = vec![];
            for row in elsewhere {
                let name = platform_name(row.platform.as_deref().unwrap_or_default());
                if !sites.contains(&name) {
                    sites.push(name);
                }
            }
            let note = format!("Found on {}, not on e621", sites.join(", "));
            if !self.notes.contains(&note) {
                // each picture of a message missed may say the same
                self.notes.push(note);
            }
        }
        for row in elsewhere {
            let post = tweet_id(&row.url).or_else(|| bsky_post(&row.url).map(|(account, key)| format!("bsky:{account}/{key}")));
            if let Some(post) = post {
                self.tweets_found.entry(post).or_insert_with(|| found_elsewhere(row));
            }
        }
    }

    async fn result(self) -> Found {
        let mut searched: Vec<&Vec<u8>> = self.photos.iter().map(|(_, image)| image).collect();
        searched.extend(&self.still);
        let mut images: Vec<String> = self.photos.iter().map(|(url, _)| url.clone()).collect();
        if self.still.is_some() {
            images.push(self.thumb.clone());
        }
        // What tells a message holding a picture already saved in another one; see `duplicates::Links::alike`.
        let mut looks = vec![];
        for image in searched {
            looks.extend(pictures::look_later(image.clone()).await);
        }
        let mut matches: IndexMap<(Option<String>, String), Match> = IndexMap::new();
        for found in self.matches {
            matches.insert((found.site.clone(), found.post.clone()), found);
        }
        let file = if images.contains(&self.thumb) { self.item.message().and_then(|message| message.file_key.clone()) } else { None };
        Found {
            source: source_of(self.item, &self.posts, &self.tweets, &self.fa_posts),
            moving: self.item.message().is_some_and(Message::is_moving),
            seconds: self.item.message().filter(|message| message.is_moving()).and_then(|message| message.file.as_ref()).map(|file| file.duration).filter(|seconds| *seconds > 0),
            images,
            matches: matches.into_values().collect(),
            closest: self.closest,
            missed: self.missed,
            notes: self.notes,
            tweets: self.tweets_found.into_values().collect(),
            file,
            looks,
        }
    }
}

/// What an item leads to, or None when it has neither an image nor a link we understand. `services.thumbs` receives a
/// small JPEG of each Telegram image so the page can show it without downloading it again.
pub async fn look_up(item: &Item, services: &Services) -> Result<Option<Found>> {
    let mut found = Lookup::new(item, services);
    if !found.gather().await? {
        return Ok(None);
    }
    found.search_all().await?;
    Ok(Some(found.result().await))
}
