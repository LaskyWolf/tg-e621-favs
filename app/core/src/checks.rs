//! A check: every message looked up, its matches decided, and the progress kept so the next check goes on.
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Error, Result};
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use tokio::sync::{OnceCell, Semaphore};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::furaffinity::{self, Unavailable};
use crate::lookup::{Found, Item, Services, look_up};
use crate::outcomes::{check_already, decided_again, mark_wrong};
use crate::services::LimitReached;
use crate::shared::{Rule, lock};
use crate::storage::{self, PostKey, WrongKey};
use crate::types::{Match, MatchState, Outcome, Row};

pub const DEFAULT_WORKERS: usize = 4;

pub type Notice = Arc<dyn Fn(&str) + Send + Sync>;
/// Receives every finished card before it is written to results.jsonl, and may change it on the way (the board gives
/// it its number and its duplicates).
pub type Report = Arc<dyn Fn(&mut Row) + Send + Sync>;
/// Deletes a message from Telegram once its pictures are all in your favorites.
pub type Delete = Arc<dyn Fn(i64) -> BoxFuture<'static, Result<()>> + Send + Sync>;

/// The posts you turned down and the matches you judged, which a check reads while it runs and the board changes.
#[derive(Debug, Default)]
pub struct Choices {
    /// (site, post) → Skipped or Undone, so another message finding the post doesn't favorite it.
    pub refused: Mutex<HashMap<PostKey, MatchState>>,
    /// (message, site, post) → true for a match you said isn't your picture, false for one you said is.
    pub wrong: Mutex<HashMap<WrongKey, bool>>,
}

/// How a check runs and what it keeps.
#[derive(Debug, Clone)]
pub struct Options {
    /// Favorite the trusted matches (a dry run only marks them "would_favorite").
    pub apply: bool,
    /// Also favorite what the automatic rule allows, when its post is liked enough.
    pub auto: bool,
    /// Whether progress is recorded in `seen` and `position`; false keeps a terminal dry run a preview.
    pub remember: bool,
    pub workers: usize,
    /// Lists each finished message. With None, every message given is searched.
    pub seen: Option<PathBuf>,
    /// Holds the newest message with every older one finished too.
    pub position: Option<PathBuf>,
    /// Every finished message is appended here.
    pub results: Option<PathBuf>,
    pub delete_skipped: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { apply: false, auto: false, remember: false, workers: DEFAULT_WORKERS, seen: None, position: None, results: None, delete_skipped: true }
    }
}

/// What a check found, over every message it finished.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub matched: usize,
    pub unmatched: usize,
    pub failed: usize,
}

/// Which messages are finished: seen.txt lists each one, and position.txt the newest with every older one finished
/// too, so the next check starts after it.
struct Progress {
    seen_path: Option<PathBuf>,
    position_path: Option<PathBuf>,
    remember: bool,
    seen: HashSet<String>,
    waiting: VecDeque<i64>,
    finished: HashSet<i64>,
}

