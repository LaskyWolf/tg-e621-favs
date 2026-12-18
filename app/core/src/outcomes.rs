//! The rules that turn a message's matches into its outcome, and that decide what is favorited without asking.
use crate::types::{Match, MatchState, Outcome, Row, Tweet, Via};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Videos and GIFs are searched by one frame, which can match another video that starts or looks the same.
const MOVING: [&str; 2] = ["video", "gif"];

/// The thresholds of the automatic favorite. Page runs favorite a match without asking when it is a near-copy (or a
/// direct link) of a post that people like: on e621 a score of at least `score`, on Fur Affinity favorites from at
/// least `fa_ratio` of its views. Below `fa_views` views the ratio says too little, so it waits for you.
/// Serialized, it is the "auto_rule" of config.json and of the page.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AutoRule {
    /// Similarity: 0 to 1 for Fluffle, SauceNAO's percent is compared against 100 times this.
    #[serde(rename = "match")]
    pub similarity: f64,
    pub score: i64,
    pub fa_ratio: f64,
    pub fa_views: i64,
}

impl Default for AutoRule {
    fn default() -> Self {
        Self { similarity: 0.85, score: 50, fa_ratio: 0.02, fa_views: 100 }
    }
}

/// Bluesky posts need this many likes before they are liked without asking.
pub const AUTO_MIN_LIKES: i64 = 10;

/// (key, low, high, whole number): the range each value of a rule must be in.
const LIMITS: [(&str, f64, f64, bool); 4] = [
    ("match", 0.5, 1.0, false),
    ("score", 0.0, 100000.0, true),
    ("fa_ratio", 0.0, 1.0, false),
    ("fa_views", 0.0, 10000000.0, true),
];

impl AutoRule {
    /// The rule in `rule` (the keys of the serialized AutoRule). The error names the value when one is missing or out
    /// of range; the caller then keeps its current rule. Whole-number values take the integer part of a decimal.
    pub fn from_json(rule: &Value) -> Result<Self, String> {
        let Some(map) = rule.as_object() else {
            return Err("The automatic rule must be a set of values.".into());
        };
        let mut values = [0.0; 4];
        for (value, (key, low, high, whole)) in values.iter_mut().zip(LIMITS) {
            // as_f64 is None for booleans, strings and null, as Python's isinstance check refused them.
            match map.get(key).and_then(Value::as_f64).filter(|v| (low..=high).contains(v)) {
                Some(found) => *value = found,
                None if whole => return Err(format!("{key} must be a number from {low} to {high}.")),
                None => return Err(format!("{key} must be a number from {low:?} to {high:?}.")),
            }
        }
        Ok(Self { similarity: values[0], score: values[1] as i64, fa_ratio: values[2], fa_views: values[3] as i64 })
    }

    /// Whether a match is close enough to favorite without asking; how well liked its post is is checked after.
    /// Only the similarity counts, so Fluffle matches between `similarity` and Fluffle's own minimum qualify too.
    /// A video or GIF (`moving`) waits for you unless its message links the post: one frame can't tell two videos apart.
    pub fn auto_match(&self, found: &Match, moving: bool) -> bool {
        if found.via == Via::Link {
            return true;
        }
        if moving {
            return false;
        }
        let scale = if found.via == Via::Saucenao { 100.0 } else { 1.0 };
        found.score.is_some_and(|score| score >= self.similarity * scale)
    }

    /// Whether a match counts as your picture without asking you: a link to the post, or a trusted match (an exact
    /// copy at Fluffle's or SauceNAO's 90%) that also reaches the automatic rule's similarity. Anything less may be
    /// another version of the picture.
    pub fn sure_enough(&self, found: &Match) -> bool {
        self.auto_match(found, false) && sure(found, false)
    }

