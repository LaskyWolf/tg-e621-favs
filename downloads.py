"""The zip downloads of the Twitter & Bluesky and the no-match lists, sent while they are made."""
import re
import secrets
import zipfile
from pathlib import PurePosixPath
from urllib.parse import urlsplit

from aiohttp import web

import pictures
from links import bsky_post, tweet_id
from live import LimitedDict
from page_input import body, whole
from services import FAILURES, LimitReached
from socials import TweetUnavailable, bsky_photos, tweet_photos


class Collected:
    """A write-only file for zipfile that keeps what was written until it is taken."""

    def __init__(self):
        self.parts = []

    def write(self, data):
        self.parts.append(bytes(data))
        return len(data)

    def flush(self):
        """zipfile flushes its file; what was written stays until take()."""

    def take(self):
        data, self.parts = b"".join(self.parts), []
        return data


def downloaded_elsewhere(row):
    """A duplicate isn't downloaded: the same file is in an older message, or you deleted it from Telegram."""
    return bool(row.get("duplicate") and (row["duplicate"]["same"] or row.get("deleted")))


def holds(message, video_too=False):
    """Whether Telegram still has the message's image, or its video when `video_too`."""
    if not message or not message.file:
        return False
    return (message.file.mime_type or "").startswith("image/") or (video_too and pictures.is_video(message))


def file_name(text):
    return re.sub(r"[^\w-]", "_", text)


def suffix_of(url):
    return PurePosixPath(urlsplit(url).path).suffix or ".jpg"


async def files_or_problem(files_of, row):
    try:
        return await files_of(row)
    except FAILURES as error:  # sent without it; the zip goes on with the others
        return [], f"Telegram could not send it ({error})"


async def write_zip(response, rows, files_of, heading):
    """Sends the files of each row as one zip, with a list of what could not be downloaded under `heading`.
    Returns the messages that gave at least one file."""
    out = Collected()
    names = set()
    problems = []
    downloaded = []
    with zipfile.ZipFile(out, "w") as archive:
        for row in rows:
            files, problem = await files_or_problem(files_of, row)
            if files:
                downloaded.append(row["message"])
            if problem:
                problems.append(f"Message #{row['message']}: {problem}.")
            for name, content in files:
                if name not in names:  # the same tweet can be saved in more than one message
                    names.add(name)
                    archive.writestr(name, content)
                    await response.write(out.take())
        if problems:
            archive.writestr("not downloaded.txt", f"{heading}\n" + "\n".join(problems) + "\n")
    await response.write(out.take())
    await response.write_eof()
    return downloaded


async def bsky_files(http, url):
    """([(file name, content)], why there are none or None) for a Bluesky post."""
    post = bsky_post(url)
    try:
        photos = await bsky_photos(http, post)
    except (StopIteration, *FAILURES) as error:
        return [], f"Bluesky could not be reached ({error or 'no server for the account'})"
    user = file_name(post[0])
    return [(f"{user}_{post[1]}_{number}{ext}", content) for number, (ext, content) in enumerate(photos, 1)], None


async def tweet_files(http, url, tweet):
    """([(file name, content)], why there are none or None) for a tweet, in the original size."""
    try:
        photos = await tweet_photos(http, tweet, size="orig")
    except TweetUnavailable:
        return [], "X refused the tweet (private or age-restricted)"
    except (LimitReached, *FAILURES) as error:
        return [], f"X could not be reached ({error})"
    if not photos:
        return [], None
    user = PurePosixPath(urlsplit(url).path).parts[1]
    user = "tweet" if user == "i" else file_name(user)
    return [(f"{user}_{tweet}_{number}{suffix_of(photo)}", content)
            for number, (photo, content) in enumerate(photos, 1)], None


def add_download_routes(app, live):
    selections = LimitedDict(20)  # id → the messages left out of a download; a list that long can't go in an address

    async def zip_selection(request):
        skip = (await body(request)).get("skip")
        if not isinstance(skip, list) or not all(whole(message) for message in skip):
            raise web.HTTPBadRequest(text="skip must be a list of message numbers.")
        selection = secrets.token_urlsafe(8)
        selections[selection] = set(skip)
        return web.json_response({"selection": selection})

    async def telegram_file(row, video_too=False):
        """(file name, content) of the message's own image, or video when `video_too`; None when Telegram no
        longer has it."""
        message = await live.client.get_messages(live.chat, ids=row["message"])
        if not holds(message, video_too):
            return None
        return f"telegram_{row['message']}{message.file.ext or '.jpg'}", await message.download_media(bytes)

    async def twitter_files(row):
        """([(file name, content)], why the Telegram copy was used or None) for one Twitter or Bluesky row.

        The first of the row's posts that still has pictures gives all of them in the original size.
        """
        problem = "the post is deleted or has no pictures"
        for found in row["tweets"]:
            tweet = tweet_id(found["url"])
            files, error = await (tweet_files(live.http, found["url"], tweet) if tweet
                                  else bsky_files(live.http, found["url"]))
            if files:
                return files, None
            problem = error or problem
        file = await telegram_file(row)
        if not file:
            return [], f"{problem}, and Telegram no longer has the image"
        return [file], problem

    async def x_file(row, number, url):
        """((file name, content) or None, why it is missing or None) for a picture the check got from X."""
        if urlsplit(url).hostname != "pbs.twimg.com":
            return None, f"picture {number} is not on X"
        try:
            response = await live.http.get(url.replace("name=small", "name=orig"))
            response.raise_for_status()
        except FAILURES as error:
            return None, f"X could not send picture {number} ({error})"
        return (f"tweet_{row['message']}_{number}{suffix_of(url)}", response.content), None

    async def miss_files(row):
        """([(file name, content)], why something is missing or None) for one row without a match: the
        pictures the check searched, from X in the original size or from Telegram."""
        files, problems = [], []
        for number, url in enumerate(row["images"], 1):
            if url.startswith("/thumb/"):  # a video goes in whole
                file = await telegram_file(row, video_too=True)
                problem = None if file else "Telegram no longer has the image"
            else:
                file, problem = await x_file(row, number, url)
            files += [file] if file else []
            problems += [problem] if problem else []
        if not row["images"]:
            problems.append("the check had no picture to search")
        return files, "; ".join(problems) or None

    def zip_of(outcome, name, files_of, heading, mark_downloaded=False):
        async def send(request):
            """Every row with this outcome except the messages left out, as one zip sent while it is made.

            Only for a ?selection= the page asked for with its token: a plain address could be opened by any
            other site, and the no-match zip marks its rows downloaded."""
            skip = selections.get(request.query.get("selection", ""))
            if skip is None:
                raise web.HTTPBadRequest(text="This selection is gone. Press Download again on the page.")
            rows = [row for message, row in sorted(live.rows.items())
                    if row["outcome"] == outcome and message not in skip and not downloaded_elsewhere(row)]
            response = web.StreamResponse(headers={"Content-Type": "application/zip",
                                                   "Content-Disposition": f'attachment; filename="{name}"'})
            await response.prepare(request)
            downloaded = await write_zip(response, rows, files_of, heading)
            if mark_downloaded:  # only after the whole zip was sent
                for message in downloaded:
                    live.record_downloaded(message)
            return response
        return send

    app.router.add_post("/api/zip-selection", zip_selection)
    app.router.add_get("/twitter.zip", zip_of("twitter", "twitter.zip", twitter_files,
                                              "Not downloaded from X or Bluesky:"))
    app.router.add_get("/no-match.zip", zip_of("no_match", "no-match.zip", miss_files, "Not downloaded:",
                                               mark_downloaded=True))
