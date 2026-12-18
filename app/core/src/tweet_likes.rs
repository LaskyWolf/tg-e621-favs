//! Likes on the Bluesky posts and tweets a card found, the same check the e621 favorites get.
//! The rows and results.jsonl belong to the caller: what is kept goes through
//! the `record` callbacks, and the X window that likes a tweet is opened by the caller too.
use std::collections::HashMap;

use anyhow::Result;

use crate::bluesky::{self, Account, LikeState, Unavailable};
use crate::outcomes::{AUTO_MIN_LIKES, AutoRule};
use crate::socials::Socials;
use crate::types::{Row, Tweet};

/// What you know of each (message, post link)'s likes, kept for when a new check finds the tweets again.
#[derive(Debug, Default)]
pub struct TweetLikes {
    likes: HashMap<(i64, String), LikeState>,
}

impl TweetLikes {
    pub fn forget_likes(&mut self) {
        self.likes.clear();
    }

    pub fn set_like(&mut self, message: i64, url: &str, like: LikeState) {
        self.likes.insert((message, url.to_owned()), like);
    }

    /// A new check of the message finds its tweets again; they get back what you know of their likes.
    pub fn apply_likes(&self, row: &mut Row) {
        for tweet in row.tweets.iter_mut().flatten() {
            if let Some(like) = self.likes.get(&(row.message, tweet.url.clone())) {
                tweet.like = serde_json::to_value(like).ok();
            }
        }
    }
}

/// (message, tweet) of the Bluesky posts the automatic rule would like: a trusted, close match that other
/// people liked enough.
pub fn waiting_likes<'a>(rule: &AutoRule, rows: impl IntoIterator<Item = &'a Row>) -> Vec<(i64, Tweet)> {
    let liked = |tweet: &Tweet| tweet.like.as_ref().and_then(|like| like["liked"].as_bool()).unwrap_or(false);
    rows.into_iter()
        .filter(|row| row.kept != Some(true))
        .flat_map(|row| row.tweets.iter().flatten().map(move |tweet| (row.message, tweet)))
        .filter(|(_, tweet)| bluesky::post_link(&tweet.url).is_some() && tweet.trusted && tweet.score >= rule.similarity && !liked(tweet))
        .map(|(message, tweet)| (message, tweet.clone()))
        .collect()
}

/// Likes (or unlikes) the Bluesky post on a card; returns its new like state, None when the post is gone.
pub async fn like_bluesky(account: Option<&Account>, url: &str, liked: bool) -> Result<Option<LikeState>> {
    let (Some(account), Some(post)) = (account, bluesky::post_link(url)) else {
        return Err(Unavailable("Connect Bluesky first, with your handle and an app password.".into()).into());
    };
    if liked {
        account.like(&post).await?;
    } else {
        account.unlike(&post).await?;
    }
    Ok(account.state(&post).await?.map(|state| after_click(state, liked)))
}

/// Bluesky takes a few seconds to show a new like: read right after the click, it may still tell the old state. What
/// you just did is what counts, and the count moves by one if Bluesky hasn't caught up yet.
fn after_click(state: LikeState, liked: bool) -> LikeState {
    if state.liked == liked {
        return state;
    }
    LikeState { count: (state.count + if liked { 1 } else { -1 }).max(0), liked }
}

/// The like state of a tweet after the X window ran: `result` is what it reported ("gone", "unliked", ...).
pub async fn like_on_x(socials: &Socials, tweet: &str, result: &str) -> Result<LikeState> {
    if result == "gone" {
        return Err(Unavailable("X no longer has this post.".into()).into());
    }
    Ok(LikeState { count: socials.tweet_like_count(tweet).await?.unwrap_or(0), liked: result != "unliked" })
}

