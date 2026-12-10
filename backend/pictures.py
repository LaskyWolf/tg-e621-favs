"""The pictures of Telegram messages: reading them, shrinking them, their looks, and the copies kept of them."""
import asyncio
import io
import mimetypes
import tempfile

from PIL import Image
from telethon.tl.types import MessageMediaWebPage

import storage
from services import FAILURES, MAX_IMAGE_BYTES

PREVIEW_SIDE = 512
KEEP_SIDE = 1600
MAX_VIDEO_BYTES = 200 * 1024 * 1024  # bigger videos are searched by Telegram's preview picture only
# Two pictures whose looks differ in at most this many of their 64 points are shown as the same picture.
# Resizing and Telegram's recompression change a few points at most; another picture changes about half.
SAME_LOOK = 3
# A look with at most this many points unlike the others is of a picture of almost one color, such as a black
# video frame. Unlike pictures of one color share it, so it can't tell them apart and isn't compared.
PLAIN_LOOK = 2


async def preview_later(image, side=PREVIEW_SIDE, kind="PNG"):
    """preview() in another thread, so a large image doesn't hold up the page and the other searches."""
    return await asyncio.to_thread(preview, image, side, kind)


def preview(image, side=PREVIEW_SIDE, kind="PNG"):
    """A small copy of the image: a PNG for the search services, a JPEG thumbnail for the page."""
    with Image.open(io.BytesIO(image)) as picture:
        picture.thumbnail((side, side))
        out = io.BytesIO()
        picture.convert("RGB").save(out, kind)
    return out.getvalue()


def plain(look):
    points = int(look, 16).bit_count()
    return min(points, 64 - points) <= PLAIN_LOOK


def look(image):
    """The picture's look as 16 hex digits: on a 9×8 grey copy, whether each point is brighter than the one on
    its right. None when the picture can't be read."""
    try:
        with Image.open(io.BytesIO(image)) as picture:
            points = picture.convert("L").resize((9, 8), Image.Resampling.LANCZOS).tobytes()
    except FAILURES:
        return None
    bits = 0
    for y in range(8):
        for x in range(8):
            bits = bits << 1 | (points[y * 9 + x] > points[y * 9 + x + 1])
    return f"{bits:016x}"


async def look_later(image):
    return await asyncio.to_thread(look, image)


def file_key(message):
    """Telegram's number for the message's photo or file, the same in every message that forwards it or sends
    it again; None without one."""
    if photo := getattr(message, "photo", None):
        return f"photo:{photo.id}"
    if document := getattr(message, "document", None):
        return f"file:{document.id}"
    return None


def is_video(message):
    """A video or GIF saved in Telegram (Telegram keeps GIFs as silent videos)."""
    file = message.file
    return bool(file and (file.mime_type or "").startswith("video/")
                and not isinstance(message.media, MessageMediaWebPage))


def is_image(message):
    """An image file or photo small enough to download and search."""
    file = message.file
    return bool(file and (file.mime_type or "").startswith("image/") and (file.size or 0) <= MAX_IMAGE_BYTES)


async def message_picture(message):
    """The message's picture: a video's picture (see video_picture), or the image itself. None without one."""
    if is_video(message):
        return await video_picture(message)
    if is_image(message):
        return await message.download_media(bytes)
    return None


async def video_picture(message):
    """Telegram's preview picture of a video or, when Telegram made none (a webm sent as a file, for example), the
    frame in its middle. None when neither can be had."""
    return await message.download_media(bytes, thumb=-1) or await video_frame(message)


async def video_frame(message):
    """JPEG bytes of the frame in the middle of a video; None when it is too big or ffmpeg can't read it."""
    if (message.file.size or 0) > MAX_VIDEO_BYTES:
        return None
    with tempfile.TemporaryDirectory() as folder:
        path = await message.download_media(f"{folder}/video")
        # A video sent as a file, such as a webm, may come without its length.
        middle = (message.file.duration or await video_length(path)) / 2
        try:
            ffmpeg = await asyncio.create_subprocess_exec(
                "ffmpeg", "-v", "error", "-ss", f"{middle:.2f}", "-i", path, "-frames:v", "1",
                "-f", "image2", "-c:v", "mjpeg", "pipe:1",
                stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
        except FileNotFoundError:
            return None
        frame, _ = await ffmpeg.communicate()
    return frame if ffmpeg.returncode == 0 and frame else None


async def video_length(path):
    """How many seconds the video at `path` lasts, as ffprobe reads it; 0 when it can't."""
    try:
        ffprobe = await asyncio.create_subprocess_exec(
            "ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", path,
            stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
    except FileNotFoundError:
        return 0
    seconds, _ = await ffprobe.communicate()
    try:
        return float(seconds)
    except ValueError:
        return 0


async def clear_message(client, chat, number):
    """Deletes a message from Telegram, first keeping a copy of its picture in KEPT for its card and,
    for an image, the original file in KEPT/originals. If a copy can't be kept, the error is raised and the
    message stays. An image whose original is kept goes even when its card copy can't be made, so its card shows
    no picture. False when Telegram no longer had it."""
    message = await client.get_messages(chat, ids=number)
    if not message:
        return False
    picture = await message_picture(message)
    if picture:
        video = is_video(message)
        if not video:  # an image, kept as it was sent
            original = (getattr(message.file, "ext", None) or mimetypes.guess_extension(message.file.mime_type)
                        or ".bin")
            (storage.KEPT / "originals").mkdir(parents=True, exist_ok=True)
            (storage.KEPT / "originals" / f"{number}{original}").write_bytes(picture)
        storage.KEPT.mkdir(parents=True, exist_ok=True)
        try:
            card = await preview_later(picture, KEEP_SIDE, "JPEG")
        except (OSError, Image.DecompressionBombError):  # Pillow can't read it
            if video:  # its picture is all that would be kept
                raise OSError("its picture can't be read") from None
            card = None
        if card:
            (storage.KEPT / f"{number}.jpg").write_bytes(card)
    await client.delete_messages(chat, [number])
    return True
