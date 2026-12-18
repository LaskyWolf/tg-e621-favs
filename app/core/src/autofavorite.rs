//! Favoriting the matches waiting on the page that the automatic rule allows, or all of them.
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::Result;
use tokio_util::sync::CancellationToken;

use crate::e621::PostFiles;
use crate::furaffinity;
use crate::live::Live;
use crate::outcomes::{AutoRule, decided_again, sure};
use crate::types::{Match, MatchState, Row};

/// Posts e621 gives the scores of in one request.
const BATCH: usize = 100;

/// (message, post) of matches waiting for a choice.
type Waiting = Vec<(i64, String)>;

const FA: Option<&str> = Some("furaffinity");

/// One pass over the waiting matches: e621 ones with 100 scores per request, then Fur Affinity ones with one page
/// read each. `everything` skips the rule and favorites all of them.
pub struct AutoFavorite {
    live: Arc<Live>,
    everything: bool,
    added: AtomicUsize,
}

impl AutoFavorite {
    pub fn new(live: &Arc<Live>, everything: bool) -> Self {
        Self { live: Arc::clone(live), everything, added: AtomicUsize::new(0) }
    }

    /// Runs until done or `cancel` is called, and tells the page how it ended.
    pub async fn run(&self, cancel: &CancellationToken) {
        let outcome = tokio::select! { () = cancel.cancelled() => None, done = self.pass() => Some(done) };
        let added = self.added.load(Ordering::SeqCst);
        match outcome {
            None => self.live.notice(format!("Stopped auto-favoriting after {added}.")),
            Some(Ok(())) => self.live.notice(format!("Auto-favorited {added} waiting {}.", if added == 1 { "match" } else { "matches" })),
            Some(Err(error)) => self.live.stopped(&format!("Auto-favoriting stopped after {added}"), &error),
        }
    }

    async fn pass(&self) -> Result<()> {
        let (on_e621, on_fa) = self.waiting();
        for batch in on_e621.chunks(BATCH) {
            self.on_e621(batch).await?;
        }
        self.on_fa(&on_fa).await?;
        if !self.everything {
            let liked = self.live.auto_like().await?;
            self.added.fetch_add(liked, Ordering::SeqCst);
        }
        Ok(())
    }

    /// (message, post) of the waiting e621 matches and of the waiting Fur Affinity ones.
    fn waiting(&self) -> (Waiting, Waiting) {
        let rule = self.live.auto_rule();
        let board = self.live.board();
        let (mut on_e621, mut on_fa) = (vec![], vec![]);
        for (message, row) in board.rows.iter().filter(|(_, row)| row.kept != Some(true)) {
            for found in row.matches.iter().filter(|found| self.allowed(&rule, found, row)) {
                let list = if found.site.as_deref() == FA { &mut on_fa } else { &mut on_e621 };
                list.push((*message, found.post.clone()));
            }
        }
        (on_e621, on_fa)
    }

    fn allowed(&self, rule: &AutoRule, found: &Match, row: &Row) -> bool {
        rule.waits(found, &row.matches) && (self.everything || (rule.auto_match(found, crate::outcomes::moving(row)) && found.in_favorites != Some(true)))
    }

    /// Whether the post turned out to be in your favorites already while the match may be another picture: it then
    /// keeps waiting for you, unless you asked to favorite everything.
    fn unsure_already(&self, message: i64, post: &str, state: MatchState, site: Option<&str>) -> bool {
        if state != MatchState::Already || self.everything {
            return false;
        }
        let board = self.live.board();
        let Some(row) = board.rows.get(&message) else { return false };
        row.matches.iter().find(|found| found.post == post && found.site.as_deref() == site).is_some_and(|found| !sure(found, crate::outcomes::moving(row)))
    }

    async fn chosen(&self, message: i64, post: &str, state: MatchState, site: Option<&str>) {
        self.live.board().record_choice(message, post, state, state == MatchState::Favorited, site);
        self.live.clear_done(&[message]).await;
    }