/// Reads the like count of each waiting Bluesky post and likes the ones the rule allows; returns how many.
/// `record(message, url, like)` is called for every post whose state was read.
pub async fn auto_like(account: Option<&Account>, waiting: &[(i64, Tweet)], mut record: impl FnMut(i64, &str, LikeState)) -> Result<usize> {
    let Some(account) = account else { return Ok(0) };
    let mut added = 0;
    for (message, tweet) in waiting {
        let Some(post) = bluesky::post_link(&tweet.url) else { continue };
        let Some(mut like) = account.state(&post).await? else { continue };
        if !like.liked && like.count >= AUTO_MIN_LIKES {
            account.like(&post).await?;
            like.liked = true;
            added += 1;
        }
        record(*message, &tweet.url, like);
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Outcome, Via};
    use serde_json::json;

    fn tweet(url: &str, trusted: bool, score: f64) -> Tweet {
        Tweet { url: url.into(), via: Via::Fluffle, score, trusted, thumb: None, like: None }
    }

    fn row(message: i64, kept: bool, tweets: Vec<Tweet>) -> Row {
        Row {
            seq: 1,
            liked_on: None,
            chosen: None,
            message,
            date: None,
            apply: false,
            outcome: Outcome::NoMatch,
            kept: kept.then_some(true),
            source: None,
            images: vec![],
            matches: vec![],
            closest: None,
            missed: 0,
            notes: vec![],
            tweets: Some(tweets),
            error: None,
            deleted: None,
            duplicate: None,
            moving: None,
            extra: Default::default(),
        }
    }

    const BSKY: &str = "https://bsky.app/profile/a/post/p";

    #[test]
    fn only_trusted_close_unliked_bluesky_posts_of_unkept_messages_wait() {
        let mut liked = tweet(BSKY, true, 1.0);
        liked.like = Some(json!({"count": 9, "liked": true}));
        let rows = [
            row(1, false, vec![tweet(BSKY, true, 1.0), tweet("https://x.com/a/status/5", true, 1.0), tweet(BSKY, false, 1.0), tweet(BSKY, true, 0.0), liked]),
            row(2, true, vec![tweet(BSKY, true, 1.0)]),
        ];
        let waiting = waiting_likes(&AutoRule::default(), &rows);
        assert_eq!(waiting.iter().map(|(message, tweet)| (*message, tweet.url.as_str())).collect::<Vec<_>>(), [(1, BSKY)]);
    }

    #[test]
    fn a_new_check_gets_back_what_you_know_of_the_likes() {
        let mut likes = TweetLikes::default();
        likes.set_like(1, BSKY, LikeState { count: 4, liked: true });
        let mut found = row(1, false, vec![tweet(BSKY, true, 1.0)]);
        likes.apply_likes(&mut found);
        assert_eq!(found.tweets.unwrap()[0].like, Some(json!({"count": 4, "liked": true})));
        likes.forget_likes();
        let mut again = row(1, false, vec![tweet(BSKY, true, 1.0)]);
        likes.apply_likes(&mut again);
        assert_eq!(again.tweets.unwrap()[0].like, None);
    }

    #[test]
    fn a_like_bluesky_has_not_shown_yet_still_counts() {
        assert_eq!(after_click(LikeState { count: 1929, liked: false }, true), LikeState { count: 1930, liked: true });
        assert_eq!(after_click(LikeState { count: 1930, liked: true }, true), LikeState { count: 1930, liked: true });
        assert_eq!(after_click(LikeState { count: 5, liked: true }, false), LikeState { count: 4, liked: false });
        assert_eq!(after_click(LikeState { count: 0, liked: true }, false), LikeState { count: 0, liked: false });
    }

    #[tokio::test]
    async fn liking_without_a_connected_account_says_what_to_do() {
        let error = like_bluesky(None, BSKY, true).await.unwrap_err();
        assert!(error.downcast_ref::<Unavailable>().unwrap().0.contains("Connect Bluesky"));
        assert_eq!(auto_like(None, &[], |_, _, _| {}).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn a_tweet_gone_from_x_cannot_be_liked() {
        let socials = Socials::new(reqwest::Client::new());
        assert!(like_on_x(&socials, "5", "gone").await.is_err());
    }
}
