//! A Telegram message as the rest of the program needs it: ids, date, text, links and what kind of file it holds.

use serde::Serialize;
use serde_json::Value;

/// TDLib numbers a server message `server number << 20`; the low bits tell apart messages not on the server yet.
const ID_SHIFT: u32 = 20;

/// The plain server message number (what Telethon, results.jsonl and the page call the id) of a TDLib message id.
pub fn plain_id(tdlib: i64) -> i64 {
    tdlib >> ID_SHIFT
}

/// The TDLib message id of a plain server message number.
pub fn tdlib_id(plain: i64) -> i64 {
    plain << ID_SHIFT
}

/// What a message holds, as the lookup tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Photo,
    Video,
    /// Telegram keeps GIFs as silent videos; this is one of them.
    Gif,
    /// A file of an image type sent as a file, or a webp sticker.
    ImageFile,
    /// Any other file.
    Document,
    /// A text with a link preview. Its `file` is the preview's photo, when it has one.
    LinkPreview,
    Other,
}

/// The file of a message. `file_id` is TDLib's number for downloading it; it is not stable between sessions.
#[derive(Debug, Clone, PartialEq)]
pub struct FileInfo {
    pub file_id: i32,
    pub mime_type: String,
    pub size: u64,
    pub name: String,
    /// Seconds; 0 when unknown.
    pub duration: u32,
    /// Pixels of a video or GIF; 0 when unknown.
    pub width: u32,
    pub height: u32,
    /// The file id of Telegram's preview picture of a video, when it made one.
    pub thumbnail_id: Option<i32>,
}

impl FileInfo {
    /// ".jpg", ".mp4": the extension of the file's name, else one from its MIME type, else ".bin".
    pub fn ext(&self) -> String {
        if let Some((stem, ext)) = self.name.rsplit_once('.')
            && !stem.is_empty()
            && !ext.is_empty()
        {
            return format!(".{ext}");
        }
        match self.mime_type.as_str() {
            "image/jpeg" => ".jpg",
            "image/png" => ".png",
            "image/gif" => ".gif",
            "image/webp" => ".webp",
            "video/mp4" => ".mp4",
            "video/webm" => ".webm",
            "video/quicktime" => ".mov",
            _ => ".bin",
        }
        .into()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// The plain server message number (see the `plain_id` doc). Not TDLib's id.
    pub id: i64,
    pub chat_id: i64,
    /// Seconds since 1970, UTC.
    pub date: i64,
    /// The text, or the caption of a photo or file.
    pub text: String,
    /// Every link Telegram marked in the text, including ones hidden behind words, in order.
    pub links: Vec<String>,
    pub kind: Kind,
    /// Messages sent together as an album share this number.
    pub album_id: Option<i64>,
    pub file: Option<FileInfo>,
    /// "photo:…" or "file:…": the same for every message that forwards or resends the same file; None without a file.
    /// It is TDLib's unique file id, so it never equals the key Telethon wrote into older results.jsonl lines.
    pub file_key: Option<String>,
}

impl Message {
    /// A video or GIF (not a link preview's).
    pub fn is_video(&self) -> bool {
        matches!(self.kind, Kind::Video | Kind::Gif)
    }

    /// A video, or a GIF however it was sent: a GIF file is searched by its first picture but moves like any GIF.
    pub fn is_moving(&self) -> bool {
        self.is_video() || self.file.as_ref().is_some_and(|file| file.mime_type == "image/gif")
    }

    /// Whether the file is an image; the caller adds its own size limit.
    pub fn is_image(&self) -> bool {
        self.file.as_ref().is_some_and(|file| file.mime_type.starts_with("image/"))
    }

    /// The date as Python's `datetime.isoformat()` wrote it for a UTC time ("2024-05-01T12:34:56+00:00"); None without one.
    pub fn iso_date(&self) -> Option<String> {
        (self.date != 0).then(|| iso_date(self.date))
    }

