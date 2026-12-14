//! The zip downloads of the Twitter & Bluesky and the no-match lists, written while they are made.
//! Port of backend/downloads.py. The HTTP layer calls `Selections` for `/api/zip-selection`, then `rows_for` and
//! `write_zip` for `/twitter.zip` and `/no-match.zip`.
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write as _;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use regex::Regex;
use serde_json::Value;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::links::{bsky_post, tweet_id};
use crate::socials::{Socials, TweetUnavailable};
use crate::telegram::Message;
use crate::types::{Outcome, Row};

/// How many selections are remembered; the oldest is forgotten past this.
pub const SELECTIONS_KEPT: usize = 20;

/// The two zips: what rows go in, the download's name and the heading of its list of what failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipKind {
    /// `/twitter.zip`: cards found only on X or Bluesky.
    Twitter,
    /// `/no-match.zip`: cards found nowhere.
    NoMatch,
}

impl ZipKind {
    pub fn outcome(self) -> Outcome {
        match self {
            ZipKind::Twitter => Outcome::Twitter,
            ZipKind::NoMatch => Outcome::NoMatch,
        }
    }

    /// The `Content-Disposition` file name.
    pub fn file_name(self) -> &'static str {
        match self {
            ZipKind::Twitter => "twitter.zip",
            ZipKind::NoMatch => "no-match.zip",
        }
    }

    fn heading(self) -> &'static str {
        match self {
            ZipKind::Twitter => "Not downloaded from X or Bluesky:",
            ZipKind::NoMatch => "Not downloaded:",
        }
    }

    /// Whether the rows that gave a file move to Downloaded (`record_downloaded`) once the whole zip was sent.
    pub fn marks_downloaded(self) -> bool {
        self == ZipKind::NoMatch
    }
}

/// Why a `skip` list was refused; its text is the 400 answer.
#[derive(Debug, thiserror::Error)]
#[error("skip must be a list of message numbers.")]
pub struct BadSkip;

#[derive(Default)]
struct Kept {
    order: VecDeque<String>,
    skips: HashMap<String, HashSet<i64>>,
}

/// The messages left out of a download, by token: a list that long can't go in an address. A zip is only made for
/// a token the page asked for, so another site cannot start one.
#[derive(Default)]
pub struct Selections(Mutex<Kept>);

impl Selections {
    /// Remembers the messages to leave out and returns the new token. `skip` is the JSON value the page sent;
    /// `BadSkip` unless it is a list of whole numbers (not true/false, not 1.5). Past `SELECTIONS_KEPT` the
    /// oldest token is forgotten.
    pub fn create(&self, skip: Option<&Value>) -> Result<String, BadSkip> {
        let numbers = skip.and_then(Value::as_array).ok_or(BadSkip)?;
        let skip = numbers.iter().map(|number| number.as_i64().ok_or(BadSkip)).collect::<Result<HashSet<_>, _>>()?;
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).expect("the system has randomness");
        let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let mut kept = self.0.lock().expect("selections lock");
        kept.order.push_back(token.clone());
        kept.skips.insert(token.clone(), skip);
        while kept.order.len() > SELECTIONS_KEPT {
            if let Some(oldest) = kept.order.pop_front() {
                kept.skips.remove(&oldest);
            }
        }
        Ok(token)
    }

    /// The messages the token leaves out; None for a token that was never made or has been forgotten (a 400:
    /// "This selection is gone. Press Download again on the page.").
    pub fn get(&self, token: &str) -> Option<HashSet<i64>> {
        self.0.lock().expect("selections lock").skips.get(token).cloned()
    }
}

/// A duplicate isn't downloaded: the same file is in an older message, or you deleted it from Telegram.
pub fn downloaded_elsewhere(row: &Row) -> bool {
    row.duplicate.as_ref().is_some_and(|duplicate| duplicate.same || row.deleted == Some(true))
}

/// The rows a zip holds, in message order: the kind's outcome, not in `skip`, not downloaded elsewhere.
pub fn rows_for<'a>(kind: ZipKind, rows: impl IntoIterator<Item = &'a Row>, skip: &HashSet<i64>) -> Vec<&'a Row> {
    let mut rows: Vec<_> = rows
        .into_iter()
        .filter(|row| row.outcome == kind.outcome() && !skip.contains(&row.message) && !downloaded_elsewhere(row))
        .collect();
    rows.sort_by_key(|row| row.message);
    rows
}

