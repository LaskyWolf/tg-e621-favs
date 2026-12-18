//! The jobs the page starts, and the board they fill.
use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::jobs::{Counter, rechecked};
use crate::live::{Live, Refusal, StartRequest};
use crate::outcomes::AutoRule;
use crate::shared::lock;
use crate::storage;
use crate::testing::*;
use crate::types::{MatchState, Outcome};

fn last_notice(live: &Live) -> String {
    live.state(0).notices.last().cloned().unwrap_or_default()
}

async fn chat(count: i64) -> Env {
    let env = Env::new().await;
    for id in 1..=count {
        env.telegram.add(photo(id));
    }
    env
}

#[tokio::test]
async fn a_run_goes_on_after_the_saved_position_and_counts_what_came_before() {
    let env = chat(8).await;
    std::fs::write(env.dir.path().join("position.txt"), "5").unwrap();
    let live = env.live();
    let counter = Arc::new(Counter::default());
    assert!(live.run(&counter, &CancellationToken::new()).await);
    let mut checked: Vec<i64> = env.results().iter().map(|line| line["message"].as_i64().unwrap_or(0)).collect();
    checked.sort_unstable(); // workers finish in any order
    assert_eq!(checked, [6, 7, 8]);
    assert_eq!((counter.total(), counter.done()), (Some(8), Some(8)));
    assert_eq!(last_notice(&live), "Run finished.");
}

#[tokio::test]
async fn stopping_a_run_says_it_continues_from_the_same_place() {
    let env = chat(3).await;
    env.telegram.hang_history.store(true, Ordering::SeqCst);
    let live = env.live();
    let cancel = CancellationToken::new();
    let running = tokio::spawn({
        let (live, cancel) = (Arc::clone(&live), cancel.clone());
        async move { live.run(&Arc::new(Counter::default()), &cancel).await }
    });
    until(|| env.telegram.page_reads.load(Ordering::SeqCst) > 0).await;
    cancel.cancel();
    assert!(!running.await.unwrap());
    assert_eq!(last_notice(&live), "Stopped. Start again to continue from the same place.");
}

#[tokio::test]
async fn a_run_that_loses_telegram_says_so() {
    let env = chat(3).await;
    env.telegram.fail_history.store(true, Ordering::SeqCst);
    let live = env.live();
    live.run(&Arc::new(Counter::default()), &CancellationToken::new()).await;
    assert!(last_notice(&live).starts_with("The run stopped: Telegram stopped answering"), "{}", last_notice(&live));
}

#[tokio::test]
async fn a_second_run_cannot_start_while_one_goes() {
    let env = chat(3).await;
    env.telegram.hang_history.store(true, Ordering::SeqCst);
    let live = env.live();
    let request = StartRequest::from_body(json!({}).as_object().unwrap()).unwrap();
    live.start(&request).unwrap();
    until(|| env.telegram.page_reads.load(Ordering::SeqCst) > 0).await;
    assert_eq!(live.start(&request).unwrap_err(), Refusal::Conflict("A run is already going.".into()));
    let state = live.stop_job(false).await;
    assert!(!state.running);
}

#[tokio::test]
async fn check_all_checks_the_videos_after_the_new_messages_but_not_after_a_stop() {
    let env = chat(2).await;
    env.telegram.add(video(3));
    let live = env.live();
    let counter = Arc::new(Counter::default());
    live.check_all(&counter, &CancellationToken::new()).await;
    assert_eq!(last_notice(&live), "Checked the saved videos.");

    let env = chat(2).await;
    env.telegram.hang_history.store(true, Ordering::SeqCst);
    let live = env.live();
    let cancel = CancellationToken::new();
    let running = tokio::spawn({
        let (live, cancel) = (Arc::clone(&live), cancel.clone());
        async move { live.check_all(&Arc::new(Counter::default()), &cancel).await }
    });
    until(|| env.telegram.page_reads.load(Ordering::SeqCst) > 0).await;
    cancel.cancel();
    running.await.unwrap();
    assert_eq!(last_notice(&live), "Stopped. Start again to continue from the same place.");
}

#[tokio::test]
async fn check_everything_checks_the_chat_and_each_connected_site_with_their_own_counts() {
    let env = chat(2).await;
    let live = env.live();
    live.set_x(true);
    live.set_import_likes(true);
    live.check_everything(&CancellationToken::new()).await;
    let notices = live.state(0).notices;
    assert!(!notices.iter().any(|text| text.contains("Connect Bluesky")), "{notices:?}");
    assert!(notices.iter().any(|text| text == "Checked your X likes."), "{notices:?}");
    assert!(notices.iter().any(|text| text == "Run finished."), "{notices:?}");
}

#[tokio::test]
async fn check_everything_reads_no_likes_until_you_turn_that_on() {
    let env = chat(2).await;
    let live = env.live();
    live.set_x(true);
    live.check_everything(&CancellationToken::new()).await;
    let notices = live.state(0).notices;
    assert!(!notices.iter().any(|text| text.contains("likes")), "{notices:?}");
    assert!(notices.iter().any(|text| text == "Run finished."), "{notices:?}");
}

