//! The check of messages: what is favorited, what waits, what is kept, and where the run stops.
use std::sync::{Arc, Mutex};

use futures_util::FutureExt;
use serde_json::json;

use crate::checks::{Check, Options};
use crate::shared::lock;
use crate::testing::*;
use crate::types::MatchState;

fn notices() -> Arc<Mutex<Vec<String>>> {
    Arc::default()
}

/// A chat of photos 1..=count where Fluffle finds post 7, which e621 knows.
async fn chat_with_match(count: i64, favorited: bool, score: i64) -> Env {
    let env = Env::new().await;
    for id in 1..=count {
        env.telegram.add(photo(id));
    }
    env.e621_has(vec![e621_post(7, favorited, score)]).await;
    env.fluffle_answers(exact(7)).await;
    env
}

fn applying(env: &Env) -> Options {
    Options { apply: true, ..env.options() }
}

#[tokio::test]
async fn a_dry_run_marks_the_match_and_writes_nothing_to_e621() {
    let env = chat_with_match(1, false, 0).await;
    let counts = env.run(env.check(env.options(), &notices()), &[1]).await.unwrap();
    assert_eq!(counts.matched, 1);
    assert_eq!(env.favorites_asked().await, 0);
    let card = env.card(1);
    assert_eq!((card["outcome"].as_str(), card["matches"][0]["state"].as_str()), (Some("would_favorite"), Some("would_favorite")));
}

#[tokio::test]
async fn apply_favorites_a_trusted_match() {
    let env = chat_with_match(1, false, 0).await;
    env.run(env.check(applying(&env), &notices()), &[1]).await.unwrap();
    assert_eq!(env.favorites_asked().await, 1);
    assert_eq!(env.card(1)["outcome"], "favorited");
}

#[tokio::test]
async fn a_post_already_in_your_favorites_is_reported_not_favorited_again() {
    let env = chat_with_match(1, true, 0).await;
    env.run(env.check(env.options(), &notices()), &[1]).await.unwrap();
    assert_eq!(env.card(1)["outcome"], "already");
    assert_eq!(env.favorites_asked().await, 0);
}

#[tokio::test]
async fn a_probable_match_is_left_for_you_even_with_apply() {
    let env = chat_with_match(1, false, 0).await;
    env.fluffle_answers(json!({"results": [fluffle_hit("https://e621.net/posts/7", "probable", 0.95, "e621")]})).await;
    env.run(env.check(applying(&env), &notices()), &[1]).await.unwrap();
    assert_eq!(env.favorites_asked().await, 0);
    assert_eq!(env.card(1)["matches"][0]["state"], "would_favorite");
}

/// e621 links post 6 (the parent) and 7 (its child) as versions of one drawing, with these preview pictures.
async fn versions_6_and_7(env: &Env, preview_6: Vec<u8>, preview_7: Vec<u8>) {
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, ResponseTemplate};
    let version = |id: i64, parent: Option<i64>| {
        let mut post = e621_post(id, false, 0);
        post["files"]["preview"]["jpg"] = json!(format!("{}/p{id}.jpg", env.e621.uri()));
        // as e621 sends them: a parent lists its children
        post["relationships"] = json!({"parent_id": parent, "children": if parent.is_none() { json!([7]) } else { json!([]) }});
        post
    };
    env.e621_has(vec![version(6, None), version(7, Some(6))]).await;
    let family = json!([version(6, None), version(7, Some(6))]);
    for tags in ["~id:6 ~parent:6 ~parent:7", "~id:6 ~parent:6 ~parent:6"] {
        Mock::given(method("GET")).and(path("/posts.json")).and(query_param("tags", tags))
            .respond_with(ResponseTemplate::new(200).set_body_json(family.clone())).with_priority(1).mount(&env.e621).await;
    }
    for (id, picture) in [(6, preview_6), (7, preview_7)] {
        Mock::given(method("GET")).and(path(format!("/p{id}.jpg"))).respond_with(ResponseTemplate::new(200).set_body_bytes(picture)).mount(&env.e621).await;
    }
}

fn blue() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(100, 80, image::Rgb([30, 30, 200])).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

