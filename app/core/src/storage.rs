//! The files the program keeps: each chat's progress and results, and the log.
use crate::types::MatchState;
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Past this size log.txt becomes log.old.txt, so the two never pass about 2 MB.
pub const LOG_LIMIT: u64 = 1024 * 1024;

/// Where settings, the Telegram login and every chat's progress live: TLB_DATA when set (the installed app points
/// it at the user's data folder), otherwise the current folder.
pub fn data_dir() -> PathBuf {
    let folder = std::env::var_os("TLB_DATA").filter(|value| !value.is_empty()).map(PathBuf::from);
    let folder = folder.unwrap_or_else(|| PathBuf::from("."));
    std::path::absolute(&folder).unwrap_or(folder)
}

pub fn config_path(data: &Path) -> PathBuf {
    data.join("config.json")
}

/// The e621 image links already asked for, so the page never asks twice.
pub fn previews_path(data: &Path) -> PathBuf {
    data.join("previews.jsonl")
}

/// The files of one chat. Message numbers belong to one chat, so each chat has its own folder:
/// DATA/chats/<peer id>, or DATA itself for Saved Messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatFolder {
    pub root: PathBuf,
    pub seen: PathBuf,
    pub position: PathBuf,
    pub results: PathBuf,
    /// Pictures of messages deleted from Telegram, so their cards still show them.
    pub kept: PathBuf,
    /// The cards' small pictures, so a restart doesn't ask Telegram for them again.
    pub thumbs: PathBuf,
}

impl ChatFolder {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            seen: root.join("seen.txt"),
            position: root.join("position.txt"),
            results: root.join("results.jsonl"),
            kept: root.join("kept"),
            thumbs: root.join("thumbs"),
            root,
        }
    }

    /// The folder of a chat other than Saved Messages, which uses `data` itself.
    pub fn of_chat(data: &Path, peer_id: i64) -> Self {
        Self::new(data.join("chats").join(peer_id.to_string()))
    }

    /// Creates the folder, as opening a chat does.
    pub fn create(&self) -> io::Result<()> {
        fs::create_dir_all(&self.root)
    }

    pub fn log_path(&self) -> PathBuf {
        self.root.join("log.txt")
    }

    /// Adds a dated line to log.txt beside results.jsonl, so notices outlive the page and a restart.
    /// A log that can't be written must never stop the program, so the problem only goes to the terminal.
    pub fn log(&self, text: &str) {
        log_to(&self.log_path(), text, LOG_LIMIT);
    }

    /// Writes an unexpected error with its causes to log.txt and the terminal. A job's task is never awaited, so an
    /// error raised there would only show up when the task is thrown away, or not at all.
    pub fn log_error(&self, error: &anyhow::Error) {
        let details = format!("{error:?}");
        self.log(&format!("Details of the error:\n{details}"));
        eprintln!("{details}");
    }

    /// A notice in terminal mode: shown, and kept in the log.
    pub fn tell(&self, text: &str) {
        eprintln!("{text}");
        self.log(text);
    }
}

fn log_to(path: &Path, text: &str, limit: u64) {
    let write = || -> io::Result<()> {
        if path.metadata().is_ok_and(|meta| meta.len() > limit) {
            fs::rename(path, path.with_file_name("log.old.txt"))?;
        }
        let mut out = fs::OpenOptions::new().create(true).append(true).open(path)?;
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        writeln!(out, "{now} {text}")
    };
    if let Err(error) = write() {
        let name = path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
        eprintln!("Could not write {name}: {error}");
    }
}

/// Adds each row as one JSON line to `path`, normally a results.jsonl. The lines hold plain UTF-8 where the Python
/// program wrote \u escapes; both read back the same.
pub fn append_rows<T: Serialize>(path: &Path, rows: impl IntoIterator<Item = T>) -> io::Result<()> {
    let mut lines = Vec::new();
    for row in rows {
        serde_json::to_writer(&mut lines, &row)?;
        lines.push(b'\n');
    }
    fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(&lines)
}

