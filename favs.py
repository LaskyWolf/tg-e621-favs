#!/usr/bin/env python3
"""Favorite on e621 the images and links found in your Telegram Saved Messages, or another chat of yours.

Only reports what it would do unless you pass --apply. Add --ui for the live page.
"""
import argparse
import asyncio
import io
import ipaddress
import json
import mimetypes
import os
import re
import sys
import tempfile
import time
from collections import Counter, deque
from datetime import datetime
from pathlib import Path
from urllib.parse import urlsplit

import httpx
from PIL import Image
from telethon import TelegramClient
from telethon.errors import RPCError
from telethon.tl.types import MessageEntityTextUrl, MessageEntityUrl, MessageMediaWebPage
from telethon.utils import get_display_name, get_peer_id

from furaffinity import SITE as FA_SITE
from furaffinity import Unavailable, fa_post_id

HERE = Path(__file__).resolve().parent  # the program's own files
# Where settings, the Telegram login and every chat's progress live. The installed app sets TLB_DATA to the
# user's data folder; run from the source folder it is that folder.
DATA = Path(os.environ.get("TLB_DATA") or HERE).resolve()
CONFIG = DATA / "config.json"
SEEN = DATA / "seen.txt"
POSITION = DATA / "position.txt"
RESULTS = DATA / "results.jsonl"
PREVIEWS = DATA / "previews.jsonl"  # e621 image links already asked for, so the page never asks twice
SESSION = DATA / "telegram"
KEPT = DATA / "kept"  # pictures of messages deleted from Telegram, so their cards still show them
DEFAULT = object()  # "the current chat's file", for arguments where None means "no file"

FLUFFLE = "https://api.fluffle.xyz/exact-search-by-file"
SAUCENAO = "https://saucenao.com/search.php"
E621 = "https://e621.net"
FXTWITTER = "https://api.fxtwitter.com"
BSKY = "https://public.api.bsky.app"
TWEET_HOSTS = ("x.com", "twitter.com", "fxtwitter.com", "fixupx.com", "vxtwitter.com", "fixvx.com")

# Despite its name, Fluffle's "distance" grows toward 1 as an image gets closer to a copy: real
# copies score about 0.93 and up, other images 0.55 and below. Below this score even an "exact"
# label is only shown for a person to decide on.
MIN_FLUFFLE_SCORE = 0.9
# Results Fluffle returns across all its sites (8 to 32), so other sites' copies can't crowd out e621.
FLUFFLE_LIMIT = 32
MIN_SAUCENAO_SIMILARITY = 90.0
PREVIEW_SIDE = 512
KEEP_SIDE = 1600
MAX_IMAGE_BYTES = 50 * 1024 * 1024
MAX_VIDEO_BYTES = 200 * 1024 * 1024  # bigger videos are searched by Telegram's preview picture only
DEFAULT_WORKERS = 4
# Seconds to wait each time Fluffle reports its limit, before giving up on this run.
LIMIT_WAITS = (30, 60, 120, 300)
# Seconds to wait before each new try after a timeout, a dropped connection or a server error.
RETRY_WAITS = (2, 5, 10)
TEMPORARY = {500, 502, 503, 504}
# SauceNAO allows 4 searches every 30 seconds on a free account.
SAUCE_SPACING = 8
SAUCE_SHORT_WAIT = 30
# Page runs favorite a match without asking when it is a near-copy (or a direct link) of a post that
# people like: on e621 a score of at least AUTO_MIN_SCORE, on Fur Affinity favorites from at least
# AUTO_FA_MIN_RATIO of its views. Below AUTO_FA_MIN_VIEWS views the ratio says too little, so it waits for you.
AUTO_MIN_MATCH = 0.85
AUTO_MIN_SCORE = 50
AUTO_FA_MIN_RATIO = 0.02
AUTO_FA_MIN_VIEWS = 100
AUTO_RULE_LIMITS = {"match": (0.5, 1.0), "score": (0, 100000), "fa_ratio": (0.0, 1.0), "fa_views": (0, 10000000)}


def auto_rule():
    return {"match": AUTO_MIN_MATCH, "score": AUTO_MIN_SCORE, "fa_ratio": AUTO_FA_MIN_RATIO, "fa_views": AUTO_FA_MIN_VIEWS}


def set_auto_rule(rule):
    """Replaces the automatic-favorite thresholds with `rule` (the keys of auto_rule()). Raises ValueError, naming
    the value, when one is missing or out of range; nothing changes then."""
    if not isinstance(rule, dict):
        raise ValueError("The automatic rule must be a set of values.")
    for key, (low, high) in AUTO_RULE_LIMITS.items():
        value = rule.get(key)
        if isinstance(value, bool) or not isinstance(value, (int, float)) or not low <= value <= high:
            raise ValueError(f"{key} must be a number from {low} to {high}.")
    global AUTO_MIN_MATCH, AUTO_MIN_SCORE, AUTO_FA_MIN_RATIO, AUTO_FA_MIN_VIEWS
    AUTO_MIN_MATCH, AUTO_MIN_SCORE = float(rule["match"]), int(rule["score"])
    AUTO_FA_MIN_RATIO, AUTO_FA_MIN_VIEWS = float(rule["fa_ratio"]), int(rule["fa_views"])
# e621 allows about 2 requests per second; requests start at least this many seconds apart.
E621_PAUSE = 1
REQUIRED = ("telegram_api_id", "telegram_api_hash", "e621_username", "e621_api_key")
# Fluffle's platform names, as people write them.
PLATFORM_NAMES = {"furAffinity": "Fur Affinity", "twitter": "Twitter", "bluesky": "Bluesky",
                  "deviantArt": "DeviantArt", "inkbunny": "Inkbunny", "weasyl": "Weasyl",
                  "furryNetwork": "Furry Network"}