    /// Reads a TDLib `message` object; None for null (a message that is gone) or an object without an id.
    pub fn from_json(value: &Value) -> Option<Message> {
        let id = value["id"].as_i64()?;
        let content = &value["content"];
        let found = Found::of(content);
        let formatted = found.text.unwrap_or(&Value::Null);
        Some(Message {
            id: plain_id(id),
            chat_id: value["chat_id"].as_i64().unwrap_or(0),
            date: value["date"].as_i64().unwrap_or(0),
            text: formatted["text"].as_str().unwrap_or_default().to_string(),
            links: links_of(formatted),
            kind: found.kind,
            album_id: Some(int(&value["media_album_id"])).filter(|album| *album != 0),
            file: found.file,
            file_key: found.key,
        })
    }
}

/// An int64 from TDLib's JSON, where it is a string.
fn int(value: &Value) -> i64 {
    value.as_i64().or_else(|| value.as_str()?.parse().ok()).unwrap_or(0)
}

struct Found<'a> {
    kind: Kind,
    text: Option<&'a Value>,
    file: Option<FileInfo>,
    key: Option<String>,
}

impl<'a> Found<'a> {
    fn of(content: &'a Value) -> Found<'a> {
        let caption = Some(&content["caption"]);
        let with = |kind, text, parts: Option<(FileInfo, String)>| {
            let (file, key) = parts.unzip();
            Found { kind, text, file, key }
        };
        match content["@type"].as_str().unwrap_or_default() {
            "messageText" => {
                let preview = [&content["link_preview"], &content["web_page"]].into_iter().find(|preview| preview.is_object());
                let photo = preview.map(|preview| if preview["type"]["photo"].is_object() { &preview["type"]["photo"] } else { &preview["photo"] });
                let kind = if preview.is_some() { Kind::LinkPreview } else { Kind::Text };
                with(kind, Some(&content["text"]), photo.and_then(photo_of))
            }
            "messagePhoto" => with(Kind::Photo, caption, photo_of(&content["photo"])),
            "messageVideo" => with(Kind::Video, caption, file_of(&content["video"], "video", "video/mp4")),
            "messageVideoNote" => with(Kind::Video, None, file_of(&content["video_note"], "video", "video/mp4")),
            "messageAnimation" => with(Kind::Gif, caption, file_of(&content["animation"], "animation", "video/mp4")),
            "messageDocument" => {
                let parts = file_of(&content["document"], "document", "application/octet-stream");
                let mime = parts.as_ref().map(|(file, _)| file.mime_type.as_str()).unwrap_or_default();
                let kind = if mime.starts_with("image/") {
                    Kind::ImageFile
                } else if mime.starts_with("video/") {
                    Kind::Video
                } else {
                    Kind::Document
                };
                with(kind, caption, parts)
            }
            "messageSticker" if content["sticker"]["format"]["@type"] == "stickerFormatWebp" => {
                with(Kind::ImageFile, None, file_of(&content["sticker"], "sticker", "image/webp"))
            }
            _ => with(Kind::Other, caption, None),
        }
    }
}

/// (file id, size, unique id) of a TDLib `file`.
fn file_parts(file: &Value) -> Option<(i32, u64, String)> {
    let id = i32::try_from(file["id"].as_i64()?).ok()?;
    let size = file["size"].as_u64().filter(|size| *size > 0).or(file["expected_size"].as_u64()).unwrap_or(0);
    Some((id, size, file["remote"]["unique_id"].as_str().unwrap_or_default().to_string()))
}

/// The biggest size of a TDLib `photo`, with the key "photo:<unique id>".
fn photo_of(photo: &Value) -> Option<(FileInfo, String)> {
    let size = photo["sizes"].as_array()?.iter().max_by_key(|size| size["width"].as_i64().unwrap_or(0) * size["height"].as_i64().unwrap_or(0))?;
    let (file_id, bytes, unique) = file_parts(&size["photo"])?;
    let (width, height) = (size["width"].as_u64().unwrap_or(0) as u32, size["height"].as_u64().unwrap_or(0) as u32);
    let file = FileInfo { file_id, mime_type: "image/jpeg".into(), size: bytes, name: String::new(), duration: 0, width, height, thumbnail_id: None };
    Some((file, format!("photo:{unique}")))
}

/// A video, animation, document or sticker object whose file sits under `field`, with the key "file:<unique id>".
fn file_of(object: &Value, field: &str, default_mime: &str) -> Option<(FileInfo, String)> {
    let (file_id, size, unique) = file_parts(&object[field])?;
    let mime = object["mime_type"].as_str().filter(|mime| !mime.is_empty()).unwrap_or(default_mime);
    let file = FileInfo {
        file_id,
        mime_type: mime.to_string(),
        size,
        name: object["file_name"].as_str().unwrap_or_default().to_string(),
        duration: object["duration"].as_u64().unwrap_or(0) as u32,
        width: object["width"].as_u64().unwrap_or(0) as u32,
        height: object["height"].as_u64().unwrap_or(0) as u32,
        thumbnail_id: object["thumbnail"]["file"]["id"].as_i64().and_then(|id| i32::try_from(id).ok()),
    };
    Some((file, format!("file:{unique}")))
}

/// The links of a TDLib `formattedText`. Entity offsets count UTF-16 units, like Telethon's.
fn links_of(formatted: &Value) -> Vec<String> {
    let text = formatted["text"].as_str().unwrap_or_default();
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut found = Vec::new();
    for entity in formatted["entities"].as_array().into_iter().flatten() {
        match entity["type"]["@type"].as_str() {
            Some("textEntityTypeTextUrl") => found.extend(entity["type"]["url"].as_str().map(String::from)),
            Some("textEntityTypeUrl") => {
                let start = entity["offset"].as_u64().unwrap_or(0) as usize;
                let end = start + entity["length"].as_u64().unwrap_or(0) as usize;
                let shown = String::from_utf16_lossy(units.get(start..end).unwrap_or_default());
                found.push(if shown.contains("://") { shown } else { format!("https://{shown}") });
            }
            _ => {}
        }
    }
    found
}

/// "2024-05-01T12:34:56+00:00" for a Unix time in seconds.
pub fn iso_date(unix: i64) -> String {
    let (days, secs) = (unix.div_euclid(86400), unix.rem_euclid(86400));
    // Days since 1970 to a calendar date: Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}+00:00", secs / 3600, secs % 3600 / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn file(id: i64, unique: &str, size: u64) -> Value {
        json!({"id": id, "size": size, "expected_size": size, "remote": {"unique_id": unique}})
    }

