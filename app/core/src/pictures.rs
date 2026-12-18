//! The pictures of Telegram messages: shrinking them, their looks, video frames, the copies kept of them, and
//! the e621 preview links already asked for. Reading a picture out of a Telegram
//! message is Telegram's side; this takes bytes and file paths.
use std::collections::HashMap;
use std::io::{Cursor, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Result, anyhow};
use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, ImageFormat};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::process::Command;

use crate::e621::PostFiles;

pub const PREVIEW_SIDE: u32 = 512;
pub const KEEP_SIDE: u32 = 1600;
/// Bigger videos are searched by Telegram's preview picture only.
pub const MAX_VIDEO_BYTES: u64 = 200 * 1024 * 1024;
/// Two pictures whose looks differ in at most this many of their 64 points are shown as the same picture.
/// Resizing and Telegram's recompression change a few points at most; another picture changes about half.
pub const SAME_LOOK: u32 = 3;
/// A look with at most this many points unlike the others is of a picture of almost one color, such as a black
/// video frame. Unlike pictures of one color share it, so it can't tell them apart and isn't compared.
const PLAIN_LOOK: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
}

/// A small copy of the image no larger than `side`: a PNG for the search services, a JPEG thumbnail for the page.
pub fn preview(image: &[u8], side: u32, kind: Kind) -> Result<Vec<u8>> {
    let mut picture = image::load_from_memory(image)?;
    if picture.width().max(picture.height()) > side {
        picture = picture.resize(side, side, FilterType::CatmullRom);
    }
    let mut out = Cursor::new(Vec::new());
    let format = if kind == Kind::Png { ImageFormat::Png } else { ImageFormat::Jpeg };
    DynamicImage::ImageRgb8(picture.to_rgb8()).write_to(&mut out, format)?;
    Ok(out.into_inner())
}

/// `preview` on another thread, so a large image doesn't hold up the page and the other searches.
pub async fn preview_later(image: Vec<u8>, side: u32, kind: Kind) -> Result<Vec<u8>> {
    tokio::task::spawn_blocking(move || preview(&image, side, kind)).await?
}

/// Whether a look is of a picture of almost one color.
pub fn plain(look: &str) -> bool {
    let points = u64::from_str_radix(look, 16).map_or(0, u64::count_ones);
    points.min(64 - points) <= PLAIN_LOOK
}

/// How many of the 64 points two looks differ in; None when either is not a look.
pub fn apart(one: &str, other: &str) -> Option<u32> {
    Some((u64::from_str_radix(one, 16).ok()? ^ u64::from_str_radix(other, 16).ok()?).count_ones())
}

/// The picture's look as 16 hex digits: on a 9×8 grey copy, whether each point is brighter than the one on
/// its right. None when the picture can't be read.
pub fn look(image: &[u8]) -> Option<String> {
    let rgb = image::load_from_memory(image).ok()?.to_rgb8();
    let (width, height) = rgb.dimensions();
    // The same grey as Pillow's "L", so looks kept from the Python program stay comparable.
    let grey = GrayImage::from_fn(width, height, |x, y| {
        let [r, g, b] = rgb.get_pixel(x, y).0.map(u32::from);
        image::Luma([((r * 299 + g * 587 + b * 114) / 1000) as u8])
    });
    let points = image::imageops::resize(&grey, 9, 8, FilterType::Lanczos3);
    let mut bits = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            bits = bits << 1 | u64::from(points.get_pixel(x, y).0[0] > points.get_pixel(x + 1, y).0[0]);
        }
    }
    Some(format!("{bits:016x}"))
}

pub async fn look_later(image: Vec<u8>) -> Option<String> {
    tokio::task::spawn_blocking(move || look(&image)).await.ok()?
}

/// The side of the grey grid `distance` compares. Finer than a look, so two versions of one drawing that only
/// differ in a hand or a line of text are far apart.
const GRID: u32 = 32;

fn grid(image: &[u8]) -> Option<GrayImage> {
    let grey = image::load_from_memory(image).ok()?.to_luma8();
    // stretched to a square: a picture and a smaller copy of it, such as e621's preview, stay alike
    Some(image::imageops::resize(&grey, GRID, GRID, FilterType::Triangle))
}