    /// Whether a match is in your favorites without counting as your picture: it isn't sure_enough(), and you haven't
    /// said it is your picture ("mine"). It may be another version of the picture, so its message stays in Telegram
    /// and its card waits in To review.
    pub fn unconfirmed(&self, found: &Match) -> bool {
        matches!(found.state, Some(MatchState::Favorited | MatchState::Already))
            && found.mine != Some(true)
            && !self.sure_enough(found)
    }

    pub fn fa_liked(&self, views: i64, favorites: i64) -> bool {
        views >= self.fa_views && favorites as f64 >= self.fa_ratio * views as f64
    }

    /// Whether a match puts your picture in your favorites: it is there, and it is your picture as far as is known.
    pub fn saved(&self, found: &Match) -> bool {
        matches!(found.state, Some(MatchState::Favorited | MatchState::Already))
            && found.wrong != Some(true)
            && !self.unconfirmed(found)
    }

    pub fn in_e621_favorites(&self, matches: &[Match]) -> bool {
        matches.iter().any(|found| found.site.as_deref().is_none_or(str::is_empty) && self.saved(found))
    }

    /// Whether a match needs a choice. A Fur Affinity copy doesn't once the picture is in your e621 favorites, and
    /// a match you said isn't your picture never does.
    pub fn waits(&self, found: &Match, matches: &[Match]) -> bool {
        found.state == Some(MatchState::WouldFavorite)
            && found.wrong != Some(true)
            && !(found.site.as_deref() == Some("furaffinity") && self.in_e621_favorites(matches))
    }

    /// Whether every picture of a message is in your favorites (or skipped, when `skips`), so its Telegram copy is
    /// no longer needed. A match you said isn't your picture never is: your picture isn't in your favorites then. Nor
    /// is one unconfirmed() alone: you haven't said yet that it is your picture.
    pub fn done_with(&self, matches: &[Match], missed: i64, skips: bool) -> bool {
        use MatchState::*;
        let finished: &[MatchState] = if skips { &[Favorited, Already, Skipped] } else { &[Favorited, Already] };
        if matches.iter().any(|found| found.wrong == Some(true)) {
            return false;
        }
        missed == 0
            && matches.iter().any(|found| is_finished(found, finished) && !self.unconfirmed(found))
            && matches.iter().all(|found| self.settled(found, matches, finished))
    }

    /// Whether a match keeps no picture of the message waiting: finished, gone, or one that needs no choice.
    fn settled(&self, found: &Match, matches: &[Match], finished: &[MatchState]) -> bool {
        is_finished(found, finished)
            || found.state == Some(MatchState::Gone)
            || (found.state == Some(MatchState::WouldFavorite) && !self.waits(found, matches))
    }

    /// The row's outcome: its most important match state, or Twitter when only X or Bluesky has the image. A match
    /// you said isn't your picture doesn't count, so a card with only such matches has none. An unconfirmed() one
    /// waits for your yes, unless another match already saved the picture.
    pub fn outcome_of(&self, matches: &[Match], tweets: &[Tweet]) -> Outcome {
        use MatchState::*;
        let asking = !matches.iter().any(|found| self.saved(found));
        let states: Vec<MatchState> = matches
            .iter()
            .filter(|found| found.wrong != Some(true))
            .filter(|found| found.state != Some(WouldFavorite) || self.waits(found, matches))
            .filter_map(|found| {
                if asking && self.unconfirmed(found) { Some(WouldFavorite) } else { found.state }
            })
            .collect();
        let first = [
            (Favorited, Outcome::Favorited),
            (WouldFavorite, Outcome::WouldFavorite),
            (Already, Outcome::Already),
            (Skipped, Outcome::Skipped),
            (Undone, Outcome::Undone),
        ]
        .into_iter()
        .find(|(state, _)| states.contains(state));
        match first {
            Some((_, outcome)) => outcome,
            None if tweets.is_empty() => Outcome::NoMatch,
            None => Outcome::Twitter,
        }
    }
}