    fn message(content: Value) -> Message {
        Message::from_json(&json!({"id": 7 << 20, "chat_id": -1001, "date": 1_700_000_000, "media_album_id": "0", "content": content})).unwrap()
    }

    #[test]
    fn tdlib_ids_are_the_server_number_shifted() {
        assert_eq!(plain_id(5 << 20), 5);
        assert_eq!(tdlib_id(5), 5_242_880);
        assert_eq!(plain_id(tdlib_id(123_456)), 123_456);
        assert_eq!(message(json!({"@type": "messageText", "text": {"text": "hi"}})).id, 7);
    }

    #[test]
    fn dates_are_written_like_pythons_isoformat() {
        assert_eq!(iso_date(0), "1970-01-01T00:00:00+00:00");
        assert_eq!(iso_date(1_700_000_000), "2023-11-14T22:13:20+00:00");
        assert_eq!(iso_date(951_782_400), "2000-02-29T00:00:00+00:00");
        assert_eq!(message(json!({"@type": "messageText", "text": {}})).iso_date().as_deref(), Some("2023-11-14T22:13:20+00:00"));
    }

    #[test]
    fn a_photo_is_its_biggest_size() {
        let photo = json!({"sizes": [{"width": 90, "height": 60, "photo": file(1, "small", 10)}, {"width": 1280, "height": 853, "photo": file(2, "big", 900)}]});
        let found = message(json!({"@type": "messagePhoto", "photo": photo, "caption": {"text": "cute"}}));
        assert_eq!((found.kind, found.text.as_str()), (Kind::Photo, "cute"));
        assert_eq!(found.file.as_ref().map(|f| (f.file_id, f.size)), Some((2, 900)));
        assert_eq!(found.file_key.as_deref(), Some("photo:big"));
        assert!(found.is_image() && !found.is_video());
    }