/// Whether Telegram still has the message's image, or its video when `video_too`.
pub fn holds(message: Option<&Message>, video_too: bool) -> bool {
    message.is_some_and(|message| message.file.is_some() && (message.is_image() || (video_too && message.is_video())))
}

/// A message's own file as Telegram has it.
pub struct TelegramFile {
    /// With its dot, as `FileInfo::ext` gives it.
    pub ext: String,
    pub content: Vec<u8>,
}

/// What the zips need from Telegram.
pub trait TelegramFiles: Sync {
    /// The message's image, or its video when `video_too`. `Ok(None)` when Telegram no longer has it (the message
    /// is gone, or `holds` says no); `Err` when Telegram refused this one download.
    fn file(&self, message: i64, video_too: bool) -> impl Future<Output = Result<Option<TelegramFile>>> + Send;
}

/// A file name and its content.
type Named = (String, Vec<u8>);

fn file_name(text: &str) -> String {
    let unsafe_part = Regex::new(r"[^\w-]").expect("a valid pattern");
    unsafe_part.replace_all(text, "_").into_owned()
}

/// The extension of the last part of an address's path, with its dot; ".jpg" without one.
fn suffix_of(url: &str) -> String {
    let path = path_of(url);
    let name = path.rsplit('/').next().unwrap_or("");
    match name.rfind('.') {
        Some(at) if at > 0 && at + 1 < name.len() => name[at..].to_owned(),
        _ => ".jpg".to_owned(),
    }
}

fn path_of(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(parts) => parts.path().to_owned(),
        Err(_) => url.split(['?', '#']).next().unwrap_or("").to_owned(),
    }
}

async fn telegram_file<T: TelegramFiles>(telegram: &T, row: &Row, video_too: bool) -> Result<Option<Named>> {
    Ok(telegram.file(row.message, video_too).await?.map(|file| (format!("telegram_{}{}", row.message, file.ext), file.content)))
}

/// The files and what is missing for each kind of row.
pub struct Downloads<'a, T> {
    pub socials: &'a Socials,
    pub telegram: &'a T,
}