# RPCError: Telegram refused one request, such as a download whose file reference expired; only that message fails.
FAILURES = (httpx.HTTPError, OSError, Image.DecompressionBombError, RPCError,
            ValueError, TypeError, KeyError, AttributeError)


class LimitReached(Exception):
    """A service keeps refusing requests, so later messages would fail too and the run stops."""


class TweetUnavailable(Exception):
    """X refused the tweet: it is private, age-restricted or needs a login."""


def e621_post_id(url):
    if not isinstance(url, str):
        return None
    parts = urlsplit(url)
    if parts.scheme not in ("http", "https") or parts.hostname not in ("e621.net", "www.e621.net"):
        return None
    found = re.fullmatch(r"/posts/(\d+)/?", parts.path)
    return found[1] if found else None


def bsky_post(url):
    """(account, post key) of a bsky.app post link, or None. The account is a handle or a DID."""
    parts = urlsplit(url)
    if parts.scheme not in ("http", "https") or parts.hostname not in ("bsky.app", "www.bsky.app"):
        return None
    found = re.fullmatch(r"/profile/([^/]+)/post/([\w.~-]+)/?", parts.path)
    return (found[1], found[2]) if found else None


def tweet_id(url):
    parts = urlsplit(url)
    host = parts.hostname or ""
    if parts.scheme not in ("http", "https") or not any(
        host == known or host.endswith(f".{known}") for known in TWEET_HOSTS
    ):
        return None
    found = re.search(r"/status(?:es)?/(\d+)", parts.path)
    return found[1] if found else None


def links(message):
    """Every link Telegram detected in the message, including ones hidden behind text."""
    found = []
    for entity, text in message.get_entities_text():
        if isinstance(entity, MessageEntityTextUrl):
            found.append(entity.url)
        elif isinstance(entity, MessageEntityUrl):
            found.append(text if "://" in text else f"https://{text}")
    return found


def match(post, via, score, trusted=True, site="e621"):
    found = {"post": post, "via": via, "score": score, "trusted": trusted}
    if site != "e621":
        found["site"] = site
    return found


def auto_match(found):
    """Whether a match is close enough to favorite without asking; how well liked its post is is checked after.

    Only the similarity counts, so Fluffle matches between AUTO_MIN_MATCH and MIN_FLUFFLE_SCORE qualify too.
    """
    if found["via"] == "link":
        return True
    return found["score"] >= AUTO_MIN_MATCH * (100 if found["via"] == "saucenao" else 1)


def fa_liked(views, favorites):
    return views >= AUTO_FA_MIN_VIEWS and favorites >= AUTO_FA_MIN_RATIO * views


def fa_match(row):
    """A Fur Affinity match from a Fluffle result."""
    score = float(row["distance"])
    found = match(fa_post_id(row["url"]), "fluffle", score, row["match"] == "exact" and score >= MIN_FLUFFLE_SCORE,
                  "furaffinity")
    found["thumb"] = (row.get("thumbnail") or {}).get("url")
    return found


def fluffle_result(body):
    """(match or None, closest e621 candidate or None, likely results from other sites, best first).

    The match is trusted, or untrusted when it is only close enough for a person to check.
    """
    candidates = []
    elsewhere = []
    for row in body["results"]:
        score = float(row["distance"])
        likely = row["match"] in ("exact", "probable")
        post = e621_post_id(row["url"])
        if not post:
            if likely:
                elsewhere.append(row)
            continue
        found = match(post, "fluffle", score, row["match"] == "exact" and score >= MIN_FLUFFLE_SCORE)
        found["reviewable"] = likely
        candidates.append(found)
    candidates.sort(key=lambda found: (not found["trusted"], not found["reviewable"], -found["score"]))
    best = candidates[0] if candidates else None
    picked = best if best and best.pop("reviewable") else None
    for found in candidates[1:]:
        found.pop("reviewable")
    elsewhere.sort(key=lambda row: -float(row["distance"]))
    return picked, best, elsewhere


def saucenao_result(body):
    """(trusted match or None, closest e621 candidate or None, tweets) from a SauceNAO answer.

    Tweets come in Fluffle's result shape, and only at a trusted similarity.
    """
    if body["header"]["status"] < 0:
        raise ValueError("SauceNAO could not search this image")
    best = None
    tweets = []
    for row in body.get("results") or []:
        score = float(row["header"]["similarity"])
        data = row["data"]
        tweet = next(filter(tweet_id, data.get("ext_urls") or []), None)
        if tweet and score >= MIN_SAUCENAO_SIMILARITY:
            tweets.append({"platform": "twitter", "url": tweet, "match": "exact", "distance": score / 100,
                           "via": "saucenao", "thumbnail": {"url": row["header"].get("thumbnail")}})
        post = str(data.get("e621_id") or "")
        if not post.isdigit():
            post = next(filter(None, (e621_post_id(url) for url in data.get("ext_urls") or [])), None)
        if post and (best is None or score > best["score"]):
            best = match(post, "saucenao", score, score >= MIN_SAUCENAO_SIMILARITY)
    return (best if best and best["trusted"] else None), best, tweets