    #[test]
    fn videos_gifs_and_documents_are_told_apart() {
        let video = message(json!({"@type": "messageVideo", "video": {"mime_type": "video/mp4", "duration": 12, "video": file(3, "v", 5), "thumbnail": {"file": {"id": 4}}}}));
        assert_eq!(video.kind, Kind::Video);
        assert_eq!(video.file.as_ref().map(|f| (f.duration, f.thumbnail_id)), Some((12, Some(4))));
        let gif = message(json!({"@type": "messageAnimation", "animation": {"mime_type": "video/mp4", "animation": file(5, "g", 5)}}));
        assert!(gif.kind == Kind::Gif && gif.is_video());
        let webm = message(json!({"@type": "messageDocument", "document": {"mime_type": "video/webm", "file_name": "a.webm", "document": file(6, "w", 5)}}));
        assert!(webm.kind == Kind::Video && webm.file_key.as_deref() == Some("file:w"));
        let image = message(json!({"@type": "messageDocument", "document": {"mime_type": "image/png", "file_name": "a.png", "document": file(7, "p", 5)}}));
        assert!(image.kind == Kind::ImageFile && image.is_image());
        let pdf = message(json!({"@type": "messageDocument", "document": {"mime_type": "application/pdf", "document": file(8, "d", 5)}}));
        assert!(pdf.kind == Kind::Document && !pdf.is_image() && !pdf.is_video());
        let sticker = message(json!({"@type": "messageSticker", "sticker": {"format": {"@type": "stickerFormatWebp"}, "sticker": file(9, "s", 5)}}));
        assert_eq!(sticker.kind, Kind::ImageFile);
        let animated = message(json!({"@type": "messageSticker", "sticker": {"format": {"@type": "stickerFormatTgs"}, "sticker": file(9, "s", 5)}}));
        assert_eq!(animated.kind, Kind::Other);
    }

    #[test]
    fn a_link_preview_brings_its_photo_but_is_not_a_photo() {
        let photo = json!({"sizes": [{"width": 100, "height": 100, "photo": file(1, "pre", 10)}]});
        let found = message(json!({"@type": "messageText", "text": {"text": "x"}, "link_preview": {"url": "https://e621.net/posts/1", "type": {"@type": "linkPreviewTypeArticle", "photo": photo}}}));
        assert!(found.kind == Kind::LinkPreview && found.is_image() && !found.is_video());
        assert_eq!(found.file_key.as_deref(), Some("photo:pre"));
        let bare = message(json!({"@type": "messageText", "text": {"text": "plain"}, "link_preview": null}));
        assert!(bare.kind == Kind::Text && bare.file.is_none() && bare.file_key.is_none());
        assert_eq!(message(json!({"@type": "messageContact"})).kind, Kind::Other);
    }

    #[test]
    fn links_count_utf16_units_and_hidden_urls_come_along() {
        // The emoji is two UTF-16 units, so the link starts at 3, not 2.
        let text = json!({"text": "🙂 e621.net/posts/9 and more", "entities": [
            {"offset": 3, "length": 16, "type": {"@type": "textEntityTypeUrl"}},
            {"offset": 20, "length": 3, "type": {"@type": "textEntityTypeTextUrl", "url": "https://x.com/a/status/1"}},
            {"offset": 0, "length": 2, "type": {"@type": "textEntityTypeBold"}}]});
        let found = message(json!({"@type": "messageText", "text": text}));
        assert_eq!(found.links, ["https://e621.net/posts/9", "https://x.com/a/status/1"]);
    }

    #[test]
    fn albums_and_missing_messages() {
        let json = json!({"id": 1 << 20, "media_album_id": "13979", "content": {"@type": "messageText", "text": {}}});
        assert_eq!(Message::from_json(&json).unwrap().album_id, Some(13979));
        assert_eq!(message(json!({"@type": "messageText", "text": {}})).album_id, None);
        assert!(Message::from_json(&Value::Null).is_none());
    }

    #[test]
    fn extensions_come_from_the_name_then_the_type() {
        let file = |name: &str, mime: &str| FileInfo { file_id: 1, mime_type: mime.into(), size: 0, name: name.into(), duration: 0, width: 0, height: 0, thumbnail_id: None };
        assert_eq!(file("cat.PNG", "image/jpeg").ext(), ".PNG");
        assert_eq!(file("", "image/jpeg").ext(), ".jpg");
        assert_eq!(file("noext", "video/webm").ext(), ".webm");
        assert_eq!(file("", "application/zip").ext(), ".bin");
    }
}
