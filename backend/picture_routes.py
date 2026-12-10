"""The pictures and videos the cards show, from Telegram, e621, Fluffle and Fur Affinity."""
import asyncio
import os
import re
import time

from aiohttp import hdrs, web

import furaffinity
import pictures
import storage
from links import text_of
from page_input import number_in_path
from services import FAILURES, LimitReached

THUMB_SIDE = 240
FULL_SIDE = 1600
# After Fur Affinity fails to give a picture, the page's other Fur Affinity pictures fail at once for this
# long instead of each waiting its turn to fail the same way.
FA_IMAGE_PAUSE = 300
FA_IMAGE_DOWN = "Fur Affinity isn't answering. Reload in a few minutes, or log in there again and restart."
CACHED = {"Cache-Control": "max-age=86400"}


async def shown_picture(message):
    """The picture a card shows for a Telegram message: an image, or a video's picture (see
    pictures.video_picture). None for other messages."""
    video = bool(message) and pictures.is_video(message)
    if not message or not message.file or not ((message.file.mime_type or "").startswith("image/") or video):
        return None
    return await pictures.video_picture(message) if video else await message.download_media(bytes)


def byte_range(request, file):
    """(start, stop, headers) of the part of a file a request asks for: the whole file without a Range header.
    416 Range Not Satisfiable for a part outside it."""
    size = file.size
    headers = {"Content-Type": file.mime_type or "video/mp4", "Accept-Ranges": "bytes"}
    try:
        start, stop, _ = request.http_range.indices(size)
    except ValueError:
        start = stop = size  # a Range this program doesn't understand, such as several ranges
    if hdrs.RANGE in request.headers:
        if start >= stop:
            raise web.HTTPRequestRangeNotSatisfiable(headers={"Content-Range": f"bytes */{size}"})
        headers["Content-Range"] = f"bytes {start}-{stop - 1}/{size}"
    headers["Content-Length"] = str(stop - start)
    return start, stop, headers


def save_thumb(path, image):
    """Keeps a card's small picture on disk. One that can't be written is simply asked of Telegram again later."""
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        part = path.with_suffix(".part")
        part.write_bytes(image)
        os.replace(part, path)  # never a half-written picture, even if the program stops meanwhile
    except OSError:
        pass