async def patiently(send, *args, lost_answers=True, failed=None, **options):
    """`await send(*args, **options)`, tried again after RETRY_WAITS when the answer is a timeout, a
    dropped connection or a server error (500, 502, 503, 504). The last try's answer or error is kept.

    With `lost_answers=False`, a request that may have reached the service but whose answer never came
    is not sent again: SauceNAO counts such a search. Each failed try is added to `failed`, a list, when given.
    """
    for wait in (*RETRY_WAITS, None):
        try:
            response = await send(*args, **options)
        except httpx.TransportError as error:
            never_sent = isinstance(error, (httpx.ConnectError, httpx.ConnectTimeout))
            if wait is None or not (lost_answers or never_sent):
                raise
            problem = error
        else:
            if response.status_code not in TEMPORARY or wait is None:
                return response
            problem = response.status_code
        if failed is not None:
            failed.append(problem)
        await asyncio.sleep(wait)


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


# Two pictures whose looks differ in at most this many of their 64 points are shown as the same picture.
# Resizing and Telegram's recompression change a few points at most; another picture changes about half.
SAME_LOOK = 3
# A look with at most this many points unlike the others is of a picture of almost one color, such as a black
# video frame. Unlike pictures of one color share it, so it can't tell them apart and isn't compared.
PLAIN_LOOK = 2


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


class SauceNAO:
    """Searches spaced to the free account's limits; switches off for the run at the daily limit."""

    def __init__(self, key, spacing=SAUCE_SPACING, short_wait=SAUCE_SHORT_WAIT):
        self.key = key or None
        self.off = None if self.key else "no API key in config.json"
        self.remaining = None
        self.spacing = spacing
        self.short_wait = short_wait
        self.turn = asyncio.Lock()
        self.last = 0.0

    async def search(self, http, png):
        if self.off:
            return None, None, []
        async with self.turn:
            for attempt in range(2):
                await asyncio.sleep(max(0.0, self.last + self.spacing - time.monotonic()))
                self.last = time.monotonic()
                fields = {"output_type": "2", "numres": "6", "db": "999", "dedupe": "2", "api_key": self.key}
                # A search whose answer was lost still counts toward the daily limit, so it isn't sent again.
                response = await patiently(http.post, SAUCENAO, files={"file": ("image.png", png, "image/png")},
                                           data=fields, lost_answers=False)
                if response.status_code != 429:
                    break
                message = response.json().get("header", {}).get("message") or ""
                if "Daily" in message or attempt:
                    self.off = "daily limit reached, back tomorrow"
                    return None, None, []
                await asyncio.sleep(self.short_wait)
            if response.status_code in (401, 403):
                self.off = "SauceNAO refused the API key"
                return None, None, []
            response.raise_for_status()
            body = response.json()
            remaining = body["header"].get("long_remaining")
            if remaining is not None:
                self.remaining = int(remaining)
            return saucenao_result(body)


class E621Account:
    """Every e621 request goes through here, one at a time and spaced to its limit."""

    def __init__(self, http, config, pause=E621_PAUSE):
        self.http = http
        self.user = config["e621_username"]
        self.auth = (self.user, config["e621_api_key"])
        # e621 asks every client to identify itself and its user.
        self.headers = {"User-Agent": f"tg-e621-favs/1.0 (by {self.user} on e621)"}
        self.pause = pause
        self.turn = asyncio.Lock()
        self.last = 0.0

    async def request(self, method, path, failed=None, **options):
        response = await patiently(self.send, method, path, failed=failed, **options)
        if response.status_code == 429:
            raise LimitReached("e621 reports its request limit")
        return response

    async def send(self, method, path, **options):
        async with self.turn:
            # Counted from the previous start, so the time e621 takes to answer is part of the pause.
            await asyncio.sleep(max(0.0, self.last + self.pause - time.monotonic()))
            self.last = time.monotonic()
            return await self.http.request(method, f"{E621}{path}", auth=self.auth,
                                           headers=self.headers, **options)

    async def is_favorite(self, post):
        response = await self.request("GET", "/posts.json", params={"tags": f"id:{post} fav:{self.user}"})
        response.raise_for_status()
        return bool(response.json())

    async def posts(self, posts):
        """{post: {"favorited", "score", "preview", "large"}} for up to 100 posts. Deleted posts are missing.

        "preview" and "large" are image URLs; either can be None, e.g. for a deleted file.
        """
        response = await self.request("GET", "/posts.json", params={"tags": f"id:{','.join(posts)}", "limit": 100})
        response.raise_for_status()
        return {str(found["id"]): {"favorited": found["stats"]["is_favorited"], "score": found["stats"]["score"]["total"],
                                   "preview": found["files"]["preview"]["jpg"],
                                   "large": found["files"]["sample"]["jpg"] or found["files"]["original"]["url"]
                                   or found["files"]["preview"]["jpg"]}
                for found in response.json()}

    async def favorite(self, post):
        """True when this added the favorite, False when it was already there."""
        failed = []
        response = await self.request("POST", "/favorites.json", data={"post_id": post}, failed=failed)
        # e621 answers 422 for a post that is already a favorite, and for other refusals.
        if response.status_code == 422 and await self.is_favorite(post):
            # After a try whose answer was lost, the favorite is almost surely that try's own.
            return bool(failed)
        response.raise_for_status()
        return True

    async def unfavorite(self, post):
        response = await self.request("DELETE", f"/favorites/{post}.json")
        if response.status_code != 404:
            response.raise_for_status()


async def fluffle(http, png):
    for wait in LIMIT_WAITS:
        response = await patiently(
            http.post, FLUFFLE, files={"File": ("image.png", png, "image/png")}, data={"Limit": str(FLUFFLE_LIMIT)}
        )
        if response.status_code != 429:
            response.raise_for_status()
            return fluffle_result(response.json())
        print(f"Fluffle reports its limit, waiting {wait} seconds", file=sys.stderr)
        await asyncio.sleep(wait)
    raise LimitReached("Fluffle keeps reporting its request limit")


