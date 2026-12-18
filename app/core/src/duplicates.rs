//! Telling the cards whose picture an older message already holds: the same Telegram file, or the same look.
use std::collections::{BTreeSet, HashMap, HashSet};

use indexmap::IndexMap;

use crate::pictures::{SAME_LOOK, plain};
use crate::types::{Duplicate, Row};

/// The posts a card found, as (site, post).
fn found_posts(row: &Row) -> BTreeSet<(String, String)> {
    row.matches
        .iter()
        .filter(|found| !found.post.is_empty())
        .map(|found| (found.site.clone().filter(|site| !site.is_empty()).unwrap_or_else(|| "e621".into()), found.post.clone()))
        .collect()
}

/// Whether two cards found posts on the same site and none in common, so their pictures, however alike, are not the
/// same: two pages of a set, or a version with another face.
fn other_versions(row: &Row, other: Option<&Row>) -> bool {
    let Some(other) = other else { return false };
    let (mine, theirs) = (found_posts(row), found_posts(other));
    let sites = |posts: &BTreeSet<(String, String)>| posts.iter().map(|(site, _)| site.clone()).collect::<HashSet<_>>();
    !sites(&mine).is_disjoint(&sites(&theirs)) && mine.is_disjoint(&theirs)
}

/// Two videos whose lengths differ by more than Telegram's rounding: alike frames don't make them one video.
fn other_lengths(row: &Row, other: Option<&Row>) -> bool {
    let seconds = |row: &Row| row.extra.get("seconds").and_then(serde_json::Value::as_i64);
    other.and_then(|other| seconds(row).zip(seconds(other))).is_some_and(|(mine, theirs)| (mine - theirs).abs() > 1)
}

/// (which quarter, its 16 bits) of a look as a number. Two looks at most `SAME_LOOK` (under 4) points apart share at
/// least one quarter, so only looks sharing one are compared.
fn quarters(bits: u64) -> [(u8, u16); 4] {
    [0, 1, 2, 3].map(|quarter| (quarter, (bits >> (16 * u32::from(quarter)) & 0xFFFF) as u16))
}

/// The Telegram file number of a card, which a check keeps with its looks.
pub fn file_of(row: &Row) -> Option<&str> {
    row.extra.get("file").and_then(|file| file.as_str())
}

/// The looks of a card's pictures; empty for a card checked before looks were kept.
pub fn looks_of(row: &Row) -> Vec<String> {
    row.extra.get("looks").and_then(|looks| looks.as_array()).into_iter().flatten().filter_map(|look| look.as_str().map(str::to_owned)).collect()
}

type Known = (Option<String>, Vec<String>, BTreeSet<(String, String)>);

/// Links each card to the oldest earlier message with the same picture. The board owns the rows; every call is given
/// them with the board's `seq`, which a relinked card takes a new number of.
#[derive(Debug, Default)]
pub struct Links {
    /// Telegram file number → the messages holding it
    by_file: HashMap<String, BTreeSet<i64>>,
    /// quarters() of a look → (message, look as a number) for the looks that have them
    by_quarter: HashMap<(u8, u16), HashSet<(i64, u64)>>,
    /// message → (file, looks, posts) as last linked, so a row put again for a choice costs nothing
    linked: HashMap<i64, Known>,
    /// message → (not the same file, the message it copies), the smaller the better
    originals: HashMap<i64, Option<(bool, i64)>>,
    /// message → the later messages it is the original of
    copied_by: HashMap<i64, BTreeSet<i64>>,
    /// the pairs of look-alike messages you checked are other pictures
    different: HashSet<(i64, i64)>,
    /// message → the look-alikes you checked are the same picture, both ways
    called_same: HashMap<i64, BTreeSet<i64>>,
    /// messages deleted from Telegram outside the program, so no copy goes because of them
    gone: HashSet<i64>,
}

fn pair(one: i64, other: i64) -> (i64, i64) {
    (one.min(other), one.max(other))
}