impl<T: TelegramFiles> Downloads<'_, T> {
    /// (files, why there are none or None) for a Bluesky post.
    async fn bsky_files(&self, url: &str) -> (Vec<Named>, Option<String>) {
        let Some(post) = bsky_post(url) else { return (vec![], Some("Bluesky could not be reached (not a Bluesky post)".into())) };
        let photos = match self.socials.bsky_photos(&post).await {
            Ok(photos) => photos,
            Err(error) => return (vec![], Some(format!("Bluesky could not be reached ({error})"))),
        };
        let user = file_name(&post.0);
        let files = photos.into_iter().enumerate().map(|(index, (ext, content))| (format!("{user}_{}_{}{ext}", post.1, index + 1), content)).collect();
        (files, None)
    }

    /// (files, why there are none or None) for a tweet, in the original size.
    async fn tweet_files(&self, url: &str, tweet: &str) -> (Vec<Named>, Option<String>) {
        let photos = match self.socials.tweet_photos(tweet, Some("orig")).await {
            Ok(photos) => photos,
            Err(error) if error.downcast_ref::<TweetUnavailable>().is_some() => {
                return (vec![], Some("X refused the tweet (private or age-restricted)".into()));
            }
            Err(error) => {
                return (vec![], Some(format!("X could not be reached ({error})")));
            }
        };
        if photos.is_empty() {
            return (vec![], None);
        }
        let first = path_of(url).split('/').find(|part| !part.is_empty()).unwrap_or("tweet").to_owned();
        let user = if first == "i" { "tweet".to_owned() } else { file_name(&first) };
        let files = photos.into_iter().enumerate().map(|(index, (photo, content))| (format!("{user}_{tweet}_{}{}", index + 1, suffix_of(&photo)), content)).collect();
        (files, None)
    }

    /// (files, why the Telegram copy was used or None) for one Twitter or Bluesky row. The first of the row's
    /// posts that still has pictures gives all of them in the original size.
    async fn twitter_files(&self, row: &Row) -> Result<(Vec<Named>, Option<String>)> {
        let mut problem = "the post is deleted or has no pictures".to_owned();
        for found in row.tweets.iter().flatten() {
            let (files, error) = match tweet_id(&found.url) {
                Some(tweet) => self.tweet_files(&found.url, &tweet).await,
                None => self.bsky_files(&found.url).await,
            };
            if !files.is_empty() {
                return Ok((files, None));
            }
            problem = error.unwrap_or(problem);
        }
        match telegram_file(self.telegram, row, false).await? {
            Some(file) => Ok((vec![file], Some(problem))),
            None => Ok((vec![], Some(format!("{problem}, and Telegram no longer has the image")))),
        }
    }

    /// (file or None, why it is missing or None) for a picture the check got from X.
    async fn x_file(&self, row: &Row, number: usize, url: &str) -> (Option<Named>, Option<String>) {
        let on_x = url::Url::parse(url).ok().and_then(|parts| parts.host_str().map(|host| host == self.socials.hosts.photo_host)) == Some(true);
        if !on_x {
            return (None, Some(format!("picture {number} is not on X")));
        }
        let fetched = async {
            let response = self.socials.http.get(url.replace("name=small", "name=orig")).send().await?.error_for_status()?;
            Ok::<_, reqwest::Error>(response.bytes().await?.to_vec())
        };
        match fetched.await {
            Ok(content) => (Some((format!("tweet_{}_{number}{}", row.message, suffix_of(url)), content)), None),
            Err(error) => (None, Some(format!("X could not send picture {number} ({error})"))),
        }
    }

    /// (files, why something is missing or None) for one row without a match: the pictures the check searched,
    /// from X in the original size or from Telegram.
    async fn miss_files(&self, row: &Row) -> Result<(Vec<Named>, Option<String>)> {
        let (mut files, mut problems) = (vec![], vec![]);
        for (index, url) in row.images.iter().enumerate() {
            let (file, problem) = if url.starts_with("/thumb/") {
                // a video goes in whole
                let file = telegram_file(self.telegram, row, true).await?;
                let problem = file.is_none().then(|| "Telegram no longer has the image".to_owned());
                (file, problem)
            } else {
                self.x_file(row, index + 1, url).await
            };
            files.extend(file);
            problems.extend(problem);
        }
        if row.images.is_empty() {
            problems.push("the check had no picture to search".into());
        }
        Ok((files, (!problems.is_empty()).then(|| problems.join("; "))))
    }

    /// The row's files and problem; a Telegram refusal leaves only this row out and says so.
    async fn files_or_problem(&self, kind: ZipKind, row: &Row) -> (Vec<Named>, Option<String>) {
        let found = match kind {
            ZipKind::Twitter => self.twitter_files(row).await,
            ZipKind::NoMatch => self.miss_files(row).await,
        };
        found.unwrap_or_else(|error| (vec![], Some(format!("Telegram could not send it ({error})"))))
    }
}

/// What zip writes to: keeps the bytes until they are taken, so each file can be sent as soon as it is in.
#[derive(Clone, Default)]
struct Collected(Arc<Mutex<Vec<u8>>>);

impl Collected {
    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *self.0.lock().expect("collected lock"))
    }
}

