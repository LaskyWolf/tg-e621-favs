//! The cards of one chat and the choices made on them. Every change of a card gets a new sequence number, so the page
//! only asks for what changed since its last look. Nothing here waits: callers hold the board's lock only briefly.
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::bluesky::LikeState;
use crate::checks::Choices;
use crate::duplicates::Links;
use crate::outcomes::{mark_wrong, settle_missed};
use crate::shared::{Rule, lock};
use crate::storage::{self, ChatFolder};
use crate::tweet_likes::TweetLikes;
use crate::types::{Match, MatchState, Outcome, Row, Via};

pub const DELETED_NOTE: &str = "Deleted from Telegram after favoriting or skipping";
/// Rows the page gets when it opens; a tab asks for the rest of its own.
pub const FIRST_PAGE: usize = 500;
/// The notices the page shows.
const NOTICES: usize = 5;

/// Which of a post's matches a choice is about: one on the site (None for e621), or one on any site, as choices saved
/// before they named their site apply.
#[derive(Debug, Clone, PartialEq)]
pub enum Site {
    Any,
    Is(Option<String>),
}

impl Site {
    pub fn matches(&self, found: &Match) -> bool {
        match self {
            Site::Any => true,
            Site::Is(site) => found.site == *site,
        }
    }
}

/// How many cards the page shows under each heading.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Cards {
    pub favorited: usize,
    pub would_favorite: usize,
    pub already: usize,
    pub no_match: usize,
    pub failed: usize,
    pub skipped: usize,
    pub undone: usize,
    pub kept: usize,
    pub twitter: usize,
    pub downloaded: usize,
    pub gone: usize,
}

impl Cards {
    fn add_state(&mut self, state: MatchState) {
        match state {
            MatchState::Favorited => self.favorited += 1,
            MatchState::WouldFavorite => self.would_favorite += 1,
            MatchState::Already => self.already += 1,
            MatchState::Skipped => self.skipped += 1,
            MatchState::Undone => self.undone += 1,
            MatchState::Gone => self.gone += 1,
        }
    }
}

/// (site, post, state) of the row's matches the page lists. A card whose picture is already favorited through another
/// match isn't listed in To review.
fn listed_matches(row: &Row, rule: &crate::outcomes::AutoRule) -> Vec<(Option<String>, String, MatchState)> {
    row.matches
        .iter()
        .filter(|found| {
            found.wrong != Some(true)
                && !(found.state == Some(MatchState::WouldFavorite) && (row.outcome != Outcome::WouldFavorite || !rule.waits(found, &row.matches)))
        })
        .map(|found| (found.site.clone(), found.post.clone(), found.state.unwrap_or(MatchState::WouldFavorite)))
        .collect()
}

type TotalsKey = (i64, usize, bool, bool);

pub struct Board {
    pub rows: IndexMap<i64, Row>,
    pub seq: i64,
    /// Counts the choices made, in the order results.jsonl keeps them: a card's "chosen" is the count at its last one,
    /// so the page can put the latest choices first, the older ones too.
    choices_made: i64,
    pub notices: Vec<String>,
    /// Older checks saved GIFs as videos; true once those found in Telegram were marked.
    pub gifs_marked: bool,
    pub delete_after: bool,
    pub delete_skipped: bool,
    /// What the totals were counted from, the counts, and the messages to clear: see `totals_now`.
    totals: Option<(TotalsKey, Cards, usize)>,
    links: Links,
    likes: TweetLikes,
    folder: ChatFolder,
    rule: Arc<Rule>,
    choices: Arc<Choices>,
}

fn rows_of(row: &Row) -> &[crate::types::Tweet] {
    row.tweets.as_deref().unwrap_or_default()
}

/// The line of results.jsonl as a card, with the fields older lines lack filled in.
fn card_of(mut line: Map<String, Value>) -> Result<Row, serde_json::Error> {
    for (key, value) in [("seq", 0.into()), ("apply", false.into()), ("source", Value::Null), ("date", Value::Null), ("closest", Value::Null),
        ("missed", 0.into()), ("images", Value::Array(vec![])), ("matches", Value::Array(vec![])), ("notes", Value::Array(vec![]))]
    {
        line.entry(key).or_insert(value);
    }
    serde_json::from_value(Value::Object(line))
}

fn is_true(line: &Map<String, Value>, key: &str) -> bool {
    line.get(key).and_then(Value::as_bool) == Some(true)
}

