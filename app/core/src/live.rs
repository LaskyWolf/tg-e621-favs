//! The board of one chat: every card the page shows, the choices made on them, and the messages they delete.
//! `Live` is shared (`Arc<Live>`); the cards sit in `board::Board` behind one short lock that is never held across an
//! await. The calls the page's routes make are in `routes` and `pictures`; the long jobs are in `jobs`.
mod board;
mod pictures;
mod routes;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use anyhow::Result;
use async_trait::async_trait;
use serde::Serialize;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::bluesky;
use crate::chat::{self, Telegram, lost_telegram};
use crate::checks::{Choices, DEFAULT_WORKERS};
use crate::furaffinity;
use crate::jobs::Counter;
use crate::lookup::Services;
use crate::outcomes::AutoRule;
use crate::pictures::Previews;
use crate::shared::{Rule, lock};
use crate::storage::{self, ChatFolder};
use crate::types::{MatchState, Row};
use crate::likes::LikeWindow;

pub use board::{Cards, DELETED_NOTE, Site};
pub use pictures::{FLUFFLE_CONTENT, Image, PictureError, Video};
pub use routes::{ChooseRequest, Refusal, StartRequest};

/// Fur Affinity tabs open at once while the browser favorites the posts you picked.
pub const FA_TABS: usize = 10;
/// Seconds after which a tab that never reported gives its place to the next post.
const FA_TAB_WAIT: Duration = Duration::from_secs(120);

/// Fur Affinity's own window, where a favorite is made as you: the program opens it for each post.
#[async_trait]
pub trait FaBrowser: Send + Sync {
    /// Favorites ("favorite") or unfavorites ("undo") a post in the window; the state of the match afterwards. An
    /// error is `furaffinity::Unavailable` with the reason.
    async fn choice(&self, post: &str, action: &str) -> Result<MatchState>;
}

/// Opens an address in the user's browser.
pub type OpenTab = Arc<dyn Fn(&str) + Send + Sync>;

/// Everything a board is made of. The accounts are built by the caller, which is also where their test doubles go.
pub struct Parts {
    pub telegram: Arc<dyn Telegram>,
    pub services: Arc<Services>,
    pub bluesky: Option<bluesky::Account>,
    /// Whether you signed in on X in the program's X window.
    pub x: bool,
    /// Whether Start check reads your Bluesky and X likes too.
    pub import_likes: bool,
    /// The Fur Affinity login, or why there is none.
    pub fa: std::result::Result<furaffinity::Account, String>,
    pub window: Arc<dyn LikeWindow>,
    pub fa_browser: Arc<dyn FaBrowser>,
    pub open_tab: OpenTab,
    pub folder: ChatFolder,
    /// previews.jsonl, in the data folder.
    pub previews: PathBuf,
    /// Where Fluffle's thumbnails live; `https://content.fluffle.xyz` outside tests.
    pub fluffle_content: String,
    pub chat: i64,
    pub chat_name: String,
    pub delete_after: bool,
    pub delete_skipped: bool,
    pub rule: AutoRule,
}

struct Accounts {
    bluesky: Option<Arc<bluesky::Account>>,
    x: bool,
    import_likes: bool,
    fa: Option<Arc<furaffinity::Account>>,
    fa_off: Option<String>,
}

#[derive(Default)]
struct FaTabs {
    /// Fur Affinity posts you picked on the page, waiting for a tab.
    queue: Vec<String>,
    /// post → when its tab opened, until the browser script reports it
    tabs: HashMap<String, Instant>,
    suffix: String,
    /// Posts already opened in the browser, so the next press opens new ones.
    opened: HashSet<String>,
}

pub(crate) struct Running {
    pub handle: JoinHandle<()>,
    pub cancel: CancellationToken,
}

impl Running {
    fn going(&self) -> bool {
        !self.handle.is_finished()
    }
}

pub(crate) struct JobState {
    /// A check of messages or misses.
    pub task: Option<Running>,
    /// Auto-favoriting the waiting matches; runs beside a check.
    pub auto: Option<Running>,
    /// "check", "recheck" or "clear": what the running task does, for the page's lamps.
    pub job: Option<&'static str>,
    pub nuking: bool,
    pub workers: usize,
    /// One per source checked together, so they don't overwrite each other's progress.
    pub counters: Vec<Arc<Counter>>,
}

/// How long a delete from Telegram waits, so Undo can take it back.
pub const UNDO_WINDOW: Duration = Duration::from_secs(3);

