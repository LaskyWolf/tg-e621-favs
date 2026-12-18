//! The data the page and the files share. Field names and values match web/src/api.ts and the lines of results.jsonl,
//! so a port reads and writes the same files as the Python program did.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchState {
    Favorited,
    WouldFavorite,
    Already,
    Skipped,
    Undone,
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Favorited,
    WouldFavorite,
    Already,
    Skipped,
    Undone,
    Gone,
    NoMatch,
    Failed,
    Twitter,
    Downloaded,
    Kept,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    Fluffle,
    Saucenao,
    Link,
    /// You picked this version of the picture with Find the right version.
    Chosen,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Match {
    pub post: String,
    pub via: Via,
    /// Fluffle: 0 to 1. SauceNAO: percent. Links: None.
    pub score: Option<f64>,
    pub trusted: bool,
    /// "furaffinity" for Fur Affinity posts; None means e621.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<MatchState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrong: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mine: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_score: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub views: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faves: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_favorites: Option<bool>,
    /// e621 has other versions of the drawing about as like the picture as this post: you tell which it is, and the
    /// card is never one of a group of copies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_versions: Option<bool>,
    /// For a video or GIF: how the post compares with it in length, shape and kind (see `versions::fit`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<Fit>,
}

/// How an e621 post compares with a video or GIF, without opening either: each is None when one side doesn't say.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Fit {
    /// Whether they last as long, within a second (Telegram counts whole seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<bool>,
    /// Whether they have the same shape: width to height, within a few percent, as copies of other sizes do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<bool>,
    /// Whether the post moves too: a video or GIF, not a still picture.
    pub moving: bool,
    /// How long the post lasts, to show beside the video's own length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
}

impl Fit {
    /// The post can't be this video: it is a still picture, or lasts or is shaped otherwise.
    pub fn fails(&self) -> bool {
        !self.moving || self.length == Some(false) || self.shape == Some(false)
    }

    /// Everything that can be told without opening them agrees.
    pub fn holds(&self) -> bool {
        self.moving && self.length == Some(true) && self.shape == Some(true)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tweet {
    pub url: String,
    pub via: Via,
    pub score: f64,
    pub trusted: bool,
    pub thumb: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub like: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Duplicate {
    pub of: i64,
    pub same: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
}

/// A card as the page shows it. Fields the page does not know stay in `extra`, so nothing is lost on a round trip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub seq: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liked_on: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<i64>,
    pub message: i64,
    pub date: Option<String>,
    pub apply: bool,
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<bool>,
    pub source: Option<String>,
    pub images: Vec<String>,
    pub matches: Vec<Match>,
    pub closest: Option<Match>,
    pub missed: i64,
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tweets: Option<Vec<Tweet>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicate: Option<Duplicate>,
    /// A video or GIF, whatever led to its post (see `outcomes::moving`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moving: Option<bool>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}