#[tokio::test]
async fn the_version_of_the_drawing_like_the_picture_wins_over_the_one_the_search_found() {
    let env = Env::new().await;
    env.telegram.add(photo(1));
    // Fluffle calls version 7 exact, but the picture is version 6
    versions_6_and_7(&env, jpeg(), blue()).await;
    env.fluffle_answers(exact(7)).await;
    env.run(env.check(applying(&env), &notices()), &[1]).await.unwrap();
    let card = env.card(1);
    assert_eq!((card["matches"][0]["post"].as_str(), card["matches"][0]["trusted"].as_bool()), (Some("6"), Some(true)));
    assert_eq!(card["notes"][0], "e621 has other versions of this drawing: #6 is the one like your picture, not #7");
}

#[tokio::test]
async fn a_child_version_like_the_picture_wins_over_the_parent_the_search_found() {
    let env = Env::new().await;
    env.telegram.add(photo(1));
    versions_6_and_7(&env, blue(), jpeg()).await;
    env.fluffle_answers(exact(6)).await;
    env.run(env.check(env.options(), &notices()), &[1]).await.unwrap();
    assert_eq!(env.card(1)["matches"][0]["post"], "7");
}

#[tokio::test]
async fn versions_too_alike_to_tell_apart_wait_for_you_even_with_apply() {
    let env = Env::new().await;
    env.telegram.add(photo(1));
    versions_6_and_7(&env, jpeg(), jpeg()).await;
    env.fluffle_answers(exact(7)).await;
    env.run(env.check(applying(&env), &notices()), &[1]).await.unwrap();
    let card = env.card(1);
    assert_eq!(env.favorites_asked().await, 0);
    assert_eq!((card["matches"][0]["post"].as_str(), card["matches"][0]["trusted"].as_bool()), (Some("7"), Some(false)));
    assert_eq!(card["matches"][0]["close_versions"], true);
}