fn is_finished(found: &Match, finished: &[MatchState]) -> bool {
    found.state.is_some_and(|state| finished.contains(&state))
}

/// Whether a card is a video or GIF, so only a frame of it is searched and kept: by its message's type, or by its
/// source on lines written before the type was kept. The one place that decides it.
pub fn moving(row: &Row) -> bool {
    row.moving == Some(true) || row.source.as_deref().is_some_and(|source| MOVING.contains(&source))
}

/// Whether a match is surely the message's picture: a link to the post, or a trusted match of a picture. A probable
/// match, or one found by a video's single frame, may be another picture.
pub fn sure(found: &Match, moving: bool) -> bool {
    matches!(found.via, Via::Link | Via::Chosen) || (found.trusted && !moving)
}

/// A match not sure() to be your picture doesn't count as saved because its post is already in your favorites: it
/// waits for you with `in_favorites`, so its message isn't deleted before you look.
pub fn check_already(found: &mut Match, moving: bool) {
    if found.state == Some(MatchState::Already) && found.mine != Some(true) && !sure(found, moving) {
        found.state = Some(MatchState::WouldFavorite);
        found.in_favorites = Some(true);
    }
}

/// Flags a match as not your picture (`wrong`), or as your picture ("mine").
pub fn mark_wrong(found: &mut Match, wrong: bool) {
    found.wrong = wrong.then_some(true);
    found.mine = (!wrong).then_some(true);
}

/// The state of another match of a post already decided: one favorited the first time is already there.
pub fn decided_again(state: MatchState) -> MatchState {
    match state {
        MatchState::Favorited | MatchState::Already => MatchState::Already,
        other => other,
    }
}