#[tokio::test]
async fn check_everything_leaves_out_the_accounts_you_never_connected() {
    let env = chat(2).await;
    let live = env.live();
    live.set_import_likes(true);
    live.check_everything(&CancellationToken::new()).await;
    let notices = live.state(0).notices;
    assert!(!notices.iter().any(|text| text.contains("X likes") || text.contains("Bluesky")), "{notices:?}");
    assert!(notices.iter().any(|text| text == "Run finished."), "{notices:?}");
}

#[tokio::test]
async fn misses_are_checked_again_and_deleted_ones_left_out() {
    let env = chat(4).await;
    let live = env.live();
    live.run(&Arc::new(Counter::default()), &CancellationToken::new()).await;
    lock(&env.telegram.messages).remove(&4);
    live.recheck(&CancellationToken::new()).await;
    assert_eq!(last_notice(&live), "Checked 3 misses again. 1 was already deleted from Telegram.");
    assert_eq!(env.position().as_deref(), Some("4"));
}

#[tokio::test]
async fn check_again_also_retries_failures_and_counts_its_progress() {
    let env = chat(4).await;
    env.live().run(&Arc::new(Counter::default()), &CancellationToken::new()).await;
    // A message that failed during a check of the misses: no run goes back to it.
    let path = env.dir.path().join("results.jsonl");
    let lines: Vec<String> = env.results().into_iter().map(|mut line| {
        if line["message"] == 4 && line.get("outcome").is_some() {
            line["outcome"] = json!("failed");
        }
        line.to_string()
    }).collect();
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    let live = env.live();
    live.recheck(&CancellationToken::new()).await;
    assert_eq!(last_notice(&live), "Checked 4 misses again.");
    let state = live.state(0);
    assert_eq!((state.total, state.done), (Some(4), Some(4)));
}

#[test]
fn check_again_says_how_many_it_searched_and_how_many_were_gone() {
    assert_eq!(rechecked(1, 0), "Checked 1 miss again.");
    assert_eq!(rechecked(10, 0), "Checked 10 misses again.");
    assert_eq!(rechecked(0, 2), "Checked 0 misses again. 2 were already deleted from Telegram.");
}

#[tokio::test]
async fn checking_misses_and_videos_report_a_lost_telegram() {
    let env = chat(2).await;
    let live = env.live();
    live.run(&Arc::new(Counter::default()), &CancellationToken::new()).await;
    env.telegram.fail_messages.store(true, Ordering::SeqCst);
    live.recheck(&CancellationToken::new()).await;
    assert!(last_notice(&live).starts_with("Checking misses stopped: Telegram stopped answering"), "{}", last_notice(&live));
    env.telegram.fail_count.store(true, Ordering::SeqCst);
    live.check_videos(&Arc::new(Counter::default()), &CancellationToken::new()).await;
    assert!(last_notice(&live).starts_with("Checking videos stopped: Telegram stopped answering"), "{}", last_notice(&live));
}

#[tokio::test]
async fn checking_videos_reports_a_stop() {
    let env = Env::new().await;
    env.telegram.add(video(1));
    env.telegram.hang_history.store(true, Ordering::SeqCst);
    let live = env.live();
    let cancel = CancellationToken::new();
    let running = tokio::spawn({
        let (live, cancel) = (Arc::clone(&live), cancel.clone());
        async move { live.check_videos(&Arc::new(Counter::default()), &cancel).await }
    });
    until(|| env.telegram.page_reads.load(Ordering::SeqCst) > 0).await;
    cancel.cancel();
    running.await.unwrap();
    assert_eq!(last_notice(&live), "Stopped checking videos.");
}

fn finished(live: &Live, messages: &[i64]) {
    for message in messages {
        live.report(&mut card(*message, Outcome::Already, vec![found(&message.to_string(), None, MatchState::Already)]));
    }
}

#[tokio::test]
async fn clearing_deletes_only_the_oldest_finished_messages_asked_for() {
    let env = Env::new().await;
    for id in 10..=13 {
        env.telegram.add(photo(id));
    }
    let live = env.live();
    finished(&live, &[12, 10, 11]);
    live.report(&mut card(13, Outcome::NoMatch, vec![]));
    let counter = Arc::new(Counter::default());
    live.clear_leftover(Some(2), &counter, &CancellationToken::new()).await;
    assert_eq!(env.telegram.deleted(), [10, 11]);
    assert_eq!((counter.total(), counter.done()), (Some(2), Some(2)));
    assert_eq!(last_notice(&live), "Deleted 2 messages from Telegram.");
    live.clear_leftover(None, &counter, &CancellationToken::new()).await;
    assert_eq!(last_notice(&live), "Deleted 1 message from Telegram.");
}

#[tokio::test]
async fn stopping_a_clear_says_how_many_were_deleted() {
    let env = Env::new().await;
    for id in 10..=12 {
        env.telegram.add(photo(id));
    }
    env.telegram.hold_delete.store(true, Ordering::SeqCst);
    let live = env.live();
    finished(&live, &[10, 11, 12]);
    let cancel = CancellationToken::new();
    let running = tokio::spawn({
        let (live, cancel) = (Arc::clone(&live), cancel.clone());
        async move { live.clear_leftover(None, &Arc::new(Counter::default()), &cancel).await }
    });
    until(|| env.telegram.delete_calls.load(Ordering::SeqCst) >= 2).await;
    cancel.cancel();
    running.await.unwrap();
    assert_eq!(env.telegram.deleted(), [10]);
    assert_eq!(last_notice(&live), "Stopped after deleting 1 message.");
}