#[tokio::test]
async fn a_miss_is_recorded_with_its_closest_candidate_and_not_searched_again() {
    let env = chat_with_match(1, false, 0).await;
    env.fluffle_answers(json!({"results": [fluffle_hit("https://e621.net/posts/7", "unlikely", 0.4, "e621")]})).await;
    let counts = env.run(env.check(env.options(), &notices()), &[1]).await.unwrap();
    assert_eq!(counts.unmatched, 1);
    let card = env.card(1);
    assert_eq!((card["outcome"].as_str(), card["closest"]["post"].as_str()), (Some("no_match"), Some("7")));
    env.run(env.check(env.options(), &notices()), &[1]).await.unwrap();
    assert_eq!(env.results().len(), 1);
    assert_eq!(env.fluffle.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn every_message_is_searched_again_without_a_seen_file() {
    let env = chat_with_match(1, false, 0).await;
    let options = Options { seen: None, ..env.options() };
    env.run(env.check(options.clone(), &notices()), &[1]).await.unwrap();
    env.run(env.check(options, &notices()), &[1]).await.unwrap();
    assert_eq!(env.fluffle.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn the_position_is_the_last_message_of_the_finished_run() {
    let env = chat_with_match(3, false, 0).await;
    env.run(env.check(env.options(), &notices()), &[1, 2, 3]).await.unwrap();
    assert_eq!(env.position().as_deref(), Some("3"));
}

#[tokio::test]
async fn the_position_stops_before_a_failed_message_and_the_others_still_finish() {
    let env = chat_with_match(3, false, 0).await;
    lock(&env.telegram.fail_download).insert(2);
    let counts = env.run(env.check(env.options(), &notices()), &[1, 2, 3]).await.unwrap();
    assert_eq!((counts.matched, counts.failed), (2, 1));
    assert_eq!(env.position().as_deref(), Some("1"));
    let seen = std::fs::read_to_string(env.dir.path().join("seen.txt")).unwrap();
    assert_eq!(seen.split_whitespace().collect::<Vec<_>>().len(), 2);
    assert!(!seen.split_whitespace().any(|id| id == "2"));
    assert_eq!(env.card(2)["outcome"], "failed");
}

#[tokio::test]
async fn a_dry_run_without_remembering_leaves_the_position_alone() {
    let env = chat_with_match(1, false, 0).await;
    let options = Options { remember: false, ..env.options() };
    env.run(env.check(options, &notices()), &[1]).await.unwrap();
    assert_eq!(env.position(), None);
}

#[tokio::test]
async fn the_automatic_rule_favorites_a_near_copy_of_a_well_liked_post() {
    let env = chat_with_match(1, false, 60).await;
    env.run(env.check(Options { auto: true, ..env.options() }, &notices()), &[1]).await.unwrap();
    let card = env.card(1);
    assert_eq!((card["outcome"].as_str(), card["matches"][0]["auto"].as_bool()), (Some("favorited"), Some(true)));
}

#[tokio::test]
async fn the_automatic_rule_takes_a_score_exactly_at_the_limit_and_leaves_a_lower_one() {
    for (score, favorited) in [(50, 1), (49, 0)] {
        let env = chat_with_match(1, false, score).await;
        env.run(env.check(Options { auto: true, ..env.options() }, &notices()), &[1]).await.unwrap();
        assert_eq!(env.favorites_asked().await, favorited, "score {score}");
    }
}

#[tokio::test]
async fn the_automatic_rule_leaves_a_video_for_you_however_close_and_liked() {
    let env = Env::new().await;
    env.telegram.add(video(1));
    env.e621_has(vec![e621_post(7, false, 900)]).await;
    env.fluffle_answers(exact(7)).await;
    env.run(env.check(Options { auto: true, ..env.options() }, &notices()), &[1]).await.unwrap();
    assert_eq!(env.favorites_asked().await, 0);
    let card = env.card(1);
    assert_eq!((card["source"].as_str(), card["matches"][0]["state"].as_str()), (Some("video"), Some("would_favorite")));
}

#[tokio::test]
async fn a_video_matched_to_a_still_picture_is_not_trusted() {
    let env = Env::new().await;
    env.telegram.add(video(1));
    env.e621_has(vec![e621_post(7, false, 0)]).await;
    env.fluffle_answers(exact(7)).await;
    env.run(env.check(env.options(), &notices()), &[1]).await.unwrap();
    let found = &env.card(1)["matches"][0];
    assert_eq!((found["trusted"].as_bool(), found["fit"]["moving"].as_bool()), (Some(false), Some(false)));
    assert!(env.card(1)["notes"].to_string().contains("still picture"));
}

#[tokio::test]
async fn the_version_as_long_and_shaped_as_the_video_becomes_its_match() {
    let env = Env::new().await;
    env.telegram.add(video(1)); // 4 seconds, 640 × 360
    // Fluffle finds #7, a longer cut; #6, its parent, lasts as long as the video
    env.e621_has(vec![e621_video(6, 4.2, 1280, 720, None), e621_video(7, 12.0, 1280, 720, Some(6))]).await;
    env.fluffle_answers(exact(7)).await;
    env.run(env.check(env.options(), &notices()), &[1]).await.unwrap();
    let found = &env.card(1)["matches"][0];
    assert_eq!(found["post"], "6");
    assert_eq!((found["fit"]["length"].as_bool(), found["fit"]["shape"].as_bool()), (Some(true), Some(true)));
}

#[tokio::test]
async fn a_post_you_turned_down_is_never_favorited_again() {
    let env = chat_with_match(1, false, 0).await;
    let check = env.check(applying(&env), &notices());
    lock(&check.choices.refused).insert((None, "7".into()), MatchState::Skipped);
    env.run(check, &[1]).await.unwrap();
    assert_eq!(env.favorites_asked().await, 0);
    assert_eq!(env.card(1)["matches"][0]["state"], "skipped");
}

#[tokio::test]
async fn a_match_you_said_is_not_your_picture_is_never_favorited() {
    let env = chat_with_match(1, false, 0).await;
    let check = env.check(applying(&env), &notices());
    lock(&check.choices.wrong).insert((1, None, "7".into()), true);
    env.run(check, &[1]).await.unwrap();
    assert_eq!(env.favorites_asked().await, 0);
    assert_eq!(env.card(1)["matches"][0]["wrong"], true);
}

#[tokio::test]
async fn a_post_saved_in_several_messages_is_favorited_once() {
    let env = chat_with_match(3, false, 0).await;
    env.run(env.check(applying(&env), &notices()), &[1, 2, 3]).await.unwrap();
    assert_eq!(env.favorites_asked().await, 1);
    let states: Vec<_> = (1..=3).map(|id| env.card(id)["outcome"].as_str().unwrap_or_default().to_owned()).collect();
    assert_eq!(states.iter().filter(|state| *state == "favorited").count(), 1);
    assert_eq!(states.iter().filter(|state| *state == "already").count(), 2);
}

#[tokio::test]
async fn an_e621_link_is_favorited_without_any_search() {
    let env = Env::new().await;
    let mut message = photo(1);
    (message.kind, message.file, message.file_key) = (crate::telegram::Kind::Text, None, None);
    message.links = vec!["https://e621.net/posts/7".into()];
    env.telegram.add(message);
    env.e621_has(vec![e621_post(7, false, 0)]).await;
    env.run(env.check(applying(&env), &notices()), &[1]).await.unwrap();
    assert_eq!(env.card(1)["source"], "e621 link");
    assert_eq!(env.card(1)["outcome"], "favorited");
    assert!(env.fluffle.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_lasting_e621_limit_stops_the_run_and_says_so() {
    let env = chat_with_match(2, false, 0).await;
    env.e621_limit().await;
    let seen = notices();
    env.run(env.check(applying(&env), &seen), &[1, 2]).await.unwrap();
    assert!(lock(&seen).iter().any(|text| text.starts_with("Stopped: ") && text.ends_with("Run again later to continue.")));
    assert_eq!(env.position(), None);
    assert!(env.card(1).is_null());
}

#[tokio::test]
async fn a_message_whose_pictures_are_all_in_your_favorites_is_deleted_and_a_miss_or_dry_run_is_not() {
    let env = chat_with_match(1, false, 0).await;
    let deleted = Arc::new(Mutex::new(vec![]));
    let with_delete = |env: &Env, options: Options| -> Check {
        let deleted = Arc::clone(&deleted);
        let mut check = env.check(options, &notices());
        check.delete = Some(Arc::new(move |message| {
            lock(&deleted).push(message);
            async { Ok(()) }.boxed()
        }));
        check
    };
    env.run(with_delete(&env, Options { seen: None, ..env.options() }), &[1]).await.unwrap();
    assert!(lock(&deleted).is_empty(), "a dry run deletes nothing");
    env.run(with_delete(&env, Options { seen: None, ..applying(&env) }), &[1]).await.unwrap();
    assert_eq!(*lock(&deleted), [1]);
    env.fluffle_answers(json!({"results": []})).await;
    env.telegram.add(photo(2));
    env.run(with_delete(&env, applying(&env)), &[2]).await.unwrap();
    assert_eq!(*lock(&deleted), [1], "a miss deletes nothing");
}

#[tokio::test]
async fn a_video_is_searched_by_its_preview_and_a_check_keeps_the_look_and_file_number() {
    let env = Env::new().await;
    env.telegram.add(video(1));
    env.telegram.add(photo(2));
    env.run(env.check(env.options(), &notices()), &[1, 2]).await.unwrap();
    assert_eq!(env.card(1)["source"], "video");
    let photo_card = env.card(2);
    assert_eq!(photo_card["file"], "photo:2");
    assert_eq!(photo_card["looks"].as_array().map(Vec::len), Some(1));
    assert_eq!(photo_card["images"][0], "/thumb/2");
}

#[tokio::test]
async fn a_video_spends_one_saucenao_search_not_two() {
    use wiremock::{Mock, ResponseTemplate};
    use wiremock::matchers::method;
    let env = Env::new().await;
    env.telegram.add(video(1));
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"header": {"long_remaining": 99, "short_remaining": 5}, "results": []})))
        .mount(&env.sauce).await;
    let mut check = env.check(env.options(), &notices());
    check.services = env.services_with_sauce(Some("k"));
    env.run(check, &[1]).await.unwrap();
    assert_eq!(env.sauce.received_requests().await.unwrap().len(), 1, "the preview goes to Fluffle only");
    assert_eq!(env.card(1)["outcome"], "no_match");
}

#[tokio::test]
async fn searches_never_run_above_the_worker_count() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wiremock::{Mock, ResponseTemplate};
    use wiremock::matchers::method;
    let env = chat_with_match(6, false, 0).await;
    let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (inside, peak) = (Arc::clone(&now), Arc::clone(&most));
    env.fluffle.reset().await;
    Mock::given(method("POST"))
        .respond_with(move |_: &wiremock::Request| {
            peak.fetch_max(inside.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            inside.fetch_sub(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(exact(7)).set_delay(std::time::Duration::from_millis(30))
        })
        .mount(&env.fluffle)
        .await;
    env.run(env.check(Options { workers: 2, ..env.options() }, &notices()), &[1, 2, 3, 4, 5, 6]).await.unwrap();
    assert!(most.load(Ordering::SeqCst) <= 2);
}