/// Cards checked before Telegram's picture of a link stopped counting as missing: when it was the only picture
/// searched and the card has a match, nothing is missing. It is the linked post, or the picture of a tweet X
/// didn't give.
pub fn settle_missed(row: &mut Row) {
    if row.missed != 0 && !row.matches.is_empty() && row.images == [format!("/thumb/{}", row.message)] {
        row.missed = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn found(post: &str, via: Via, score: f64, state: MatchState) -> Match {
        Match {
            post: post.into(), via, score: Some(score), trusted: true, site: None, thumb: None, state: Some(state),
            auto: None, wrong: None, mine: None, probable: None, post_score: None, views: None, faves: None,
            in_favorites: None, close_versions: None, fit: None,
        }
    }

    fn fa(state: MatchState) -> Match {
        Match { site: Some("furaffinity".into()), ..found("9", Via::Fluffle, 0.99, state) }
    }

    #[test]
    fn done_with_needs_every_picture_in_your_favorites() {
        use MatchState::*;
        let rule = AutoRule::default();
        let e621 = found("7", Via::Fluffle, 0.99, Favorited);
        let with = |m: &Match, state| Match { state: Some(state), ..m.clone() };
        let skipped = found("8", Via::Fluffle, 0.99, Skipped);
        let gone = fa(Gone);
        assert!(rule.done_with(&[e621.clone(), fa(WouldFavorite)], 0, true)); // an FA copy isn't needed once on e621
        assert!(!rule.done_with(&[fa(WouldFavorite)], 0, true));
        assert!(rule.done_with(&[e621.clone(), fa(Favorited)], 0, true));
        assert!(!rule.done_with(&[with(&e621, Skipped)], 0, false)); // skipped stay in Telegram
        assert!(rule.done_with(&[with(&e621, Skipped)], 0, true));
        assert!(!rule.done_with(std::slice::from_ref(&e621), 1, true)); // another picture found nothing
        assert!(rule.done_with(&[e621.clone(), skipped.clone()], 0, true));
        assert!(rule.done_with(std::slice::from_ref(&skipped), 0, true));
        assert!(!rule.done_with(std::slice::from_ref(&skipped), 1, true));
        assert!(!rule.done_with(&[skipped, fa(WouldFavorite)], 0, true)); // its FA copy still waits
        assert!(!rule.done_with(&[e621.clone(), found("8", Via::Fluffle, 0.99, Undone)], 0, true));
        assert!(!rule.done_with(&[], 0, true));
        assert!(rule.done_with(&[e621, gone.clone()], 0, true)); // deleted from FA: nothing left to favorite
        assert!(!rule.done_with(&[gone], 0, true)); // nothing was favorited at all
    }

    #[test]
    fn done_with_needs_your_yes_for_a_match_below_the_automatic_rule() {
        use MatchState::*;
        let rule = AutoRule::default();
        let probable = found("7", Via::Fluffle, 0.56, Favorited);
        let sure_one = found("8", Via::Fluffle, 0.99, Already);
        let mine = Match { mine: Some(true), ..probable.clone() };
        assert!(rule.unconfirmed(&probable));
        assert!(!rule.done_with(std::slice::from_ref(&probable), 0, true)); // it may be another version of the picture
        assert_eq!(rule.outcome_of(std::slice::from_ref(&probable), &[]), Outcome::WouldFavorite);
        assert!(rule.done_with(std::slice::from_ref(&mine), 0, true));
        assert_eq!(rule.outcome_of(&[mine], &[]), Outcome::Favorited);
        assert!(rule.done_with(&[probable.clone(), sure_one.clone()], 0, true)); // another match saved it
        assert_eq!(rule.outcome_of(&[probable.clone(), sure_one], &[]), Outcome::Favorited);
        let link = Match { via: Via::Link, score: None, ..probable.clone() };
        assert!(rule.done_with(&[link], 0, true)); // the message links it
        assert!(!rule.unconfirmed(&Match { score: Some(rule.similarity), ..probable.clone() }));
        assert!(rule.unconfirmed(&Match { via: Via::Saucenao, score: Some(80.0), ..probable }));
    }

    #[test]
    fn a_match_that_is_not_trusted_waits_for_your_yes_even_above_the_automatic_rule() {
        use MatchState::*;
        let rule = AutoRule::default();
        let close = Match { trusted: false, ..found("7", Via::Fluffle, 0.888, Favorited) };
        assert!(rule.auto_match(&close, false)); // close enough to favorite by itself
        assert!(rule.unconfirmed(&close)); // but not sure enough to delete the message
        assert!(!rule.done_with(std::slice::from_ref(&close), 0, true));
        let mine = Match { mine: Some(true), ..close.clone() };
        assert!(rule.done_with(&[mine], 0, true)); // once you say it is your picture
        let trusted = Match { trusted: true, ..close };
        assert!(!rule.unconfirmed(&trusted));
        assert!(rule.done_with(&[trusted], 0, true));
    }

    #[test]
    fn outcome_picks_the_most_important_state() {
        use MatchState::*;
        let rule = AutoRule::default();
        let e621 = found("7", Via::Fluffle, 0.99, Already);
        // a Fur Affinity copy doesn't count as waiting once the picture is on e621
        assert_eq!(rule.outcome_of(&[e621.clone(), fa(WouldFavorite)], &[]), Outcome::Already);
        assert_eq!(rule.outcome_of(&[], &[]), Outcome::NoMatch);
        let wrong = Match { wrong: Some(true), ..found("7", Via::Fluffle, 0.99, Favorited) };
        assert_eq!(rule.outcome_of(&[wrong], &[]), Outcome::NoMatch);
        let tweet = Tweet { url: "u".into(), via: Via::Fluffle, score: 1.0, trusted: true, thumb: None, like: None };
        assert_eq!(rule.outcome_of(&[], &[tweet]), Outcome::Twitter);
    }

    #[test]
    fn video_matches_wait_unless_linked_and_saucenao_scores_are_percent() {
        let rule = AutoRule::default();
        let m = found("7", Via::Fluffle, 0.9, MatchState::WouldFavorite);
        assert!(rule.auto_match(&m, false));
        assert!(!rule.auto_match(&m, true));
        assert!(rule.auto_match(&Match { via: Via::Link, score: None, ..m.clone() }, true));
        assert!(!rule.auto_match(&Match { score: Some(rule.similarity - 0.001), ..m.clone() }, false));
        assert!(rule.auto_match(&Match { via: Via::Saucenao, score: Some(90.0), ..m }, false));
    }

    #[test]
    fn an_already_favorited_guess_waits_for_you() {
        let mut probable = Match { trusted: false, ..found("7", Via::Fluffle, 0.6, MatchState::Already) };
        check_already(&mut probable, false);
        assert_eq!((probable.state, probable.in_favorites), (Some(MatchState::WouldFavorite), Some(true)));
        let mut trusted = found("7", Via::Fluffle, 0.99, MatchState::Already);
        check_already(&mut trusted, true); // one frame of a video is not sure
        assert_eq!(trusted.state, Some(MatchState::WouldFavorite));
    }

    #[test]
    fn mark_wrong_flips_between_wrong_and_mine() {
        let mut m = found("7", Via::Fluffle, 0.9, MatchState::Favorited);
        mark_wrong(&mut m, true);
        assert_eq!((m.wrong, m.mine), (Some(true), None));
        mark_wrong(&mut m, false);
        assert_eq!((m.wrong, m.mine), (None, Some(true)));
    }

    #[test]
    fn the_rule_is_checked_and_nothing_changes_when_it_is_refused() {
        let rule = json!({"match": 0.9, "score": 100, "fa_ratio": 0.05, "fa_views": 50});
        assert_eq!(
            AutoRule::from_json(&rule),
            Ok(AutoRule { similarity: 0.9, score: 100, fa_ratio: 0.05, fa_views: 50 })
        );
        assert_eq!(
            AutoRule::from_json(&json!({"match": 2, "score": 1, "fa_ratio": 0, "fa_views": 1})),
            Err("match must be a number from 0.5 to 1.0.".into())
        );
        assert_eq!(
            AutoRule::from_json(&json!({"match": 1, "score": true, "fa_ratio": 0, "fa_views": 1})),
            Err("score must be a number from 0 to 100000.".into())
        );
        assert!(AutoRule::from_json(&json!({"match": 1})).is_err());
        assert_eq!(AutoRule::from_json(&json!([])), Err("The automatic rule must be a set of values.".into()));
        let json = serde_json::to_value(AutoRule::default()).unwrap();
        assert_eq!(json, json!({"match": 0.85, "score": 50, "fa_ratio": 0.02, "fa_views": 100}));
    }

    #[test]
    fn fur_affinity_needs_enough_views_and_a_share_of_favorites() {
        let rule = AutoRule::default();
        assert!(!rule.fa_liked(rule.fa_views - 1, 50));
        assert!(!rule.fa_liked(1000, 19));
        assert!(rule.fa_liked(1000, 20));
    }

    #[test]
    fn settle_missed_clears_a_link_cards_lone_telegram_picture() {
        let mut row: Row = serde_json::from_value(json!({
            "seq": 1, "message": 5, "date": null, "apply": false, "outcome": "favorited", "source": null,
            "images": ["/thumb/5"], "matches": [{"post": "7", "via": "link", "score": null, "trusted": true}],
            "closest": null, "missed": 1, "notes": []
        }))
        .unwrap();
        settle_missed(&mut row);
        assert_eq!(row.missed, 0);
        row.missed = 1;
        row.images.push("/thumb/5-2".into());
        settle_missed(&mut row);
        assert_eq!(row.missed, 1);
        assert_eq!(decided_again(MatchState::Favorited), MatchState::Already);
        assert_eq!(decided_again(MatchState::Skipped), MatchState::Skipped);
    }
}