impl Links {
    /// Notes in the card the oldest earlier message with the same picture, preferring the same file to a look-alike,
    /// and links again the later ones with the same picture. A message's file and look don't change, but a check can
    /// find other posts, and two look-alikes with other posts are other pictures.
    pub fn link(&mut self, rows: &mut IndexMap<i64, Row>, seq: &mut i64, message: i64) {
        let Some(row) = rows.get(&message) else { return };
        let known: Known = (file_of(row).map(str::to_owned), looks_of(row), found_posts(row));
        if self.linked.get(&message) != Some(&known) {
            self.linked.insert(message, known);
            self.index(message, row);
            let alike = self.alike(rows, row);
            self.set_original(message, &alike);
            // The later look-alikes, and the copies of this message from before it found other posts.
            let mut later: BTreeSet<i64> = alike.keys().copied().filter(|other| *other > message).collect();
            later.extend(self.copied_by.get(&message).into_iter().flatten());
            self.relink(rows, seq, &later);
        }
        self.show_original(rows, message);
    }

    fn index(&mut self, message: i64, row: &Row) {
        if let Some(file) = file_of(row) {
            self.by_file.entry(file.to_owned()).or_default().insert(message);
        }
        for look in looks_of(row).iter().filter(|look| !plain(look)) {
            if let Ok(bits) = u64::from_str_radix(look, 16) {
                for key in quarters(bits) {
                    self.by_quarter.entry(key).or_default().insert((message, bits));
                }
            }
        }
    }

    /// Finds the original of each of these later messages again, and shows the ones that changed.
    fn relink(&mut self, rows: &mut IndexMap<i64, Row>, seq: &mut i64, messages: &BTreeSet<i64>) {
        for &other in messages {
            let Some(later) = rows.get(&other) else { continue };
            let before = self.originals.get(&other).copied().flatten();
            let alike = self.alike(rows, later);
            self.set_original(other, &alike);
            if self.originals.get(&other).copied().flatten() != before {
                self.show_original(rows, other);
                *seq += 1;
                if let Some(later) = rows.get_mut(&other) {
                    later.seq = *seq;
                }
            }
        }
    }

    fn set_original(&mut self, message: i64, alike: &HashMap<i64, bool>) {
        if let Some((_, before)) = self.originals.get(&message).copied().flatten()
            && let Some(copies) = self.copied_by.get_mut(&before)
        {
            copies.remove(&message);
        }
        let original = alike.iter().filter(|(other, _)| **other < message).map(|(other, same)| (!*same, *other)).min();
        self.originals.insert(message, original);
        if let Some((_, original)) = original {
            self.copied_by.entry(original).or_default().insert(message);
        }
    }

    /// Two look-alikes you compared are other pictures: neither is linked to the other again.
    pub fn set_different(&mut self, rows: &mut IndexMap<i64, Row>, seq: &mut i64, message: i64, other: i64) {
        self.different.insert(pair(message, other));
        self.relink(rows, seq, &BTreeSet::from([message, other]));
    }

    /// Two look-alikes you compared are the same picture: the later one goes with the older card.
    pub fn set_same(&mut self, rows: &mut IndexMap<i64, Row>, seq: &mut i64, message: i64, other: i64) {
        self.called_same.entry(message).or_default().insert(other);
        self.called_same.entry(other).or_default().insert(message);
        self.relink(rows, seq, &BTreeSet::from([message, other]));
    }

    /// A message was deleted from Telegram outside the program: it no longer holds the picture of its copies, so
    /// they are linked to another message or to none.
    pub fn set_gone(&mut self, rows: &mut IndexMap<i64, Row>, seq: &mut i64, message: i64) {
        self.gone.insert(message);
        let later: BTreeSet<i64> = self.copied_by.get(&message).cloned().unwrap_or_default();
        self.relink(rows, seq, &later);
    }

