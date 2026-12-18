//! What the board's buttons do: starting and stopping jobs, and the choices made on each card. Each method answers
//! what the matching route answers, or the `Refusal` the route turns into an HTTP error.
use std::fmt;

use serde_json::{Map, Value};

use super::{FA_TABS, Live, State};
use crate::bluesky::{self, LikeState};
use crate::checks::DEFAULT_WORKERS;
use crate::furaffinity;
use crate::jobs::Job;
use crate::likes::SITES;
use crate::links::tweet_id;
use crate::tweet_likes;
use crate::outcomes::moving as is_moving;
use crate::types::{Match, MatchState, Row};

use super::board::Site;


/// A request the board turns down. `status()` is the HTTP status of the route's answer, `text()` its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    BadRequest(String),
    NotFound(String),
    Conflict(String),
    BadGateway(String),
    Unavailable(String),
}

impl Refusal {
    pub fn status(&self) -> u16 {
        match self {
            Refusal::BadRequest(_) => 400,
            Refusal::NotFound(_) => 404,
            Refusal::Conflict(_) => 409,
            Refusal::BadGateway(_) => 502,
            Refusal::Unavailable(_) => 503,
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Refusal::BadRequest(text) | Refusal::NotFound(text) | Refusal::Conflict(text) | Refusal::BadGateway(text) | Refusal::Unavailable(text) => text,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.text())
    }
}

impl std::error::Error for Refusal {}

type Answer = Result<State, Refusal>;

fn bad(text: &str) -> Refusal {
    Refusal::BadRequest(text.to_owned())
}

/// The whole number a field holds; None for a decimal, a boolean or anything else.
fn whole(value: Option<&Value>) -> Option<i64> {
    value?.as_i64()
}

/// What `/api/start` asks for.
#[derive(Debug, Clone, Default)]
pub struct StartRequest {
    pub workers: usize,
    pub misses: bool,
    pub auto: bool,
    pub nuke: bool,
    pub videos: bool,
    pub clear: bool,
    pub everything: bool,
    /// "bluesky" or "x"
    pub likes: Option<String>,
    pub limit: Option<i64>,
    /// The automatic-favorite rule to use from now on, in the shape of the serialized `AutoRule`.
    pub rule: Option<Value>,
}

impl StartRequest {
    /// Checks the body of `/api/start`: workers 1 to 16 and the flags true or false.
    pub fn from_body(data: &Map<String, Value>) -> Result<Self, Refusal> {
        let workers = match data.get("workers") {
            None => DEFAULT_WORKERS as i64,
            Some(value) => whole(Some(value)).filter(|workers| (1..=16).contains(workers)).ok_or_else(|| bad("workers must be 1 to 16."))?,
        };
        let flag = |key: &str| match data.get(key) {
            None => Ok(false),
            Some(Value::Bool(value)) => Ok(*value),
            Some(_) => Err(bad("misses, auto, nuke, videos and clear must be true or false.")),
        };
        let (misses, auto, nuke, videos, clear) = (flag("misses")?, flag("auto")?, flag("nuke")?, flag("videos")?, flag("clear")?);
        Ok(Self {
            workers: workers as usize,
            misses,
            auto,
            nuke,
            videos,
            clear,
            everything: data.get("everything") == Some(&Value::Bool(true)),
            likes: data.get("likes").and_then(Value::as_str).filter(|site| SITES.contains(site)).map(str::to_owned),
            limit: match data.get("limit") {
                None | Some(Value::Null) => None,
                Some(value) => Some(whole(Some(value)).ok_or_else(|| bad("limit must be a whole number of 1 or more."))?),
            },
            rule: data.get("rule").cloned(),
        })
    }
}

/// What `/api/choose` asks for.
#[derive(Debug, Clone)]
pub struct ChooseRequest {
    pub message: i64,
    pub post: String,
    /// "favorite", "skip", "undo" or "done"
    pub action: String,
    /// The site tells an e621 and a Fur Affinity post with the same number apart; a page from before sends none.
    pub site: Site,
}