pub fn record_deleted(results: &Path, message: i64) -> io::Result<()> {
    append_rows(results, [serde_json::json!({"message": message, "deleted": true})])
}

/// Marks checked messages as GIFs, which older checks saved as videos, and notes that the marking is done.
pub fn record_gifs(results: &Path, messages: &[i64]) -> io::Result<()> {
    let marks = messages.iter().map(|message| serde_json::json!({"message": message, "gif": true}));
    append_rows(results, marks.chain([serde_json::json!({"gifs_marked": true})]))
}

/// The lines of `path` that are JSON objects; a missing file has none. A damaged line is skipped: the page reports these.
fn object_lines(path: &Path) -> io::Result<Vec<Map<String, Value>>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error),
    };
    let rows = text.lines().filter_map(|line| match serde_json::from_str(line) {
        Ok(Value::Object(row)) => Some(row),
        _ => None,
    });
    Ok(rows.collect())
}

/// The row as a choice line, turning the older {"undo": post} lines into one; None for other lines.
pub fn choice_of(row: &Map<String, Value>) -> Option<Map<String, Value>> {
    if let Some(post) = row.get("undo") {
        // older files wrote undos this way
        let mut choice = Map::new();
        choice.insert("message".into(), row.get("message")?.clone());
        choice.insert("post".into(), post.clone());
        choice.insert("state".into(), "undone".into());
        return Some(choice);
    }
    row.contains_key("state").then(|| row.clone())
}

/// (site, post) of one match; the site is None for e621.
pub type PostKey = (Option<String>, String);

/// (site, post) → Skipped or Undone for the posts last turned down on the page, read from `results_path`, so a
/// terminal --apply doesn't favorite them when another message finds them again.
pub fn refused_posts(results_path: &Path) -> io::Result<HashMap<PostKey, MatchState>> {
    let mut refused = HashMap::new();
    let mut found_in: HashMap<i64, Vec<PostKey>> = HashMap::new(); // message → the posts of its matches, from the rows checked
    for row in object_lines(results_path)? {
        let Some(message) = row.get("message").and_then(Value::as_i64) else { continue };
        if let Some(choice) = choice_of(&row) {
            let known = found_in.get(&message).map(Vec::as_slice).unwrap_or_default();
            note_choice(&mut refused, known, &choice);
        } else if let Some(matches) = row.get("matches").and_then(Value::as_array).filter(|m| !m.is_empty()) {
            // a match without a post makes the whole line damaged
            let posts: Option<Vec<PostKey>> = matches
                .iter()
                .map(|found| {
                    let post = found.get("post")?.as_str()?.to_string();
                    Some((found.get("site").and_then(Value::as_str).map(String::from), post))
                })
                .collect();
            if let Some(posts) = posts {
                found_in.insert(message, posts);
            }
        }
    }
    Ok(refused)
}

/// Updates `refused` with one choice among a message's (site, post) matches.
pub fn note_choice(refused: &mut HashMap<PostKey, MatchState>, matches: &[PostKey], choice: &Map<String, Value>) {
    let Some(post) = choice.get("post").and_then(Value::as_str) else { return };
    let state = choice.get("state").and_then(Value::as_str);
    for (site, found_post) in matches {
        // Older lines don't name the site, and apply to the post on any site.
        let other_site = choice.get("site").is_some_and(|named| named.as_str() != site.as_deref());
        if found_post != post || other_site {
            continue;
        }
        match state {
            Some("skipped") => refused.insert((site.clone(), found_post.clone()), MatchState::Skipped),
            Some("undone") => refused.insert((site.clone(), found_post.clone()), MatchState::Undone),
            _ => refused.remove(&(site.clone(), found_post.clone())),
        };
    }
}