#[tokio::test]
async fn looking_for_older_duplicates_stops_quietly_when_telegram_fails_and_goes_on_next_start() {
    let env = Env::new().await;
    let live = env.live();
    let mut old = card(20, Outcome::NoMatch, vec![]);
    old.images = vec!["/thumb/20".into()];
    live.report(&mut old);
    env.telegram.fail_messages.store(true, Ordering::SeqCst);
    live.fill_looks().await;
    assert!(last_notice(&live).starts_with("Stopped looking for duplicates among the older cards; the next start goes on:"));
    assert_eq!(live.without_looks(), [20]);
}

// --- the board -----------------------------------------------------------------------------------

#[tokio::test]
async fn a_restart_rebuilds_every_card_and_skips_damaged_lines() {
    let env = Env::new().await;
    let lines = [
        serde_json::to_value(card(1, Outcome::WouldFavorite, vec![found("7", None, MatchState::WouldFavorite)])).unwrap(),
        serde_json::to_value(card(2, Outcome::WouldFavorite, vec![found("8", None, MatchState::WouldFavorite)])).unwrap(),
        serde_json::to_value(card(3, Outcome::WouldFavorite, vec![found("9", None, MatchState::WouldFavorite)])).unwrap(),
        json!({"message": 1, "post": "7", "site": null, "state": "skipped"}),
        json!({"message": 99, "post": "1", "site": null, "state": "skipped"}),
        json!({"message": 2, "deleted": true}),
        json!({"message": 3, "gif": true}),
        json!({"message": 4, "date": null, "outcome": "failed", "notes": ["e621 timed out"]}),
    ];
    let text: Vec<String> = lines.iter().map(ToString::to_string).chain(["{damaged".to_owned()]).collect();
    std::fs::write(env.dir.path().join("results.jsonl"), text.join("\n") + "\n").unwrap();
    std::fs::write(env.dir.path().join("previews.jsonl"), "{\"post\": \"7\", \"urls\": null}\n[\"damaged\"]\n").unwrap();
    let live = env.live();
    let state = live.state(0);
    let by = |message: i64| state.rows.iter().find(|row| row.message == message).cloned();
    assert_eq!(by(1).map(|row| row.outcome), Some(Outcome::Skipped));
    assert_eq!(by(2).and_then(|row| row.deleted), Some(true));
    assert!(by(2).is_some_and(|row| row.notes.iter().any(|note| note.starts_with("Deleted from Telegram"))));
    assert_eq!(by(3).and_then(|row| row.source).as_deref(), Some("photo"));
    assert_eq!(by(4).map(|row| row.outcome), Some(Outcome::Failed));
    assert!(by(99).is_none());
    for file in ["previews.jsonl", "results.jsonl"] {
        assert!(state.notices.contains(&format!("Skipped a damaged line in {file}")), "{:?}", state.notices);
    }
}

#[tokio::test]
async fn without_a_fur_affinity_login_the_board_says_its_automatic_favorites_are_off() {
    let env = Env::new().await;
    let live = env.live();
    assert_eq!(live.state(0).notices, ["Fur Affinity automatic favorites are off: no Fur Affinity login"]);
    let logged_in = Live::new(env.parts(Ok(env.fa_account())));
    assert!(logged_in.state(0).notices.is_empty());
}

#[tokio::test]
async fn a_skip_taken_back_with_a_favorite_leaves_review_even_for_a_probable_match() {
    let env = Env::new().await;
    let live = env.live();
    let probable = || crate::types::Match { score: Some(0.88), trusted: false, ..found("7", None, MatchState::WouldFavorite) };
    for message in [1, 2] {
        live.report(&mut card(message, Outcome::WouldFavorite, vec![probable()]));
    }
    live.board().record_choice(1, "7", MatchState::Skipped, false, None);
    live.board().set_deleted(1);
    for message in [1, 2] {
        live.board().record_choice(message, "7", MatchState::Favorited, false, None);
    }
    let state = live.state(0);
    let by = |message: i64| state.rows.iter().find(|row| row.message == message).cloned().unwrap();
    assert_eq!((by(1).outcome, by(1).matches[0].probable), (Outcome::Favorited, None));
    assert_eq!((by(2).outcome, by(2).matches[0].probable), (Outcome::WouldFavorite, Some(true)), "still in Telegram: it asks");
}

#[tokio::test]
async fn a_tweet_saved_in_two_messages_counts_once() {
    let env = Env::new().await;
    let live = env.live();
    for (message, status) in [(10, 1), (11, 1), (12, 2)] {
        let mut row = card(message, Outcome::Twitter, vec![]);
        row.tweets = Some(vec![crate::types::Tweet { url: format!("https://twitter.com/a/status/{status}"), via: crate::types::Via::Fluffle, score: 1.0, trusted: true, thumb: None, like: None }]);
        live.report(&mut row);
    }
    assert_eq!(live.state(0).counts.twitter, 2);
}

#[tokio::test]
async fn a_message_telegram_refuses_to_delete_stays_with_a_notice() {
    let env = Env::new().await;
    env.telegram.add(photo(5));
    lock(&env.telegram.refuse_delete).insert(5);
    let live = env.live();
    finished(&live, &[5]);
    live.clear_done(&[5]).await;
    let state = live.state(0);
    assert_ne!(state.rows[0].deleted, Some(true));
    assert!(last_notice(&live).starts_with("Message #5 stays in Telegram:"), "{}", last_notice(&live));
}