impl Progress {
    fn new(options: &Options) -> Result<Self> {
        let seen = match options.seen.as_deref().map(std::fs::read_to_string) {
            Some(Ok(text)) => text.split_whitespace().map(str::to_owned).collect(),
            Some(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => HashSet::new(),
            Some(Err(error)) => return Err(error.into()),
            None => HashSet::new(),
        };
        Ok(Self {
            seen_path: options.seen.clone(),
            position_path: options.position.clone(),
            remember: options.remember,
            seen,
            waiting: VecDeque::new(),
            finished: HashSet::new(),
        })
    }

    /// Queues the message in order; true when an earlier check finished it already.
    fn skips(&mut self, message: i64) -> Result<bool> {
        self.waiting.push_back(message);
        if !self.seen.contains(&message.to_string()) {
            return Ok(false);
        }
        self.finish(message)?;
        Ok(true)
    }

    fn done(&mut self, message: i64) -> Result<()> {
        if let (true, Some(path)) = (self.remember, &self.seen_path) {
            use std::io::Write;
            writeln!(std::fs::OpenOptions::new().create(true).append(true).open(path)?, "{message}")?;
        }
        self.finish(message)
    }

    fn finish(&mut self, message: i64) -> Result<()> {
        // Messages finish out of order, so the position only moves over an unbroken run of them.
        let (true, Some(path)) = (self.remember, &self.position_path) else { return Ok(()) };
        self.finished.insert(message);
        let mut last = None;
        while let Some(first) = self.waiting.front().copied().filter(|first| self.finished.contains(first)) {
            self.waiting.pop_front();
            self.finished.remove(&first);
            last = Some(first);
        }
        if let Some(last) = last {
            let temporary = path.with_extension("tmp");
            std::fs::write(&temporary, format!("{last}\n"))?;
            std::fs::rename(&temporary, path)?; // a crash mid-write can't damage the position
        }
        Ok(())
    }
}

/// An error that several messages wait for, kept so each gets it: `limit` says the run must stop.
#[derive(Debug, Clone)]
struct Shared {
    text: String,
    limit: bool,
}

fn is_limit(error: &Error) -> bool {
    error.chain().any(|cause| cause.is::<LimitReached>())
}

impl Shared {
    fn of(error: &Error) -> Self {
        Self { text: format!("{error:#}"), limit: is_limit(error) }
    }

    fn error(&self) -> Error {
        if self.limit { LimitReached(self.text.clone()).into() } else { anyhow::anyhow!("{}", self.text) }
    }
}

type Decision = Arc<OnceCell<std::result::Result<Match, Shared>>>;

/// Gives each match its state. A post saved in several messages is decided once, and the others follow.
pub struct Decider {
    services: Arc<Services>,
    fa: Mutex<Option<Arc<furaffinity::Account>>>,
    rule: Arc<Rule>,
    notice: Notice,
    apply: bool,
    auto: bool,
    choices: Arc<Choices>,
    /// (site, post) → the decision of the first message that found it.
    asked: Mutex<HashMap<PostKey, Decision>>,
}

impl Decider {
    pub fn new(services: Arc<Services>, fa: Option<Arc<furaffinity::Account>>, rule: Arc<Rule>, notice: Notice, options: &Options, choices: Arc<Choices>) -> Self {
        Self { services, fa: Mutex::new(fa), rule, notice, apply: options.apply, auto: options.auto, choices, asked: Mutex::new(HashMap::new()) }
    }

    /// Decides the matches of one message; `moving` when it holds a video or GIF.
    pub async fn settle(&self, matches: &mut [Match], moving: bool) -> Result<()> {
        // e621 first: a Fur Affinity copy of a picture already in your e621 favorites is left alone
        let mut order: Vec<usize> = (0..matches.len()).collect();
        order.sort_by_key(|&at| matches[at].site.as_deref() == Some("furaffinity"));
        for at in order {
            if matches[at].site.as_deref() == Some("furaffinity") && self.rule.get().in_e621_favorites(matches) {
                matches[at].state = Some(MatchState::WouldFavorite);
                continue;
            }
            let key = (matches[at].site.clone(), matches[at].post.clone());
            let cell = Arc::clone(lock(&self.asked).entry(key).or_default());
            let first_asked = std::sync::atomic::AtomicBool::new(false);
            let first = cell
                .get_or_init(|| async {
                    first_asked.store(true, std::sync::atomic::Ordering::SeqCst);
                    let mut item = matches[at].clone();
                    match self.decide(&mut item, moving).await {
                        Ok(()) => Ok(item),
                        Err(error) => Err(Shared::of(&error)),
                    }
                })
                .await;
            let first = first.as_ref().map_err(Shared::error)?;
            let item = &mut matches[at];
            if first_asked.load(std::sync::atomic::Ordering::SeqCst) {
                *item = first.clone();
            } else {
                item.post_score = first.post_score.or(item.post_score);
                item.views = first.views.or(item.views);
                item.faves = first.faves.or(item.faves);
                // The first message's match may wait for you while this one is sure to be the picture.
                let state = if first.in_favorites == Some(true) { MatchState::Already } else { first.state.unwrap_or(MatchState::WouldFavorite) };
                item.state = Some(decided_again(state));
            }
            check_already(item, moving);
        }
        Ok(())
    }