/// The messages you keep in Telegram, read from `results_path`, so a terminal --apply never deletes them.
pub fn kept_messages(results_path: &Path) -> io::Result<HashSet<i64>> {
    let mut kept = HashSet::new();
    for row in object_lines(results_path)? {
        if let (Some(keep), Some(message)) = (row.get("kept"), row.get("message").and_then(Value::as_i64)) {
            if keep.as_bool().unwrap_or(false) {
                kept.insert(message);
            } else {
                kept.remove(&message);
            }
        }
    }
    Ok(kept)
}

/// (message, site, post) of one match.
pub type WrongKey = (i64, Option<String>, String);

/// WrongKey → true for the matches you said aren't your picture, false for the ones you said are,
/// read from `results_path`, so a terminal --apply doesn't favorite the first nor delete their message, and counts
/// the second as your picture.
pub fn wrong_matches(results_path: &Path) -> io::Result<HashMap<WrongKey, bool>> {
    let mut wrong = HashMap::new();
    for row in object_lines(results_path)? {
        let key = (|| {
            let message = row.get("message")?.as_i64()?;
            let post = row.get("post")?.as_str()?.to_string();
            Some((message, row.get("site").and_then(Value::as_str).map(String::from), post))
        })();
        if let (Some(flag), Some(key)) = (row.get("wrong"), key) {
            wrong.insert(key, flag.as_bool().unwrap_or(false));
        }
    }
    Ok(wrong)
}