#[tokio::test]
async fn deleting_keeps_a_copy_of_the_picture_for_the_card() {
    let env = Env::new().await;
    env.telegram.add(photo(5));
    let live = env.live();
    finished(&live, &[5]);
    live.clear_done(&[5]).await;
    assert_eq!(env.telegram.deleted(), [5]);
    assert!(env.dir.path().join("kept/5.jpg").exists());
    assert_eq!(storage::kept_messages(&env.dir.path().join("results.jsonl")).unwrap().len(), 0);
}

// --- auto-favoriting -----------------------------------------------------------------------------

async fn auto(live: &Arc<Live>, everything: bool) {
    crate::autofavorite::AutoFavorite::new(live, everything).run(&CancellationToken::new()).await;
}

#[tokio::test]
async fn a_copy_stays_when_its_older_message_was_deleted_by_hand() {
    let env = Env::new().await;
    env.telegram.add(photo(1));
    env.telegram.add(photo(2));
    let rows: Vec<_> = [1, 2]
        .map(|message| {
            let mut row = card(message, Outcome::WouldFavorite, vec![found("7", None, MatchState::WouldFavorite)]);
            row.extra.insert("file".into(), json!("photo:1"));
            row
        })
        .into();
    crate::storage::append_rows(&env.dir.path().join("results.jsonl"), &rows).unwrap();
    let live = env.live();
    assert_eq!(live.board().rows[&2].duplicate.as_ref().map(|found| found.of), Some(1));
    crate::shared::lock(&env.telegram.messages).remove(&1); // deleted by hand in Telegram
    live.delete_duplicate(2).await.unwrap();
    assert!(env.telegram.deleted().is_empty(), "the only copy left stays");
    assert_eq!(live.board().rows[&2].duplicate, None);
    assert_eq!(live.board().rows[&1].deleted, Some(true));
    // and so it is after a restart, read from a copy of the file
    assert!(env.results().iter().any(|line| line["message"] == 1 && line["gone"] == true));
    let later = Env::new().await;
    std::fs::copy(env.dir.path().join("results.jsonl"), later.dir.path().join("results.jsonl")).unwrap();
    let again = later.live();
    let board = again.board();
    assert_eq!((board.rows[&2].duplicate.clone(), board.rows[&1].deleted), (None, Some(true)));
}

#[tokio::test]
async fn one_delete_skips_every_older_copy_deleted_by_hand() {
    let env = Env::new().await;
    for message in [1, 2, 3, 4] {
        env.telegram.add(photo(message));
    }
    let rows: Vec<_> = [1, 2, 3, 4]
        .map(|message| {
            let mut row = card(message, Outcome::WouldFavorite, vec![found("7", None, MatchState::WouldFavorite)]);
            row.extra.insert("file".into(), json!("photo:1"));
            row
        })
        .into();
    crate::storage::append_rows(&env.dir.path().join("results.jsonl"), &rows).unwrap();
    let live = env.live();
    for message in [1, 2] {
        crate::shared::lock(&env.telegram.messages).remove(&message); // deleted by hand in Telegram
    }
    live.delete_duplicate(4).await.unwrap();
    assert_eq!(env.telegram.deleted(), [4], "#3 is still there, so #4 goes at the first click");
    let deleted = |message| live.board().rows[&message].deleted;
    assert_eq!((deleted(1), deleted(2)), (Some(true), Some(true)));
    // with every older copy gone, one click says the last one stays
    let env = Env::new().await;
    env.telegram.add(photo(4));
    crate::storage::append_rows(&env.dir.path().join("results.jsonl"), &rows).unwrap();
    let live = env.live();
    live.delete_duplicate(4).await.unwrap();
    assert!(env.telegram.deleted().is_empty());
    assert_eq!(live.board().rows[&4].duplicate, None);
}

#[tokio::test]
async fn picking_the_post_called_wrong_by_mistake_makes_it_right_and_keeps_so() {
    let env = Env::new().await;
    env.telegram.add(photo(1));
    let live = env.live();
    waiting(&live, 1, "7", None);
    live.mark_wrong(1, "7", None, true, true).await.unwrap();
    live.pick_version(1, "7").await.unwrap();
    let wrong = |live: &Live| live.board().rows[&1].matches[0].wrong;
    assert_eq!(wrong(&live), None);
    assert_eq!(env.telegram.deleted(), [1]);
    let later = Env::new().await;
    std::fs::copy(env.dir.path().join("results.jsonl"), later.dir.path().join("results.jsonl")).unwrap();
    assert_eq!(wrong(&later.live()), None, "after a restart too");
}

#[tokio::test]
async fn the_version_you_pick_goes_to_every_message_of_the_card() {
    let env = Env::new().await;
    for message in [1, 2, 3] {
        env.telegram.add(photo(message));
    }
    let live = env.live();
    for message in [1, 2, 3] {
        waiting(&live, message, "7", None);
    }
    live.mark_wrong(1, "7", None, true, false).await.unwrap();
    live.pick_version(1, "8").await.unwrap();
    for message in [1, 2, 3] {
        assert_eq!(live.board().rows[&message].matches.iter().map(|found| found.post.as_str()).collect::<Vec<_>>(), ["8"]);
    }
    assert_eq!(env.telegram.deleted(), [1, 2, 3]);
}