    async fn on_e621(&self, batch: &[(i64, String)]) -> Result<()> {
        let mut asked: Vec<String> = vec![];
        for (_, post) in batch {
            if !asked.contains(post) {
                asked.push(post.clone());
            }
        }
        let mut posts = self.live.services.e621.posts(&asked).await?;
        self.live.remember_previews(&asked, &posts);
        for (message, post) in batch {
            // not chosen on the page while this ran
            if self.live.board().match_state(*message, post, None) == Some(MatchState::WouldFavorite) {
                self.e621_match(*message, post, posts.get_mut(post)).await?;
            }
        }
        Ok(())
    }

    async fn e621_match(&self, message: i64, post: &str, found: Option<&mut PostFiles>) -> Result<()> {
        let Some(found) = found else { return Ok(()) };
        if found.favorited {
            if !self.unsure_already(message, post, MatchState::Already, None) {
                self.chosen(message, post, MatchState::Already, None).await;
            }
        } else if self.everything || found.score >= self.live.auto_rule().score {
            let new = self.live.services.e621.favorite(post).await?;
            found.favorited = true; // the same post can wait in two messages
            self.added.fetch_add(usize::from(new), Ordering::SeqCst);
            self.chosen(message, post, if new { MatchState::Favorited } else { MatchState::Already }, None).await;
        }
        Ok(())
    }

    async fn on_fa(&self, waiting: &[(i64, String)]) -> Result<()> {
        if waiting.is_empty() {
            return Ok(());
        }
        let (account, off) = self.live.fa();
        let Some(account) = account else {
            self.live.notice(format!("Fur Affinity matches wait for you: {}", off.unwrap_or_default()));
            return Ok(());
        };
        let mut decided: HashMap<String, MatchState> = HashMap::new(); // a submission saved in several messages is read once
        for (message, post) in waiting {
            if !self.fa_waits(*message, post) {
                continue; // chosen on the page, or its e621 copy was just favorited
            }
            let state = match self.fa_state(&account, post, &mut decided).await {
                Ok(state) => state,
                Err(error) => {
                    let why = error.downcast::<furaffinity::Unavailable>()?;
                    self.live.notice(format!("Fur Affinity matches wait for you: {why}"));
                    break;
                }
            };
            self.fa_decided(*message, post, state).await;
        }
        Ok(())
    }

    /// Records what reading the submission decided, unless the match was chosen on the page meanwhile or may be
    /// another picture.
    async fn fa_decided(&self, message: i64, post: &str, state: MatchState) {
        if self.unsure_already(message, post, state, FA) {
            return;
        }
        if state != MatchState::WouldFavorite && self.live.board().match_state(message, post, FA) == Some(MatchState::WouldFavorite) {
            self.added.fetch_add(usize::from(state == MatchState::Favorited), Ordering::SeqCst);
            self.chosen(message, post, state, FA).await;
        }
    }

    fn fa_waits(&self, message: i64, post: &str) -> bool {
        let rule = self.live.auto_rule();
        let board = self.live.board();
        board.rows.get(&message).is_some_and(|row| row.matches.iter().any(|found| found.post == post && found.site.as_deref() == FA && rule.waits(found, &row.matches)))
    }

    async fn fa_state(&self, account: &furaffinity::Account, post: &str, decided: &mut HashMap<String, MatchState>) -> Result<MatchState> {
        if let Some(state) = decided.get(post) {
            return Ok(decided_again(*state));
        }
        let state = if self.everything {
            if account.favorite(post, None).await? { MatchState::Favorited } else { MatchState::Already }
        } else {
            let rule = self.live.auto_rule();
            account.favorite_if_liked(post, |views, faves| rule.fa_liked(views, faves)).await?.0
        };
        decided.insert(post.to_owned(), state);
        Ok(state)
    }
}