def add_picture_routes(app, live):
    fa_image_turn = asyncio.Lock()

    async def read_original(message):
        kept = storage.KEPT / f"{message}.jpg"
        if kept.exists():  # the message was deleted from Telegram after favoriting
            return kept.read_bytes()
        image = await shown_picture(await live.client.get_messages(live.chat, ids=message))
        if not image:
            raise web.HTTPNotFound()
        live.sent_pictures[message] = image
        return image

    async def original(message):
        """The message's picture as it was sent. Read once, even when its small and large copies are asked for
        together or one after the other."""
        if message in live.sent_pictures:
            return live.sent_pictures[message]
        if message not in live.reading_pictures:
            def done(task):
                live.reading_pictures.pop(message, None)
                if not task.cancelled():
                    task.exception()  # seen here, so a read whose requests all went away leaves no unseen error

            live.reading_pictures[message] = asyncio.ensure_future(read_original(message))
            live.reading_pictures[message].add_done_callback(done)
        # Shielded: a request that goes away doesn't stop the read the others wait for.
        return await asyncio.shield(live.reading_pictures[message])

    async def picture(message, side):
        return await pictures.preview_later(await original(message), side, "JPEG")

    async def telegram_image(request, cache, side):
        message = number_in_path(request, "message")
        try:
            if message not in cache:
                cache[message] = await picture(message, side)
        except FAILURES:  # Telegram refused it, or the picture is damaged
            raise web.HTTPNotFound(text="Telegram didn't send this picture.")
        return web.Response(body=cache[message], content_type="image/jpeg", headers=CACHED)

    async def message_text(request):
        """The text and links of a saved message, asked of Telegram; empty once the message was deleted there."""
        message = number_in_path(request, "message")
        try:
            found = await live.client.get_messages(live.chat, ids=message)
        except FAILURES:
            raise web.HTTPServiceUnavailable(text="Telegram didn't send the message's text. Try again later.")
        return web.json_response(text_of(found) if found else {"text": "", "links": []})

    async def thumb(request):
        """A card's small picture: from memory, from disk, or else from Telegram, and then kept on disk."""
        saved = storage.THUMBS / f"{number_in_path(request, 'message')}.jpg"
        if saved.exists():
            return web.Response(body=saved.read_bytes(), content_type="image/jpeg", headers=CACHED)
        response = await telegram_image(request, live.thumbs, THUMB_SIDE)
        save_thumb(saved, response.body)
        return response

    async def full(request):
        return await telegram_image(request, live.full, FULL_SIDE)

    async def video(request):
        """A saved video or GIF, streamed from Telegram so the page can play it. A Range request gets only
        the part asked for, so the player can jump ahead."""
        number = number_in_path(request, "message")
        try:
            found = await live.client.get_messages(live.chat, ids=number)
        except FAILURES:
            raise web.HTTPNotFound()
        if not found or not pictures.is_video(found):
            raise web.HTTPNotFound()
        start, stop, headers = byte_range(request, found.file)
        response = web.StreamResponse(status=206 if "Content-Range" in headers else 200, headers=headers)
        await response.prepare(request)
        try:
            await send_part(response, found, start, stop)
        except FAILURES:  # Telegram stopped sending, or the player was closed: the video just ends
            if request.transport:  # closed, or the player would wait forever for the size it was promised
                request.transport.close()
            return response
        await response.write_eof()
        return response

    async def send_part(response, message, start, stop):
        left = stop - start
        async for chunk in live.client.iter_download(message.document, offset=start, file_size=message.file.size):
            await response.write(chunk[:left])
            left -= len(chunk[:left])
            if not left:
                break

    async def e621_preview(request):
        post = request.match_info["post"]
        if not post.isdigit():
            raise web.HTTPNotFound()
        if post not in live.previews:
            try:
                live.remember_previews([post], await live.e621.posts([post]))
            except (LimitReached, *FAILURES):
                raise web.HTTPServiceUnavailable(text="e621 isn't answering. Reload the page later.")
        urls = live.previews[post]
        if not urls:  # e621 leaves deleted posts out of its search
            raise web.HTTPNotFound(text="Deleted from e621")
        large = request.query.get("size") == "large"
        url = urls["large" if large else "preview"]
        if not url:
            raise web.HTTPNotFound(text="e621 has no picture for this post")
        cache = live.e621_large if large else live.e621_small
        if url not in cache:
            cache[url] = await e621_picture(url)
        content, kind = cache[url]
        return web.Response(body=content, content_type=kind, headers=CACHED)

    async def e621_picture(url):
        """(content, kind) of a picture on e621's image servers."""
        # Fetched here rather than redirected: e621's image servers refuse a picture another site's page asks for
        # without a Referer, and the page sends none (Fur Affinity needs that).
        try:
            response = await live.http.get(url)
            response.raise_for_status()
        except FAILURES:
            raise web.HTTPServiceUnavailable(text="e621 isn't answering. Reload the page later.")
        return response.content, response.headers.get("content-type", "image/jpeg").split(";")[0]

    async def fluffle_thumb(request):
        """A Fluffle thumbnail, fetched here so the browser's blockers can't stop it. Only Fluffle's own host."""
        path = request.match_info["path"]
        if not re.fullmatch(r"[\w/.-]+", path) or ".." in path:
            raise web.HTTPNotFound()
        if path not in live.fluffle_thumbs:
            try:
                response = await live.http.get(f"https://content.fluffle.xyz/{path}")
                response.raise_for_status()
            except FAILURES:
                raise web.HTTPNotFound()
            live.fluffle_thumbs[path] = (response.content, response.headers.get("content-type", "image/jpeg"))
        content, kind = live.fluffle_thumbs[path]
        return web.Response(body=content, content_type=kind.split(";")[0], headers=CACHED)

    async def fa_image(request):
        post = request.match_info["post"]
        if not post.isdigit():
            raise web.HTTPNotFound()
        if not live.fa:
            raise web.HTTPNotFound(text="No Fur Affinity login. Log in there, then restart this program.")
        if post not in live.fa_images:
            await read_fa_image(post)
        if not live.fa_images[post]:
            raise web.HTTPNotFound(text="Fur Affinity has no picture for this submission")
        raise web.HTTPFound(live.fa_images[post])

    async def read_fa_image(post):
        async with fa_image_turn:  # one page at a time; those waiting see a failure at once
            if time.monotonic() < live.fa_images_down_until:
                raise web.HTTPServiceUnavailable(text=FA_IMAGE_DOWN)
            if post in live.fa_images:
                return
            try:
                live.fa_images[post] = await live.fa.image_url(post)
            except (furaffinity.Unavailable, *FAILURES):
                live.fa_images_down_until = time.monotonic() + FA_IMAGE_PAUSE
                raise web.HTTPServiceUnavailable(text=FA_IMAGE_DOWN)

    app.router.add_get(r"/thumb/{message}", thumb)
    app.router.add_get(r"/text/{message}", message_text)
    app.router.add_get(r"/full/{message}", full)
    app.router.add_get(r"/video/{message}", video)
    app.router.add_get(r"/e621/{post}", e621_preview)
    app.router.add_get(r"/fa/{post}", fa_image)
    app.router.add_get(r"/fluffle/{path:.+}", fluffle_thumb)