impl ChooseRequest {
    pub fn from_body(data: &Map<String, Value>) -> Result<Self, Refusal> {
        let site = match data.get("site") {
            None => Site::Any,
            Some(Value::Null) => Site::Is(None),
            Some(Value::String(site)) if site == "furaffinity" => Site::Is(Some(site.clone())),
            Some(_) => return Err(bad("site must be null or furaffinity.")),
        };
        let text = |key: &str| data.get(key).and_then(Value::as_str).map(str::to_owned);
        Ok(Self {
            message: whole(data.get("message")).ok_or_else(|| bad("That choice doesn't fit this match any more. Reload the page."))?,
            post: text("post").unwrap_or_default(),
            action: text("action").unwrap_or_default(),
            site,
        })
    }
}

/// The states a choice is allowed from.
fn allowed(action: &str) -> Option<&'static [MatchState]> {
    match action {
        "favorite" => Some(&[MatchState::WouldFavorite, MatchState::Skipped, MatchState::Undone]),
        "skip" | "done" => Some(&[MatchState::WouldFavorite]),
        "undo" => Some(&[MatchState::Favorited]),
        _ => None,
    }
}

fn match_in<'a>(row: Option<&'a Row>, post: &str, site: &Site) -> Option<&'a Match> {
    row?.matches.iter().find(|found| found.post == post && site.matches(found))
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

impl Live {
    // --- jobs --------------------------------------------------------------------------------------

    /// Starts the check, or the auto-favoriting, that `/api/start` asked for.
    pub fn start(self: &std::sync::Arc<Self>, request: &StartRequest) -> Answer {
        let workers = request.workers;
        if request.auto || request.nuke {
            self.start_auto_job(request)?;
            return Ok(self.answer());
        }
        let (job, text) = self.job_of(request)?;
        self.set_workers(workers);
        self.start_task(job)?;
        self.notice(text.replace("{workers}", &workers.to_string()));
        Ok(self.answer())
    }

    fn start_auto_job(self: &std::sync::Arc<Self>, request: &StartRequest) -> Result<(), Refusal> {
        if let Some(rule) = &request.rule {
            self.set_auto_rule(rule).map_err(Refusal::BadRequest)?;
        }
        self.start_auto(request.nuke)?;
        self.notice(if request.nuke { "Favoriting every waiting match." } else { "Auto-favoriting the waiting matches." });
        Ok(())
    }

    /// The job /api/start asked for, and the notice that announces it ({workers} is filled in).
    fn job_of(&self, request: &StartRequest) -> Result<(Job, String), Refusal> {
        if request.clear {
            if !self.delete_after() {
                return Err(Refusal::Conflict("Turn on deleting from Telegram in Choose chats first.".into()));
            }
            let limit = match request.limit {
                Some(limit) if limit < 1 => return Err(bad("limit must be a whole number of 1 or more.")),
                limit => limit.map(|limit| limit as usize),
            };
            let waiting = self.board().leftover().len();
            let count = limit.map_or(waiting, |limit| limit.min(waiting));
            return Ok((Job::Clear(limit), format!("Deleting {} from Telegram.", plural(count, "message", "messages"))));
        }
        Ok(if request.everything {
            let likes = SITES.iter().any(|site| self.likes_connected(site));
            (Job::Everything, if likes { "Started checking the chat and your likes with {workers} at once." } else { "Started checking the chat with {workers} at once." }.into())
        } else if let Some(site) = &request.likes {
            (Job::Likes(site.clone()), format!("Checking your {site} likes with {{workers}} at once."))
        } else if request.videos {
            (Job::Videos, "Checking the saved videos with {workers} at once.".into())
        } else if request.misses {
            let misses = self.board().counts().no_match;
            (Job::Recheck, format!("Checking {misses} misses again with {{workers}} at once."))
        } else {
            (Job::Check, "Started checking with {workers} at once.".into())
        })
    }

    /// Stops the check, or with `auto` the auto-favoriting.
    pub async fn stop_job(&self, auto: bool) -> State {
        self.stop(auto).await;
        self.answer()
    }

    // --- cards -------------------------------------------------------------------------------------