/// How far apart two pictures are: the mean difference of their grey points on a 32×32 grid, from 0 (the same) to
/// 255. A picture and its own e621 preview are about 1 apart; another version of the drawing with a hand or a
/// text changed, 4 or more. None when either can't be read.
pub fn distance(one: &[u8], other: &[u8]) -> Option<f64> {
    let (one, other) = (grid(one)?, grid(other)?);
    let total: u32 = one.pixels().zip(other.pixels()).map(|(a, b)| u32::from(a.0[0].abs_diff(b.0[0]))).sum();
    Some(f64::from(total) / f64::from(GRID * GRID))
}

pub async fn distance_later(one: Vec<u8>, other: Vec<u8>) -> Option<f64> {
    tokio::task::spawn_blocking(move || distance(&one, &other)).await.ok()?
}

/// How many seconds the video at `path` lasts, as ffprobe reads it; 0 when it can't.
pub async fn video_length(path: &Path) -> f64 {
    let probe = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .await;
    probe.ok().and_then(|out| String::from_utf8_lossy(&out.stdout).trim().parse().ok()).unwrap_or(0.0)
}

/// Where the frames that tell a video apart are taken, as shares of its length. The same for every copy, so two
/// copies of one video give the same frames, and the same on e621's copy of it.
pub const FRAME_POINTS: [f64; 3] = [0.25, 0.5, 0.75];
/// The frame that stands for a video without Telegram's preview picture: its look must not change between checks.
pub const MIDDLE: f64 = 0.5;

/// JPEG bytes of a frame at a random point between 10% and 90% of the video at `path`, so each search, a Check
/// again too, looks at another frame and skips title cards and end screens; None when ffmpeg is missing or can't
/// read it. `duration` is the length Telegram knows; a video sent as a file, such as a webm, may come without it.
pub async fn video_frame(path: &Path, duration: Option<f64>) -> Option<Vec<u8>> {
    let mut byte = [0u8; 1];
    // no randomness is no reason to search nothing: the middle stands in
    let share = getrandom::fill(&mut byte).map_or(MIDDLE, |()| 0.1 + 0.8 * f64::from(byte[0]) / 255.0);
    frames_at(path.as_os_str(), duration, &[share]).await.into_iter().next().flatten()
}

/// JPEG bytes of the frames at these `shares` of the video's length, in order; None for one ffmpeg can't take.
/// `input` is a file or a web address: ffmpeg then downloads only the parts around each frame. `duration` is the
/// length when known; else ffprobe reads it.
pub async fn frames_at(input: &std::ffi::OsStr, duration: Option<f64>, shares: &[f64]) -> Vec<Option<Vec<u8>>> {
    let length = match duration.filter(|seconds| *seconds > 0.0) {
        Some(seconds) => seconds,
        None => video_length(Path::new(input)).await,
    };
    let mut frames = vec![];
    for share in shares {
        frames.push(frame_at(input, length * share).await);
    }
    frames
}