#[tokio::test]
async fn a_picture_with_versions_about_as_like_it_is_never_a_copy() {
    let env = Env::new().await;
    let live = env.live();
    waiting(&live, 1, "7", None);
    let unsure = crate::types::Match { trusted: false, close_versions: Some(true), ..found("7", None, MatchState::WouldFavorite) };
    live.report(&mut card(2, Outcome::WouldFavorite, vec![unsure]));
    waiting(&live, 3, "7", None);
    assert_eq!(live.board().copies(1, "7", None), [1, 3]);
    assert_eq!(live.board().copies(2, "7", None), [2]);
}

fn state_of(live: &Live, message: i64) -> Option<MatchState> {
    live.state(0).rows.iter().find(|row| row.message == message)?.matches.first()?.state
}

fn waiting(live: &Live, message: i64, post: &str, site: Option<&str>) {
    live.report(&mut card(message, Outcome::WouldFavorite, vec![found(post, site, MatchState::WouldFavorite)]));
}

#[tokio::test]
async fn a_copy_taken_out_of_its_card_stays_when_the_others_are_favorited() {
    use crate::live::ChooseRequest;
    let env = Env::new().await;
    for message in [1, 2, 3] {
        env.telegram.add(photo(message));
    }
    let live = env.live();
    for message in [1, 2, 3] {
        waiting(&live, message, "7", None);
    }
    live.mark_wrong(2, "7", None, true, true).await.unwrap();
    assert_eq!(live.board().copies(1, "7", None), [1, 3]);
    assert_eq!(live.board().copies(2, "7", None), [2]);
    let request = ChooseRequest::from_body(json!({"message": 1, "post": "7", "action": "favorite"}).as_object().unwrap()).unwrap();
    live.choose(&request).await.unwrap();
    assert_eq!((state_of(&live, 1), state_of(&live, 2), state_of(&live, 3)), (Some(MatchState::Favorited), Some(MatchState::WouldFavorite), Some(MatchState::Favorited)));
    assert_eq!(env.telegram.deleted(), [1, 3], "the copy taken out stays in Telegram");
}

#[tokio::test]
async fn the_version_you_pick_becomes_the_match_is_favorited_and_its_message_leaves() {
    let env = Env::new().await;
    env.telegram.add(photo(1));
    let live = env.live();
    waiting(&live, 1, "7", None);
    live.mark_wrong(1, "7", None, true, true).await.unwrap();
    assert!(live.pick_version(1, "x").await.is_err());
    live.pick_version(1, "8").await.unwrap();
    let row = live.state(0).rows.into_iter().find(|row| row.message == 1).unwrap();
    assert_eq!(row.matches.iter().map(|found| (found.post.as_str(), found.state, found.via)).collect::<Vec<_>>(), [("8", Some(MatchState::Favorited), crate::types::Via::Chosen)]);
    assert_eq!(row.outcome, Outcome::Favorited);
    assert_eq!(env.telegram.deleted(), [1]);
}

#[tokio::test]
async fn a_card_with_no_right_version_can_leave_telegram_with_nothing_favorited() {
    let env = Env::new().await;
    env.telegram.add(photo(1));
    env.telegram.add(photo(2));
    let live = env.live();
    waiting(&live, 1, "7", None);
    waiting(&live, 2, "7", None);
    assert!(live.delete_unmatched(1).await.is_err(), "not called wrong");
    live.mark_wrong(1, "7", None, true, false).await.unwrap();
    live.delete_unmatched(1).await.unwrap();
    assert_eq!(env.telegram.deleted(), [1, 2], "every message of the card");
    assert_eq!((state_of(&live, 1), state_of(&live, 2)), (Some(MatchState::WouldFavorite), Some(MatchState::WouldFavorite)));
    assert_eq!(last_notice(&live), "Deleting 2 messages from Telegram, with nothing favorited.");
}

#[tokio::test]
async fn a_post_e621_deleted_stays_waiting() {
    let env = Env::new().await;
    env.e621_has(vec![]).await;
    let live = env.live();
    waiting(&live, 20, "404", None);
    auto(&live, false).await;
    assert_eq!(state_of(&live, 20), Some(MatchState::WouldFavorite));
    assert_eq!(env.favorites_asked().await, 0);
}

#[tokio::test]
async fn without_a_fur_affinity_login_its_matches_wait_and_e621_ones_still_go() {
    let env = Env::new().await;
    env.e621_has(vec![e621_post(30, false, 900)]).await;
    let live = env.live();
    waiting(&live, 30, "30", None);
    waiting(&live, 31, "31", Some("furaffinity"));
    auto(&live, false).await;
    assert_eq!((state_of(&live, 30), state_of(&live, 31)), (Some(MatchState::Favorited), Some(MatchState::WouldFavorite)));
    let notices = live.state(0).notices;
    assert_eq!(notices[notices.len() - 2..], ["Fur Affinity matches wait for you: no Fur Affinity login", "Auto-favorited 1 waiting match."]);
}