async def find_post(http, sauce, png):
    """(match or None, closest candidate or None, other sites that have the image, best first).

    SauceNAO only searches images without a trusted Fluffle match; a trusted SauceNAO match wins
    over an untrusted Fluffle one.
    """
    found, closest, elsewhere = await fluffle(http, png)
    if found and found["trusted"]:
        return found, None, []
    sauce_found, sauce_closest, sauce_tweets = await sauce.search(http, png)
    if sauce_found:
        return sauce_found, None, []
    if found:
        return found, None, []
    return None, closest or sauce_closest, elsewhere + sauce_tweets


async def tweet_photos(http, tweet, size=None):
    """URLs and contents of a tweet's photos. Empty when it has none or no longer exists.

    `size` is X's name for a photo size, such as "orig"; without it X sends its default size.
    """
    response = await patiently(http.get, f"{FXTWITTER}/status/{tweet}")
    if response.status_code == 429:
        raise LimitReached("FxTwitter reports its request limit")
    if response.status_code == 404:
        return []
    if response.status_code in (401, 403):
        raise TweetUnavailable(tweet)
    response.raise_for_status()
    body = response.json()
    if body["code"] == 404:
        return []
    if body["code"] in (401, 403):
        raise TweetUnavailable(tweet)
    if body["code"] != 200:
        raise ValueError(f"FxTwitter answered {body['code']} for tweet {tweet}")
    photos = []
    for photo in (body["tweet"].get("media") or {}).get("photos") or []:
        parts = urlsplit(photo["url"])
        if parts.scheme != "https" or parts.hostname != "pbs.twimg.com":
            raise ValueError(f"FxTwitter gave a photo on another host: {parts.hostname}")
        url = f"{photo['url'].split('?')[0]}?name={size}" if size else photo["url"]
        image = await patiently(http.get, url)
        if image.status_code in (401, 403):
            raise TweetUnavailable(tweet)
        image.raise_for_status()
        if len(image.content) > MAX_IMAGE_BYTES:
            raise ValueError(f"A photo of tweet {tweet} is too large")
        photos.append((url, image.content))
    return photos


async def bsky_photos(http, post):
    """(file extension, content) of each picture of a Bluesky post, as the artist uploaded it.
    Empty when the post has none or no longer exists.

    The originals live on the artist's own server (PDS), which the account's DID document names.
    """
    account, key = post
    did = account
    if not did.startswith("did:"):
        response = await patiently(http.get, f"{BSKY}/xrpc/com.atproto.identity.resolveHandle", params={"handle": account})
        if response.status_code == 400:
            return []  # the handle no longer exists
        response.raise_for_status()
        did = response.json()["did"]
    if did.startswith("did:plc:"):
        document = await patiently(http.get, f"https://plc.directory/{did}")
    elif did.startswith("did:web:"):
        document = await patiently(http.get, f"https://{did.removeprefix('did:web:')}/.well-known/did.json")
    else:
        raise ValueError(f"Bluesky account {did} is of an unknown kind")
    if document.status_code in (404, 410):
        return []  # the account is deleted
    document.raise_for_status()
    pds = next(service["serviceEndpoint"] for service in document.json()["service"]
               if service["id"].endswith("#atproto_pds"))
    host = urlsplit(pds).hostname or ""
    try:
        ipaddress.ip_address(host)
        literal = True
    except ValueError:
        literal = False
    # The DID document is written by the account owner, so its server must be a public https name.
    if urlsplit(pds).scheme != "https" or literal or host == "localhost" or host.endswith(".localhost"):
        raise ValueError(f"Bluesky account {did} names an unusual server: {pds}")
    record = await patiently(http.get, f"{pds}/xrpc/com.atproto.repo.getRecord",
                             params={"repo": did, "collection": "app.bsky.feed.post", "rkey": key})
    if record.status_code == 400:
        return []  # the post is deleted
    record.raise_for_status()
    embed = record.json()["value"].get("embed") or {}
    photos = []
    for picture in (embed.get("media") or embed).get("images") or []:
        image = await patiently(http.get, f"{pds}/xrpc/com.atproto.sync.getBlob",
                                params={"did": did, "cid": picture["image"]["ref"]["$link"]})
        image.raise_for_status()
        if len(image.content) > MAX_IMAGE_BYTES:
            raise ValueError(f"A picture of Bluesky post {key} is too large")
        photos.append((mimetypes.guess_extension(picture["image"].get("mimeType", "")) or ".jpg", image.content))
    return photos


def source_of(message, posts, tweets, fa_posts=()):
    if tweets:
        return "tweet"
    if posts:
        return "e621 link"
    if fa_posts:
        return "furaffinity link"
    if isinstance(message.media, MessageMediaWebPage):
        return "link preview"
    if is_video(message):
        return "gif" if getattr(message, "gif", None) else "video"
    return "photo" if getattr(message, "photo", None) else "image file"


def is_video(message):
    """A video or GIF saved in Telegram (Telegram keeps GIFs as silent videos)."""
    file = message.file
    return bool(file and (file.mime_type or "").startswith("video/")
                and not isinstance(message.media, MessageMediaWebPage))