async fn frame_at(input: &std::ffi::OsStr, seconds: f64) -> Option<Vec<u8>> {
    let point = format!("{seconds:.2}");
    let frame = Command::new("ffmpeg")
        .args(["-v", "error", "-ss", &point, "-i"])
        .arg(input)
        .args(["-frames:v", "1", "-f", "image2", "-c:v", "mjpeg", "pipe:1"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    (frame.status.success() && !frame.stdout.is_empty()).then_some(frame.stdout)
}

/// Keeps a copy of a message's picture in `kept` before the message is deleted: for its card, and for an image the
/// original file in `kept/originals` named `{number}{original_ext}`. If a copy can't be kept, the error is
/// returned and the message must stay. An image whose original is kept goes even when its card copy can't be
/// made, so its card shows no picture; a video's picture is all that would be kept, so it can't go without one.
pub async fn keep_picture(kept: &Path, number: i64, picture: Vec<u8>, video: bool, original_ext: &str) -> Result<()> {
    if !video {
        let originals = kept.join("originals");
        std::fs::create_dir_all(&originals)?;
        std::fs::write(originals.join(format!("{number}{original_ext}")), &picture)?;
    }
    std::fs::create_dir_all(kept)?;
    match preview_later(picture, KEEP_SIDE, Kind::Jpeg).await {
        Ok(card) => std::fs::write(kept.join(format!("{number}.jpg")), card)?,
        Err(_) if video => return Err(anyhow!("its picture can't be read")),
        Err(_) => {}
    }
    Ok(())
}

/// The image links of an e621 post.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewUrls {
    pub preview: Option<String>,
    pub large: Option<String>,
}

/// The e621 image links already asked for (previews.jsonl), so the page never asks twice. A post e621 no longer
/// has is remembered too, as None.
#[derive(Debug)]
pub struct Previews {
    path: PathBuf,
    known: HashMap<String, Option<PreviewUrls>>,
}

impl Previews {
    /// The links kept in `path`, and a notice for each damaged line. A missing file is an empty cache.
    pub fn load(path: PathBuf) -> (Self, Vec<String>) {
        let mut known = HashMap::new();
        let mut notices = vec![];
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
            Err(error) => {
                notices.push(format!("Could not read {}: {error}", file_name(&path)));
                String::new()
            }
        };
        for line in text.lines() {
            match serde_json::from_str::<Value>(line).ok().and_then(parse_line) {
                Some((post, urls)) => {
                    known.insert(post, urls);
                }
                None => notices.push(format!("Skipped a damaged line in {}", file_name(&path))),
            }
        }
        (Self { path, known }, notices)
    }

    /// `Some(None)` for a post e621 no longer has, None for one not asked about yet.
    pub fn get(&self, post: &str) -> Option<&Option<PreviewUrls>> {
        self.known.get(post)
    }

    /// Keeps the image links of the posts e621 was asked about; posts it no longer has are missing from `found`.
    pub fn remember(&mut self, asked: &[String], found: &HashMap<String, PostFiles>) -> std::io::Result<()> {
        let mut lines = String::new();
        for post in asked {
            if self.known.contains_key(post) {
                continue;
            }
            let urls = found.get(post).map(|files| PreviewUrls { preview: files.preview.clone(), large: files.large.clone() });
            lines.push_str(&json!({"post": post, "urls": urls}).to_string());
            lines.push('\n');
            self.known.insert(post.clone(), urls);
        }
        std::fs::OpenOptions::new().create(true).append(true).open(&self.path)?.write_all(lines.as_bytes())
    }
}