    async fn decide(&self, item: &mut Match, moving: bool) -> Result<()> {
        let key = (item.site.clone(), item.post.clone());
        let refused = lock(&self.choices.refused).get(&key).copied();
        let on_fa = item.site.as_deref() == Some("furaffinity");
        if let Some(state) = refused {
            item.state = Some(state);
        } else if item.wrong == Some(true) {
            // not your picture: only whether the post is in your favorites already
            let state = if on_fa { MatchState::WouldFavorite } else { self.already_or_waiting(&item.post).await? };
            item.state = Some(state);
        } else if on_fa {
            self.decide_on_fa(item, moving).await?;
        } else {
            self.decide_on_e621(item, moving).await?;
        }
        Ok(())
    }

    async fn decide_on_e621(&self, item: &mut Match, moving: bool) -> Result<()> {
        if self.apply && item.trusted {
            item.state = Some(self.favorite(&item.post).await?);
        } else if self.auto && self.rule.get().auto_match(item, moving) {
            self.decide_by_score(item).await?;
        } else {
            item.state = Some(self.already_or_waiting(&item.post).await?);
        }
        Ok(())
    }

    async fn already_or_waiting(&self, post: &str) -> Result<MatchState> {
        Ok(if self.services.e621.is_favorite(post).await? { MatchState::Already } else { MatchState::WouldFavorite })
    }

    async fn favorite(&self, post: &str) -> Result<MatchState> {
        Ok(if self.services.e621.favorite(post).await? { MatchState::Favorited } else { MatchState::Already })
    }

    async fn decide_on_fa(&self, item: &mut Match, moving: bool) -> Result<()> {
        item.state = Some(MatchState::WouldFavorite);
        let rule = self.rule.get();
        let fa = lock(&self.fa).clone();
        let Some(fa) = fa.filter(|_| self.auto && rule.auto_match(item, moving)) else { return Ok(()) };
        match fa.favorite_if_liked(&item.post, |views, favorites| rule.fa_liked(views, favorites)).await {
            Ok((state, shown)) => {
                item.state = Some(state);
                if let Some((views, faves)) = shown {
                    item.views = Some(views);
                    item.faves = Some(faves);
                }
                if state == MatchState::Favorited {
                    item.auto = Some(true);
                }
            }
            Err(error) => match error.downcast_ref::<Unavailable>() {
                Some(unavailable) => {
                    (self.notice)(&format!("Fur Affinity matches wait for you for the rest of this check: {unavailable}"));
                    *lock(&self.fa) = None;
                }
                None => return Err(error),
            },
        }
        Ok(())
    }