async def video_frame(message):
    """JPEG bytes of the frame in the middle of a video; None when it is too big or ffmpeg can't read it."""
    if (message.file.size or 0) > MAX_VIDEO_BYTES:
        return None
    with tempfile.TemporaryDirectory() as folder:
        path = await message.download_media(f"{folder}/video")
        middle = (message.file.duration or 0) / 2
        try:
            ffmpeg = await asyncio.create_subprocess_exec(
                "ffmpeg", "-v", "error", "-ss", f"{middle:.2f}", "-i", path, "-frames:v", "1",
                "-f", "image2", "-c:v", "mjpeg", "pipe:1",
                stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
        except FileNotFoundError:
            return None
        frame, _ = await ffmpeg.communicate()
    return frame if ffmpeg.returncode == 0 and frame else None


async def look_up(message, http, sauce, thumbs):
    """What a message leads to, or None when it has neither an image nor a link we understand.

    Returns {source, images, matches, closest, missed, notes}. `thumbs` receives a small JPEG of
    each Telegram image so the page can show it without downloading it again.
    """
    urls = links(message)
    posts = list(dict.fromkeys(post for url in urls if (post := e621_post_id(url))))
    fa_posts = list(dict.fromkeys(post for url in urls if (post := fa_post_id(url))))
    tweets = list(dict.fromkeys(tweet for url in urls if (tweet := tweet_id(url))))
    photos = []  # (url the page shows, image bytes)
    notes = []
    unread = False  # a tweet whose photos X didn't give: refused, deleted, or only a video
    missed = 0
    for tweet in tweets:
        try:
            found = await tweet_photos(http, tweet)
        except TweetUnavailable:
            unread = True
            notes.append("X refused the tweet (private or age-restricted)")
            continue
        photos += [(f"{url.split('?')[0]}?name=small", content) for url, content in found]
        unread = unread or not found
    file = message.file
    has_image = (file and (file.mime_type or "").startswith("image/")
                 and (file.size or 0) <= MAX_IMAGE_BYTES)
    is_preview = isinstance(message.media, MessageMediaWebPage)
    # The preview of a link we already understand adds nothing, and can be a collage of its photos.
    # When X doesn't give the tweet's photos, Telegram's preview is the only copy of its image we can get.
    if has_image and (unread or not (is_preview and (posts or tweets))):
        image = await message.download_media(bytes)
        thumbs[message.id] = await preview_later(image, 240, "JPEG")
        photos.append((f"/thumb/{message.id}", image))
        if unread:
            notes.append("used Telegram's preview instead")
    elif unread:
        missed += 1
    still = None  # a video's preview picture, searched after the photos
    if is_video(message) and not (posts or fa_posts or tweets):
        still = await message.download_media(bytes, thumb=-1)
        if still:
            thumbs[message.id] = await preview_later(still, 240, "JPEG")
    if not (posts or fa_posts or tweets or photos or still):
        return None
    matches = [match(post, "link", None) for post in posts]
    matches += [match(post, "link", None, False, "furaffinity") for post in fa_posts]
    closest = None
    tweets_found = {}  # tweet number or Bluesky post → where the image is, for images found nowhere else

    async def search(image, last=True):
        """Searches one image; True when it led to a match. A miss is only counted when it is the `last` try."""
        nonlocal missed, closest
        found, near, elsewhere = await find_post(http, sauce, await preview_later(image))
        fa = next((row for row in elsewhere if fa_post_id(row["url"])), None)
        if found:
            matches.append(found)
            return True
        if fa and not posts and not fa_posts:
            # Not on e621: Fur Affinity is the next place to favorite it. A linked submission is already
            # a match, and the preview of a link Fur Affinity hides from guests is its logo.
            matches.append(fa_match(fa))
            return True
        if last:
            missed += 1
            closest = closest or near
            if elsewhere:
                sites = dict.fromkeys(PLATFORM_NAMES.get(row["platform"], row["platform"]) for row in elsewhere)
                notes.append(f"Found on {', '.join(sites)}, not on e621")
            for row in elsewhere:
                if (tweet := tweet_id(row["url"]) or bsky_post(row["url"])) and tweet not in tweets_found:
                    score = float(row["distance"])
                    tweets_found[tweet] = {"url": row["url"], "via": row.get("via", "fluffle"), "score": score,
                                           "trusted": row["match"] == "exact" and score >= MIN_FLUFFLE_SCORE,
                                           "thumb": (row.get("thumbnail") or {}).get("url")}
        return False

    for url, image in photos:
        # Telegram's picture of a linked e621 or Fur Affinity post is that post: it is searched to find an
        # e621 copy of a Fur Affinity submission, but finding none leaves nothing missing.
        await search(image, last=not (url == f"/thumb/{message.id}" and (posts or fa_posts)))
    if still and not await search(still, last=False):
        # The preview is often a title card or a blurred first frame; the middle of the video is likelier
        # to look like the post's own preview.
        frame = await video_frame(message)
        if frame:
            await search(frame)
        else:
            missed += 1
            notes.append("the video itself could not be searched (too big, or ffmpeg is missing)")
    if missed and sauce.off:
        notes.append(f"SauceNAO not used: {sauce.off}")
    unique = list({(found.get("site"), found["post"]): found for found in matches}.values())
    images = [url for url, _ in photos] + ([f"/thumb/{message.id}"] if still else [])
    # What tells a message holding a picture already saved in another one; see Live.alike in server.py.
    looks = [found for image in [image for _, image in photos] + ([still] if still else [])
             if (found := await look_later(image))]
    return {"source": source_of(message, posts, tweets, fa_posts), "images": images,
            "matches": unique, "closest": closest, "missed": missed, "notes": notes,
            "tweets": list(tweets_found.values()),
            "file": file_key(message) if f"/thumb/{message.id}" in images else None, "looks": looks}


def settle_missed(row):
    """Cards checked before Telegram's picture of a link stopped counting as missing: when it was the only
    picture searched and the card has a match, nothing is missing. It is the linked post, or the picture
    of a tweet X didn't give."""
    if row.get("missed") and row.get("matches") and row.get("images") == [f"/thumb/{row['message']}"]:
        row["missed"] = 0


def done_with(matches, missed, skips=True):
    """Whether every picture of a message is in your favorites (or skipped, when `skips`), so its Telegram copy is
    no longer needed."""
    finished = ("favorited", "already", "skipped") if skips else ("favorited", "already")
    return not missed and any(found["state"] in finished for found in matches) and all(
        found["state"] in (*finished, "gone")
        or (found["state"] == "would_favorite" and not waits(found, matches))
        for found in matches)


async def clear_message(client, chat, number):
    """Deletes a message from Telegram, first keeping a copy of its picture in KEPT for its card and,
    for an image, the original file in KEPT/originals. If a copy can't be kept, the error is raised and the
    message stays. False when Telegram no longer had it."""
    message = await client.get_messages(chat, ids=number)
    if not message:
        return False
    picture = None
    original = None  # the file extension of an image kept as it was sent
    if is_video(message):
        picture = await message.download_media(bytes, thumb=-1)
    elif (message.file and (message.file.mime_type or "").startswith("image/")
          and (message.file.size or 0) <= MAX_IMAGE_BYTES):
        picture = await message.download_media(bytes)
        original = (getattr(message.file, "ext", None) or mimetypes.guess_extension(message.file.mime_type)
                    or ".bin")
    if picture:
        if original:
            (KEPT / "originals").mkdir(parents=True, exist_ok=True)
            (KEPT / "originals" / f"{number}{original}").write_bytes(picture)
        KEPT.mkdir(parents=True, exist_ok=True)
        (KEPT / f"{number}.jpg").write_bytes(await preview_later(picture, KEEP_SIDE, "JPEG"))
    await client.delete_messages(chat, [number])
    return True


LOG_LIMIT = 1024 * 1024  # past this size log.txt becomes log.old.txt, so the two never pass about 2 MB


def log(text):
    """Adds a dated line to log.txt beside results.jsonl, so notices outlive the page and a restart.
    A log that can't be written is left alone: it must never stop the program."""
    path = RESULTS.with_name("log.txt")
    try:
        if path.exists() and path.stat().st_size > LOG_LIMIT:
            os.replace(path, path.with_name("log.old.txt"))
        with path.open("a", encoding="utf-8") as out:
            out.write(f"{datetime.now().isoformat(sep=' ', timespec='seconds')} {text}\n")
    except OSError:
        pass


def tell(text):
    """A notice in terminal mode: shown, and kept in the log."""
    print(text, file=sys.stderr)
    log(text)


def record_deleted(number):
    with RESULTS.open("a", encoding="utf-8") as out:
        out.write(json.dumps({"message": number, "deleted": True}) + "\n")


def record_gifs(numbers):
    """Marks checked messages as GIFs, which older checks saved as videos, and notes that the marking is done."""
    with RESULTS.open("a", encoding="utf-8") as out:
        out.writelines(json.dumps({"message": number, "gif": True}) + "\n" for number in numbers)
        out.write(json.dumps({"gifs_marked": True}) + "\n")


def in_e621_favorites(matches):
    return any(not found.get("site") and found.get("state") in ("favorited", "already") for found in matches)


def waits(found, matches):
    """Whether a match needs a choice. A Fur Affinity copy doesn't once the picture is in your e621 favorites."""
    return found["state"] == "would_favorite" and not (found.get("site") == "furaffinity"
                                                       and in_e621_favorites(matches))


def outcome_of(matches, tweets=()):
    """The row's outcome: its most important match state, or "twitter" when only X or Bluesky has the image."""
    states = {found["state"] for found in matches if found["state"] != "would_favorite" or waits(found, matches)}
    for state in ("favorited", "would_favorite", "already", "skipped", "undone"):
        if state in states:
            return state
    return "twitter" if tweets else "no_match"


def print_result(result):
    number = result["message"]
    if result["outcome"] == "failed":
        print(f"message {number}: failed, will retry next run ({result['error']})", file=sys.stderr)
        return
    words = {"favorited": "favorited", "would_favorite": "would favorite", "already": "already in favorites",
             "skipped": "skipped before, left alone", "undone": "undone before, left alone",
             "gone": "no longer on the site"}
    for found in result["matches"]:
        probable = "" if found["trusted"] else " (probable, check it)"
        on_fa = found.get("site") == "furaffinity"
        url = f"{FA_SITE}/view/{found['post']}/" if on_fa else f"{E621}/posts/{found['post']}"
        print(f"message {number}: {words[found['state']]} {url}{probable}")
    if result["missed"]:
        print(f"message {number}: {result['missed']} without a trusted e621 match")
    for note in result["notes"]:
        print(f"message {number}: {note}")


def refused_posts(results_path=DEFAULT):
    """(site, post) → "skipped" or "undone" for the posts last turned down on the page, read from results_path,
    so a terminal --apply doesn't favorite them when another message finds them again."""
    results_path = RESULTS if results_path is DEFAULT else results_path
    refused = {}
    if not results_path.exists():
        return refused
    found_in = {}  # message → the (site, post) of its matches, from the rows checked
    for line in results_path.read_text(encoding="utf-8").splitlines():
        try:
            row = json.loads(line)
            if "undo" in row:  # older files wrote undos this way
                row = {"message": row["message"], "post": row["undo"], "state": "undone"}
            if "state" in row:
                for site, post in found_in.get(row["message"], ()):
                    # Older lines don't name the site, and apply to the post on any site.
                    if post == row["post"] and ("site" not in row or row["site"] == site):
                        if row["state"] in ("skipped", "undone"):
                            refused[site, post] = row["state"]
                        else:
                            refused.pop((site, post), None)
            elif row.get("matches"):
                found_in[row["message"]] = [(found.get("site"), found["post"]) for found in row["matches"]]
        except (ValueError, KeyError, TypeError, AttributeError):
            continue  # a damaged line; the page reports these
    return refused


async def run(messages, http, config, apply, seen_path=DEFAULT, position_path=DEFAULT,
              workers=DEFAULT_WORKERS, e621=None, sauce=None, report=print_result,
              results_path=DEFAULT, thumbs=None, notice=tell,
              remember=None, auto=False, fa=None, refused=None, delete=None, delete_skipped=True):
    """Handles messages given oldest first and returns (matched, unmatched, failed).

    Without `apply`, matches are only marked "would_favorite" for someone to decide on later, except
    that `auto` favorites the ones auto_match allows when their post is liked enough: an e621 score of
    at least AUTO_MIN_SCORE, or on Fur Affinity (through the `fa` account) fa_liked views and favorites.
    Progress is recorded when `remember` is true (default: same as `apply`), so a terminal dry run
    stays a preview. The position stops before a message that failed, so the next run returns to
    it; seen_path keeps later finished messages from being searched again. With seen_path None,
    every message given is searched. `refused` maps (site, post) to "skipped" or "undone" for posts
    turned down in another message; a new find of one of them takes that state instead of being decided.
    Every finished message is passed to `report` and appended to results_path. `delete(message number)`, when
    given, is awaited for each message whose pictures are all in your favorites, newly or from before.
    """
    seen_path = SEEN if seen_path is DEFAULT else seen_path
    position_path = POSITION if position_path is DEFAULT else position_path
    results_path = RESULTS if results_path is DEFAULT else results_path
    remember = apply if remember is None else remember
    seen = set(seen_path.read_text(encoding="utf-8").split()) if seen_path and seen_path.exists() else set()
    e621 = e621 or E621Account(http, config)
    sauce = sauce or SauceNAO(config.get("saucenao_api_key"))
    thumbs = {} if thumbs is None else thumbs
    counts = Counter()
    slots = asyncio.Semaphore(workers)
    waiting = deque()
    finished = set()

    def finish(message_id):
        # Messages finish out of order, so the position only moves over an unbroken run of them.
        if not remember:
            return
        finished.add(message_id)
        last = None
        while waiting and waiting[0] in finished:
            last = waiting.popleft()
            finished.remove(last)
        if last is not None:
            temporary = position_path.with_suffix(".tmp")
            temporary.write_text(f"{last}\n", encoding="utf-8")
            os.replace(temporary, position_path)  # a crash mid-write can't damage the position

    def record(message, result):
        result = {"message": message.id, "date": message.date.isoformat() if message.date else None,
                  "apply": apply, **result}
        report(result)
        if results_path:
            with results_path.open("a", encoding="utf-8") as out:
                out.write(json.dumps(result) + "\n")

    asked = {}  # (site, post) → the task deciding it, so a post saved in several messages is asked about once

    async def decide(item):
        nonlocal fa
        if state := (refused or {}).get((item.get("site"), item["post"])):
            item["state"] = state
            return item
        if item.get("site") == "furaffinity":
            item["state"] = "would_favorite"
            if auto and fa and auto_match(item):
                try:
                    item["state"], shown = await fa.favorite_if_liked(item["post"], fa_liked)
                except Unavailable as error:
                    notice(f"Fur Affinity matches wait for you for the rest of this check: {error}")
                    fa = None
                else:
                    if shown:
                        item["views"], item["faves"] = shown
                    if item["state"] == "favorited":
                        item["auto"] = True
        elif apply and item["trusted"]:
            item["state"] = "favorited" if await e621.favorite(item["post"]) else "already"
        elif auto and auto_match(item):
            post = (await e621.posts([item["post"]])).get(item["post"])
            item["state"] = "would_favorite"
            if post:
                item["post_score"] = post["score"]
                if post["favorited"]:
                    item["state"] = "already"
                elif post["score"] >= AUTO_MIN_SCORE:
                    item["state"] = "favorited" if await e621.favorite(item["post"]) else "already"
                    item["auto"] = True
        else:
            item["state"] = "already" if await e621.is_favorite(item["post"]) else "would_favorite"
        return item

    async def handle(message):
        try:
            found = await look_up(message, http, sauce, thumbs)
            if found is None:
                finish(message.id)
                return
            # e621 first: a Fur Affinity copy of a picture already in your e621 favorites is left alone
            for item in sorted(found["matches"], key=lambda item: item.get("site") == "furaffinity"):
                if item.get("site") == "furaffinity" and in_e621_favorites(found["matches"]):
                    item["state"] = "would_favorite"
                    continue
                key = (item.get("site"), item["post"])
                if key not in asked:
                    asked[key] = asyncio.ensure_future(decide(item))
                    await asked[key]
                    continue
                first = await asked[key]
                item.update({name: first[name] for name in ("post_score", "views", "faves") if name in first})
                item["state"] = "already" if first["state"] in ("favorited", "already") else first["state"]
        except FAILURES as error:
            counts["failed"] += 1
            record(message, {"outcome": "failed", "error": str(error), "source": None, "images": [],
                             "matches": [], "closest": None, "missed": 0, "notes": []})
            return
        finally:
            slots.release()
        counts["matched"] += len(found["matches"])
        counts["unmatched"] += found["missed"]
        record(message, {"outcome": outcome_of(found["matches"], found["tweets"]), **found})
        if delete and done_with(found["matches"], found["missed"], delete_skipped):
            try:
                await delete(message.id)
            except FAILURES as error:
                notice(f"Message {message.id} stays in Telegram: {error}")
        if remember:
            with seen_path.open("a", encoding="utf-8") as out:
                out.write(f"{message.id}\n")
        finish(message.id)

    try:
        async with asyncio.TaskGroup() as group:
            async for message in messages:
                waiting.append(message.id)
                if str(message.id) in seen:
                    finish(message.id)
                    continue
                await slots.acquire()
                group.create_task(handle(message))
    except* LimitReached as limits:
        notice(f"Stopped: {limits.exceptions[0]}. Run again later to continue.")
    return counts["matched"], counts["unmatched"], counts["failed"]


def read_position(path=None):
    """The newest message with everything up to it finished, or 0 to start from the oldest."""
    path = path or POSITION
    if not path.exists():
        return 0
    try:
        return int(path.read_text(encoding="utf-8"))
    except ValueError:
        sys.exit(f"{path.name} should hold one message number. Delete it to start from the oldest message.")


def use_folder(folder):
    """Keeps the progress of a chat other than Saved Messages in its own folder: message numbers belong to one chat."""
    global SEEN, POSITION, RESULTS, KEPT
    folder.mkdir(parents=True, exist_ok=True)
    SEEN, POSITION, RESULTS, KEPT = (folder / "seen.txt", folder / "position.txt", folder / "results.jsonl",
                                     folder / "kept")


async def chat_of(client, wanted):
    """(chat to read, its name, folder for its progress or None) from config's telegram_chat: empty for Saved
    Messages, otherwise a chat you are in, as its number, @name, t.me link or exact title."""
    if not wanted or wanted == "me":
        return "me", "Saved Messages", None
    if isinstance(wanted, str) and re.fullmatch(r"-?\d+", wanted.strip()):
        wanted = int(wanted)
    try:
        entity = await client.get_entity(wanted)
    except (ValueError, RPCError):
        # A private chat this session hasn't met yet: Telegram only gives it in the list of your chats.
        entity = None
        async for dialog in client.iter_dialogs():
            if wanted in (dialog.id, dialog.name):
                entity = dialog.entity
                break
        if entity is None:
            sys.exit(f"telegram_chat in config.json: none of your chats is {wanted!r}. "
                     "Use its number, @name, link or exact title.")
    return await client.get_input_entity(entity), get_display_name(entity), DATA / "chats" / str(get_peer_id(entity))


def load_config():
    try:
        config = json.loads(CONFIG.read_text(encoding="utf-8-sig"))  # -sig: Notepad may start it with a BOM
    except FileNotFoundError:
        sys.exit("config.json is missing. Copy config.example.json to config.json and fill it in.")
    except ValueError as error:
        sys.exit(f"config.json is not valid JSON: {error}")
    missing = [key for key in REQUIRED if not config.get(key)]
    if missing:
        sys.exit(f"config.json needs a value for: {', '.join(missing)}")
    return config


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apply", action="store_true", help="really favorite on e621")
    parser.add_argument("--limit", type=int, help="look at only the next N messages")
    parser.add_argument("--workers", type=int, default=DEFAULT_WORKERS,
                        help=f"messages to handle at once (default {DEFAULT_WORKERS})")
    parser.add_argument("--ui", action="store_true", help="open the live page instead of running here")
    parser.add_argument("--no-browser", action="store_true", help="with --ui: do not open the page in a browser")
    parser.add_argument("--port", type=int, help="with --ui: the page's port (default 8621)")
    args = parser.parse_args()
    if args.workers < 1:
        parser.error("--workers must be at least 1")

    if args.ui:
        import server
        async with httpx.AsyncClient(headers={"User-Agent": "tg-e621-favs/1.0"}, timeout=60) as http:
            await server.serve(http, open_browser=not args.no_browser, port=args.port)
        return

    config = load_config()
    os.chmod(CONFIG, 0o600)
    client = TelegramClient(str(SESSION), int(config["telegram_api_id"]), config["telegram_api_hash"],
                            flood_sleep_threshold=3600,  # wait out Telegram's limits instead of crashing
                            request_retries=10, retry_delay=3)  # and its short outages: ~30 s instead of ~5 s
    async with client:
        # The session file logs in as you, like your phone does.
        os.chmod(f"{SESSION}.session", 0o600)
        async with httpx.AsyncClient(headers={"User-Agent": "tg-e621-favs/1.0"}, timeout=60) as http:
            chat, name, folder = await chat_of(client, config.get("telegram_chat"))
            if folder:
                use_folder(folder)
            total = (await client.get_messages(chat, limit=0)).total
            print(f"{total} messages in {name}")
            position = read_position()
            if position:
                print(f"Continuing after message {position}")

            async def delete(number):
                await clear_message(client, chat, number)
                record_deleted(number)
                print(f"message {number}: deleted from {name}")

            # Oldest first, so messages saved later simply come at the end.
            messages = client.iter_messages(chat, limit=args.limit, reverse=True, min_id=position)
            matched, unmatched, failed = await run(
                messages, http, config, args.apply, workers=args.workers, refused=refused_posts(),
                delete=delete if args.apply and config.get("delete_after_favorite") else None,
                delete_skipped=bool(config.get("delete_after_skip", True)))
    print(f"{matched} matched, {unmatched} without a match, {failed} failed")
    if not args.apply:
        print("Dry run: nothing was favorited. Add --apply to do it, or use --ui to choose each one.")


if __name__ == "__main__":
    # server.py imports favs: this must be the same module, or it would keep the paths use_folder changed here.
    sys.modules.setdefault("favs", sys.modules[__name__])
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        print("Stopped.")