pub struct Live {
    /// This board itself, for the deletes that go later.
    me: Weak<Live>,
    /// Messages waiting to leave Telegram, and when they go.
    deleting: Mutex<BTreeMap<i64, Instant>>,
    /// `UNDO_WINDOW`; zero deletes at once.
    pub(crate) undo_window: Mutex<Duration>,
    pub chat: i64,
    pub chat_name: String,
    pub folder: ChatFolder,
    pub(crate) telegram: Arc<dyn Telegram>,
    pub(crate) services: Arc<Services>,
    pub(crate) window: Arc<dyn LikeWindow>,
    pub(crate) fa_browser: Arc<dyn FaBrowser>,
    open_tab: OpenTab,
    pub(crate) fluffle_content: String,
    pub(crate) rule: Arc<Rule>,
    pub(crate) choices: Arc<Choices>,
    board: Mutex<board::Board>,
    accounts: Mutex<Accounts>,
    pub(crate) jobs: Mutex<JobState>,
    fa_tabs: Mutex<FaTabs>,
    previews: Mutex<Previews>,
    caches: Mutex<pictures::Caches>,
    /// One Fur Affinity window at a time.
    pub(crate) fa_choice: tokio::sync::Mutex<()>,
    /// Tasks the page doesn't wait for, such as the upkeep of old cards.
    pub(crate) background: Mutex<Vec<JoinHandle<()>>>,
}

#[derive(Debug, Serialize)]
pub struct SauceState {
    pub remaining: Option<i64>,
    pub off: Option<String>,
}

/// What `/api/state` answers.
#[derive(Debug, Serialize)]
pub struct State {
    pub chat: String,
    pub running: bool,
    pub auto_running: bool,
    pub workers: usize,
    pub total: Option<i64>,
    pub done: Option<i64>,
    pub position: i64,
    pub sauce: SauceState,
    pub fluffle: Option<&'static str>,
    pub counts: Cards,
    pub notices: Vec<String>,
    pub to_clear: usize,
    pub auto_rule: AutoRule,
    pub job: Option<&'static str>,
    pub nuking: bool,
    pub seq: i64,
    pub rows: Vec<Row>,
    pub history: usize,
    pub fa_left: usize,
    pub bluesky: bool,
    /// The messages that leave Telegram unless you press Undo, with how many milliseconds are left.
    pub deleting: Vec<Deleting>,
}

#[derive(Debug, Serialize)]
pub struct Deleting {
    pub message: i64,
    pub left_ms: u64,
}