    fn show_original(&self, rows: &mut IndexMap<i64, Row>, message: i64) {
        let original = self.originals.get(&message).copied().flatten();
        let older_file = original.and_then(|(_, of)| rows.get(&of)).and_then(|older| file_of(older).map(str::to_owned));
        let Some(row) = rows.get_mut(&message) else { return };
        row.duplicate = original.map(|(not_same, of)| {
            // the same because you said so, not by its file
            let checked = self.called_same.get(&message).is_some_and(|same| same.contains(&of)) && older_file.as_deref() != file_of(row);
            Duplicate { of, same: !not_same, checked: checked.then_some(true) }
        });
    }

    /// The other messages with the same picture → true for the same Telegram file, false for one that only looks the
    /// same (it can also be a version of it, with other colors for example). A look-alike whose card found other
    /// posts on the same site is another picture, such as the next page of a set, and so is one you compared and
    /// called different. One you called the same counts as the same file.
    fn alike(&self, rows: &IndexMap<i64, Row>, row: &Row) -> HashMap<i64, bool> {
        let mut found: HashMap<i64, bool> = file_of(row).and_then(|file| self.by_file.get(file)).into_iter().flatten().map(|other| (*other, true)).collect();
        found.extend(self.called_same.get(&row.message).into_iter().flatten().map(|other| (*other, true)));
        for look in looks_of(row).iter().filter(|look| !plain(look)) {
            let Ok(bits) = u64::from_str_radix(look, 16) else { continue };
            for other in self.near(bits) {
                if !found.contains_key(&other) && !self.different.contains(&pair(row.message, other)) && !other_versions(row, rows.get(&other)) && !other_lengths(row, rows.get(&other)) {
                    found.insert(other, false);
                }
            }
        }
        found.remove(&row.message);
        found.retain(|other, _| !self.gone.contains(other));
        found
    }