    async fn decide_by_score(&self, item: &mut Match) -> Result<()> {
        let posts = self.services.e621.posts(std::slice::from_ref(&item.post)).await?;
        item.state = Some(MatchState::WouldFavorite);
        let Some(post) = posts.get(&item.post) else { return Ok(()) };
        item.post_score = Some(post.score);
        if post.favorited {
            item.state = Some(MatchState::Already);
        } else if post.score >= self.rule.get().score {
            item.state = Some(self.favorite(&item.post).await?);
            item.auto = Some(true);
        }
        Ok(())
    }
}

/// A check of the items given, oldest first.
pub struct Check {
    pub services: Arc<Services>,
    /// Fur Affinity, when logged in: for the automatic favorites there.
    pub fa: Option<Arc<furaffinity::Account>>,
    pub rule: Arc<Rule>,
    pub choices: Arc<Choices>,
    pub options: Options,
    pub report: Report,
    pub notice: Notice,
    /// Awaited for each message whose pictures are all in your favorites, newly or from before.
    pub delete: Option<Delete>,
}

fn failed_row(item: &Item, apply: bool, error: &Error) -> Row {
    row_of(item, apply, Outcome::Failed, None, Some(format!("{error:#}")))
}

fn row_of(item: &Item, apply: bool, outcome: Outcome, found: Option<Found>, error: Option<String>) -> Row {
    let mut extra = serde_json::Map::new();
    let mut row = Row {
        seq: 0,
        liked_on: None,
        chosen: None,
        message: item.id(),
        date: item.date(),
        apply,
        outcome,
        kept: None,
        source: None,
        images: vec![],
        matches: vec![],
        closest: None,
        missed: 0,
        notes: vec![],
        tweets: None,
        error,
        deleted: None,
        duplicate: None,
        moving: None,
        extra: serde_json::Map::new(),
    };
    if let Some(found) = found {
        extra.insert("file".into(), found.file.into());
        extra.insert("looks".into(), found.looks.into());
        if let Some(seconds) = found.seconds {
            extra.insert("seconds".into(), seconds.into());
        }
        row.source = Some(found.source.to_owned());
        row.moving = found.moving.then_some(true);
        row.images = found.images;
        row.matches = found.matches;
        row.closest = found.closest;
        row.missed = found.missed;
        row.notes = found.notes;
        row.tweets = Some(found.tweets);
        row.extra = extra;
    }
    row
}

impl Check {
    /// Handles items given oldest first and returns how many pictures matched, were missed and failed.
    ///
    /// Without `apply`, matches are only marked "would_favorite" for someone to decide on later, except that `auto`
    /// favorites the ones the automatic rule allows when their post is liked enough. The position stops before a
    /// message that failed, so the next run returns to it; the seen file keeps later finished messages from being
    /// searched again. A service that keeps refusing stops the run (and says so through `notice`). An error of the
    /// stream of items ends the check and is returned.
    pub async fn run(self, items: BoxStream<'_, Result<Item>>) -> Result<Counts> {
        let check = Arc::new(self);
        let progress = Arc::new(Mutex::new(Progress::new(&check.options)?));
        let decider = Arc::new(Decider::new(
            Arc::clone(&check.services),
            check.fa.clone(),
            Arc::clone(&check.rule),
            Arc::clone(&check.notice),
            &check.options,
            Arc::clone(&check.choices),
        ));
        let job = Handle { check: Arc::clone(&check), decider, progress, counts: Arc::default(), stop: CancellationToken::new(), limit: Arc::default() };
        // the first error of a message's own bookkeeping (a file that can't be written) ends the check
        let problem: Arc<Mutex<Option<Error>>> = Arc::default();
        let mut tasks = JoinSet::new();
        let broken = feed(&job, items, &problem, &mut tasks).await?;
        finish(&mut tasks, &job.stop, broken.is_some() || job.stop.is_cancelled()).await?;
        if let Some(text) = lock(&job.limit).take() {
            (check.notice)(&format!("Stopped: {text}. Run again later to continue."));
        }
        if let Some(error) = broken.or_else(|| lock(&problem).take()) {
            return Err(error);
        }
        let counts = *lock(&job.counts);
        Ok(counts)
    }
}

/// Starts a task for each item not finished before, `workers` at a time, until the items end or the check stops.
/// Returns the error of the stream of items when it broke.
async fn feed(job: &Handle, mut items: BoxStream<'_, Result<Item>>, problem: &Arc<Mutex<Option<Error>>>, tasks: &mut JoinSet<()>) -> Result<Option<Error>> {
    let slots = Arc::new(Semaphore::new(job.check.options.workers.max(1)));
    loop {
        let next = tokio::select! { () = job.stop.cancelled() => break, next = items.next() => next };
        let item = match next {
            None => break,
            Some(Ok(item)) => item,
            Some(Err(error)) => return Ok(Some(error)),
        };
        if lock(&job.progress).skips(item.id())? {
            continue;
        }
        let permit = tokio::select! { () = job.stop.cancelled() => break, permit = Arc::clone(&slots).acquire_owned() => permit? };
        let (job, stop, problem) = (job.clone(), job.stop.clone(), Arc::clone(problem));
        tasks.spawn(async move {
            if let Err(error) = job.handle(item, permit).await {
                lock(&problem).get_or_insert(error);
                stop.cancel();
            }
        });
    }
    Ok(None)
}

/// Waits for the started tasks, aborting them once the check stops. A task that crashed ends the check.
async fn finish(tasks: &mut JoinSet<()>, stop: &CancellationToken, mut aborted: bool) -> Result<()> {
    if aborted {
        tasks.abort_all();
    }
    while !tasks.is_empty() {
        tokio::select! {
            () = stop.cancelled(), if !aborted => {
                tasks.abort_all();
                aborted = true;
            }
            Some(done) = tasks.join_next() => {
                if let Err(error) = done && error.is_panic() {
                    return Err(anyhow::anyhow!("A message's check crashed: {error}"));
                }
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
struct Handle {
    check: Arc<Check>,
    decider: Arc<Decider>,
    progress: Arc<Mutex<Progress>>,
    counts: Arc<Mutex<Counts>>,
    stop: CancellationToken,
    limit: Arc<Mutex<Option<String>>>,
}

impl Handle {
    async fn examine(&self, item: &Item) -> Result<Option<Found>> {
        let Some(mut found) = look_up(item, &self.check.services).await? else { return Ok(None) };
        for item_match in &mut found.matches {
            let key = (item.id(), item_match.site.clone(), item_match.post.clone());
            let judged = lock(&self.check.choices.wrong).get(&key).copied();
            if let Some(wrong) = judged {
                mark_wrong(item_match, wrong);
            }
        }
        self.decider.settle(&mut found.matches, found.moving).await?;
        Ok(Some(found))
    }

    fn record(&self, mut row: Row) -> Result<()> {
        (self.check.report)(&mut row);
        if let Some(path) = &self.check.options.results {
            storage::append_rows(path, [&row])?;
        }
        Ok(())
    }

    async fn handle(self, item: Item, permit: tokio::sync::OwnedSemaphorePermit) -> Result<()> {
        let apply = self.check.options.apply;
        let looked = self.examine(&item).await;
        drop(permit);
        let found = match looked {
            Err(error) if is_limit(&error) => {
                let text = error.chain().find_map(|cause| cause.downcast_ref::<LimitReached>()).map_or_else(|| error.to_string(), |limit| limit.0.clone());
                lock(&self.limit).get_or_insert(text);
                self.stop.cancel();
                return Ok(());
            }
            Err(error) => {
                lock(&self.counts).failed += 1;
                return self.record(failed_row(&item, apply, &error));
            }
            Ok(None) => return lock(&self.progress).finish(item.id()),
            Ok(Some(found)) => found,
        };
        {
            let mut counts = lock(&self.counts);
            counts.matched += found.matches.len();
            counts.unmatched += found.missed as usize;
        }
        let rule = self.check.rule.get();
        let outcome = rule.outcome_of(&found.matches, &found.tweets);
        let done = rule.done_with(&found.matches, found.missed, self.check.options.delete_skipped);
        self.record(row_of(&item, apply, outcome, Some(found), None))?;
        if let (true, Some(delete)) = (done, &self.check.delete)
            && let Err(error) = delete(item.id()).await
        {
            (self.check.notice)(&format!("Message {} stays in Telegram: {error:#}", item.id()));
        }
        lock(&self.progress).done(item.id())
    }
}