impl Live {
    /// The board of a chat, rebuilt from its results.jsonl and previews.jsonl. A damaged line is reported as a notice.
    pub fn new(parts: Parts) -> Arc<Self> {
        let choices = Arc::new(Choices::default());
        let rule = Arc::new(Rule::new(parts.rule));
        let mut board = board::Board::new(parts.folder.clone(), Arc::clone(&rule), Arc::clone(&choices), parts.delete_after, parts.delete_skipped);
        if let Err(error) = parts.folder.create() {
            board.notice(format!("Could not create the chat's folder: {error}"));
        }
        let (previews, damaged) = Previews::load(parts.previews);
        for notice in damaged {
            board.notice(notice);
        }
        let (fa, fa_off) = match parts.fa {
            Ok(account) => (Some(Arc::new(account)), None),
            Err(why) => (None, Some(why)),
        };
        if let Some(why) = &fa_off {
            board.notice(format!("Fur Affinity automatic favorites are off: {why}"));
        }
        board.load_history();
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            deleting: Mutex::new(BTreeMap::new()),
            undo_window: Mutex::new(UNDO_WINDOW),
            chat: parts.chat,
            chat_name: parts.chat_name,
            folder: parts.folder,
            telegram: parts.telegram,
            services: parts.services,
            window: parts.window,
            fa_browser: parts.fa_browser,
            open_tab: parts.open_tab,
            fluffle_content: parts.fluffle_content,
            rule,
            choices,
            board: Mutex::new(board),
            accounts: Mutex::new(Accounts { bluesky: parts.bluesky.map(Arc::new), x: parts.x, import_likes: parts.import_likes, fa, fa_off }),
            jobs: Mutex::new(JobState { task: None, auto: None, job: None, nuking: false, workers: DEFAULT_WORKERS, counters: vec![] }),
            fa_tabs: Mutex::new(FaTabs::default()),
            previews: Mutex::new(previews),
            caches: Mutex::new(pictures::Caches::default()),
            fa_choice: tokio::sync::Mutex::new(()),
            background: Mutex::new(vec![]),
        })
    }

    pub(crate) fn board(&self) -> MutexGuard<'_, board::Board> {
        lock(&self.board)
    }

    pub fn notice(&self, text: impl Into<String>) {
        self.board().notice(text);
    }

    pub fn seq(&self) -> i64 {
        self.board().seq
    }

    pub fn gifs_marked(&self) -> bool {
        self.board().gifs_marked
    }

    pub fn auto_rule(&self) -> AutoRule {
        self.rule.get()
    }

    /// Makes `rule` (the keys of the serialized `AutoRule`) the automatic-favorite rule. The error names the value
    /// out of range; the rule stays as it was. The caller keeps it in the settings for the next start.
    pub fn set_auto_rule(&self, rule: &serde_json::Value) -> std::result::Result<AutoRule, String> {
        let rule = AutoRule::from_json(rule)?;
        self.rule.set(rule);
        Ok(rule)
    }

    pub fn workers(&self) -> usize {
        lock(&self.jobs).workers
    }

    pub fn set_workers(&self, workers: usize) {
        lock(&self.jobs).workers = workers;
    }

    /// Whether messages are deleted from Telegram after favoriting, and after skipping.
    pub fn set_delete(&self, after: bool, skipped: bool) {
        let mut board = self.board();
        board.delete_after = after;
        board.delete_skipped = skipped;
    }

    pub fn delete_after(&self) -> bool {
        self.board().delete_after
    }

    pub fn set_bluesky(&self, account: Option<bluesky::Account>) {
        lock(&self.accounts).bluesky = account.map(Arc::new);
    }

    pub(crate) fn bluesky(&self) -> Option<Arc<bluesky::Account>> {
        lock(&self.accounts).bluesky.clone()
    }

    /// Says you signed in on X, so Start check reads your X likes too.
    pub fn set_x(&self, signed_in: bool) {
        lock(&self.accounts).x = signed_in;
    }

    /// Turns on or off the reading of your Bluesky and X likes by Start check.
    pub fn set_import_likes(&self, on: bool) {
        lock(&self.accounts).import_likes = on;
    }

    /// Whether Start check should read your likes on `site`: only when you turned that on, and only for an account
    /// you connected, so a check never opens the X window, or reports a missing Bluesky login, unasked.
    pub(crate) fn likes_connected(&self, site: &str) -> bool {
        let accounts = lock(&self.accounts);
        accounts.import_likes && match site {
            "bluesky" => accounts.bluesky.is_some(),
            "x" => accounts.x,
            _ => false,
        }
    }

    /// Takes the Fur Affinity login again, such as one just made in the program's own window.
    pub fn refresh_fa(&self, login: std::result::Result<furaffinity::Account, String>) {
        let mut accounts = lock(&self.accounts);
        (accounts.fa, accounts.fa_off) = match login {
            Ok(account) => (Some(Arc::new(account)), None),
            Err(why) => (None, Some(why)),
        };
    }

    pub fn has_fa(&self) -> bool {
        lock(&self.accounts).fa.is_some()
    }

    pub(crate) fn fa(&self) -> (Option<Arc<furaffinity::Account>>, Option<String>) {
        let accounts = lock(&self.accounts);
        (accounts.fa.clone(), accounts.fa_off.clone())
    }

    /// Saves that a card's picture was downloaded to this computer.
    pub fn record_downloaded(&self, message: i64) {
        self.board().record_downloaded(message);
    }

    /// A card a check finished, as the check hands it over: the board numbers it, and it is changed to what is kept.
    pub fn report(&self, row: &mut Row) {
        self.board().report(row);
    }

    /// Tells the page why a job stopped. Telegram not answering ends there, since pressing the button again goes on;
    /// for any other error the details go to log.txt and the terminal too.
    pub fn stopped(&self, text: &str, error: &anyhow::Error) {
        if lost_telegram(error) {
            self.notice(format!("{text}: Telegram stopped answering ({error}). Try again in a moment; it goes on from where it stopped."));
            return;
        }
        self.notice(format!("{text} with an error: {error:#}"));
        self.folder.log_error(error);
    }

    // --- the state the page polls ------------------------------------------------------------------

    pub fn state(&self, after: i64) -> State {
        let (counts, to_clear, notices, seq, rows, history) = {
            let mut board = self.board();
            let (counts, to_clear) = board.totals_now();
            (counts, to_clear, board.notices.clone(), board.seq, board.changed_rows(after), board.rows.len())
        };
        let (running, auto_running, job, nuking, workers, total, done) = {
            let jobs = lock(&self.jobs);
            let running = jobs.task.as_ref().is_some_and(Running::going);
            let auto_running = jobs.auto.as_ref().is_some_and(Running::going);
            let sum = |read: fn(&Counter) -> Option<i64>| {
                let values: Vec<i64> = jobs.counters.iter().filter_map(|counter| read(counter)).collect();
                (!values.is_empty()).then(|| values.iter().sum())
            };
            (running, auto_running, running.then_some(jobs.job).flatten(), auto_running && jobs.nuking, jobs.workers, sum(Counter::total), sum(Counter::done))
        };
        let position = storage::read_position(&self.folder.position).unwrap_or_else(|error| {
            eprintln!("[developer] could not read the position: {error}");
            0
        });
        let (tabs, queued) = {
            let tabs = lock(&self.fa_tabs);
            (tabs.tabs.len(), tabs.queue.len())
        };
        State {
            chat: self.chat_name.clone(),
            running,
            auto_running,
            workers,
            total,
            done,
            position,
            sauce: SauceState { remaining: self.services.sauce.remaining(), off: self.services.sauce.off() },
            fluffle: self.services.fluffle.status().map(|status| status.as_str()),
            counts,
            notices,
            to_clear,
            auto_rule: self.rule.get(),
            job,
            nuking,
            seq,
            rows,
            history,
            fa_left: queued + tabs,
            bluesky: lock(&self.accounts).bluesky.is_some(),
            deleting: lock(&self.deleting)
                .iter()
                .map(|(message, due)| Deleting { message: *message, left_ms: due.saturating_duration_since(Instant::now()).as_millis() as u64 })
                .collect(),
        }
    }

    /// The state with no rows: the answer of a button that changed no card.
    pub fn answer(&self) -> State {
        self.state(self.seq())
    }

    // --- deleting from Telegram --------------------------------------------------------------------

    /// Deletes a message from Telegram after `UNDO_WINDOW`, unless Undo takes it back first; its card keeps a copy
    /// of the picture. A kept card's message stays. A delete that fails then becomes a notice.
    pub async fn delete_message(&self, message: i64) -> Result<()> {
        if self.board().rows.get(&message).is_some_and(|row| row.kept == Some(true)) {
            return Ok(());
        }
        let window = *lock(&self.undo_window);
        if window.is_zero() {
            return self.delete_now(&[message]).await.into_iter().next().map_or(Ok(()), |(_, result)| result);
        }
        lock(&self.deleting).insert(message, Instant::now() + window);
        if let Some(live) = self.me.upgrade() {
            tokio::spawn(async move {
                tokio::time::sleep(window).await;
                live.delete_due(false).await;
            });
        }
        Ok(())
    }

    /// Deletes the messages whose wait is over, or all that wait with `all`, together.
    pub async fn delete_due(&self, all: bool) {
        let due: Vec<i64> = {
            let mut deleting = lock(&self.deleting);
            let now = Instant::now();
            let due: Vec<i64> = deleting.iter().filter(|(_, when)| all || **when <= now).map(|(message, _)| *message).collect();
            for message in &due {
                deleting.remove(message);
            }
            due
        };
        for (message, result) in self.delete_now(&due).await {
            if let Err(error) = result {
                self.notice(format!("Message #{message} stays in Telegram: {error:#}"));
            }
        }
    }

    async fn delete_now(&self, messages: &[i64]) -> Vec<(i64, Result<()>)> {
        let messages: Vec<i64> = {
            let board = self.board();
            messages.iter().copied().filter(|message| board.rows.get(message).is_none_or(|row| row.kept != Some(true))).collect()
        };
        if messages.is_empty() {
            return vec![];
        }
        let results = match chat::clear_messages(&*self.telegram, self.chat, &messages, &self.folder.kept).await {
            Ok(results) => results,
            Err(error) => return messages.iter().map(|message| (*message, Err(anyhow::anyhow!("{error:#}")))).collect(),
        };
        let mut board = self.board();
        results
            .into_iter()
            .map(|(message, result)| {
                let result = result.map(|_| {
                    if let Err(error) = storage::record_deleted(&self.folder.results, message) {
                        board.notice(format!("Could not write results.jsonl: {error}"));
                    }
                    board.set_deleted(message);
                });
                (message, result)
            })
            .collect()
    }

    /// Takes back every delete still waiting: those messages stay in Telegram, their cards kept there.
    pub fn undo_delete(&self) -> State {
        let taken: Vec<i64> = std::mem::take(&mut *lock(&self.deleting)).into_keys().collect();
        let before = self.seq();
        let mut board = self.board();
        for message in &taken {
            board.record_kept(*message, true);
        }
        if !taken.is_empty() {
            let numbers: Vec<String> = taken.iter().map(|message| format!("#{message}")).collect();
            board.notice(format!("Kept {} in Telegram.", numbers.join(", ")));
        }
        drop(board);
        self.state(before)
    }

    /// Deletes from Telegram the messages whose pictures are now all in your favorites (or skipped, when the chat
    /// choice says so), and the look-alikes you called the same as them.
    pub async fn clear_done(&self, messages: &[i64]) {
        let wanted = {
            let board = self.board();
            if !board.delete_after {
                return;
            }
            // The look-alikes you called the same as one of these go with it.
            let followers = board.rows.iter().filter(|(_, row)| row.duplicate.as_ref().is_some_and(|dup| dup.checked == Some(true) && messages.contains(&dup.of))).map(|(other, _)| *other);
            messages.iter().copied().chain(followers).collect::<Vec<_>>()
        };
        for message in wanted {
            let due = {
                let board = self.board();
                board.rows.get(&message).is_some_and(|row| row.deleted != Some(true) && row.kept != Some(true) && board.finished(row))
            };
            if due && let Err(error) = self.delete_message(message).await {
                self.notice(format!("Message #{message} stays in Telegram: {error:#}"));
            }
        }
    }

    /// Replies to a saved message in its own chat, so tapping the quote in Telegram jumps to it. The previous reply
    /// is deleted first, so they don't pile up.
    pub async fn show_in_telegram(&self, message: i64) -> Result<(), Refusal> {
        let gone = |error: anyhow::Error| Refusal::BadGateway(format!("Telegram didn't take it: {error:#}"));
        let found = self.telegram.messages(self.chat, &[message]).await.map_err(|error| gone(error.into()))?;
        if found.into_iter().flatten().next().is_none() {
            return Err(Refusal::NotFound(format!("Telegram no longer has message {message}")));
        }
        let pointer = self.folder.root.join("telegram-pointer.txt");
        let previous = std::fs::read_to_string(&pointer).ok().and_then(|text| text.trim().parse::<i64>().ok());
        if let Some(previous) = previous
            && let Err(error) = self.telegram.delete_messages(self.chat, &[previous]).await
        {
            // already deleted by hand, for example; the new reply still goes out
            self.folder.log(&format!("The previous reply to Show in Telegram stays in {}: {error}", self.chat_name));
        }
        let sent = self.telegram.reply_to(self.chat, message, "↑ found with Yiff 'Em All").await.map_err(|error| gone(error.into()))?;
        std::fs::write(&pointer, format!("{sent}\n")).map_err(|error| gone(error.into()))?;
        self.notice(format!("Open {} in Telegram and tap the quote in the newest message.", self.chat_name));
        Ok(())
    }

    /// Runs a future without making the page wait for it; its error becomes a notice.
    pub(crate) fn later(self: &Arc<Self>, what: &'static str, work: impl Future<Output = Result<()>> + Send + 'static) {
        let live = Arc::clone(self);
        let task = tokio::spawn(async move {
            if let Err(error) = work.await {
                live.notice(format!("{what} stopped: {error:#}"));
                live.folder.log_error(&error);
            }
        });
        let mut background = lock(&self.background);
        background.retain(|task| !task.is_finished());
        background.push(task);
    }

    // --- Fur Affinity tabs -------------------------------------------------------------------------

    /// A Fur Affinity post was favorited ("already"), skipped ("skipped") or found deleted ("gone") in the browser:
    /// every card of it waiting for you takes that state, and so does a skipped one now favorited, or a favorite you
    /// removed there. Returns the messages that changed.
    pub fn mark_fa_done(&self, post: &str, state: MatchState) -> Vec<i64> {
        let before: &[MatchState] = match state {
            MatchState::Already => &[MatchState::WouldFavorite, MatchState::Skipped],
            MatchState::Skipped => &[MatchState::WouldFavorite, MatchState::Already],
            _ => &[MatchState::WouldFavorite],
        };
        lock(&self.fa_tabs).tabs.remove(post);
        self.fill_fa_tabs(None);
        let mut board = self.board();
        let changed: Vec<i64> = board
            .rows
            .iter()
            .filter(|(_, row)| row.matches.iter().any(|found| found.site.as_deref() == Some("furaffinity") && found.post == post && found.state.is_some_and(|s| before.contains(&s))))
            .map(|(message, _)| *message)
            .collect();
        for message in &changed {
            board.record_choice(*message, post, state, false, Some("furaffinity"));
        }
        changed
    }

    /// The Fur Affinity posts waiting for a choice, oldest first, that are on cards not kept.
    fn waiting_fa(&self) -> Vec<String> {
        let rule = self.rule.get();
        let board = self.board();
        let mut posts: Vec<String> = vec![];
        for row in board.rows.values().filter(|row| row.kept != Some(true)) {
            for found in row.matches.iter().filter(|found| found.site.as_deref() == Some("furaffinity") && rule.waits(found, &row.matches)) {
                if !posts.contains(&found.post) {
                    posts.push(found.post.clone());
                }
            }
        }
        posts
    }

    /// Queues the Fur Affinity posts you picked: the browser opens `FA_TABS` of them at a time, each address ending
    /// in `suffix`, and its script favorites them. Returns how many were added.
    pub fn favorite_on_fa(&self, posts: &[String], suffix: &str) -> usize {
        let waiting = self.waiting_fa();
        let added = {
            let mut tabs = lock(&self.fa_tabs);
            let mut added = 0;
            for post in posts {
                if waiting.contains(post) && !tabs.queue.contains(post) && !tabs.tabs.contains_key(post) {
                    tabs.queue.push(post.clone());
                    added += 1;
                }
            }
            tabs.suffix = suffix.to_owned();
            added
        };
        self.fill_fa_tabs(None);
        added
    }

    /// Opens queued posts while fewer than `FA_TABS` tabs wait for their script. A tab silent for two minutes
    /// (closed, or stuck on a check) gives its place up.
    pub fn fill_fa_tabs(&self, now: Option<Instant>) {
        let now = now.unwrap_or_else(Instant::now);
        let urls: Vec<String> = {
            let mut state = lock(&self.fa_tabs);
            state.tabs.retain(|_, opened| now.saturating_duration_since(*opened) <= FA_TAB_WAIT);
            let mut urls = vec![];
            while !state.queue.is_empty() && state.tabs.len() < FA_TABS {
                let post = state.queue.remove(0);
                urls.push(format!("{}/view/{post}/{}", furaffinity::SITE, state.suffix));
                state.tabs.insert(post.clone(), now);
                state.opened.insert(post);
            }
            urls
        };
        for url in urls {
            (self.open_tab)(&url);
        }
    }

    /// Forgets the picked posts not opened yet; the open tabs still report what they do.
    pub fn stop_fa(&self) {
        let mut tabs = lock(&self.fa_tabs);
        tabs.queue.clear();
        tabs.tabs.clear();
    }

    /// Opens up to `count` waiting Fur Affinity posts, oldest first, in the browser, each address ending in `suffix`.
    /// Returns (opened, left).
    pub fn open_on_fa(&self, count: usize, suffix: &str) -> (usize, usize) {
        let waiting = self.waiting_fa();
        let (urls, left) = {
            let mut tabs = lock(&self.fa_tabs);
            let fresh: Vec<String> = waiting.into_iter().filter(|post| !tabs.opened.contains(post)).collect();
            let left = fresh.len().saturating_sub(count);
            let chosen: Vec<String> = fresh.into_iter().take(count).collect();
            let urls: Vec<String> = chosen.iter().map(|post| format!("{}/view/{post}/{suffix}", furaffinity::SITE)).collect();
            tabs.opened.extend(chosen);
            (urls, left)
        };
        for url in &urls {
            (self.open_tab)(url);
        }
        (urls.len(), left)
    }

    // --- previews of e621 posts --------------------------------------------------------------------

    /// Keeps the image links of the posts e621 was asked about; posts it no longer has are missing from `found`.
    pub fn remember_previews(&self, asked: &[String], found: &HashMap<String, crate::e621::PostFiles>) {
        if let Err(error) = lock(&self.previews).remember(asked, found) {
            self.notice(format!("Could not write previews.jsonl: {error}"));
        }
    }
}