#[tokio::test]
async fn a_submission_saved_twice_is_read_once_and_the_second_copy_is_already_there() {
    let env = Env::new().await;
    env.fa_shows("40", 30).await;
    let live = Live::new(env.parts(Ok(env.fa_account())));
    waiting(&live, 40, "40", Some("furaffinity"));
    waiting(&live, 41, "40", Some("furaffinity"));
    auto(&live, false).await;
    assert_eq!(env.fa_pages_read("40").await, 1);
    assert_eq!((state_of(&live, 40), state_of(&live, 41)), (Some(MatchState::Favorited), Some(MatchState::Already)));
}

#[tokio::test]
async fn a_fur_affinity_copy_of_a_picture_just_favorited_on_e621_is_left_alone() {
    let env = Env::new().await;
    env.e621_has(vec![e621_post(50, false, 900)]).await;
    env.fa_shows("51", 30).await;
    let live = Live::new(env.parts(Ok(env.fa_account())));
    live.report(&mut card(50, Outcome::WouldFavorite, vec![found("50", None, MatchState::WouldFavorite), found("51", Some("furaffinity"), MatchState::WouldFavorite)]));
    auto(&live, false).await;
    assert_eq!(env.fa_pages_read("51").await, 0);
    let row = live.state(0).rows.into_iter().find(|row| row.message == 50).unwrap();
    assert_eq!(row.matches.iter().map(|found| found.state).collect::<Vec<_>>(), [Some(MatchState::Favorited), Some(MatchState::WouldFavorite)]);
}

#[tokio::test]
async fn fur_affinity_going_away_stops_its_matches_but_keeps_what_was_done() {
    let env = Env::new().await;
    env.fa_shows("60", 30).await;
    use wiremock::matchers::{method, path_regex};
    use wiremock::{Mock, ResponseTemplate};
    Mock::given(method("GET")).and(path_regex("^/view/6[12]/")).respond_with(ResponseTemplate::new(503)).mount(&env.fa).await;
    let live = Live::new(env.parts(Ok(env.fa_account())));
    for message in [60, 61, 62] {
        waiting(&live, message, &message.to_string(), Some("furaffinity"));
    }
    auto(&live, false).await;
    assert_eq!(state_of(&live, 60), Some(MatchState::Favorited));
    assert_eq!(state_of(&live, 61), Some(MatchState::WouldFavorite));
    assert!(last_notice(&live).starts_with("Auto-favorit") || last_notice(&live).contains("Fur Affinity"), "{}", last_notice(&live));
}

#[tokio::test]
async fn stopping_auto_favoriting_says_how_many_were_favorited_and_losing_e621_says_so() {
    let env = Env::new().await;
    env.e621.reset().await;
    use wiremock::matchers::method;
    use wiremock::{Mock, ResponseTemplate};
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(json!([])).set_delay(std::time::Duration::from_secs(60))).mount(&env.e621).await;
    let live = env.live();
    waiting(&live, 70, "70", None);
    let cancel = CancellationToken::new();
    let running = tokio::spawn({
        let (live, cancel) = (Arc::clone(&live), cancel.clone());
        async move { crate::autofavorite::AutoFavorite::new(&live, false).run(&cancel).await }
    });
    until(|| true).await;
    tokio::task::yield_now().await;
    cancel.cancel();
    running.await.unwrap();
    assert_eq!(last_notice(&live), "Stopped auto-favoriting after 0.");
    env.e621.reset().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(500)).mount(&env.e621).await;
    auto(&live, false).await;
    assert!(last_notice(&live).starts_with("Auto-favoriting stopped after 0 with an error"), "{}", last_notice(&live));
}

// --- the page's choices --------------------------------------------------------------------------

#[tokio::test]
async fn choosing_favorites_a_match_on_every_card_holding_the_post_and_refuses_a_choice_that_does_not_fit() {
    use crate::live::ChooseRequest;
    let env = Env::new().await;
    env.telegram.add(photo(1));
    env.telegram.add(photo(2));
    let live = env.live();
    waiting(&live, 1, "7", None);
    waiting(&live, 2, "7", None);
    let request = |message: i64, action: &str| ChooseRequest::from_body(json!({"message": message, "post": "7", "action": action}).as_object().unwrap()).unwrap();
    live.choose(&request(1, "favorite")).await.unwrap();
    assert_eq!((state_of(&live, 1), state_of(&live, 2)), (Some(MatchState::Favorited), Some(MatchState::Favorited)));
    assert_eq!(env.telegram.deleted().len(), 2, "both messages leave Telegram");
    let refused = live.choose(&request(1, "skip")).await.unwrap_err();
    assert_eq!(refused.status(), 400);
    assert_eq!(live.choose(&request(1, "done")).await.unwrap_err().status(), 400);
}

#[tokio::test]
async fn start_checks_its_flags() {
    let body = |value: serde_json::Value| StartRequest::from_body(value.as_object().unwrap());
    assert!(body(json!({"workers": 16, "misses": true})).is_ok());
    for bad in [json!({"workers": 0}), json!({"workers": 17}), json!({"workers": 2.5}), json!({"workers": "4"}), json!({"auto": "yes"}), json!({"clear": 1})] {
        assert_eq!(body(bad.clone()).unwrap_err().status(), 400, "{bad}");
    }
}