/// Older checks also searched the preview of a Fur Affinity link, which is often its logo.
fn drop_link_previews(row: &mut Row) {
    if row.matches.iter().any(|found| found.site.as_deref() == Some("furaffinity") && found.via == Via::Link) {
        row.matches.retain(|found| found.site.as_deref() != Some("furaffinity") || found.via == Via::Link);
    }
}

/// The outcome of a card by the current rules. The yes a probable favorite waits for only protects its message, so once
/// that was deleted from Telegram, as by a skip you then took back, the favorite counts without it.
fn outcome_now(row: &Row, rule: &crate::outcomes::AutoRule) -> Outcome {
    if row.deleted != Some(true) {
        return rule.outcome_of(&row.matches, rows_of(row));
    }
    let mut matches = row.matches.clone();
    for found in &mut matches {
        found.mine = Some(true);
    }
    rule.outcome_of(&matches, rows_of(row))
}

/// A kept card is shown in its own tab; its own outcome comes back when it is put back.
fn keep_outcome(row: &mut Row) {
    if row.kept != Some(true) {
        return;
    }
    if row.outcome != Outcome::Kept {
        row.extra.insert("kept_from".into(), serde_json::to_value(row.outcome).unwrap_or(Value::Null));
    }
    row.outcome = Outcome::Kept;
}

impl Board {
    pub fn new(folder: ChatFolder, rule: Arc<Rule>, choices: Arc<Choices>, delete_after: bool, delete_skipped: bool) -> Self {
        Self {
            rows: IndexMap::new(),
            seq: 0,
            choices_made: 0,
            notices: vec![],
            gifs_marked: false,
            delete_after,
            delete_skipped,
            totals: None,
            links: Links::default(),
            likes: TweetLikes::default(),
            folder,
            rule,
            choices,
        }
    }

    pub fn notice(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.folder.log(&text);
        self.notices.push(text);
        if self.notices.len() > NOTICES {
            self.notices.remove(0);
        }
    }

    fn save<T: Serialize>(&mut self, rows: impl IntoIterator<Item = T>) {
        if let Err(error) = storage::append_rows(&self.folder.results, rows) {
            self.notice(format!("Could not write results.jsonl: {error}"));
        }
    }

    // --- loading -----------------------------------------------------------------------------------