#[derive(Debug, thiserror::Error)]
pub enum PositionError {
    #[error("{0} should hold one message number. Delete it to start from the oldest message.")]
    NotANumber(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// The newest message with everything up to it finished, or 0 to start from the oldest.
pub fn read_position(path: &Path) -> Result<i64, PositionError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    text.trim().parse().map_err(|_| {
        PositionError::NotANumber(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn results(lines: &[Value], extra: &str) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("results.jsonl");
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        fs::write(&path, text + extra).unwrap();
        (folder, path)
    }

    #[test]
    fn refused_posts_reads_the_last_choice_on_each_post_from_the_results() {
        let (folder, path) = results(
            &[
                json!({"message": 1, "matches": [{"post": "7"}, {"post": "8", "site": "furaffinity"}]}),
                json!({"message": 2, "matches": [{"post": "9"}]}),
                json!({"message": 1, "post": "7", "state": "skipped"}),
                json!({"message": 1, "post": "8", "state": "skipped"}),
                json!({"message": 1, "post": "8", "state": "favorited"}),
                json!({"message": 2, "undo": "9"}),
                json!({"message": 3, "post": "5", "state": "skipped"}), // a row the file doesn't have
            ],
            "not json\n",
        );
        let expected = HashMap::from([((None, "7".to_string()), MatchState::Skipped), ((None, "9".into()), MatchState::Undone)]);
        assert_eq!(refused_posts(&path).unwrap(), expected);
        assert!(refused_posts(&folder.path().join("missing.jsonl")).unwrap().is_empty());
    }

    #[test]
    fn refused_posts_tells_apart_e621_and_fur_affinity_posts_with_the_same_number() {
        let (_folder, path) = results(
            &[
                json!({"message": 1, "matches": [{"post": "7"}, {"post": "7", "site": "furaffinity"}]}),
                json!({"message": 1, "post": "7", "site": "furaffinity", "state": "skipped"}),
            ],
            "",
        );
        let expected = HashMap::from([((Some("furaffinity".to_string()), "7".to_string()), MatchState::Skipped)]);
        assert_eq!(refused_posts(&path).unwrap(), expected);
    }

    #[test]
    fn kept_messages_reads_the_last_keep_of_each_message() {
        let (folder, path) = results(
            &[
                json!({"message": 1, "kept": true}),
                json!({"message": 2, "kept": true}),
                json!({"message": 2, "kept": false}),
                json!({"message": 3, "matches": [], "kept": true}),
            ],
            "not json\n",
        );
        assert_eq!(kept_messages(&path).unwrap(), HashSet::from([1, 3]));
        assert!(kept_messages(&folder.path().join("missing.jsonl")).unwrap().is_empty());
    }

    #[test]
    fn wrong_matches_reads_the_last_word_on_each_match() {
        let (_folder, path) = results(
            &[
                json!({"message": 1, "post": "7", "wrong": true}),
                json!({"message": 1, "post": "7", "wrong": false}),
                json!({"message": 1, "post": "8", "site": "furaffinity", "wrong": true}),
            ],
            "",
        );
        let expected = HashMap::from([
            ((1, None, "7".to_string()), false),
            ((1, Some("furaffinity".to_string()), "8".to_string()), true),
        ]);
        assert_eq!(wrong_matches(&path).unwrap(), expected);
    }

    #[test]
    fn append_rows_adds_one_line_each_and_record_helpers_use_the_same_lines() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("results.jsonl");
        record_deleted(&path, 4).unwrap();
        record_gifs(&path, &[5, 6]).unwrap();
        let lines: Vec<Value> = fs::read_to_string(&path).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(
            lines,
            [
                json!({"message": 4, "deleted": true}),
                json!({"message": 5, "gif": true}),
                json!({"message": 6, "gif": true}),
                json!({"gifs_marked": true}),
            ]
        );
    }

    #[test]
    fn position_is_zero_when_missing_and_a_damaged_one_explains_itself() {
        let folder = tempfile::tempdir().unwrap();
        let chat = ChatFolder::new(folder.path());
        assert_eq!(read_position(&chat.position).unwrap(), 0);
        fs::write(&chat.position, "3\n").unwrap();
        assert_eq!(read_position(&chat.position).unwrap(), 3);
        fs::write(&chat.position, "nonsense").unwrap();
        let error = read_position(&chat.position).unwrap_err().to_string();
        assert!(error.starts_with("position.txt should hold") && error.contains("Delete it"), "{error}");
    }

    #[test]
    fn a_chat_has_its_own_folder_of_files() {
        let chat = ChatFolder::of_chat(Path::new("/data"), -100);
        assert_eq!(chat.results, Path::new("/data/chats/-100/results.jsonl"));
        assert_eq!(chat.thumbs, Path::new("/data/chats/-100/thumbs"));
        assert_eq!(ChatFolder::new("/data").seen, Path::new("/data/seen.txt"));
    }

    #[test]
    fn notices_are_kept_with_their_time_beside_the_results() {
        let folder = tempfile::tempdir().unwrap();
        let chat = ChatFolder::new(folder.path());
        chat.log("Message 5 stays in Telegram: àè 🦊");
        chat.log("Stopped.");
        let text = fs::read_to_string(chat.log_path()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!([&lines[0][20..], &lines[1][20..]], ["Message 5 stays in Telegram: àè 🦊", "Stopped."]);
        let stamp = &lines[0][..19];
        assert!(chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H:%M:%S").is_ok(), "{stamp}");
    }

    #[test]
    fn a_full_log_moves_aside_so_it_never_grows_without_end() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("log.txt");
        log_to(&path, "first line, longer than the limit", 10);
        log_to(&path, "second", 10);
        assert!(fs::read_to_string(folder.path().join("log.old.txt")).unwrap().contains("first line"));
        assert_eq!(&fs::read_to_string(&path).unwrap()[20..], "second\n");
    }

    #[test]
    fn a_log_that_cannot_be_written_never_stops_the_program() {
        let folder = tempfile::tempdir().unwrap();
        let chat = ChatFolder::new(folder.path());
        fs::create_dir(chat.log_path()).unwrap(); // a folder where the file should be
        chat.log("still running");
    }

    #[test]
    fn an_unexpected_error_leaves_its_causes_in_the_log() {
        let folder = tempfile::tempdir().unwrap();
        let chat = ChatFolder::new(folder.path());
        chat.log_error(&anyhow::anyhow!("no matches").context("checking message 5"));
        let written = fs::read_to_string(chat.log_path()).unwrap();
        assert!(written.contains("Details of the error:\nchecking message 5"), "{written}");
        assert!(written.contains("no matches"));
    }
}