    /// The messages with a look at most `SAME_LOOK` points from this one.
    fn near(&self, bits: u64) -> impl Iterator<Item = i64> + '_ {
        quarters(bits)
            .into_iter()
            .flat_map(|key| self.by_quarter.get(&key).into_iter().flatten())
            .filter(move |(_, theirs)| (bits ^ theirs).count_ones() <= SAME_LOOK)
            .map(|(other, _)| *other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::searches::new_match;
    use crate::types::{Match, Outcome, Via};
    use serde_json::json;

    fn card(message: i64, file: Option<&str>, looks: &[&str], posts: &[&str]) -> Row {
        let matches: Vec<Match> = posts.iter().map(|post| new_match((*post).into(), Via::Fluffle, 0.99, true, None)).collect();
        let mut extra = serde_json::Map::new();
        extra.insert("file".into(), file.into());
        extra.insert("looks".into(), json!(looks));
        Row {
            seq: 0, liked_on: None, chosen: None, message, date: None, apply: false, outcome: Outcome::NoMatch, kept: None,
            source: None, images: vec![], matches, closest: None, missed: 0, notes: vec![], tweets: None, error: None,
            deleted: None, duplicate: None, moving: None, extra,
        }
    }

    struct Board {
        rows: IndexMap<i64, Row>,
        seq: i64,
        links: Links,
    }

    impl Board {
        fn new() -> Self {
            Self { rows: IndexMap::new(), seq: 0, links: Links::default() }
        }

        fn put(&mut self, row: Row) {
            let message = row.message;
            self.seq += 1;
            self.rows.insert(message, Row { seq: self.seq, ..row });
            self.links.link(&mut self.rows, &mut self.seq, message);
        }

        fn duplicate(&self, message: i64) -> Option<(i64, bool, Option<bool>)> {
            self.rows[&message].duplicate.as_ref().map(|found| (found.of, found.same, found.checked))
        }
    }

    const LOOK: &str = "0f0f0f0f0f0f0f0f";
    const NEAR: &str = "0f0f0f0f0f0f0f0e";
    const OTHER: &str = "3c5a96e1b4d2780f";

    #[test]
    fn a_later_card_with_the_same_file_points_at_the_oldest_one() {
        let mut board = Board::new();
        board.put(card(1, Some("photo:1"), &[], &[]));
        board.put(card(2, Some("photo:1"), &[], &[]));
        board.put(card(3, Some("photo:1"), &[], &[]));
        assert_eq!(board.duplicate(1), None);
        assert_eq!(board.duplicate(2), Some((1, true, None)));
        assert_eq!(board.duplicate(3), Some((1, true, None)));
    }

    #[test]
    fn looks_a_few_points_apart_are_look_alikes_and_far_ones_are_not() {
        let mut board = Board::new();
        board.put(card(1, Some("photo:1"), &[LOOK], &[]));
        board.put(card(2, Some("photo:2"), &[NEAR], &[]));
        board.put(card(3, Some("photo:3"), &[OTHER], &[]));
        assert_eq!(board.duplicate(2), Some((1, false, None)));
        assert_eq!(board.duplicate(3), None);
    }

    #[test]
    fn look_alikes_with_other_posts_on_the_same_site_are_other_pictures() {
        let mut board = Board::new();
        board.put(card(1, Some("photo:1"), &[LOOK], &["7"]));
        board.put(card(2, Some("photo:2"), &[NEAR], &["8"]));
        assert_eq!(board.duplicate(2), None);
        board.put(card(3, Some("photo:3"), &[NEAR], &["7"]));
        assert_eq!(board.duplicate(3), Some((1, false, None)));
    }

    #[test]
    fn an_older_card_found_later_takes_over_as_the_original() {
        let mut board = Board::new();
        board.put(card(5, Some("photo:1"), &[], &[]));
        board.put(card(7, Some("photo:1"), &[], &[]));
        assert_eq!(board.duplicate(7), Some((5, true, None)));
        board.put(card(2, Some("photo:1"), &[], &[]));
        assert_eq!(board.duplicate(5), Some((2, true, None)));
        assert_eq!(board.duplicate(7), Some((2, true, None)));
    }

    #[test]
    fn a_copy_of_a_message_deleted_outside_the_program_goes_to_another_original_or_none() {
        let mut board = Board::new();
        for message in [1, 2, 3] {
            board.put(card(message, Some("photo:1"), &[], &[]));
        }
        let Board { rows, seq, links } = &mut board;
        links.set_gone(rows, seq, 1);
        assert_eq!(board.duplicate(2), None);
        assert_eq!(board.duplicate(3), Some((2, true, None)));
    }

    #[test]
    fn two_videos_alike_at_their_middle_but_of_other_lengths_are_two_videos() {
        let mut board = Board::new();
        let video = |message, seconds: i64| {
            let mut row = card(message, None, &["f0f0f0f0f0f0f0f0"], &[]);
            row.extra.insert("seconds".into(), seconds.into());
            row
        };
        board.put(video(1, 8));
        board.put(video(2, 30)); // the same opening, a longer cut
        board.put(video(3, 9)); // Telegram's rounding
        assert_eq!(board.duplicate(2), None);
        assert_eq!(board.duplicate(3), Some((1, false, None)));
    }

    #[test]
    fn calling_two_look_alikes_different_or_the_same_relinks_them() {
        let mut board = Board::new();
        board.put(card(1, Some("photo:1"), &[LOOK], &[]));
        board.put(card(2, Some("photo:2"), &[NEAR], &[]));
        let Board { rows, seq, links } = &mut board;
        links.set_different(rows, seq, 2, 1);
        assert_eq!(board.duplicate(2), None);

        let mut board = Board::new();
        board.put(card(1, Some("photo:1"), &[], &[]));
        board.put(card(2, Some("photo:2"), &[], &[]));
        let Board { rows, seq, links } = &mut board;
        links.set_same(rows, seq, 2, 1);
        assert_eq!(board.duplicate(2), Some((1, true, Some(true))));
    }
}