#[tokio::test]
async fn the_automatic_rule_changes_only_with_values_in_range() {
    let env = Env::new().await;
    let live = env.live();
    assert!(live.set_auto_rule(&json!({"match": 0.9, "score": 10, "fa_ratio": 0.1, "fa_views": 5})).is_ok());
    assert_eq!(live.auto_rule().score, 10);
    assert!(live.set_auto_rule(&json!({"match": 0.1, "score": 10, "fa_ratio": 0.1, "fa_views": 5})).is_err());
    assert_eq!(live.auto_rule(), AutoRule { similarity: 0.9, score: 10, fa_ratio: 0.1, fa_views: 5 });
}

// --- pictures ------------------------------------------------------------------------------------

#[tokio::test]
async fn a_photo_and_a_videos_preview_show_and_are_asked_of_telegram_once() {
    let env = Env::new().await;
    env.telegram.add(photo(1));
    env.telegram.add(video(2));
    let live = env.live();
    for _ in 0..2 {
        let image = live.thumb(1).await.unwrap();
        assert_eq!(image.content_type, "image/jpeg");
    }
    live.full(1).await.unwrap();
    live.thumb(2).await.unwrap();
    assert_eq!(env.telegram.downloads.load(Ordering::SeqCst), 1, "the photo was downloaded once for both sizes; a video gives its preview");
}

#[tokio::test]
async fn a_message_without_a_picture_has_none_to_show_and_a_kept_copy_needs_no_telegram() {
    use crate::live::PictureError;
    let env = Env::new().await;
    let mut document = photo(3);
    if let Some(file) = document.file.as_mut() {
        file.mime_type = "application/pdf".into();
    }
    env.telegram.add(document);
    let live = env.live();
    for message in [3, 4] {
        assert!(matches!(live.thumb(message).await, Err(PictureError::NotFound(_))), "message {message}");
    }
    std::fs::create_dir_all(env.dir.path().join("kept")).unwrap();
    std::fs::write(env.dir.path().join("kept/5.jpg"), jpeg()).unwrap();
    let before = env.telegram.downloads.load(Ordering::SeqCst);
    assert!(live.thumb(5).await.is_ok());
    assert_eq!(env.telegram.downloads.load(Ordering::SeqCst), before);
}