fn parse_line(line: Value) -> Option<(String, Option<PreviewUrls>)> {
    let urls = match line.get("urls")? {
        Value::Null => None,
        urls => Some(serde_json::from_value(urls.clone()).ok()?),
    };
    Some((line.get("post")?.as_str()?.to_owned(), urls))
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn encode(picture: &RgbImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        picture.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn jpeg() -> Vec<u8> {
        encode(&RgbImage::from_pixel(1000, 800, Rgb([255, 0, 0])), ImageFormat::Jpeg)
    }

    /// A JPEG of rectangles in many shades, the same for the same `seed`; another seed draws another picture.
    fn drawing(seed: u64, side: u32) -> Vec<u8> {
        let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let mut next = move |below: u32| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 33) as u32) % below
        };
        let mut picture = RgbImage::from_pixel(600, 600, Rgb([255, 255, 255]));
        for _ in 0..30 {
            let (x, y) = (next(500), next(500));
            let (width, height) = (next(160) + 40, next(160) + 40);
            let color = Rgb([next(256) as u8, next(256) as u8, next(256) as u8]);
            for px in x..(x + width).min(600) {
                for py in y..(y + height).min(600) {
                    picture.put_pixel(px, py, color);
                }
            }
        }
        let scaled = image::imageops::resize(&picture, side, side, FilterType::Triangle);
        encode(&scaled, ImageFormat::Jpeg)
    }

    #[test]
    fn a_preview_is_a_small_png() {
        let small = preview(&jpeg(), PREVIEW_SIDE, Kind::Png).unwrap();
        assert_eq!(image::guess_format(&small).unwrap(), ImageFormat::Png);
        let picture = image::load_from_memory(&small).unwrap();
        assert_eq!((picture.width(), picture.height()), (512, 410));
    }

    #[test]
    fn a_small_picture_is_not_enlarged() {
        let small = encode(&RgbImage::from_pixel(100, 50, Rgb([1, 2, 3])), ImageFormat::Png);
        let picture = image::load_from_memory(&preview(&small, PREVIEW_SIDE, Kind::Jpeg).unwrap()).unwrap();
        assert_eq!((picture.width(), picture.height()), (100, 50));
    }

    #[test]
    fn a_smaller_recompressed_copy_looks_the_same_and_another_picture_does_not() {
        let original = look(&drawing(0, 600)).unwrap();
        assert!(apart(&original, &look(&drawing(0, 100)).unwrap()).unwrap() <= SAME_LOOK);
        assert!(apart(&original, &look(&drawing(1, 600)).unwrap()).unwrap() > 10);
        assert_eq!(look(b"not a picture"), None);
    }

    #[test]
    fn a_smaller_copy_is_near_and_a_version_with_one_part_changed_is_not() {
        let original = drawing(0, 600);
        let near = distance(&original, &drawing(0, 150)).unwrap();
        // the same drawing with one dark square added, as a hand or a line of text
        let mut changed = image::load_from_memory(&original).unwrap().to_rgb8();
        for x in 0..150 {
            for y in 0..150 {
                changed.put_pixel(x, y, Rgb([0, 0, 0]));
            }
        }
        let version = distance(&original, &encode(&changed, ImageFormat::Jpeg)).unwrap();
        assert!(near < 2.0, "{near}");
        assert!(version > near + 4.0, "{version} vs {near}");
        assert_eq!(distance(&original, b"not a picture"), None);
    }

    #[test]
    fn a_picture_of_one_color_has_a_plain_look() {
        assert!(plain(&look(&jpeg()).unwrap()));
        assert!(!plain(&look(&drawing(0, 600)).unwrap()));
    }

    #[tokio::test]
    async fn an_image_keeps_its_original_and_a_copy_for_the_card() {
        let folder = tempfile::tempdir().unwrap();
        let kept = folder.path().join("kept");
        let original = jpeg();
        keep_picture(&kept, 5, original.clone(), false, ".jpg").await.unwrap();
        assert_eq!(std::fs::read(kept.join("originals/5.jpg")).unwrap(), original);
        let card = image::open(kept.join("5.jpg")).unwrap();
        assert_eq!((card.width(), card.height()), (1000, 800));
    }

    #[tokio::test]
    async fn a_message_stays_when_its_original_cannot_be_kept() {
        let folder = tempfile::tempdir().unwrap();
        let kept = folder.path().join("kept");
        std::fs::create_dir(&kept).unwrap();
        std::fs::write(kept.join("originals"), "a file where the folder should be").unwrap();
        assert!(keep_picture(&kept, 5, jpeg(), false, ".jpg").await.is_err());
    }

    #[tokio::test]
    async fn an_unreadable_image_goes_once_its_original_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let kept = folder.path().join("kept");
        keep_picture(&kept, 5, b"not a picture".to_vec(), false, ".jpg").await.unwrap();
        assert_eq!(std::fs::read(kept.join("originals/5.jpg")).unwrap(), b"not a picture");
        assert!(!kept.join("5.jpg").exists());
    }

    #[tokio::test]
    async fn a_video_stays_when_its_picture_cannot_be_read() {
        let folder = tempfile::tempdir().unwrap();
        let kept = folder.path().join("kept");
        let error = keep_picture(&kept, 5, b"not a picture".to_vec(), true, ".mp4").await.unwrap_err();
        assert_eq!(error.to_string(), "its picture can't be read");
        assert!(!kept.join("originals").exists());
    }

    async fn make_clip(folder: &Path, name: &str, args: &[&str]) -> Option<PathBuf> {
        let clip = folder.join(name);
        let made = Command::new("ffmpeg").args(["-v", "error"]).args(args).arg(&clip).status().await.ok()?;
        made.success().then_some(clip)
    }

    #[tokio::test]
    async fn a_frame_of_a_real_video() {
        let folder = tempfile::tempdir().unwrap();
        let Some(clip) = make_clip(folder.path(), "clip.mp4", &["-f", "lavfi", "-i", "testsrc=duration=2:size=64x64:rate=5"]).await else {
            return; // ffmpeg is not installed here
        };
        let frame = video_frame(&clip, Some(2.0)).await.unwrap();
        let picture = image::load_from_memory(&frame).unwrap();
        assert_eq!((picture.width(), picture.height()), (64, 64));
    }

    #[tokio::test]
    async fn a_frame_inside_a_real_video_sent_without_its_length() {
        let folder = tempfile::tempdir().unwrap();
        // Black for the first 5%, then white: the frame is white only when the length was read.
        let args = ["-f", "lavfi", "-i", "color=black:size=64x64:rate=5:duration=0.2", "-f", "lavfi", "-i", "color=white:size=64x64:rate=5:duration=3.8",
                    "-filter_complex", "[0][1]concat=n=2:v=1"];
        let Some(clip) = make_clip(folder.path(), "clip.webm", &args).await else { return };
        let frame = video_frame(&clip, None).await.unwrap();
        let grey = image::load_from_memory(&frame).unwrap().to_luma8();
        assert!(grey.get_pixel(32, 32).0[0] > 200);
    }

    #[tokio::test]
    async fn each_search_takes_another_frame_so_a_check_again_is_not_the_same_search() {
        let folder = tempfile::tempdir().unwrap();
        let Some(clip) = make_clip(folder.path(), "clip.mp4", &["-f", "lavfi", "-i", "testsrc=duration=10:size=64x64:rate=10"]).await else { return };
        let mut frames = std::collections::HashSet::new();
        for _ in 0..6 {
            frames.insert(video_frame(&clip, Some(10.0)).await.unwrap());
        }
        assert!(frames.len() > 1, "six searches all took the same frame");
    }

    #[tokio::test]
    async fn frames_at_fixed_points_are_the_same_every_time() {
        let folder = tempfile::tempdir().unwrap();
        let Some(clip) = make_clip(folder.path(), "clip.mp4", &["-f", "lavfi", "-i", "testsrc=duration=10:size=64x64:rate=10"]).await else { return };
        let first = frames_at(clip.as_os_str(), Some(10.0), &FRAME_POINTS).await;
        assert_eq!(first.len(), 3);
        assert!(first.iter().all(Option::is_some));
        assert_eq!(first, frames_at(clip.as_os_str(), None, &FRAME_POINTS).await);
        assert_ne!(first[0], first[2]);
    }

    #[tokio::test]
    async fn no_frame_comes_from_a_file_that_is_not_a_video() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("not.mp4");
        std::fs::write(&path, b"nothing").unwrap();
        assert_eq!(video_frame(&path, Some(1.0)).await, None);
    }

    fn files(preview: &str, large: &str) -> PostFiles {
        PostFiles { favorited: false, score: 0, preview: Some(preview.into()), large: Some(large.into()), moving: None }
    }

    #[test]
    fn previews_are_kept_in_the_file_and_asked_for_only_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("previews.jsonl");
        let (mut previews, notices) = Previews::load(path.clone());
        assert!(notices.is_empty() && previews.get("7").is_none());
        let found = HashMap::from([("7".to_owned(), files("p.jpg", "s.jpg"))]);
        previews.remember(&["7".into(), "8".into()], &found).unwrap();
        previews.remember(&["7".into()], &HashMap::new()).unwrap();

        let (again, notices) = Previews::load(path.clone());
        assert!(notices.is_empty());
        assert_eq!(again.get("7"), Some(&Some(PreviewUrls { preview: Some("p.jpg".into()), large: Some("s.jpg".into()) })));
        assert_eq!(again.get("8"), Some(&None)); // e621 no longer has it
        assert_eq!(std::fs::read_to_string(path).unwrap().lines().count(), 2);
    }

    #[test]
    fn a_line_written_by_the_python_program_is_read_and_a_damaged_one_is_reported() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("previews.jsonl");
        std::fs::write(&path, "{\"post\": \"7\", \"urls\": {\"preview\": \"p\", \"large\": null}}\n{\"post\": \"8\", \"urls\": null}\nnot json\n{\"post\": \"9\"}\n").unwrap();
        let (previews, notices) = Previews::load(path);
        assert_eq!(previews.get("7"), Some(&Some(PreviewUrls { preview: Some("p".into()), large: None })));
        assert_eq!(previews.get("8"), Some(&None));
        assert_eq!(notices, ["Skipped a damaged line in previews.jsonl"; 2]);
    }
}