impl std::io::Write for Collected {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("collected lock").extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn zip_error(error: zip::result::ZipError) -> std::io::Error {
    std::io::Error::other(error)
}

/// Writes the files of each row to `out` as one zip while it is made (each file leaves as soon as it is in), with a
/// list "not downloaded.txt" of what could not be downloaded under the kind's heading. A file name already in the
/// zip is left out (the same tweet can be saved in more than one message). Files are stored, not compressed:
/// pictures are already. Closes `out` when done (the end of the HTTP answer).
///
/// Returns the messages that gave at least one file, only after the whole zip was sent; the caller then calls
/// `record_downloaded` for them when `kind.marks_downloaded()`. Errors only when `out` or the zip cannot be
/// written (the download was dropped); then nothing should be marked downloaded.
pub async fn write_zip<T: TelegramFiles, W: AsyncWrite + Unpin>(
    out: &mut W,
    kind: ZipKind,
    rows: &[&Row],
    downloads: &Downloads<'_, T>,
) -> std::io::Result<Vec<i64>> {
    let collected = Collected::default();
    let mut archive = ZipWriter::new_stream(collected.clone());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let (mut names, mut problems, mut downloaded) = (HashSet::new(), vec![], vec![]);
    for row in rows {
        let (files, problem) = downloads.files_or_problem(kind, row).await;
        if !files.is_empty() {
            downloaded.push(row.message);
        }
        if let Some(problem) = problem {
            problems.push(format!("Message #{}: {problem}.", row.message));
        }
        for (name, content) in files {
            if names.insert(name.clone()) {
                archive.start_file(name, options).map_err(zip_error)?;
                archive.write_all(&content)?;
                out.write_all(&collected.take()).await?;
            }
        }
    }
    if !problems.is_empty() {
        archive.start_file("not downloaded.txt", options).map_err(zip_error)?;
        archive.write_all(format!("{}\n{}\n", kind.heading(), problems.join("\n")).as_bytes())?;
    }
    archive.finish().map_err(zip_error)?;
    out.write_all(&collected.take()).await?;
    out.shutdown().await?;
    Ok(downloaded)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read as _};