#[tokio::test]
async fn only_post_numbers_reach_e621_and_fur_affinity() {
    use crate::live::PictureError;
    let env = Env::new().await;
    let live = env.live();
    assert!(matches!(live.e621_preview("abc", false).await, Err(PictureError::NotFound(_))));
    assert!(matches!(live.fa_image("abc").await, Err(PictureError::NotFound(_))));
    assert!(env.e621.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn e621_not_answering_asks_to_reload_later_and_a_post_without_a_large_picture_says_so() {
    use crate::live::PictureError;
    let env = Env::new().await;
    use wiremock::matchers::method;
    use wiremock::{Mock, ResponseTemplate};
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(500)).mount(&env.e621).await;
    let live = env.live();
    assert_eq!(live.e621_preview("7", false).await.unwrap_err(), PictureError::Unavailable("e621 isn't answering. Reload the page later.".into()));
    env.e621.reset().await;
    let mut post = e621_post(8, false, 0);
    post["files"] = json!({"preview": {"jpg": null}, "sample": {"jpg": null}, "original": {"url": null}});
    env.e621_has(vec![post]).await;
    let error = live.e621_preview("8", true).await.unwrap_err();
    assert!(matches!(error, PictureError::NotFound(_)), "{error:?}");
}

#[tokio::test]
async fn fluffle_thumbnails_come_through_the_program_once_and_only_from_fluffle() {
    use crate::live::PictureError;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, ResponseTemplate};
    let env = Env::new().await;
    Mock::given(method("GET")).and(path("/thumbnails/ab/cd.webp")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"thumb".to_vec()).insert_header("content-type", "image/webp; charset=binary")).mount(&env.fluffle).await;
    let live = env.live();
    for _ in 0..2 {
        let image = live.fluffle_thumb("thumbnails/ab/cd.webp").await.unwrap();
        assert_eq!((image.content_type.as_str(), image.bytes.as_slice()), ("image/webp", &b"thumb"[..]));
    }
    for bad in ["a/../../secret", "a?b", ""] {
        assert!(matches!(live.fluffle_thumb(bad).await, Err(PictureError::NotFound(_))), "{bad}");
    }
    assert!(matches!(live.fluffle_thumb("thumbnails/gone.webp").await, Err(PictureError::NotFound(_))));
    assert_eq!(env.fluffle.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn fur_affinity_pictures_need_a_login_and_a_picture_and_are_read_once() {
    use crate::live::PictureError;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, ResponseTemplate};
    let env = Env::new().await;
    let no_login = env.live();
    assert!(matches!(no_login.fa_image("9").await, Err(PictureError::NotFound(text)) if text.contains("No Fur Affinity login")));
    let page = r#"<a href="/logout/">x</a> <a href="//d.furaffinity.net/art/someone/9.png">Download</a>"#;
    Mock::given(method("GET")).and(path("/view/9/")).respond_with(ResponseTemplate::new(200).set_body_string(page).set_delay(std::time::Duration::from_millis(50))).mount(&env.fa).await;
    Mock::given(method("GET")).and(path("/view/10/")).respond_with(ResponseTemplate::new(200).set_body_string(r#"<a href="/logout/">x</a>"#)).mount(&env.fa).await;
    let live = Live::new(env.parts(Ok(env.fa_account())));
    let (one, other) = tokio::join!(live.fa_image("9"), live.fa_image("9"));
    assert_eq!(one.unwrap(), "https://d.furaffinity.net/art/someone/9.png");
    assert_eq!(other.unwrap(), "https://d.furaffinity.net/art/someone/9.png");
    assert_eq!(env.fa_pages_read("9").await, 1);
    assert!(matches!(live.fa_image("10").await, Err(PictureError::NotFound(text)) if text.contains("no picture")));
}

#[tokio::test]
async fn a_video_is_sent_whole_or_by_the_range_asked_for() {
    use futures_util::StreamExt;
    use crate::live::PictureError;
    let env = Env::new().await;
    env.telegram.add(video(1));
    let live = env.live();
    let whole = live.video(1, None).await.unwrap();
    assert_eq!((whole.status, whole.length, whole.content_range.clone()), (200, 3000, None));
    let bytes: usize = whole.body.map(|chunk| chunk.map_or(0, |bytes| bytes.len())).fold(0, |all, part| async move { all + part }).await;
    assert_eq!(bytes, 3000);
    let part = live.video(1, Some("bytes=100-199")).await.unwrap();
    assert_eq!((part.status, part.length, part.content_range.as_deref()), (206, 100, Some("bytes 100-199/3000")));
    assert!(matches!(live.video(1, Some("bytes=5000-")).await, Err(PictureError::RangeNotSatisfiable(text)) if text == "bytes */3000"));
    assert!(matches!(live.video(2, None).await, Err(PictureError::NotFound(_))));
}

#[tokio::test]
async fn show_in_telegram_replies_and_removes_the_previous_reply() {
    let env = Env::new().await;
    env.telegram.add(photo(1));
    let live = env.live();
    live.show_in_telegram(1).await.unwrap();
    live.show_in_telegram(1).await.unwrap();
    assert_eq!(env.telegram.replies.lock().unwrap().len(), 2);
    assert_eq!(env.telegram.deleted(), [9001]);
    assert_eq!(live.show_in_telegram(77).await.unwrap_err().status(), 404);
}

#[tokio::test]
async fn opening_a_chat_does_not_wait_for_its_history() {
    let env = Env::new().await;
    env.telegram.hang_listing.store(true, Ordering::SeqCst);
    let live = env.live();
    tokio::time::timeout(std::time::Duration::from_secs(5), live.open()).await.expect("open waited for the history").unwrap();
    live.shutdown().await;
}

#[tokio::test]
async fn a_delete_waits_for_undo_and_deletes_together_what_comes_due_together() {
    let env = Env::new().await;
    for message in [1, 2] {
        env.telegram.add(photo(message));
    }
    let live = env.live();
    for message in [1, 2] {
        waiting(&live, message, "7", None);
    }
    *crate::shared::lock(&live.undo_window) = std::time::Duration::from_millis(200);
    live.delete_message(1).await.unwrap();
    live.delete_message(2).await.unwrap();
    assert_eq!(live.answer().deleting.iter().map(|waiting| waiting.message).collect::<Vec<_>>(), [1, 2]);
    assert!(env.telegram.deleted().is_empty(), "nothing goes before the wait is over");
    until(|| env.telegram.deleted().len() == 2).await;
    assert_eq!(env.telegram.delete_calls.load(std::sync::atomic::Ordering::SeqCst), 1, "one request for both");
    assert!(live.answer().deleting.is_empty());
    assert_eq!(live.board().rows[&1].deleted, Some(true));
}

#[tokio::test]
async fn undo_keeps_the_message_in_telegram() {
    let env = Env::new().await;
    env.telegram.add(photo(1));
    let live = env.live();
    waiting(&live, 1, "7", None);
    *crate::shared::lock(&live.undo_window) = std::time::Duration::from_millis(100);
    live.delete_message(1).await.unwrap();
    let state = live.undo_delete();
    assert!(state.deleting.is_empty());
    tokio::time::sleep(std::time::Duration::from_millis(300)).await; // the time the delete would have taken: it must not come
    assert!(env.telegram.deleted().is_empty());
    assert_eq!(live.board().rows[&1].kept, Some(true));
    assert_eq!(last_notice(&live), "Kept #1 in Telegram.");
}

#[tokio::test]
async fn two_look_alike_videos_can_be_called_the_same_while_both_play() {
    let env = Env::new().await;
    let rows: Vec<_> = [1, 2]
        .map(|message| {
            let mut row = card(message, Outcome::NoMatch, vec![]);
            row.moving = Some(true);
            row.extra.insert("file".into(), json!(format!("video:{message}")));
            row.extra.insert("looks".into(), json!(["f0f0f0f0f0f0f0f0"]));
            row
        })
        .into();
    crate::storage::append_rows(&env.dir.path().join("results.jsonl"), &rows).unwrap();
    let live = env.live();
    live.same(2).unwrap();
    assert_eq!(live.board().rows[&2].duplicate.as_ref().and_then(|duplicate| duplicate.checked), Some(true));
    // once #1 is deleted only a frame of it is left
    let env = Env::new().await;
    let mut rows = rows;
    rows[0].deleted = Some(true);
    crate::storage::append_rows(&env.dir.path().join("results.jsonl"), &rows).unwrap();
    let live = env.live();
    assert_eq!(live.board().rows[&2].duplicate.as_ref().map(|duplicate| duplicate.of), Some(1));
    assert!(live.same(2).is_err());
}