    /// Rebuilds the board from results.jsonl; a damaged line is skipped and reported.
    pub fn load_history(&mut self) {
        let text = match std::fs::read_to_string(&self.folder.results) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => return self.notice(format!("Could not read results.jsonl: {error}")),
        };
        for line in text.lines() {
            match serde_json::from_str::<Value>(line) {
                Ok(Value::Object(row)) => self.load_row(row),
                _ => self.notice("Skipped a damaged line in results.jsonl"),
            }
        }
    }

    fn load_row(&mut self, line: Map<String, Value>) {
        let message = line.get("message").and_then(Value::as_i64);
        if let Some(choice) = storage::choice_of(&line) {
            self.load_choice(message, &choice);
        } else if is_true(&line, "downloaded") {
            if let Some(message) = message {
                self.set_downloaded(message);
            }
        } else if is_true(&line, "gifs_marked") {
            self.gifs_marked = true;
        } else if line.contains_key("matches") {
            self.load_card(line);
        } else if let Some(message) = message {
            self.load_mark(message, line);
        }
    }

    fn load_choice(&mut self, message: Option<i64>, choice: &Map<String, Value>) {
        let state = choice.get("state").cloned().and_then(|state| serde_json::from_value(state).ok());
        let post = choice.get("post").and_then(Value::as_str);
        let (Some(message), Some(post), Some(state)) = (message, post, state) else { return };
        let site = match choice.get("site") {
            Some(site) => Site::Is(site.as_str().map(str::to_owned)),
            None => Site::Any,
        };
        let auto = choice.get("auto").and_then(Value::as_bool).unwrap_or(false);
        self.set_state(message, post, state, auto, &site);
    }

    fn load_card(&mut self, line: Map<String, Value>) {
        match card_of(line) {
            Ok(mut row) => {
                self.number_decided(&mut row);
                self.put(&mut row, false);
            }
            Err(_) => self.notice("Skipped a damaged line in results.jsonl"),
        }
    }

    /// A line that marks a card from before as deleted (by the program, or outside it), as a GIF, with its looks, as
    /// another picture than a look-alike, or the same one, as kept, as a wrong match, or with its likes.
    fn load_mark(&mut self, message: i64, line: Map<String, Value>) {
        if is_true(&line, "deleted") {
            self.set_deleted(message);
        } else if is_true(&line, "gone") {
            self.set_gone(message);
        } else if is_true(&line, "gif") {
            self.set_gif(message);
        } else if let Some(looks) = line.get("looks").and_then(Value::as_array) {
            let file = line.get("file").and_then(Value::as_str).map(str::to_owned);
            let looks = looks.iter().filter_map(|look| look.as_str().map(str::to_owned)).collect();
            self.set_looks(message, file, looks);
        } else if let Some(other) = line.get("different").and_then(Value::as_i64) {
            self.set_different(message, other);
        } else if let Some(other) = line.get("same_as").and_then(Value::as_i64) {
            self.set_same(message, other);
        } else if let Some(kept) = line.get("kept").and_then(Value::as_bool) {
            self.set_kept(message, kept);
        } else {
            self.load_judgement(message, line);
        }
    }

    /// The rest of `load_mark`: a wrong match, the likes, or an older card without matches.
    fn load_judgement(&mut self, message: i64, line: Map<String, Value>) {
        if let (Some(wrong), Some(post)) = (line.get("wrong").and_then(Value::as_bool), line.get("post").and_then(Value::as_str)) {
            let site = line.get("site").and_then(Value::as_str).map(str::to_owned);
            self.set_wrong(message, post, &site, wrong);
        } else if let (Some(url), Some(like)) = (line.get("tweet").and_then(Value::as_str), line.get("like")) {
            if let Ok(like) = serde_json::from_value::<LikeState>(like.clone()) {
                self.set_like(message, url, like);
            }
        } else if line.contains_key("outcome") {
            // an older line of a card without matches, such as a failed one
            if let Ok(mut row) = card_of(line) {
                self.put(&mut row, false);
            }
        }
    }

    // --- cards -------------------------------------------------------------------------------------

    /// Puts a card on the board, replacing the one of its message, and gives it what the board knows: its place among
    /// the choices, the likes and judgements, its outcome by the current rules, and its duplicate. `same` is true when
    /// the card is the one already there, changed. `row` is changed to what the board keeps.
    pub fn put(&mut self, row: &mut Row, same: bool) {
        let rule = self.rule.get();
        if !same {
            self.keep_earlier(row);
        }
        self.seq += 1;
        row.seq = self.seq;
        drop_link_previews(row);
        settle_missed(row);
        self.likes.apply_likes(row);
        self.judge_matches(row, &rule);
        if !row.matches.is_empty() {
            // recomputed, so saved rows follow the current outcome rules
            row.outcome = outcome_now(row, &rule);
        }
        keep_outcome(row);
        let message = row.message;
        self.rows.insert(message, row.clone());
        self.links.link(&mut self.rows, &mut self.seq, message);
        if let Some(stored) = self.rows.get(&message) {
            row.duplicate.clone_from(&stored.duplicate);
            row.seq = stored.seq;
        }
    }

    /// A new check of a message keeps when it was chosen and whether it was kept.
    fn keep_earlier(&self, row: &mut Row) {
        let before = self.rows.get(&row.message);
        if row.chosen.is_none() {
            row.chosen = before.and_then(|before| before.chosen);
        }
        if row.kept.is_none() && before.is_some_and(|before| before.kept == Some(true)) {
            row.kept = Some(true);
        }
    }

    /// Gives the matches the judgements made on them and tells the page which favorites wait for your yes: none on a
    /// message already deleted from Telegram.
    fn judge_matches(&self, row: &mut Row, rule: &crate::outcomes::AutoRule) {
        let wrong = lock(&self.choices.wrong);
        for found in &mut row.matches {
            if let Some(judged) = wrong.get(&(row.message, found.site.clone(), found.post.clone())) {
                mark_wrong(found, *judged); // a new check finds it again
            }
            found.probable = (row.deleted != Some(true) && !rule.sure_enough(found)).then_some(true);
        }
    }

    /// Puts the card of a message again after a change, so it gets a new sequence number.
    fn refresh(&mut self, message: i64) {
        if let Some(mut row) = self.rows.get(&message).cloned() {
            self.put(&mut row, true);
        }
    }

    /// A card a check finished: it gets its place among the choices, then goes on the board.
    pub fn report(&mut self, row: &mut Row) {
        self.number_decided(row);
        self.put(row, false);
    }

    /// Gives a card the check decided, such as one it favorited, its place among the choices, unless the message
    /// already has one. A number saved in results.jsonl counted another run, so it is never used.
    fn number_decided(&mut self, row: &mut Row) {
        row.chosen = None;
        if self.rows.get(&row.message).is_some_and(|before| before.chosen.is_some()) {
            return;
        }
        if row.matches.iter().any(|found| found.state.is_some_and(|state| state != MatchState::WouldFavorite)) {
            self.choices_made += 1;
            row.chosen = Some(self.choices_made);
        }
    }

    pub fn set_looks(&mut self, message: i64, file: Option<String>, looks: Vec<String>) {
        let Some(row) = self.rows.get_mut(&message).filter(|row| !row.extra.contains_key("looks")) else { return };
        row.extra.insert("file".into(), file.into());
        row.extra.insert("looks".into(), looks.into());
        self.refresh(message);
    }

    pub fn record_different(&mut self, message: i64, other: i64) {
        self.save([serde_json::json!({"message": message, "different": other})]);
        self.set_different(message, other);
    }

    pub fn record_same(&mut self, message: i64, other: i64) {
        self.save([serde_json::json!({"message": message, "same_as": other})]);
        self.set_same(message, other);
    }

    /// A message was deleted from Telegram outside the program: its card says it is deleted, and its copies no
    /// longer count on it.
    pub fn record_gone(&mut self, message: i64) {
        self.save([serde_json::json!({"message": message, "gone": true})]);
        self.set_gone(message);
    }

    fn set_gone(&mut self, message: i64) {
        self.set_deleted(message);
        self.links.set_gone(&mut self.rows, &mut self.seq, message);
    }

    fn set_different(&mut self, message: i64, other: i64) {
        self.links.set_different(&mut self.rows, &mut self.seq, message, other);
    }

    fn set_same(&mut self, message: i64, other: i64) {
        self.links.set_same(&mut self.rows, &mut self.seq, message, other);
    }

    /// Whether a card's message is no longer needed in Telegram: its pictures are all in your favorites (or skipped,
    /// when the chat choice says so), or you called it the same picture as an older card that is.
    pub fn finished(&self, row: &Row) -> bool {
        let rule = self.rule.get();
        if rule.done_with(&row.matches, row.missed, self.delete_skipped) {
            return true;
        }
        let older = row.duplicate.as_ref().filter(|duplicate| duplicate.checked == Some(true)).and_then(|duplicate| self.rows.get(&duplicate.of));
        older.is_some_and(|older| rule.done_with(&older.matches, older.missed, self.delete_skipped))
    }

    pub fn set_state(&mut self, message: i64, post: &str, state: MatchState, auto: bool, site: &Site) {
        let Some(row) = self.rows.get_mut(&message) else { return };
        let mut chosen = false;
        for found in row.matches.iter_mut().filter(|found| found.post == post && site.matches(found)) {
            found.state = Some(state);
            let key = (found.site.clone(), found.post.clone());
            let mut refused = lock(&self.choices.refused);
            if matches!(state, MatchState::Skipped | MatchState::Undone) {
                refused.insert(key, state);
            } else {
                refused.remove(&key);
            }
            found.auto = auto.then_some(true);
            chosen = true;
        }
        if chosen {
            self.choices_made += 1;
            row.chosen = Some(self.choices_made);
        }
        self.refresh(message); // gives the card its new outcome
    }

    /// A miss whose picture was downloaded moves to its own category, so it isn't downloaded again.
    pub fn set_downloaded(&mut self, message: i64) {
        if let Some(row) = self.rows.get_mut(&message).filter(|row| row.outcome == Outcome::NoMatch) {
            row.outcome = Outcome::Downloaded;
            self.refresh(message);
        }
    }

    pub fn set_kept(&mut self, message: i64, kept: bool) {
        let Some(row) = self.rows.get_mut(&message).filter(|row| (row.kept == Some(true)) != kept) else { return };
        row.kept = Some(kept);
        if !kept {
            let back = row.extra.remove("kept_from").and_then(|outcome| serde_json::from_value(outcome).ok());
            row.outcome = back.unwrap_or(row.outcome);
        }
        self.refresh(message);
    }

    /// Keeps a card in Telegram, or puts it back, with the other messages it shows as one card.
    pub fn record_kept(&mut self, message: i64, kept: bool) {
        let Some(row) = self.rows.get(&message) else { return };
        let mut messages = BTreeSet::from([message]);
        for found in &row.matches {
            messages.extend(self.copies(message, &found.post, found.site.as_deref()));
        }
        self.save(messages.iter().map(|number| serde_json::json!({"message": number, "kept": kept})).collect::<Vec<_>>());
        for number in messages {
            self.set_kept(number, kept);
        }
    }

    /// Marks the message's match for the post on the site as not your picture, or as your picture.
    pub fn set_wrong(&mut self, message: i64, post: &str, site: &Option<String>, wrong: bool) {
        lock(&self.choices.wrong).insert((message, site.clone(), post.to_owned()), wrong);
        let Some(row) = self.rows.get_mut(&message) else { return };
        for found in row.matches.iter_mut().filter(|found| found.post == post && found.site == *site) {
            mark_wrong(found, wrong);
        }
        self.refresh(message);
    }

    /// Says the match isn't your picture (or is), for every message the card stands for, or for this one alone with
    /// `only` (a copy taken out of its card). One that isn't never counts as in your favorites: it isn't favorited by
    /// itself and its message stays in Telegram. One that is counts even below the automatic rule's similarity, so once
    /// in your favorites its message can go.
    pub fn record_wrong(&mut self, message: i64, post: &str, site: &Option<String>, wrong: bool, only: bool) {
        let messages = if only { vec![message] } else { self.copies(message, post, site.as_deref()) };
        self.save(messages.iter().map(|number| serde_json::json!({"message": number, "post": post, "site": site, "wrong": wrong})).collect::<Vec<_>>());
        for number in messages {
            self.set_wrong(number, post, site, wrong);
        }
    }

    pub fn set_deleted(&mut self, message: i64) {
        let Some(row) = self.rows.get_mut(&message).filter(|row| row.deleted != Some(true)) else { return };
        row.deleted = Some(true);
        row.notes.push(DELETED_NOTE.into());
        self.refresh(message);
    }

    pub fn set_gif(&mut self, message: i64) {
        if let Some(row) = self.rows.get_mut(&message).filter(|row| row.source.as_deref() == Some("video")) {
            row.source = Some("gif".into());
            self.refresh(message);
        }
    }

    pub fn record_downloaded(&mut self, message: i64) {
        self.save([serde_json::json!({"message": message, "downloaded": true})]);
        self.set_downloaded(message);
    }

    /// Saves a choice made on a card (or by the automatic rule, with `auto`) and applies it. `site` is None for e621.
    pub fn record_choice(&mut self, message: i64, post: &str, state: MatchState, auto: bool, site: Option<&str>) {
        let mut line = serde_json::json!({"message": message, "post": post, "site": site, "state": state});
        if auto {
            line["auto"] = true.into();
        }
        self.save([line]);
        self.set_state(message, post, state, auto, &Site::Is(site.map(str::to_owned)));
    }

    /// Makes `post`, a version you picked, the card's only match, and keeps the card so in results.jsonl.
    pub fn record_version(&mut self, message: i64, post: &str) {
        let Some(mut row) = self.rows.get(&message).cloned() else { return };
        let mut chosen = crate::searches::new_match(post.to_owned(), Via::Chosen, 0.0, true, None);
        chosen.score = None;
        chosen.mine = Some(true);
        row.matches = vec![chosen];
        row.closest = None;
        self.put(&mut row, true);
        if let Ok(line) = serde_json::to_value(&row) {
            self.save([line]);
        }
        // A "wrong" said before on this post would be given back to it by every refresh and every restart.
        self.record_wrong(message, post, &None, false, true);
    }

    /// The state of the message's match for this post on this site (None for e621).
    pub fn match_state(&self, message: i64, post: &str, site: Option<&str>) -> Option<MatchState> {
        self.rows.get(&message)?.matches.iter().find(|found| found.post == post && found.site.as_deref() == site)?.state
    }

    /// The messages the page shows as one card with this one, this one included: they hold a match for the same post on
    /// the same site, and you called it the wrong match on all of them or on none. A copy you took out of the card with
    /// Copies ("Not the same picture") is a card of its own, so a choice on the others leaves it alone.
    pub fn copies(&self, message: i64, post: &str, site: Option<&str>) -> Vec<i64> {
        let found_in = |row: &Row| row.matches.iter().find(|found| found.post == post && found.site.as_deref() == site).cloned();
        let Some(found) = self.rows.get(&message).and_then(found_in) else { return vec![] };
        // a picture with versions of its drawing about as like it may be another version than the others' picture
        let alone = |found: &Match| found.close_versions == Some(true);
        if alone(&found) {
            return vec![message];
        }
        let wrong = found.wrong == Some(true);
        self.rows
            .iter()
            .filter(|(_, row)| found_in(row).is_some_and(|other| (other.wrong == Some(true)) == wrong && !alone(&other)))
            .map(|(other, _)| *other)
            .collect()
    }

    // --- likes -------------------------------------------------------------------------------------

    pub fn tweet_of(&self, message: i64, url: &str) -> bool {
        self.rows.get(&message).is_some_and(|row| rows_of(row).iter().any(|tweet| tweet.url == url))
    }

    pub fn set_like(&mut self, message: i64, url: &str, like: LikeState) {
        self.likes.set_like(message, url, like);
        let value = serde_json::to_value(like).ok();
        if let Some(tweet) = self.rows.get_mut(&message).and_then(|row| row.tweets.as_mut()).and_then(|tweets| tweets.iter_mut().find(|tweet| tweet.url == url)) {
            tweet.like = value;
            self.refresh(message);
        }
    }

    pub fn record_like(&mut self, message: i64, url: &str, like: LikeState) {
        self.save([serde_json::json!({"message": message, "tweet": url, "like": like})]);
        self.set_like(message, url, like);
    }

    // --- what the page asks for --------------------------------------------------------------------

    /// Messages already checked whose pictures are all in your favorites but that are still in Telegram.
    pub fn leftover(&self) -> Vec<i64> {
        if !self.delete_after {
            return vec![];
        }
        self.rows
            .iter()
            .filter(|(_, row)| row.deleted != Some(true) && row.kept != Some(true) && row.liked_on.is_none() && self.finished(row))
            .map(|(message, _)| *message)
            .collect()
    }

    pub fn counts(&self) -> Cards {
        let rule = self.rule.get();
        let mut cards = Cards::default();
        let mut tweets: HashSet<&str> = HashSet::new(); // a tweet saved in several messages is one card, so it counts once
        let mut posts: HashSet<(Option<String>, String, MatchState)> = HashSet::new();
        for row in self.rows.values() {
            if row.kept == Some(true) {
                cards.kept += 1;
                continue;
            }
            match row.outcome {
                Outcome::Twitter => {
                    if let Some(tweet) = rows_of(row).first().filter(|tweet| tweets.insert(&tweet.url)) {
                        let _ = tweet;
                        cards.twitter += 1;
                    }
                }
                Outcome::Failed => cards.failed += 1,
                Outcome::NoMatch => cards.no_match += 1,
                Outcome::Downloaded => cards.downloaded += 1,
                _ => {}
            }
            for key in listed_matches(row, &rule) {
                if posts.insert(key.clone()) {
                    cards.add_state(key.2);
                }
            }
        }
        cards
    }

    /// `counts()` and how many messages `leftover()` finds, counted again only when a card changed: every change moves
    /// `seq`. The page asks every few seconds, and counting tens of thousands of cards each time was most of its wait.
    pub fn totals_now(&mut self) -> (Cards, usize) {
        let made_from = (self.seq, self.rows.len(), self.delete_after, self.delete_skipped);
        if self.totals.as_ref().is_none_or(|(known, ..)| *known != made_from) {
            self.totals = Some((made_from, self.counts(), self.leftover().len()));
        }
        self.totals.as_ref().map(|(_, cards, left)| (cards.clone(), *left)).unwrap_or_default()
    }

    pub fn changed_rows(&self, after: i64) -> Vec<Row> {
        if after != 0 && after >= self.seq {
            return vec![]; // nothing changed: the usual answer, so it skips going through every row
        }
        let mut changed: Vec<&Row> = self.rows.values().filter(|row| row.seq > after).collect();
        changed.sort_by_key(|row| row.seq);
        // The page opens on the newest rows only: with tens of thousands of messages, every waiting match and miss
        // made megabytes the page had to read before it showed anything.
        let skip = if after == 0 { changed.len().saturating_sub(FIRST_PAGE) } else { 0 };
        changed.into_iter().skip(skip).cloned().collect()
    }
}