    use serde_json::json;
    use wiremock::matchers::{path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::socials::Hosts;
    use crate::types::{Duplicate, Tweet, Via};

    /// Telegram with the same copy for every message, except the ones listed.
    #[derive(Default)]
    struct Fake {
        missing: Vec<i64>,
        refused: Vec<i64>,
    }

    impl TelegramFiles for Fake {
        async fn file(&self, message: i64, _video_too: bool) -> Result<Option<TelegramFile>> {
            if self.refused.contains(&message) {
                anyhow::bail!("file reference expired");
            }
            Ok((!self.missing.contains(&message)).then(|| TelegramFile { ext: ".jpg".into(), content: b"telegram copy".to_vec() }))
        }
    }

    fn row(message: i64, outcome: Outcome) -> Row {
        serde_json::from_value(json!({"seq": message, "message": message, "date": null, "apply": false,
            "outcome": outcome, "source": "photo", "images": [], "matches": [], "closest": null, "missed": 1, "notes": []}))
        .unwrap()
    }

    fn twitter_row(message: i64, url: String) -> Row {
        let mut row = row(message, Outcome::Twitter);
        row.tweets = Some(vec![Tweet { url, via: Via::Fluffle, score: 0.97, trusted: true, thumb: None, like: None }]);
        row
    }

    fn miss_row(message: i64, images: &[String]) -> Row {
        let mut row = row(message, Outcome::NoMatch);
        row.images = images.to_vec();
        row
    }

    fn socials(server: &MockServer) -> Socials {
        let uri = server.uri();
        let hosts = Hosts { fxtwitter: uri.clone(), bsky: uri.clone(), plc_directory: uri, photo_host: "127.0.0.1".into(), public_only: false };
        Socials { http: reqwest::Client::new(), hosts }
    }

    async fn x_server() -> MockServer {
        let server = MockServer::start().await;
        let photos: Vec<_> = ["a", "b"].iter().map(|name| json!({"url": format!("{}/media/{name}.jpg?name=large", server.uri())})).collect();
        let body = json!({"code": 200, "tweet": {"media": {"photos": photos}}});
        Mock::given(path("/status/5")).respond_with(ResponseTemplate::new(200).set_body_json(body)).mount(&server).await;
        Mock::given(path("/status/404")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
        for name in ["a", "b"] {
            Mock::given(path(format!("/media/{name}.jpg"))).and(query_param("name", "orig"))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(format!("orig {name}"))).mount(&server).await;
        }
        server
    }

    async fn zipped(kind: ZipKind, rows: &[&Row], socials: &Socials, telegram: &Fake) -> (zip::ZipArchive<Cursor<Vec<u8>>>, Vec<i64>) {
        let mut out = vec![];
        let downloaded = write_zip(&mut out, kind, rows, &Downloads { socials, telegram }).await.unwrap();
        (zip::ZipArchive::new(Cursor::new(out)).unwrap(), downloaded)
    }

    fn names(archive: &mut zip::ZipArchive<Cursor<Vec<u8>>>) -> Vec<String> {
        (0..archive.len()).map(|at| archive.by_index_raw(at).unwrap().name().unwrap().into_owned()).collect()
    }

    fn read(archive: &mut zip::ZipArchive<Cursor<Vec<u8>>>, name: &str) -> String {
        let mut text = String::new();
        archive.by_name(name).unwrap().read_to_string(&mut text).unwrap();
        text
    }

    #[tokio::test]
    async fn twitter_finds_download_as_one_zip_of_originals_without_the_left_out_ones() {
        let server = x_server().await;
        let at = |tweet: &str| format!("https://twitter.com/artist/status/{tweet}");
        let rows = [twitter_row(10, at("5")), twitter_row(11, at("404")), twitter_row(12, at("6")), twitter_row(13, at("5"))];
        let chosen = rows_for(ZipKind::Twitter, &rows, &HashSet::from([12]));
        assert_eq!(chosen.iter().map(|row| row.message).collect::<Vec<_>>(), [10, 11, 13]);
        let (mut archive, downloaded) = zipped(ZipKind::Twitter, &chosen, &socials(&server), &Fake::default()).await;
        assert_eq!(names(&mut archive), ["artist_5_1.jpg", "artist_5_2.jpg", "telegram_11.jpg", "not downloaded.txt"]);
        assert_eq!(read(&mut archive, "artist_5_1.jpg"), "orig a");
        assert_eq!(read(&mut archive, "telegram_11.jpg"), "telegram copy");
        assert!(read(&mut archive, "not downloaded.txt").starts_with("Not downloaded from X or Bluesky:\nMessage #11: the post is deleted"));
        assert_eq!(downloaded, [10, 11, 13]); // 13 only repeated names, but it did give files
    }

    #[tokio::test]
    async fn misses_download_as_one_zip_of_the_pictures_you_saved() {
        let server = MockServer::start().await;
        Mock::given(path("/media/a.jpg")).and(query_param("name", "orig")).respond_with(ResponseTemplate::new(200).set_body_bytes("orig a")).mount(&server).await;
        let rows = [
            miss_row(20, &[format!("{}/media/a.jpg?name=small", server.uri())]),
            miss_row(21, &["/thumb/21".into()]),
            miss_row(22, &[]),
            miss_row(23, &["/thumb/23".into()]),
            miss_row(24, &["https://example.com/a.jpg".into()]),
        ];
        let left_out: HashSet<i64> = (1000..6000).chain([23]).collect(); // far more numbers than an address can hold
        let chosen = rows_for(ZipKind::NoMatch, &rows, &left_out);
        let (mut archive, downloaded) = zipped(ZipKind::NoMatch, &chosen, &socials(&server), &Fake::default()).await;
        assert_eq!(names(&mut archive), ["tweet_20_1.jpg", "telegram_21.jpg", "not downloaded.txt"]);
        assert_eq!(read(&mut archive, "tweet_20_1.jpg"), "orig a");
        let problems = read(&mut archive, "not downloaded.txt");
        assert!(problems.starts_with("Not downloaded:\n"));
        assert!(problems.contains("Message #22: the check had no picture to search."));
        assert!(problems.contains("Message #24: picture 1 is not on X."));
        assert_eq!(server.received_requests().await.unwrap().len(), 1); // never a site named by the saved results
        assert_eq!(downloaded, [20, 21]); // only these move to Downloaded
        assert!(ZipKind::NoMatch.marks_downloaded() && !ZipKind::Twitter.marks_downloaded());
    }

    #[tokio::test]
    async fn a_telegram_refusal_leaves_only_that_message_out_of_a_zip() {
        let server = MockServer::start().await;
        let rows = [20, 21, 22].map(|message| miss_row(message, &[format!("/thumb/{message}")]));
        let telegram = Fake { refused: vec![21], ..Fake::default() };
        let (mut archive, downloaded) = zipped(ZipKind::NoMatch, &rows.iter().collect::<Vec<_>>(), &socials(&server), &telegram).await;
        assert_eq!(names(&mut archive), ["telegram_20.jpg", "telegram_22.jpg", "not downloaded.txt"]);
        assert!(read(&mut archive, "not downloaded.txt").contains("Message #21: Telegram could not send it (file reference expired)."));
        assert_eq!(downloaded, [20, 22]);
    }

    #[tokio::test]
    async fn a_row_nothing_can_download_is_listed_and_a_clean_zip_has_no_list() {
        let server = x_server().await;
        let gone = twitter_row(30, "https://twitter.com/artist/status/404".into());
        let telegram = Fake { missing: vec![30], ..Fake::default() };
        let (mut archive, downloaded) = zipped(ZipKind::Twitter, &[&gone], &socials(&server), &telegram).await;
        assert_eq!(names(&mut archive), ["not downloaded.txt"]);
        assert!(read(&mut archive, "not downloaded.txt").contains("Message #30: the post is deleted or has no pictures, and Telegram no longer has the image."));
        assert!(downloaded.is_empty());
        let (mut archive, _) = zipped(ZipKind::NoMatch, &[], &socials(&server), &telegram).await;
        assert!(names(&mut archive).is_empty());
    }

    #[tokio::test]
    async fn a_duplicate_of_the_same_file_is_not_downloaded_again_but_a_look_alike_is() {
        let mut same = row(51, Outcome::NoMatch);
        same.duplicate = Some(Duplicate { of: 50, same: true, checked: None });
        let mut like = row(52, Outcome::NoMatch);
        like.duplicate = Some(Duplicate { of: 50, same: false, checked: None });
        let mut deleted = row(53, Outcome::NoMatch);
        deleted.duplicate = Some(Duplicate { of: 50, same: false, checked: None });
        deleted.deleted = Some(true);
        let rows = [same, like, deleted, row(50, Outcome::NoMatch)];
        let chosen = rows_for(ZipKind::NoMatch, &rows, &HashSet::new());
        assert_eq!(chosen.iter().map(|row| row.message).collect::<Vec<_>>(), [50, 52]);
    }

    #[test]
    fn a_selection_must_be_a_list_of_whole_numbers_and_known_when_asked_for() {
        let selections = Selections::default();
        for bad in [json!("1,2"), json!([true]), json!([1.5]), json!(["1"]), json!(null)] {
            assert!(selections.create(Some(&bad)).is_err(), "{bad}");
        }
        assert!(selections.create(None).is_err());
        let token = selections.create(Some(&json!([1, 2]))).unwrap();
        assert_eq!(selections.get(&token), Some(HashSet::from([1, 2])));
        assert_eq!(selections.get("nope"), None);
        assert_ne!(token, selections.create(Some(&json!([]))).unwrap());
    }

    #[test]
    fn the_oldest_selection_is_forgotten_past_twenty() {
        let selections = Selections::default();
        let tokens: Vec<_> = (0..SELECTIONS_KEPT + 1).map(|number| selections.create(Some(&json!([number]))).unwrap()).collect();
        assert_eq!(selections.get(&tokens[0]), None);
        assert!(selections.get(&tokens[1]).is_some() && selections.get(&tokens[SELECTIONS_KEPT]).is_some());
    }

    #[test]
    fn only_an_image_or_a_wanted_video_counts_as_held() {
        use crate::telegram::{FileInfo, Kind};
        let file = |mime: &str, kind| Message {
            id: 1,
            chat_id: 1,
            date: 0,
            text: String::new(),
            links: vec![],
            kind,
            album_id: None,
            file: Some(FileInfo { file_id: 1, mime_type: mime.into(), size: 1, name: String::new(), duration: 0, thumbnail_id: None }),
            file_key: None,
        };
        let photo = file("image/jpeg", Kind::Photo);
        let video = file("video/mp4", Kind::Video);
        assert!(holds(Some(&photo), false) && holds(Some(&photo), true));
        assert!(!holds(Some(&video), false) && holds(Some(&video), true));
        assert!(!holds(None, true));
    }

    #[test]
    fn file_names_keep_letters_digits_and_dashes() {
        assert_eq!(file_name("a.b c-é"), "a_b_c-é");
        assert_eq!(suffix_of("https://pbs.twimg.com/media/a.png?name=orig"), ".png");
        assert_eq!(suffix_of("https://example.com/a"), ".jpg");
        assert_eq!(suffix_of("https://example.com/.hidden"), ".jpg");
    }
}
