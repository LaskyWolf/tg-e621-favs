//! The long jobs the page starts on a chat: checks, deleting from Telegram, and the one-time upkeep of old cards.
//! Each job tells the page how it ended through a notice. A job is stopped by its `CancellationToken`.
use std::collections::VecDeque;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use serde_json::json;
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;

use crate::bluesky;
use crate::chat::{self, Pages};
use crate::checks::{Check, Counts, Delete, Options, Report};
use crate::furaffinity;
use crate::live::{JobState, Live, Refusal, Running};
use crate::lookup::Item;
use crate::pictures;
use crate::shared::lock;
use crate::storage;
use crate::telegram::{Filter, Message};
use crate::types::Row;
use crate::likes::{self, SITES};

/// Messages asked of Telegram at once.
const BATCH: usize = 100;

/// What one source of a job has counted: its messages `total` and how many are `done`. Sources checked together each
/// have their own, and the page sums them.
#[derive(Debug, Default)]
pub struct Counter(Mutex<(Option<i64>, Option<i64>)>);

impl Counter {
    pub fn total(&self) -> Option<i64> {
        lock(&self.0).0
    }

    pub fn done(&self) -> Option<i64> {
        lock(&self.0).1
    }

    pub fn set(&self, total: Option<i64>, done: Option<i64>) {
        *lock(&self.0) = (total, done);
    }

    fn add_total(&self, by: i64) {
        let mut counts = lock(&self.0);
        counts.0 = Some(counts.0.unwrap_or(0) + by);
    }

    fn add_done(&self, by: i64) {
        let mut counts = lock(&self.0);
        counts.1 = Some(counts.1.unwrap_or(0) + by);
    }
}

/// What Check again says once done: the misses it searched, and those already deleted from Telegram.
pub fn rechecked(searched: usize, gone: usize) -> String {
    let mut text = format!("Checked {searched} {}.", if searched == 1 { "miss again" } else { "misses again" }).replace("miss again", "miss again");
    if gone > 0 {
        text += &format!(" {gone} {} already deleted from Telegram.", if gone == 1 { "was" } else { "were" });
    }
    text
}

/// What a job the page started does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// The new messages, then the saved videos and GIFs.
    Check,
    /// The chat and your likes, all at once.
    Everything,
    Likes(String),
    Videos,
    /// The misses, again.
    Recheck,
    /// Delete the finished messages from Telegram, the oldest `limit` of them when given.
    Clear(Option<usize>),
}

impl Job {
    /// What the page's lamps say the job does.
    pub fn kind(&self) -> &'static str {
        match self {
            Job::Recheck => "recheck",
            Job::Clear(_) => "clear",
            _ => "check",
        }
    }
}