    /// Up to 50 cards whose message number, or one of whose post numbers, is `query` (a leading # is fine).
    pub fn find(&self, query: &str) -> Result<Vec<Row>, Refusal> {
        let wanted = query.trim().trim_start_matches('#');
        if wanted.is_empty() || !wanted.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(bad("Search for a number, like #123456."));
        }
        let board = self.board();
        Ok(board
            .rows
            .iter()
            .filter(|(message, row)| message.to_string() == wanted || row.matches.iter().any(|found| found.post == wanted))
            .take(50)
            .map(|(_, row)| row.clone())
            .collect())
    }

    /// Every card with one of the outcomes of `outcomes` (comma-separated, snake_case), or every card for "all",
    /// oldest change first.
    pub fn rows_of_outcomes(&self, outcomes: &str) -> Vec<Row> {
        let wanted: Vec<&str> = outcomes.split(',').collect();
        let board = self.board();
        let mut rows: Vec<Row> = board
            .rows
            .values()
            .filter(|row| wanted.contains(&"all") || serde_json::to_value(row.outcome).ok().and_then(|value| value.as_str().map(|name| wanted.contains(&name))) == Some(true))
            .cloned()
            .collect();
        rows.sort_by_key(|row| row.seq);
        rows
    }

    /// Replies to the message in Telegram so the quote can be tapped there.
    pub async fn show(&self, message: i64) -> Answer {
        self.show_in_telegram(message).await?;
        Ok(self.answer())
    }

    /// Deletes from Telegram a message whose picture an older message holds; its card keeps a copy.
    pub async fn delete_duplicate(&self, message: i64) -> Answer {
        let (mut of, mut original_here) = self.duplicate_of(message)?;
        let before = self.seq();
        // An older message the program didn't delete must still be in Telegram: deleted by hand, it holds the picture
        // no more. The card then goes to the next older copy, checked the same way, until one is there or none is.
        while original_here && !self.still_in_telegram(of).await? {
            self.board().record_gone(of);
            if self.board().rows.get(&message).and_then(|row| row.duplicate.as_ref()).is_none() {
                self.notice(format!("No older message with this picture is in Telegram any more, so #{message} is its only copy: it stays."));
                return Ok(self.state(before));
            }
            (of, original_here) = self.duplicate_of(message)?;
        }
        self.delete_message(message).await.map_err(|error| Refusal::BadGateway(format!("Telegram didn't delete it: {error:#}")))?;
        self.notice(format!("Deleting message #{message} from Telegram, a duplicate of #{of}."));
        Ok(self.state(before.max(self.seq() - 1)))
    }

    /// The older message a duplicate goes because of, and whether that one is still in Telegram as far as the program
    /// knows; refused when this duplicate can't be deleted.
    fn duplicate_of(&self, message: i64) -> Result<(i64, bool), Refusal> {
        let board = self.board();
        let row = board.rows.get(&message).filter(|row| row.duplicate.is_some() && row.deleted != Some(true)).ok_or_else(|| bad("Only a duplicate still in Telegram can be deleted here. Reload the page."))?;
        if row.kept == Some(true) {
            return Err(bad("This card is kept in Telegram. Put it back first."));
        }
        let duplicate = row.duplicate.as_ref().ok_or_else(|| bad("Reload the page."))?;
        let original_here = board.rows.get(&duplicate.of).is_some_and(|original| original.deleted != Some(true));
        if is_moving(row) && !self.rule.get().done_with(&row.matches, row.missed, false) && !(duplicate.same && original_here) {
            return Err(bad("Only a frame of a video is kept, so it goes only when it is in your favorites, or when an older message still in Telegram has the same file."));
        }
        Ok((duplicate.of, original_here))
    }

    async fn still_in_telegram(&self, message: i64) -> Result<bool, Refusal> {
        let found = self.telegram.messages(self.chat, &[message]).await.map_err(|error| Refusal::BadGateway(format!("Telegram didn't answer: {error:#}")))?;
        Ok(found.into_iter().flatten().next().is_some())
    }

    fn look_alike(&self, message: i64) -> Result<i64, Refusal> {
        let board = self.board();
        board
            .rows
            .get(&message)
            .and_then(|row| row.duplicate.as_ref())
            .filter(|duplicate| !duplicate.same)
            .map(|duplicate| duplicate.of)
            .ok_or_else(|| bad("Only a look-alike can be marked like that. Reload the page."))
    }

    /// A look-alike you compared is another picture than the older message: the two are no longer linked.
    pub fn different(&self, message: i64) -> Answer {
        let older = self.look_alike(message)?;
        let before = self.seq();
        self.board().record_different(message, older);
        Ok(self.state(before))
    }

    /// A look-alike you compared is the same picture: it goes from Telegram with the older card.
    pub fn same(&self, message: i64) -> Answer {
        let older = self.look_alike(message)?;
        let before = self.seq();
        let board = self.board();
        let gone = |number| board.rows.get(&number).is_some_and(|row| row.deleted == Some(true));
        // Compare plays both videos from Telegram: one deleted left only a frame, too little to call them the same
        let refused = board.rows.get(&message).is_some_and(is_moving) && (gone(message) || gone(older));
        drop(board);
        if refused {
            return Err(bad("One of the two videos is gone from Telegram and only a frame of it is kept, so they can't be called the same."));
        }
        self.board().record_same(message, older);
        Ok(self.state(before))
    }

    /// Keeps a card's message in Telegram (`kept`), or puts the card back where it was.
    pub fn keep(&self, message: i64, kept: bool) -> Answer {
        let mut board = self.board();
        if !board.rows.get(&message).is_some_and(|row| row.deleted != Some(true)) {
            return Err(bad("Only a card still in Telegram can be kept. Reload the page."));
        }
        board.record_kept(message, kept);
        let seq = board.seq;
        drop(board);
        Ok(self.state(seq - 1))
    }

    /// Says a card's match isn't your picture (`wrong`), or is: then a match below the automatic rule's similarity
    /// counts as saved once favorited, and its messages leave Telegram. With `only`, just this message: a copy taken
    /// out of its card, which then has a card of its own.
    pub async fn mark_wrong(&self, message: i64, post: &str, site: Option<String>, wrong: bool, only: bool) -> Answer {
        if site.as_deref().is_some_and(|site| site != "furaffinity") {
            return Err(bad("That match isn't on this card any more. Reload the page."));
        }
        let before = self.seq();
        let copies = {
            let mut board = self.board();
            let found = match_in(board.rows.get(&message), post, &Site::Is(site.clone())).filter(|found| found.state != Some(MatchState::Gone)).is_some();
            if !found {
                return Err(bad("That match isn't on this card any more. Reload the page."));
            }
            board.record_wrong(message, post, &site, wrong, only);
            board.copies(message, post, site.as_deref())
        };
        if !wrong {
            self.clear_done(&copies).await;
        }
        Ok(self.state(before))
    }

    /// The e621 versions of the post a card's match found, that post too, for a card whose match you said isn't your
    /// picture.
    pub async fn versions(&self, message: i64) -> Result<Vec<String>, Refusal> {
        let post = {
            let board = self.board();
            let found = board.rows.get(&message).and_then(|row| row.matches.iter().find(|found| found.site.is_none() && found.wrong == Some(true)));
            found.map(|found| found.post.clone()).ok_or_else(|| bad("Only a card whose e621 match you called wrong has other versions to pick. Reload the page."))?
        };
        // the post you called wrong is among them, in case you pressed Wrong match by mistake
        let family = self.services.e621.family(&post).await.map_err(|error| Refusal::BadGateway(format!("e621 didn't list the versions: {error:#}")))?;
        let posts: Vec<String> = family.into_iter().map(|version| version.post).collect();
        Ok(if posts.is_empty() { vec![post] } else { posts })
    }

    /// The version you picked for a card: it becomes the card's match, goes in your e621 favorites, and the message
    /// leaves Telegram like any favorited one, with the other messages that hold the same post.
    pub async fn pick_version(&self, message: i64, post: &str) -> Answer {
        if post.is_empty() || !post.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(bad("That isn't an e621 post number."));
        }
        if !self.board().rows.get(&message).is_some_and(|row| row.deleted != Some(true)) {
            return Err(bad("Only a card still in Telegram can take another version. Reload the page."));
        }
        let state = self.state_after("favorite", post, false).await?;
        let before = self.seq();
        let copies = {
            let mut board = self.board();
            // every message of the card you called wrong takes the version, not only the one whose button you pressed
            let wrong = board.rows.get(&message).and_then(|row| row.matches.iter().find(|found| found.site.is_none() && found.wrong == Some(true)).map(|found| found.post.clone()));
            let card = wrong.map_or_else(|| vec![message], |wrong| board.copies(message, &wrong, None));
            for number in card {
                board.record_version(number, post);
            }
            let copies = board.copies(message, post, None);
            for copy in &copies {
                board.record_choice(*copy, post, state, false, None);
            }
            copies
        };
        self.clear_done(&copies).await;
        Ok(self.state(before))
    }

    /// Deletes from Telegram, favoriting nothing, the messages of a card whose e621 match you called wrong, when no
    /// version of it is your picture. Only pictures: the card keeps a copy of each, as of any deleted message.
    pub async fn delete_unmatched(&self, message: i64) -> Answer {
        let messages = {
            let board = self.board();
            let row = board.rows.get(&message).filter(|row| row.deleted != Some(true) && row.kept != Some(true));
            let wrong = row.and_then(|row| row.matches.iter().find(|found| found.site.is_none() && found.wrong == Some(true)));
            let (Some(row), Some(wrong)) = (row, wrong) else {
                return Err(bad("Only a card in Telegram whose e621 match you called wrong can be deleted like that. Reload the page."));
            };
            if is_moving(row) {
                return Err(bad("Only a frame of a video or GIF would be kept, so it isn't deleted without a favorite."));
            }
            board.copies(message, &wrong.post, None)
        };
        let before = self.seq();
        for number in &messages {
            self.delete_message(*number).await.map_err(|error| Refusal::BadGateway(format!("Telegram didn't delete #{number}: {error:#}")))?;
        }
        self.notice(format!("Deleting {} from Telegram, with nothing favorited.", plural(messages.len(), "message", "messages")));
        Ok(self.state(before.max(self.seq() - 1)))
    }

    /// Likes (`liked`) or unlikes the Bluesky or X post `url` that a card found.
    pub async fn like(&self, message: i64, url: &str, liked: bool) -> Answer {
        if !self.board().tweet_of(message, url) {
            return Err(bad("That post isn't on this card any more. Reload the page."));
        }
        let before = self.seq();
        self.like_tweet(message, url, liked).await.map_err(|error| {
            if error.downcast_ref::<bluesky::Unavailable>().is_some() || error.downcast_ref::<furaffinity::Unavailable>().is_some() {
                Refusal::Conflict(error.to_string())
            } else {
                Refusal::BadGateway(format!("The like didn't go through: {error:#}"))
            }
        })?;
        Ok(self.state(before))
    }

    /// Likes (or unlikes) the post on a card and keeps its new like state, None when the post is gone.
    pub async fn like_tweet(&self, message: i64, url: &str, liked: bool) -> anyhow::Result<Option<LikeState>> {
        let like = if let Some(tweet) = tweet_id(url) {
            let result = self.window.like(&tweet, if liked { "like" } else { "unlike" }).await?;
            Some(tweet_likes::like_on_x(&self.services.socials, &tweet, &result).await?)
        } else {
            tweet_likes::like_bluesky(self.bluesky().as_deref(), url, liked).await?
        };
        if let Some(like) = like {
            self.board().record_like(message, url, like);
        }
        Ok(like)
    }

    /// Likes the waiting Bluesky posts the automatic rule allows; returns how many.
    pub async fn auto_like(&self) -> anyhow::Result<usize> {
        let waiting = tweet_likes::waiting_likes(&self.rule.get(), self.board().rows.values());
        tweet_likes::auto_like(self.bluesky().as_deref(), &waiting, |message, url, like| self.board().record_like(message, url, like)).await
    }

    // --- Fur Affinity in the browser ---------------------------------------------------------------

    /// Opens up to `count` waiting Fur Affinity posts in the browser, `count` being 1 to 20.
    pub fn open_fa(&self, count: i64, tab: &str) -> Answer {
        if !(1..=20).contains(&count) {
            return Err(bad("count must be 1 to 20."));
        }
        let (opened, left) = self.open_on_fa(count as usize, tab);
        self.notice(if opened > 0 { format!("Opened {} in your browser, {left} left.", plural(opened, "Fur Affinity post", "Fur Affinity posts")) } else { "No Fur Affinity post is waiting to be opened.".into() });
        Ok(self.answer())
    }

    /// What the browser script reports for Fur Affinity posts: favorited there (`Already`), skipped, or gone from the
    /// site. The messages of one post leave Telegram before the answer; those of several, in the background.
    pub async fn fa_report(self: &std::sync::Arc<Self>, posts: &[String], state: MatchState) -> State {
        let changed: Vec<i64> = posts.iter().flat_map(|post| self.mark_fa_done(post, state)).collect();
        if posts.len() == 1 {
            self.clear_done(&changed).await;
        } else {
            let live = std::sync::Arc::clone(self);
            self.later("Deleting from Telegram", async move {
                live.clear_done(&changed).await;
                Ok(())
            });
        }
        self.answer()
    }

    /// The posts to favorite in the browser, `FA_TABS` tabs at a time.
    pub fn fa_favorite(&self, posts: &[String], tab: &str) -> State {
        let added = self.favorite_on_fa(posts, &format!("{tab}&auto=1"));
        self.notice(if added > 0 { format!("Favoriting {} in your browser, {FA_TABS} tabs at a time.", plural(added, "Fur Affinity post", "Fur Affinity posts")) } else { "None of those Fur Affinity posts is waiting.".into() });
        self.answer()
    }

    pub fn fa_stop(&self) -> State {
        self.stop_fa();
        self.notice("Stopped favoriting on Fur Affinity. The tabs still open finish what they do.");
        self.answer()
    }

    // --- choosing ----------------------------------------------------------------------------------

    /// Favorites, skips, undoes or (Fur Affinity only) marks done a match, on every card holding that post.
    pub async fn choose(&self, request: &ChooseRequest) -> Answer {
        let ChooseRequest { message, post, action, site } = request;
        let on_fa = {
            let board = self.board();
            let found = match_in(board.rows.get(message), post, site).filter(|found| allowed(action).is_some_and(|states| found.state.is_some_and(|state| states.contains(&state))));
            let Some(found) = found else {
                return Err(bad("That choice doesn't fit this match any more. Reload the page."));
            };
            found.site.as_deref() == Some("furaffinity")
        };
        if action == "done" && !on_fa {
            return Err(bad("Only Fur Affinity posts can be marked done by hand."));
        }
        let window = if on_fa { Some(self.fa_choice.try_lock().map_err(|_| Refusal::Conflict("Finish or close the current Fur Affinity window first.".into()))?) } else { None };
        let state = self.state_after(action, post, on_fa).await?;
        drop(window);
        let site = on_fa.then_some("furaffinity");
        let copies = self.board().copies(*message, post, site);
        for copy in &copies {
            self.board().record_choice(*copy, post, state, false, site);
        }
        if matches!(action.as_str(), "favorite" | "done" | "skip") {
            self.clear_done(&copies).await;
        }
        Ok(self.state(self.seq() - 1))
    }

    /// The match's state once the site took the choice.
    async fn state_after(&self, action: &str, post: &str, on_fa: bool) -> Result<MatchState, Refusal> {
        let taken = if on_fa && matches!(action, "favorite" | "undo") {
            self.fa_browser.choice(post, action).await
        } else {
            self.e621_choice(action, post).await
        };
        taken.map_err(|error| match error.downcast_ref::<furaffinity::Unavailable>() {
            Some(unavailable) => Refusal::Unavailable(unavailable.to_string()),
            None => Refusal::BadGateway(format!("{} didn't take it: {error:#}", if on_fa { "Fur Affinity" } else { "e621" })),
        })
    }

    async fn e621_choice(&self, action: &str, post: &str) -> anyhow::Result<MatchState> {
        Ok(match action {
            "favorite" if self.services.e621.favorite(post).await? => MatchState::Favorited,
            "favorite" | "done" => MatchState::Already,
            "undo" => {
                self.services.e621.unfavorite(post).await?;
                MatchState::Undone
            }
            _ => MatchState::Skipped,
        })
    }
}