/// The items of a chat's pages, each passed through `pick`, which may drop it.
fn items_of(pages: Box<dyn Pages>, pick: impl FnMut(Message) -> Option<Item> + Send + 'static) -> BoxStream<'static, Result<Item>> {
    stream::unfold((pages, VecDeque::<Message>::new(), pick), |(mut pages, mut buffer, mut pick)| async move {
        loop {
            while let Some(message) = buffer.pop_front() {
                if let Some(item) = pick(message) {
                    return Some((Ok(item), (pages, buffer, pick)));
                }
            }
            match pages.next_page().await {
                Ok(page) if page.is_empty() => return None,
                Ok(page) => buffer.extend(page),
                Err(error) => {
                    // the error ends the stream: the next call finds nothing
                    return Some((Err(error.into()), (Box::new(Empty), buffer, pick)));
                }
            }
        }
    })
    .boxed()
}

struct Empty;

#[async_trait::async_trait]
impl Pages for Empty {
    fn total(&self) -> usize {
        0
    }

    async fn next_page(&mut self) -> chat::Result<Vec<Message>> {
        Ok(vec![])
    }
}

/// Runs `work` until it ends or `cancel` is called; None when it was stopped.
async fn until_stopped<T>(cancel: &CancellationToken, work: impl Future<Output = T>) -> Option<T> {
    tokio::select! { () = cancel.cancelled() => None, done = work => Some(done) }
}

impl Live {
    /// A new counter for a source of the job being started.
    fn counter(&self) -> Arc<Counter> {
        let counter = Arc::new(Counter::default());
        lock(&self.jobs).counters.push(Arc::clone(&counter));
        counter
    }

    /// Starts the job the page asked for as the running task; the page's lamps show `job.kind()`.
    pub(crate) fn start_task(self: &Arc<Self>, job: Job) -> Result<(), Refusal> {
        let cancel = CancellationToken::new();
        let live = Arc::clone(self);
        let token = cancel.clone();
        let mut jobs = lock(&self.jobs);
        if jobs.checking() {
            return Err(Refusal::Conflict("A run is already going.".into()));
        }
        jobs.counters.clear(); // a new job counts from zero, not on top of the sources of the last one
        jobs.job = Some(job.kind());
        let handle = tokio::spawn(async move { live.run_job(job, token).await });
        jobs.task = Some(Running { handle, cancel });
        Ok(())
    }

    pub(crate) fn start_auto(self: &Arc<Self>, everything: bool) -> Result<(), Refusal> {
        let cancel = CancellationToken::new();
        let live = Arc::clone(self);
        let token = cancel.clone();
        let mut jobs = lock(&self.jobs);
        if jobs.auto.as_ref().is_some_and(|running| !running.handle.is_finished()) {
            return Err(Refusal::Conflict("Auto-favoriting is already going.".into()));
        }
        jobs.nuking = everything;
        let handle = tokio::spawn(async move { crate::autofavorite::AutoFavorite::new(&live, everything).run(&token).await });
        jobs.auto = Some(Running { handle, cancel });
        Ok(())
    }

    async fn run_job(self: &Arc<Self>, job: Job, cancel: CancellationToken) {
        match job {
            Job::Check => {
                let counter = self.counter();
                self.check_all(&counter, &cancel).await;
            }
            Job::Everything => self.check_everything(&cancel).await,
            Job::Likes(site) => {
                let counter = self.counter();
                self.import_likes(&site, &counter, &cancel).await;
            }
            Job::Videos => {
                let counter = self.counter();
                self.check_videos(&counter, &cancel).await;
            }
            Job::Recheck => self.recheck(&cancel).await,
            Job::Clear(limit) => {
                let counter = self.counter();
                self.clear_leftover(limit, &counter, &cancel).await;
            }
        }
    }

    /// A check of `items` with the page's settings; the rest says whether and where the run is kept.
    async fn check(self: &Arc<Self>, items: BoxStream<'static, Result<Item>>, seen: Option<PathBuf>, position: Option<PathBuf>, remember: bool, report: Option<Report>, delete: bool) -> Result<Counts> {
        let (workers, delete_skipped, deleting) = {
            let board = self.board();
            (lock(&self.jobs).workers, board.delete_skipped, board.delete_after)
        };
        let live = Arc::clone(self);
        let notice_live = Arc::clone(self);
        let report: Report = report.unwrap_or_else(|| Arc::new(move |row: &mut Row| live.report(row)));
        let deleter = Arc::clone(self);
        let delete: Option<Delete> = (delete && deleting).then(|| {
            Arc::new(move |message| {
                let live = Arc::clone(&deleter);
                Box::pin(async move { live.delete_message(message).await }) as futures_util::future::BoxFuture<'static, Result<()>>
            }) as Delete
        });
        let check = Check {
            services: Arc::clone(&self.services),
            fa: self.fa().0,
            rule: Arc::clone(&self.rule),
            choices: Arc::clone(&self.choices),
            options: Options { apply: false, auto: true, remember, workers, seen, position, results: Some(self.folder.results.clone()), delete_skipped },
            report,
            notice: Arc::new(move |text: &str| notice_live.notice(text)),
            delete,
        };
        check.run(items).await
    }

    /// The Telegram chat's new messages, then the videos and GIFs saved before videos were searched.
    pub async fn check_all(self: &Arc<Self>, counter: &Arc<Counter>, cancel: &CancellationToken) {
        if self.run(counter, cancel).await {
            self.check_videos(counter, cancel).await;
        }
    }

    /// The Telegram chat and your Bluesky and X likes, all at the same time, each counting its own progress. A Stop
    /// ends all of them; a site that can't be read says why on the page and the others go on.
    pub async fn check_everything(self: &Arc<Self>, cancel: &CancellationToken) {
        let chat = self.counter();
        // Only connected accounts: reading X likes opens a window, which must not happen when you never signed in.
        let sites: Vec<_> = SITES.iter().filter(|site| self.likes_connected(site)).map(|site| (*site, self.counter())).collect();
        let chat_job = self.check_all(&chat, cancel);
        let site_jobs = futures_util::future::join_all(sites.iter().map(|(site, counter)| self.import_likes(site, counter, cancel)));
        tokio::join!(chat_job, site_jobs);
    }

    /// The chat's message count, at once. Returns the saved position.
    pub async fn refresh_progress(&self, counter: &Counter) -> Result<i64> {
        let position = storage::read_position(&self.folder.position)?;
        let total = self.telegram.message_count(self.chat, None).await?;
        counter.set(Some(total), None);
        Ok(position)
    }

    /// Adds to `done` the messages up to the saved position: the count less those after it. TDLib cannot count
    /// these, so the ones after it are read forward, which takes minutes for a big backlog: callers run it beside
    /// their work, which adds its own progress to the same counter.
    async fn count_finished(&self, counter: &Counter, position: i64) -> Result<()> {
        let Some(total) = counter.total().filter(|_| position > 0) else {
            counter.add_done(0);
            return Ok(());
        };
        let mut pages = self.telegram.history(self.chat, position).await?;
        let mut newer = 0;
        loop {
            let page = pages.next_page().await?;
            if page.is_empty() {
                break;
            }
            newer += page.len() as i64;
        }
        counter.add_done((total - newer).max(0));
        Ok(())
    }

    /// Reads where the chat stands, as opening it does, and starts the upkeep of old cards beside the page.
    pub async fn open(self: &Arc<Self>) -> Result<()> {
        let counter = self.counter();
        let position = self.refresh_progress(&counter).await?;
        let live = Arc::clone(self);
        self.later("Counting the messages to check", async move { live.count_finished(&counter, position).await });
        let live = Arc::clone(self);
        let marked = self.gifs_marked();
        self.later("Looking at the older cards", async move {
            if !marked {
                live.mark_gifs().await;
            }
            live.fill_looks().await;
            Ok(())
        });
        Ok(())
    }

    /// Stops every job and waits for them: the chat is closing.
    pub async fn shutdown(&self) {
        let (task, auto) = {
            let mut jobs = lock(&self.jobs);
            (jobs.task.take(), jobs.auto.take())
        };
        let mut handles: Vec<_> = std::mem::take(&mut *lock(&self.background));
        for running in [task, auto].into_iter().flatten() {
            running.cancel.cancel();
            handles.push(running.handle);
        }
        for handle in &handles {
            handle.abort();
        }
        for handle in handles {
            let _ = handle.await; // cancelled by the abort above
        }
    }

    /// Stops the check, or the auto-favoriting, and waits until it has said how it ended.
    pub async fn stop(&self, auto: bool) {
        let running = {
            let mut jobs = lock(&self.jobs);
            if auto { jobs.auto.take() } else { jobs.task.take() }
        };
        if let Some(running) = running {
            running.cancel.cancel();
            if let Err(error) = running.handle.await
                && error.is_panic()
            {
                self.notice(format!("A job crashed: {error}"));
            }
        }
    }

    /// Whether a check, or with `auto` the auto-favoriting, is going.
    pub fn is_running(&self, auto: bool) -> bool {
        let jobs = lock(&self.jobs);
        let running = if auto { &jobs.auto } else { &jobs.task };
        running.as_ref().is_some_and(|running| !running.handle.is_finished())
    }

    /// Goes through the chat's new messages from the saved position. False when stopped.
    pub(crate) async fn run(self: &Arc<Self>, counter: &Arc<Counter>, cancel: &CancellationToken) -> bool {
        let work = async {
            let position = self.refresh_progress(counter).await?;
            let (live, counted) = (Arc::clone(self), Arc::clone(counter));
            // Dropped with the run, so a stop also stops the count.
            let _count = AbortOnDropHandle::new(tokio::spawn(async move {
                if let Err(error) = live.count_finished(&counted, position).await {
                    eprintln!("[developer] The messages before the saved position could not be counted: {error:#}");
                }
            }));
            let pages = self.telegram.history(self.chat, position).await?;
            let counted = Arc::clone(counter);
            let items = items_of(pages, move |message| {
                counted.add_done(1);
                Some(Item::Chat(message))
            });
            self.check(items, Some(self.folder.seen.clone()), Some(self.folder.position.clone()), true, None, true).await
        };
        match until_stopped(cancel, work).await {
            None => {
                self.notice("Stopped. Start again to continue from the same place.");
                false
            }
            Some(Ok(_)) => {
                counter.set(counter.total(), counter.total()); // the count may still be going
                self.notice("Run finished.");
                true
            }
            Some(Err(error)) => {
                self.stopped("The run stopped", &error);
                true
            }
        }
    }

    /// Searches the misses again, for example after the matching rules changed. The position and seen.txt stay as
    /// they are, since these messages were already finished once.
    pub async fn recheck(self: &Arc<Self>, cancel: &CancellationToken) {
        // A card whose match you said isn't your picture would only find it again.
        let mut misses: Vec<(i64, bool)> = self
            .board()
            .rows
            .iter()
            // Failures too: one that failed here is not returned to by a run, which only goes on from its position.
            .filter(|(_, row)| matches!(row.outcome, crate::types::Outcome::NoMatch | crate::types::Outcome::Failed))
            .filter(|(_, row)| !row.matches.iter().any(|found| found.wrong == Some(true)))
            .map(|(message, row)| (*message, !row.notes.iter().any(|note| note.contains("not on e621"))))
            .collect();
        // Misses another site has are the likeliest to move, for example to the Twitter & Bluesky list.
        misses.sort_by_key(|(_, other_site_first)| *other_site_first);
        let misses: Vec<i64> = misses.into_iter().map(|(message, _)| message).collect();
        let gone = Arc::new(AtomicUsize::new(0));
        let counter = self.counter();
        counter.set(Some(misses.len() as i64), Some(0));
        let counter_each = Arc::clone(&counter);
        let items = {
            let (live, gone, counted) = (Arc::clone(self), Arc::clone(&gone), Arc::clone(&counter));
            let ids = misses.clone();
            stream::unfold(0usize, move |from| {
                let (live, gone, ids, counted) = (Arc::clone(&live), Arc::clone(&gone), ids.clone(), Arc::clone(&counted));
                async move {
                    if from >= ids.len() {
                        return None;
                    }
                    let batch = &ids[from..(from + BATCH).min(ids.len())];
                    let found = live.telegram.messages(live.chat, batch).await;
                    let page: Vec<Result<Item>> = match found {
                        Ok(found) => found
                            .into_iter()
                            .filter_map(|message| match message {
                                Some(message) => Some(Ok(Item::Chat(message))),
                                None => {
                                    gone.fetch_add(1, Ordering::SeqCst);
                                    counted.add_done(1); // nothing left to search: done for the bar
                                    None
                                }
                            })
                            .collect(),
                        Err(error) => vec![Err(error.into())],
                    };
                    Some((stream::iter(page), from + BATCH))
                }
            })
            .flatten()
            .inspect(move |_| counter_each.add_done(1))
            .boxed()
        };
        let work = self.check(items, None, Some(self.folder.position.clone()), false, None, true);
        match until_stopped(cancel, work).await {
            None => self.notice("Stopped checking misses."),
            Some(Ok(_)) => {
                let gone = gone.load(Ordering::SeqCst);
                self.notice(rechecked(misses.len() - gone, gone));
            }
            Some(Err(error)) => self.stopped("Checking misses stopped", &error),
        }
    }

    /// Checks the posts you liked on Bluesky or X that no earlier import finished. They become cards of this chat's
    /// board, tagged with `liked_on`; nothing is deleted anywhere.
    pub async fn import_likes(self: &Arc<Self>, site: &str, counter: &Arc<Counter>, cancel: &CancellationToken) {
        let name = if site == "bluesky" { "Bluesky" } else { "X" };
        counter.set(Some(0), Some(0));
        let (counted, tagged_counter, live) = (Arc::clone(counter), Arc::clone(counter), Arc::clone(self));
        let tag = site.to_owned();
        let report: Report = Arc::new(move |row: &mut Row| {
            row.liked_on = Some(tag.clone());
            tagged_counter.add_done(1);
            live.report(row);
        });
        let liked = likes::liked_posts(site, self.bluesky(), &self.window).map(move |liked| {
            counted.add_total(1);
            liked.map(Item::Liked)
        });
        let root = &self.folder.root;
        let work = self.check(liked.boxed(), Some(root.join(format!("likes-{site}-seen.txt"))), Some(root.join(format!("likes-{site}-position.txt"))), true, Some(report), false);
        match until_stopped(cancel, work).await {
            None => self.notice(format!("Stopped checking your {name} likes. Start again to continue.")),
            Some(Ok(_)) => {
                counter.set(counter.total(), counter.total());
                self.notice(format!("Checked your {name} likes."));
            }
            Some(Err(error)) => match (error.downcast_ref::<bluesky::Unavailable>().map(ToString::to_string)).or_else(|| error.downcast_ref::<furaffinity::Unavailable>().map(ToString::to_string)) {
                Some(why) => self.notice(why),
                None => self.stopped(&format!("Checking your {name} likes stopped"), &error),
            },
        }
    }

    /// Searches the videos and GIFs saved before videos were searched; ones already on the page are skipped.
    pub async fn check_videos(self: &Arc<Self>, counter: &Arc<Counter>, cancel: &CancellationToken) {
        let work = async {
            // The progress bar counts videos for this job, so a long check shows it is moving.
            // Videos and GIFs sent as files, and round video messages, have lists of their own.
            const KINDS: [Filter; 4] = [Filter::Video, Filter::Gif, Filter::VideoNote, Filter::Document];
            let mut total = 0;
            for kind in KINDS {
                total += self.telegram.message_count(self.chat, Some(kind)).await?;
            }
            counter.set(Some(total), Some(0));
            let mut parts = vec![];
            for kind in KINDS {
                let pages = self.telegram.history_of(self.chat, kind).await?;
                let (live, counted) = (Arc::clone(self), Arc::clone(counter));
                parts.push(items_of(pages, move |message| {
                    counted.add_done(1);
                    (message.is_moving() && !live.board().rows.contains_key(&message.id)).then_some(Item::Chat(message))
                }));
            }
            self.check(stream::iter(parts).flatten().boxed(), None, Some(self.folder.position.clone()), false, None, true).await
        };
        match until_stopped(cancel, work).await {
            None => self.notice("Stopped checking videos."),
            Some(Ok(_)) => self.notice("Checked the saved videos."),
            Some(Err(error)) => self.stopped("Checking videos stopped", &error),
        }
    }

    /// Deletes from Telegram the messages checked before, whose pictures are all in your favorites or skipped; only
    /// the oldest `limit` of them when given.
    pub async fn clear_leftover(self: &Arc<Self>, limit: Option<usize>, counter: &Arc<Counter>, cancel: &CancellationToken) {
        let mut messages = self.board().leftover();
        messages.sort_unstable();
        messages.truncate(limit.unwrap_or(usize::MAX));
        counter.set(Some(messages.len() as i64), Some(0));
        let deleted = |live: &Live| {
            let board = live.board();
            let count = messages.iter().filter(|message| board.rows.get(&**message).is_some_and(|row| row.deleted == Some(true))).count();
            format!("{count} {}", if count == 1 { "message" } else { "messages" })
        };
        let work = async {
            for message in &messages {
                self.clear_done(&[*message]).await;
                counter.add_done(1);
            }
            // asked for by the button that lists how many go: they go now, together
            self.delete_due(true).await;
            Ok::<(), anyhow::Error>(())
        };
        match until_stopped(cancel, work).await {
            None => self.notice(format!("Stopped after deleting {}.", deleted(self))),
            Some(Ok(())) => self.notice(format!("Deleted {} from Telegram.", deleted(self))),
            Some(Err(error)) => self.stopped(&format!("Deleting stopped after {}", deleted(self)), &error),
        }
    }

    /// Once per chat: the cards older checks saved as videos that Telegram lists as GIFs become GIFs. Messages
    /// already deleted from Telegram can't be asked about, so they stay videos.
    pub async fn mark_gifs(&self) {
        let found = async {
            let mut pages = self.telegram.history_of(self.chat, Filter::Gif).await?;
            let mut found = vec![];
            loop {
                let page = pages.next_page().await?;
                if page.is_empty() {
                    break;
                }
                let board = self.board();
                found.extend(page.iter().filter(|message| board.rows.get(&message.id).is_some_and(|row| row.source.as_deref() == Some("video"))).map(|message| message.id));
            }
            storage::record_gifs(&self.folder.results, &found)?;
            Ok::<_, anyhow::Error>(found)
        };
        match found.await {
            Ok(found) => {
                let mut board = self.board();
                for message in found {
                    board.set_gif(message);
                }
                board.gifs_marked = true;
            }
            Err(error) => self.notice(format!("Could not tell the GIFs from the videos yet; the next start tries again: {error:#}")),
        }
    }

    /// Cards checked before duplicates were looked for whose picture came from Telegram, oldest first.
    pub fn without_looks(&self) -> Vec<i64> {
        let mut found: Vec<i64> = self
            .board()
            .rows
            .iter()
            .filter(|(message, row)| !row.extra.contains_key("looks") && row.images.contains(&format!("/thumb/{message}")))
            .map(|(message, _)| *message)
            .collect();
        found.sort_unstable();
        found
    }

    /// Gives the cards checked before duplicates were looked for their look and Telegram file number, so they can be
    /// told apart from the new ones. A deleted message's look comes from its copy in `kept`. Each card is saved as it
    /// is done, so the next start goes on with the rest.
    pub async fn fill_looks(&self) {
        let missing = self.without_looks();
        if missing.is_empty() {
            return;
        }
        self.notice(format!("Looking for duplicates among {} cards checked before; this runs once.", missing.len()));
        for batch in missing.chunks(BATCH) {
            if let Err(error) = self.fill_batch(batch).await {
                self.notice(format!("Stopped looking for duplicates among the older cards; the next start goes on: {error:#}"));
                return;
            }
        }
        let duplicates = self.board().rows.values().filter(|row| row.duplicate.is_some()).count();
        self.notice(format!("Duplicates found: {duplicates} cards hold a picture saved in an older message."));
    }

    async fn fill_batch(&self, batch: &[i64]) -> Result<()> {
        let messages = self.telegram.messages(self.chat, batch).await?;
        if messages.len() != batch.len() {
            return Err(anyhow!("Telegram answered for {} of {} messages", messages.len(), batch.len()));
        }
        for (number, message) in batch.iter().zip(messages) {
            let (file, looks) = self.file_and_looks(*number, message).await?;
            storage::append_rows(&self.folder.results, [json!({"message": number, "file": file, "looks": looks})])?;
            self.board().set_looks(*number, file, looks);
        }
        Ok(())
    }

    /// (Telegram file number or None, looks) of a message, or of the copy kept of a deleted one.
    async fn file_and_looks(&self, number: i64, message: Option<Message>) -> Result<(Option<String>, Vec<String>)> {
        let kept = self.folder.kept.join(format!("{number}.jpg"));
        let (file, picture) = match message.filter(|message| message.file.is_some()) {
            Some(message) => (message.file_key.clone(), chat::message_picture(&*self.telegram, &message).await?),
            None if kept.exists() => (None, Some(std::fs::read(&kept)?)),
            None => (None, None),
        };
        let looks = match picture {
            Some(picture) => pictures::look_later(picture).await.into_iter().collect(),
            None => vec![],
        };
        Ok((file, looks))
    }
}

impl JobState {
    /// Whether the check task is still going.
    pub fn checking(&self) -> bool {
        self.task.as_ref().is_some_and(|running| !running.handle.is_finished())
    }
}
