"""The live page: serves the built web app, runs checks, and favorites or skips each match on request."""
import asyncio
import configparser
import json
import re
import secrets
import signal
import time
import webbrowser
import zipfile
from pathlib import Path, PurePosixPath
from urllib.parse import urlsplit

from aiohttp import hdrs, web
from telethon.tl.functions.messages import GetHistoryRequest
from telethon.tl.types import InputMessagesFilterGif, InputMessagesFilterVideo

import checks
import e621
import furaffinity
import links
import outcomes
import pictures
import searches
import services
import socials
import storage
from hub import Hub, HubError

HOST = "127.0.0.1"
PORT = 8621
DIST = storage.HERE / "web" / "dist"
TELEGRAM_NO_COUNT = 2**31 - 1  # what Telegram sends as the message count when it has none to give
# A choice saved before choices named their site (None for e621): it applies to the post on any site.
ANY_SITE = object()
POINTER = storage.DATA / "telegram-pointer.txt"  # the reply that "Show in Telegram" left in the chat
DELETED_NOTE = "Deleted from Telegram after favoriting or skipping"


def cause(error):
    """The error worth showing: a task group's own error only says how many it holds, so the first one inside."""
    while isinstance(error, BaseExceptionGroup) and error.exceptions:
        error = error.exceptions[0]
    return error


def lost_telegram(error):
    """Whether Telegram stopped answering: Telethon gives up after its retries with this ValueError."""
    return isinstance(error, ConnectionError) or (isinstance(error, ValueError)
                                                  and str(error).startswith("Request was unsuccessful"))
FIRST_PAGE = 500  # rows the page gets when it opens; older ones stay in results.jsonl
THUMB_CACHE = 3000
FULL_CACHE = 20
# After Fur Affinity fails to give a picture, the page's other Fur Affinity pictures fail at once for this
# long instead of each waiting its turn to fail the same way.
FA_IMAGE_PAUSE = 300
FA_IMAGE_DOWN = "Fur Affinity isn't answering. Reload in a few minutes, or log in there again and restart."
FULL_SIDE = 1600


# The page's rail and toolbar take these colors from the KDE color scheme: (CSS variable, section, key, opacity).
KDE_COLORS = [
    ("--chrome-bg", "Colors:Window", "BackgroundNormal", 1),
    ("--chrome-toolbar", "Colors:Header", "BackgroundNormal", 1),
    ("--chrome-text", "Colors:Window", "ForegroundNormal", 1),
    ("--chrome-muted", "Colors:Window", "ForegroundInactive", 1),
    ("--chrome-line", "Colors:Window", "ForegroundInactive", 0.2),
    ("--chrome-hover", "Colors:Selection", "BackgroundNormal", 0.25),
    ("--chrome-select", "Colors:Selection", "BackgroundNormal", 1),
    ("--chrome-select-text", "Colors:Selection", "ForegroundNormal", 1),
    ("--chrome-control", "Colors:Button", "BackgroundNormal", 1),
    ("--chrome-control-line", "Colors:Button", "ForegroundInactive", 0.35),
]


KDEGLOBALS = Path.home() / ".config" / "kdeglobals"


def kde_colors(path=KDEGLOBALS):
    """CSS variables from the KDE color scheme in kdeglobals; empty outside KDE or when it can't be read."""
    scheme = configparser.ConfigParser(interpolation=None, strict=False)
    try:
        scheme.read(path, encoding="utf-8")
    except (OSError, configparser.Error) as error:
        print(f"KDE colors not read, using the default look: {error}")
        return {}
    colors = {}
    for name, section, key, opacity in KDE_COLORS:
        if section == "Colors:Header" and not scheme.has_section(section):
            section = "Colors:Window"  # older schemes have no header colors
        value = scheme.get(section, key, fallback="")
        parts = value.split(",")[:3]
        if len(parts) == 3 and all(part.strip().isdigit() for part in parts):
            colors[name] = f"rgba({','.join(part.strip() for part in parts)},{opacity})"
    return colors


class Collected:
    """A write-only file for zipfile that keeps what was written until it is taken."""

    def __init__(self):
        self.parts = []

    def write(self, data):
        self.parts.append(bytes(data))
        return len(data)

    def flush(self):
        pass

    def take(self):
        data, self.parts = b"".join(self.parts), []
        return data


class LimitedDict(dict):
    """Forgets the oldest entries past `size`, so thumbnails can't fill the memory."""

    def __init__(self, size):
        super().__init__()
        self.size = size

    def __setitem__(self, key, value):
        super().__setitem__(key, value)
        if len(self) > self.size:
            del self[next(iter(self))]


def found_posts(row):
    """The posts a card found, as (site, post)."""
    return frozenset((found.get("site") or "e621", found["post"])
                     for found in row.get("matches", ()) if found.get("post"))


def other_versions(row, other):
    """Whether two cards found posts on the same site and none in common, so their pictures, however alike,
    are not the same: two pages of a set, or a version with another face."""
    mine, theirs = found_posts(row), found_posts(other)
    return bool({site for site, _ in mine} & {site for site, _ in theirs}) and not mine & theirs


class Live:
    """Everything the page can see. Each row change gets a new sequence number, so the page only
    asks for what changed since its last look."""

    fa_images_down_until = 0.0  # time.monotonic() before which /fa/ answers at once that Fur Affinity is down

    chat, chat_name, delete_after, delete_skipped = "me", "Saved Messages", False, False
    gifs_marked = False  # older checks saved GIFs as videos; True once those found in Telegram were marked

    def __init__(self, client, http, config, chat="me", chat_name="Saved Messages"):
        self.client = client
        self.http = http
        self.config = config
        self.chat, self.chat_name = chat, chat_name
        self.job = None  # "check", "recheck" or "clear": what the running task does, for the page's lamps
        self.nuking = False
        self.delete_after = bool(config.get("delete_after_favorite"))
        # Before this was a separate choice, deleting also covered skipped pictures.
        self.delete_skipped = bool(config.get("delete_after_skip", self.delete_after))
        self.e621 = e621.E621Account(http, config)
        try:
            self.fa, self.fa_off = furaffinity.Account(http, furaffinity.browser_login()), None
        except furaffinity.Unavailable as error:
            self.fa, self.fa_off = None, str(error)
        self.fa_images = LimitedDict(THUMB_CACHE)
        self.fluffle_thumbs = LimitedDict(THUMB_CACHE)
        self.sauce = searches.SauceNAO(config.get("saucenao_api_key"))
        self.thumbs = LimitedDict(THUMB_CACHE)
        self.full = LimitedDict(FULL_CACHE)
        self.previews = {}
        self.load_previews()
        self.rows = {}
        self.forget_duplicates()
        self.opened = set()  # Fur Affinity posts already opened in the browser, so the next press opens new ones
        self.refused = {}  # (site, post) → "skipped" or "undone", so a later find of it isn't favorited
        self.seq = 0
        self.task = None  # a check of messages or misses
        self.auto_task = None  # auto-favoriting the waiting matches; runs beside a check
        self.workers = checks.DEFAULT_WORKERS
        self.total = None
        self.done = None
        self.notices = []
        if self.fa_off:
            self.notice(f"Fur Affinity automatic favorites are off: {self.fa_off}")
        self.load_history()

    def load_previews(self):
        if not storage.PREVIEWS.exists():
            return
        for line in storage.PREVIEWS.read_text(encoding="utf-8").splitlines():
            try:
                found = json.loads(line)
                self.previews[found["post"]] = found["urls"]
            except (ValueError, KeyError, TypeError):
                self.notice(f"Skipped a damaged line in {storage.PREVIEWS.name}")

    def remember_previews(self, asked, found):
        """Keeps the image links of the posts e621 was asked about; None for posts it no longer has."""
        new = [post for post in asked if post not in self.previews]
        for post in new:
            post_found = found.get(post)
            self.previews[post] = post_found and {"preview": post_found["preview"], "large": post_found["large"]}
        with storage.PREVIEWS.open("a", encoding="utf-8") as out:
            out.writelines(json.dumps({"post": post, "urls": self.previews[post]}) + "\n" for post in new)

    def load_history(self):
        if not storage.RESULTS.exists():
            return
        for line in storage.RESULTS.read_text(encoding="utf-8").splitlines():
            try:
                row = json.loads(line)
            except ValueError:
                self.notice(f"Skipped a damaged line in {storage.RESULTS.name}")
                continue
            if "undo" in row:  # older files wrote undos this way
                self.set_state(row["message"], row["undo"], "undone")
            elif "state" in row:
                self.set_state(row["message"], row["post"], row["state"], row.get("auto", False),
                               row["site"] if "site" in row else ANY_SITE)
            elif row.get("downloaded"):
                self.set_downloaded(row["message"])
            elif row.get("deleted") and "matches" not in row:  # a whole card can carry "deleted" too
                self.set_deleted(row["message"])
            elif row.get("gifs_marked"):
                self.gifs_marked = True
            elif row.get("gif") and "matches" not in row:
                self.set_gif(row["message"])
            elif "looks" in row and "matches" not in row:
                self.set_looks(row["message"], row.get("file"), row["looks"])
            else:
                self.put(row)

    def put(self, row):
        self.seq += 1
        row["seq"] = self.seq
        if any(found.get("site") == "furaffinity" and found["via"] == "link" for found in row.get("matches", ())):
            # Older checks also searched the preview of a Fur Affinity link, which is often its logo.
            row["matches"] = [found for found in row["matches"]
                              if found.get("site") != "furaffinity" or found["via"] == "link"]
        outcomes.settle_missed(row)
        if row.get("matches"):  # recomputed, so saved rows follow the current outcome rules
            row["outcome"] = outcomes.outcome_of(row["matches"], row.get("tweets", ()))
        self.rows[row["message"]] = row
        self.link_duplicates(row)

    def forget_duplicates(self):
        self.by_file = {}  # Telegram file number → the messages holding it
        # (which quarter, its 16 bits) → (message, look as a number) for the looks that have them. Two looks at
        # most SAME_LOOK (under 4) points apart share at least one quarter, so these are the only ones to compare.
        self.by_quarter = {}
        # message → (file, looks, posts) as last linked, so a row put again for a choice costs nothing
        self.linked = {}
        self.originals = {}  # message → (not the same file, the message it copies), the smaller the better
        self.copied_by = {}  # message → the later messages it is the original of

    def link_duplicates(self, row):
        """Notes in the row the oldest earlier message with the same picture, preferring the same file to a
        look-alike, and links again the later ones with the same picture. A message's file and look don't
        change, but a check can find other posts, and two look-alikes with other posts are other pictures."""
        message = row["message"]
        known = (row.get("file"), tuple(row.get("looks", ())), found_posts(row))
        if self.linked.get(message) != known:
            self.linked[message] = known
            if row.get("file"):
                self.by_file.setdefault(row["file"], set()).add(message)
            for look in row.get("looks", ()):
                if not pictures.plain(look):
                    bits = int(look, 16)
                    for quarter in range(4):
                        key = (quarter, bits >> 16 * quarter & 0xFFFF)
                        self.by_quarter.setdefault(key, set()).add((message, bits))
            alike = self.alike(row)
            self.set_original(message, alike)
            # The later look-alikes, and the copies of this message from before it found other posts.
            for other in sorted({other for other in alike if other > message} | self.copied_by.get(message, set())):
                if later := self.rows.get(other):
                    before = self.originals.get(other)
                    self.set_original(other, self.alike(later))
                    if self.originals.get(other) != before:
                        self.show_original(later)
                        self.seq += 1
                        later["seq"] = self.seq
        self.show_original(row)

    def set_original(self, message, alike):
        if before := self.originals.get(message):
            self.copied_by.get(before[1], set()).discard(message)
        earlier = [(not same, other) for other, same in alike.items() if other < message]
        self.originals[message] = original = min(earlier) if earlier else None
        if original:
            self.copied_by.setdefault(original[1], set()).add(message)

    def show_original(self, row):
        if original := self.originals.get(row["message"]):
            row["duplicate"] = {"of": original[1], "same": not original[0]}
        else:
            row.pop("duplicate", None)

    def alike(self, row):
        """The other messages with the same picture → True for the same Telegram file, False for one that
        only looks the same (it can also be a version of it, with other colors for example). A look-alike
        whose card found other posts on the same site is another picture, such as the next page of a set."""
        found = dict.fromkeys(self.by_file.get(row.get("file"), ()), True)
        for look in row.get("looks", ()):
            if pictures.plain(look):
                continue
            bits = int(look, 16)
            for quarter in range(4):
                for other, theirs in self.by_quarter.get((quarter, bits >> 16 * quarter & 0xFFFF), ()):
                    if (other not in found and (bits ^ theirs).bit_count() <= pictures.SAME_LOOK
                            and not other_versions(row, self.rows.get(other, {}))):
                        found[other] = False
        found.pop(row["message"], None)
        return found

    def set_looks(self, message, file, looks):
        row = self.rows.get(message)
        if row and "looks" not in row:
            row["file"], row["looks"] = file, looks
            self.put(row)

    def set_state(self, message, post, state, auto=False, site=ANY_SITE):
        row = self.rows.get(message)
        if not row:
            return
        for found in row["matches"]:
            if found["post"] == post and (site is ANY_SITE or found.get("site") == site):
                found["state"] = state
                if state in ("skipped", "undone"):
                    self.refused[found.get("site"), post] = state
                else:
                    self.refused.pop((found.get("site"), post), None)
                found.pop("auto", None)
                if auto:
                    found["auto"] = True
        row["outcome"] = outcomes.outcome_of(row["matches"], row.get("tweets", ()))
        self.put(row)

    def set_downloaded(self, message):
        """A miss whose picture was downloaded moves to its own category, so it isn't downloaded again."""
        row = self.rows.get(message)
        if row and row["outcome"] == "no_match":
            row["outcome"] = "downloaded"
            self.put(row)

    def set_deleted(self, message):
        row = self.rows.get(message)
        if row and not row.get("deleted"):
            row["deleted"] = True
            row["notes"] = [*row["notes"], DELETED_NOTE]
            self.put(row)

    def set_gif(self, message):
        row = self.rows.get(message)
        if row and row.get("source") == "video":
            row["source"] = "gif"
            self.put(row)

    async def mark_gifs(self):
        """Once per chat: the cards older checks saved as videos that Telegram lists as GIFs become GIFs.
        Messages already deleted from Telegram can't be asked about, so they stay videos."""
        try:
            found = [message.id async for message in self.client.iter_messages(self.chat, filter=InputMessagesFilterGif())
                     if self.rows.get(message.id, {}).get("source") == "video"]
            storage.record_gifs(found)
            for message in found:
                self.set_gif(message)
            self.gifs_marked = True
        except services.FAILURES as error:
            self.notice(f"Could not tell the GIFs from the videos yet; the next start tries again: {error}")

    def without_looks(self):
        """Cards checked before duplicates were looked for whose picture came from Telegram, oldest first."""
        return sorted(message for message, row in self.rows.items()
                      if "looks" not in row and f"/thumb/{message}" in row.get("images", ()))

    async def fill_looks(self):
        """Gives the cards checked before duplicates were looked for their look and Telegram file number, so
        they can be told apart from the new ones. A deleted message's look comes from its copy in KEPT. Each
        card is saved as it is done, so the next start goes on with the rest."""
        missing = self.without_looks()
        if not missing:
            return
        self.notice(f"Looking for duplicates among {len(missing)} cards checked before; this runs once.")
        try:
            for first in range(0, len(missing), 100):
                batch = missing[first:first + 100]
                await self.reconnect()
                messages = await self.client.get_messages(self.chat, ids=batch)
                for number, message in zip(batch, messages, strict=True):
                    file, picture = None, None
                    kept = storage.KEPT / f"{number}.jpg"
                    if message and message.file:
                        file = pictures.file_key(message)
                        if pictures.is_video(message):
                            picture = await message.download_media(bytes, thumb=-1)
                        elif ((message.file.mime_type or "").startswith("image/")
                              and (message.file.size or 0) <= services.MAX_IMAGE_BYTES):
                            picture = await message.download_media(bytes)
                    elif kept.exists():
                        picture = kept.read_bytes()
                    looks = [found] if picture and (found := await pictures.look_later(picture)) else []
                    with storage.RESULTS.open("a", encoding="utf-8") as out:
                        out.write(json.dumps({"message": number, "file": file, "looks": looks}) + "\n")
                    self.set_looks(number, file, looks)
            duplicates = sum(1 for row in self.rows.values() if row.get("duplicate"))
            self.notice(f"Duplicates found: {duplicates} cards hold a picture saved in an older message.")
        except services.FAILURES as error:
            self.notice(f"Stopped looking for duplicates among the older cards; the next start goes on: {error}")

    async def delete_message(self, message):
        """Deletes a message from Telegram; its card keeps a copy of the picture."""
        await pictures.clear_message(self.client, self.chat, message)
        storage.record_deleted(message)
        self.set_deleted(message)

    async def clear_done(self, messages):
        """Deletes from Telegram the messages whose pictures are now all in your favorites (or skipped, when
        the chat choice says so)."""
        if not self.delete_after:
            return
        for message in messages:
            row = self.rows.get(message)
            if not row or row.get("deleted") or not outcomes.done_with(row["matches"], row.get("missed", 0), self.delete_skipped):
                continue
            try:
                await self.delete_message(message)
            except services.FAILURES as error:
                self.notice(f"Message #{message} stays in Telegram: {error}")

    def leftover(self):
        """Messages already checked whose pictures are all in your favorites but that are still in Telegram."""
        if not self.delete_after:
            return []
        return [message for message, row in self.rows.items()
                if not row.get("deleted") and outcomes.done_with(row["matches"], row.get("missed", 0), self.delete_skipped)]

    async def clear_leftover(self, limit=None):
        """Deletes from Telegram the messages checked before, whose pictures are all in your favorites or skipped;
        only the oldest `limit` of them when given."""
        messages = sorted(self.leftover())[:limit]
        self.total, self.done = len(messages), 0

        def deleted():
            count = sum(bool(self.rows[message].get("deleted")) for message in messages)
            return f"{count} {'message' if count == 1 else 'messages'}"

        try:
            await self.reconnect()
            for message in messages:
                await self.clear_done([message])
                self.done += 1
            self.notice(f"Deleted {deleted()} from Telegram.")
        except asyncio.CancelledError:
            self.notice(f"Stopped after deleting {deleted()}.")
        except Exception as error:  # reason: any crash must reach the page, not die in a task
            self.stopped(f"Deleting stopped after {deleted()}", error)

    def record_downloaded(self, message):
        with storage.RESULTS.open("a", encoding="utf-8") as out:
            out.write(json.dumps({"message": message, "downloaded": True}) + "\n")
        self.set_downloaded(message)

    def match_state(self, message, post, site=None):
        """The state of the message's match for this post on this site (None for e621)."""
        return next((found["state"] for found in self.rows[message]["matches"]
                     if found["post"] == post and found.get("site") == site), None)

    def copies(self, message, post, site=None):
        """The messages, this one included, holding a match for the same post on the same site."""
        return [other for other, row in self.rows.items()
                if any(found["post"] == post and found.get("site") == site for found in row["matches"])]

    def record_choice(self, message, post, state, auto=False, site=None):
        with storage.RESULTS.open("a", encoding="utf-8") as out:
            out.write(json.dumps({"message": message, "post": post, "site": site, "state": state,
                                  **({"auto": True} if auto else {})}) + "\n")
        self.set_state(message, post, state, auto, site)

    async def auto_favorite(self, everything=False):
        """Favorites the waiting matches that the automatic rule allows: e621 ones with 100 scores per request,
        then Fur Affinity ones with one page read each. `everything` skips the rule and favorites all of them."""
        waiting, on_fa = [], []
        for message, row in self.rows.items():
            for found in row["matches"]:
                if outcomes.waits(found, row["matches"]) and (everything or outcomes.auto_match(found)):
                    (on_fa if found.get("site") == "furaffinity" else waiting).append((message, found["post"]))
        added = 0

        async def chosen(message, post, state, site=None):
            self.record_choice(message, post, state, auto=state == "favorited", site=site)
            await self.clear_done([message])

        try:
            for first in range(0, len(waiting), 100):
                batch = waiting[first:first + 100]
                asked = list(dict.fromkeys(post for _, post in batch))
                posts = await self.e621.posts(asked)
                self.remember_previews(asked, posts)
                for message, post in batch:
                    found = posts.get(post)
                    if self.match_state(message, post) != "would_favorite":
                        continue  # chosen on the page while this ran
                    if found and found["favorited"]:
                        await chosen(message, post, "already")
                    elif found and (everything or found["score"] >= outcomes.AUTO_MIN_SCORE):
                        new = await self.e621.favorite(post)
                        found["favorited"] = True  # the same post can wait in two messages
                        added += new
                        await chosen(message, post, "favorited" if new else "already")
            if on_fa and not self.fa:
                self.notice(f"Fur Affinity matches wait for you: {self.fa_off}")
            decided = {}  # post → state, so a submission saved in several messages is read once
            for message, post in on_fa if self.fa else ():
                matches = self.rows[message]["matches"]
                if not any(outcomes.waits(found, matches) for found in matches
                           if found["post"] == post and found.get("site") == "furaffinity"):
                    continue  # chosen on the page, or its e621 copy was just favorited
                try:
                    if post in decided:
                        state = "already" if decided[post] in ("favorited", "already") else decided[post]
                    else:
                        if everything:
                            state = "favorited" if await self.fa.favorite(post) else "already"
                        else:
                            state, _ = await self.fa.favorite_if_liked(post, outcomes.fa_liked)
                        decided[post] = state
                except furaffinity.Unavailable as error:
                    self.notice(f"Fur Affinity matches wait for you: {error}")
                    break
                if state != "would_favorite" and self.match_state(message, post, "furaffinity") == "would_favorite":
                    added += state == "favorited"
                    await chosen(message, post, state, "furaffinity")
            self.notice(f"Auto-favorited {added} waiting {'match' if added == 1 else 'matches'}.")
        except asyncio.CancelledError:
            self.notice(f"Stopped auto-favoriting after {added}.")
        except Exception as error:  # reason: any crash must reach the page, not die in a task
            self.stopped(f"Auto-favoriting stopped after {added}", error)

    async def show_in_telegram(self, message):
        """Replies to a saved message in its own chat, so tapping the quote in Telegram jumps to it.
        The previous reply is deleted first, so they don't pile up."""
        if not await self.client.get_messages(self.chat, ids=message):
            raise LookupError(f"Telegram no longer has message {message}")
        try:
            previous = int(POINTER.read_text(encoding="utf-8"))
        except (OSError, ValueError):  # no reply yet, or a damaged file: it is written again below
            previous = None
        if previous:
            try:
                await self.client.delete_messages(self.chat, [previous])
            except services.FAILURES:
                pass  # already deleted by hand, for example; the new reply still goes out
        sent = await self.client.send_message(self.chat, "↑ found with Telegram Like bot", reply_to=message)
        POINTER.write_text(f"{sent.id}\n", encoding="utf-8")

    def mark_fa_done(self, post):
        """A Fur Affinity post was favorited in the browser: every waiting card of it becomes "already".
        Returns the messages that changed."""
        changed = []
        for message, row in list(self.rows.items()):
            for found in row["matches"]:
                if found.get("site") == "furaffinity" and found["post"] == post and found["state"] == "would_favorite":
                    self.record_choice(message, post, "already", site="furaffinity")
                    changed.append(message)
        return changed

    def open_on_fa(self, count, suffix=""):
        """Opens up to `count` waiting Fur Affinity posts, oldest first, in the browser, each address ending in
        `suffix`. Returns (opened, left)."""
        posts = []
        for row in self.rows.values():
            for found in row["matches"]:
                if (found.get("site") == "furaffinity" and outcomes.waits(found, row["matches"])
                        and found["post"] not in self.opened and found["post"] not in posts):
                    posts.append(found["post"])
        for post in posts[:count]:
            webbrowser.open_new_tab(f"{furaffinity.SITE}/view/{post}/{suffix}")
            self.opened.add(post)
        return min(count, len(posts)), max(0, len(posts) - count)

    def notice(self, text):
        self.notices = (self.notices + [text])[-5:]
        storage.log(text)

    def counts(self):
        counts = dict.fromkeys(("favorited", "would_favorite", "already", "no_match", "failed", "skipped", "undone",
                                "twitter", "downloaded", "gone"), 0)
        counted = set()  # a post saved in several messages is one card, so it counts once
        for row in self.rows.values():
            if row["outcome"] == "twitter" and row["tweets"][0]["url"] not in counted:
                counted.add(row["tweets"][0]["url"])
                counts["twitter"] += 1
            elif row["outcome"] in ("failed", "no_match", "downloaded"):
                counts[row["outcome"]] += 1
            for found in row["matches"]:
                # A card whose picture is already favorited through another match isn't listed in To review.
                if found["state"] == "would_favorite" and (row["outcome"] != "would_favorite"
                                                           or not outcomes.waits(found, row["matches"])):
                    continue
                if (key := (found.get("site"), found["post"], found["state"])) not in counted:
                    counted.add(key)
                    counts[found["state"]] += 1
        return counts

    async def refresh_progress(self):
        """The number of messages in the chat, and how many of them come up to the saved position."""
        position = storage.read_position()
        # A raw request, because Telethon filters min_id/max_id locally and always reports the whole
        # chat's count. offset_id_offset is how many messages are newer than the one returned.
        history = await self.client(GetHistoryRequest(
            peer=self.chat, offset_id=position + 1, offset_date=None, add_offset=0, limit=1, max_id=0, min_id=0, hash=0))
        self.total = getattr(history, "count", len(history.messages))
        newer = getattr(history, "offset_id_offset", None)
        if self.total >= TELEGRAM_NO_COUNT:  # a placeholder, not a number of messages
            # Only the messages still to check are known, so count this run's progress against them.
            self.total, self.done = newer, 0
        else:
            self.done = self.total - (newer or 0) if position else 0

    def report(self, row):
        self.put(row)

    async def recheck(self):
        """Searches the misses again, for example after the matching rules changed. The position
        and seen.txt stay as they are, since these messages were already finished once."""
        misses = [message for message, row in self.rows.items() if row["outcome"] == "no_match"]
        # Misses another site has are the likeliest to move, for example to the Twitter & Bluesky list.
        misses.sort(key=lambda message: not any("not on e621" in note for note in self.rows[message]["notes"]))

        async def messages():
            async for message in self.client.iter_messages(self.chat, ids=misses):
                if message:  # None when the message was deleted from the chat
                    yield message

        try:
            await self.reconnect()
            await checks.run(messages(), self.http, self.config, False, seen_path=None, workers=self.workers,
                           e621=self.e621, sauce=self.sauce, report=self.report,
                           thumbs=self.thumbs, notice=self.notice, remember=False, auto=True, fa=self.fa,
                           refused=self.refused, delete=self.delete_message if self.delete_after else None,
                           delete_skipped=self.delete_skipped)
            self.notice(f"Checked {len(misses)} misses again.")
        except asyncio.CancelledError:
            self.notice("Stopped checking misses.")
        except Exception as error:  # reason: any crash must reach the page, not die in a task
            self.stopped("Checking misses stopped", error)

    async def check_videos(self):
        """Searches the videos and GIFs saved before videos were searched; ones already on the page are skipped."""
        kinds = (InputMessagesFilterVideo, InputMessagesFilterGif)

        async def messages():
            for kind in kinds:
                async for message in self.client.iter_messages(self.chat, filter=kind()):
                    self.done += 1
                    if message.id not in self.rows:
                        yield message

        try:
            await self.reconnect()
            # The progress bar counts videos for this job, so a long check shows it is moving.
            self.total = sum([(await self.client.get_messages(self.chat, limit=0, filter=kind())).total
                              for kind in kinds])
            self.done = 0
            await checks.run(messages(), self.http, self.config, False, seen_path=None, workers=self.workers,
                           e621=self.e621, sauce=self.sauce, report=self.report,
                           thumbs=self.thumbs, notice=self.notice, remember=False, auto=True, fa=self.fa,
                           refused=self.refused, delete=self.delete_message if self.delete_after else None,
                           delete_skipped=self.delete_skipped)
            self.notice("Checked the saved videos.")
        except asyncio.CancelledError:
            self.notice("Stopped checking videos.")
        except Exception as error:  # reason: any crash must reach the page, not die in a task
            self.stopped("Checking videos stopped", error)

    async def reconnect(self):
        """After a long outage Telethon gives up and stays disconnected; each job connects it again first."""
        if not self.client.is_connected():
            await self.client.connect()

    def stopped(self, text, error):
        """Tells the page why a job stopped. Telegram not answering ends there, since pressing the button again
        goes on; any other error is raised again, so its details reach the terminal."""
        reason = cause(error)
        if lost_telegram(reason):
            self.notice(f"{text}: Telegram stopped answering ({reason}). Try again in a moment; "
                        "it goes on from where it stopped.")
            return
        self.notice(f"{text} with an error: {reason}")
        raise error

    async def check_all(self):
        """A check of the new messages, then of the videos and GIFs saved before videos were searched."""
        await self.run()
        if not asyncio.current_task().cancelling():  # run() reports a Stop itself and returns
            await self.check_videos()

    async def run(self):
        try:
            await self.reconnect()
            await self.refresh_progress()
            position = storage.read_position()

            async def messages():
                async for message in self.client.iter_messages(self.chat, reverse=True, min_id=position):
                    self.done += 1
                    yield message

            await checks.run(messages(), self.http, self.config, False, workers=self.workers,
                           e621=self.e621, sauce=self.sauce, report=self.report,
                           thumbs=self.thumbs, notice=self.notice, remember=True, auto=True, fa=self.fa,
                           refused=self.refused, delete=self.delete_message if self.delete_after else None,
                           delete_skipped=self.delete_skipped)
            self.notice("Run finished.")
        except asyncio.CancelledError:
            self.notice("Stopped. Start again to continue from the same place.")
        except Exception as error:  # reason: any crash must reach the page, not die in a task
            self.stopped("The run stopped", error)

    def state(self, after):
        changed = sorted((row for row in self.rows.values() if row["seq"] > after), key=lambda row: row["seq"])
        if after == 0:
            # Matches still waiting for a choice and the rows of the zip tabs always come along, however
            # old, so the page can review all of them and pick what goes into each download.
            newest = changed[-FIRST_PAGE:]
            waiting = [row for row in changed[:-FIRST_PAGE]
                       if row["outcome"] in ("would_favorite", "twitter", "no_match", "downloaded")]
            changed = waiting + newest
        return {
            "chat": self.chat_name,
            "running": bool(self.task and not self.task.done()),
            "auto_running": bool(self.auto_task and not self.auto_task.done()),
            "workers": self.workers,
            "total": self.total, "done": self.done, "position": storage.read_position(),
            "sauce": {"remaining": self.sauce.remaining, "off": self.sauce.off},
            "counts": self.counts(), "notices": self.notices, "to_clear": len(self.leftover()),
            "auto_rule": outcomes.auto_rule(), "job": self.job if self.task and not self.task.done() else None,
            "nuking": bool(self.auto_task and not self.auto_task.done() and self.nuking),
            "seq": self.seq, "rows": changed, "history": len(self.rows),
        }


class Current:
    """Stands in for the Live of the chat being checked, so the routes keep using one name while the chat changes."""

    def __init__(self, hub):
        object.__setattr__(self, "_hub", hub)

    def __getattr__(self, name):
        return getattr(self._hub.live, name)

    def __setattr__(self, name, value):
        setattr(self._hub.live, name, value)


def make_app(live, token, port=PORT, hub=None):
    allowed_hosts = {f"{HOST}:{port}", f"localhost:{port}"}
    fa_choice = asyncio.Lock()
    fa_image_turn = asyncio.Lock()

    @web.middleware
    async def guard(request, handler):
        # Only this computer's browser, through this page: blocks DNS rebinding and other sites
        # posting to localhost, since they can't read the token or send a custom header.
        if request.host not in allowed_hosts:
            raise web.HTTPForbidden(text=f"Open the page at http://{HOST}:{port}")
        if request.method == "POST" and not secrets.compare_digest(request.headers.get("X-Token", ""), token):
            raise web.HTTPForbidden(text="Reload the page and try again.")
        if hub and not hub.live and not request.path.startswith(("/assets", "/api/hub")) \
                and request.path not in ("/", "/fa-autofav.user.js"):
            raise web.HTTPConflict(text="Sign in and choose a chat first.")
        return await handler(request)

    async def index(_):
        page = DIST / "index.html"
        if not page.exists():
            return web.Response(status=500, text="The page isn't built yet. Run: cd web && npm install && npm run build")
        return web.Response(text=page.read_text(encoding="utf-8").replace("__TOKEN__", token), content_type="text/html")

    async def userscript(_):
        # A .user.js address is what makes Violentmonkey offer to install it.
        return web.Response(text=(storage.HERE / "fa-autofav.user.js").read_text(encoding="utf-8"), content_type="text/javascript")

    async def state(request):
        try:
            after = int(request.query.get("after", "0"))
        except ValueError:
            raise web.HTTPBadRequest(text="after must be a number")
        return web.json_response(live.state(after))

    async def body(request):
        try:
            data = await request.json()
        except ValueError:
            raise web.HTTPBadRequest(text="Send JSON.")
        if not isinstance(data, dict):
            raise web.HTTPBadRequest(text="Send a JSON object.")
        return data

    async def start(request):
        data = await body(request)
        workers = data.get("workers", checks.DEFAULT_WORKERS)
        if not isinstance(workers, int) or isinstance(workers, bool) or not 1 <= workers <= 16:
            raise web.HTTPBadRequest(text="workers must be 1 to 16.")
        if any(not isinstance(data.get(flag, False), bool) for flag in ("misses", "auto", "nuke", "videos", "clear")):
            raise web.HTTPBadRequest(text="misses, auto, nuke, videos and clear must be true or false.")
        if data.get("auto") is True or data.get("nuke") is True:
            if live.auto_task and not live.auto_task.done():
                raise web.HTTPConflict(text="Auto-favoriting is already going.")
            everything = data.get("nuke") is True
            if "rule" in data:
                try:
                    outcomes.set_auto_rule(data["rule"])
                except ValueError as error:
                    raise web.HTTPBadRequest(text=str(error)) from error
                if hub:
                    hub.config["auto_rule"] = outcomes.auto_rule()
                    hub.save_config()
            live.nuking = everything
            live.notice("Favoriting every waiting match." if everything else "Auto-favoriting the waiting matches.")
            live.auto_task = asyncio.create_task(live.auto_favorite(everything))
            return web.json_response(live.state(live.seq))
        if live.task and not live.task.done():
            raise web.HTTPConflict(text="A run is already going.")
        live.workers = workers
        if data.get("clear") is True:
            if not live.delete_after:
                raise web.HTTPConflict(text="Turn on deleting from Telegram in Choose chats first.")
            limit = data.get("limit")
            if limit is not None and (not isinstance(limit, int) or isinstance(limit, bool) or limit < 1):
                raise web.HTTPBadRequest(text="limit must be a whole number of 1 or more.")
            count = min(len(live.leftover()), limit or len(live.leftover()))
            live.job = "clear"
            live.notice(f"Deleting {count} messages from Telegram.")
            live.task = asyncio.create_task(live.clear_leftover(limit))
        elif data.get("videos") is True:
            live.job = "check"
            live.notice(f"Checking the saved videos with {workers} at once.")
            live.task = asyncio.create_task(live.check_videos())
        elif data.get("misses") is True:
            live.job = "recheck"
            live.notice(f"Checking {live.counts()['no_match']} misses again with {workers} at once.")
            live.task = asyncio.create_task(live.recheck())
        else:
            live.job = "check"
            live.notice(f"Started checking with {workers} at once.")
            live.task = asyncio.create_task(live.check_all())
        return web.json_response(live.state(live.seq))

    async def stop(request):
        """Stops the check, or with {"auto": true} the auto-favoriting."""
        data = await body(request)
        if not isinstance(data.get("auto", False), bool):
            raise web.HTTPBadRequest(text="auto must be true or false.")
        task = live.auto_task if data.get("auto") else live.task
        if task and not task.done():
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)
        return web.json_response(live.state(live.seq))

    async def open_fa(request):
        count = (await body(request)).get("count", 10)
        if not isinstance(count, int) or isinstance(count, bool) or not 1 <= count <= 20:
            raise web.HTTPBadRequest(text="count must be 1 to 20.")
        opened, left = live.open_on_fa(count, f"#tg-fav={token}")
        live.notice(f"Opened {opened} Fur Affinity {'post' if opened == 1 else 'posts'} in your browser, {left} left."
                    if opened else "No Fur Affinity post is waiting to be opened.")
        return web.json_response(live.state(live.seq))

    async def find(request):
        """Up to 50 cards whose message number, or one of whose post numbers, is ?q= (a leading # is fine)."""
        wanted = request.query.get("q", "").strip().lstrip("#")
        if not wanted.isdigit():
            raise web.HTTPBadRequest(text="Search for a number, like #123456.")
        rows = [row for message, row in live.rows.items()
                if str(message) == wanted or any(found["post"] == wanted for found in row["matches"])]
        return web.json_response({"rows": rows[:50]})

    async def show_in_telegram(request):
        message = (await body(request)).get("message")
        if not isinstance(message, int) or isinstance(message, bool):
            raise web.HTTPBadRequest(text="message must be a message number.")
        try:
            await live.show_in_telegram(message)
        except LookupError as error:
            raise web.HTTPNotFound(text=str(error))
        except services.FAILURES as error:
            raise web.HTTPBadGateway(text=f"Telegram didn't take it: {error}")
        live.notice(f"Open {live.chat_name} in Telegram and tap the quote in the newest message.")
        return web.json_response(live.state(live.seq))

    async def delete_duplicate(request):
        """Deletes from Telegram a message whose picture an older message holds; its card keeps a copy."""
        message = (await body(request)).get("message")
        row = live.rows.get(message) if isinstance(message, int) and not isinstance(message, bool) else None
        if not row or not row.get("duplicate") or row.get("deleted"):
            raise web.HTTPBadRequest(text="Only a duplicate still in Telegram can be deleted here. Reload the page.")
        try:
            await live.reconnect()
            await live.delete_message(message)
        except services.FAILURES as error:
            raise web.HTTPBadGateway(text=f"Telegram didn't delete it: {error}")
        live.notice(f"Deleted message #{message} from Telegram, a duplicate of #{row['duplicate']['of']}.")
        return web.json_response(live.state(live.seq - 1))

    async def fa_done(request):
        post = (await body(request)).get("post")
        if not isinstance(post, str) or not post.isdigit():
            raise web.HTTPBadRequest(text="post must be a Fur Affinity post number.")
        await live.clear_done(live.mark_fa_done(post))
        return web.json_response(live.state(live.seq))

    # action: the match states it is allowed from
    allowed = {"favorite": ("would_favorite", "skipped", "undone"), "skip": ("would_favorite",),
               "undo": ("favorited",), "done": ("would_favorite",)}

    async def choose(request):
        data = await body(request)
        message, post, action = data.get("message"), data.get("post"), data.get("action")
        # The site tells apart an e621 and a Fur Affinity post with the same number; a page from before sends none.
        site = data["site"] if "site" in data else ANY_SITE
        if site not in (ANY_SITE, None, "furaffinity"):
            raise web.HTTPBadRequest(text="site must be null or furaffinity.")
        row = live.rows.get(message) if isinstance(message, int) else None
        found = next((m for m in row["matches"] if m["post"] == post
                      and (site is ANY_SITE or m.get("site") == site)), None) if row else None
        if action not in allowed or not found or found["state"] not in allowed[action]:
            raise web.HTTPBadRequest(text="That choice doesn't fit this match any more. Reload the page.")
        on_fa = found.get("site") == "furaffinity"
        if action == "done" and not on_fa:
            raise web.HTTPBadRequest(text="Only Fur Affinity posts can be marked done by hand.")
        if on_fa and fa_choice.locked():
            raise web.HTTPConflict(text="Finish or close the current Fur Affinity window first.")
        try:
            if on_fa and action in ("favorite", "undo"):
                async with fa_choice:
                    state = await furaffinity.browser_choice(post, action)
            elif action == "favorite":
                state = "favorited" if await live.e621.favorite(post) else "already"
            elif action == "undo":
                await live.e621.unfavorite(post)
                state = "undone"
            elif action == "done":  # favorited by hand on the site; nothing to ask Fur Affinity
                state = "already"
            else:
                state = "skipped"
        except furaffinity.Unavailable as error:
            raise web.HTTPServiceUnavailable(text=str(error))
        except (services.LimitReached, *services.FAILURES) as error:
            raise web.HTTPBadGateway(text=f"{'Fur Affinity' if on_fa else 'e621'} didn't take it: {error}")
        site = found.get("site")
        copies = live.copies(message, post, site)
        for copy in copies:  # the page shows them all as one card
            live.record_choice(copy, post, state, site=site)
        if action in ("favorite", "done", "skip"):
            await live.clear_done(copies)
        return web.json_response(live.state(live.seq - 1))

    async def telegram_image(request, cache, side):
        try:
            message = int(request.match_info["message"])
        except ValueError:
            raise web.HTTPNotFound()
        kept = storage.KEPT / f"{message}.jpg"
        try:
            if message not in cache and kept.exists():  # the message was deleted from Telegram after favoriting
                cache[message] = await pictures.preview_later(kept.read_bytes(), side, "JPEG")
            if message not in cache:
                found = await live.client.get_messages(live.chat, ids=message)
                video = bool(found) and pictures.is_video(found)
                if not found or not found.file or not ((found.file.mime_type or "").startswith("image/") or video):
                    raise web.HTTPNotFound()
                # A video shows the preview picture Telegram keeps for it.
                image = await found.download_media(bytes, thumb=-1) if video else await found.download_media(bytes)
                if not image:
                    raise web.HTTPNotFound()
                cache[message] = await pictures.preview_later(image, side, "JPEG")
        except services.FAILURES:  # Telegram refused it, or the picture is damaged
            raise web.HTTPNotFound(text="Telegram didn't send this picture.")
        return web.Response(body=cache[message], content_type="image/jpeg",
                            headers={"Cache-Control": "max-age=86400"})

    async def thumb(request):
        return await telegram_image(request, live.thumbs, 240)

    async def video(request):
        """A saved video or GIF, streamed from Telegram so the page can play it. A Range request gets only
        the part asked for, so the player can jump ahead."""
        try:
            number = int(request.match_info["message"])
        except ValueError:
            raise web.HTTPNotFound()
        try:
            found = await live.client.get_messages(live.chat, ids=number)
        except services.FAILURES:
            raise web.HTTPNotFound()
        if not found or not pictures.is_video(found):
            raise web.HTTPNotFound()
        size = found.file.size
        headers = {"Content-Type": found.file.mime_type or "video/mp4", "Accept-Ranges": "bytes"}
        try:
            start, stop, _ = request.http_range.indices(size)  # the whole file without a Range header
        except ValueError:
            start = stop = size  # a Range this program doesn't understand, such as several ranges
        if hdrs.RANGE in request.headers:
            if start >= stop:
                raise web.HTTPRequestRangeNotSatisfiable(headers={"Content-Range": f"bytes */{size}"})
            headers["Content-Range"] = f"bytes {start}-{stop - 1}/{size}"
        headers["Content-Length"] = str(stop - start)
        response = web.StreamResponse(status=206 if "Content-Range" in headers else 200, headers=headers)
        await response.prepare(request)
        left = stop - start
        try:
            async for chunk in live.client.iter_download(found.document, offset=start, file_size=size):
                await response.write(chunk[:left])
                left -= len(chunk[:left])
                if not left:
                    break
        except services.FAILURES:  # Telegram stopped sending, or the player was closed: the video just ends
            if request.transport:  # closed, or the player would wait forever for the size it was promised
                request.transport.close()
            return response
        await response.write_eof()
        return response

    async def full(request):
        return await telegram_image(request, live.full, FULL_SIDE)

    async def twitter_files(row):
        """([(file name, content)], why the Telegram copy was used or None) for one Twitter or Bluesky row.

        The first of the row's posts that still has pictures gives all of them in the original size.
        """
        problem = "the post is deleted or has no pictures"
        for found in row["tweets"]:
            tweet = links.tweet_id(found["url"])
            if not tweet:
                post = links.bsky_post(found["url"])
                try:
                    photos = await socials.bsky_photos(live.http, post)
                except (StopIteration, *services.FAILURES) as error:
                    problem = f"Bluesky could not be reached ({error or 'no server for the account'})"
                    continue
                if photos:
                    user = re.sub(r"[^\w-]", "_", post[0])
                    return [(f"{user}_{post[1]}_{number}{ext}", content)
                            for number, (ext, content) in enumerate(photos, 1)], None
                continue
            try:
                photos = await socials.tweet_photos(live.http, tweet, size="orig")
            except socials.TweetUnavailable:
                problem = "X refused the tweet (private or age-restricted)"
                continue
            except (services.LimitReached, *services.FAILURES) as error:
                problem = f"X could not be reached ({error})"
                continue
            if photos:
                user = PurePosixPath(urlsplit(found["url"]).path).parts[1]
                user = "tweet" if user == "i" else re.sub(r"[^\w-]", "_", user)
                return [(f"{user}_{tweet}_{number}{PurePosixPath(urlsplit(url).path).suffix or '.jpg'}", content)
                        for number, (url, content) in enumerate(photos, 1)], None
        message = await live.client.get_messages(live.chat, ids=row["message"])
        if not message or not message.file or not (message.file.mime_type or "").startswith("image/"):
            return [], f"{problem}, and Telegram no longer has the image"
        return [(f"telegram_{row['message']}{message.file.ext or '.jpg'}", await message.download_media(bytes))], problem

    async def miss_files(row):
        """([(file name, content)], why something is missing or None) for one row without a match: the
        pictures the check searched, from X in the original size or from Telegram."""
        files, problems = [], []
        for number, url in enumerate(row["images"], 1):
            if url.startswith("/thumb/"):
                message = await live.client.get_messages(live.chat, ids=row["message"])
                if message and message.file and ((message.file.mime_type or "").startswith("image/")
                                                 or pictures.is_video(message)):  # a video goes in whole
                    files.append((f"telegram_{row['message']}{message.file.ext or '.jpg'}",
                                  await message.download_media(bytes)))
                else:
                    problems.append("Telegram no longer has the image")
                continue
            if urlsplit(url).hostname != "pbs.twimg.com":
                problems.append(f"picture {number} is not on X")
                continue
            try:
                response = await live.http.get(url.replace("name=small", "name=orig"))
                response.raise_for_status()
            except services.FAILURES as error:
                problems.append(f"X could not send picture {number} ({error})")
                continue
            suffix = PurePosixPath(urlsplit(url).path).suffix or ".jpg"
            files.append((f"tweet_{row['message']}_{number}{suffix}", response.content))
        if not row["images"]:
            problems.append("the check had no picture to search")
        return files, "; ".join(problems) or None

    def downloaded_elsewhere(row):
        """A duplicate isn't downloaded: the same file is in an older message, or you deleted it from Telegram."""
        return bool(row.get("duplicate") and (row["duplicate"]["same"] or row.get("deleted")))

    selections = LimitedDict(20)  # id → the messages left out of a download; a list that long can't go in an address

    async def zip_selection(request):
        skip = (await body(request)).get("skip")
        if not isinstance(skip, list) or not all(isinstance(message, int) and not isinstance(message, bool)
                                                 for message in skip):
            raise web.HTTPBadRequest(text="skip must be a list of message numbers.")
        selection = secrets.token_urlsafe(8)
        selections[selection] = set(skip)
        return web.json_response({"selection": selection})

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
            out = Collected()
            names = set()
            problems = []
            downloaded = []
            with zipfile.ZipFile(out, "w") as archive:
                for row in rows:
                    try:
                        files, problem = await files_of(row)
                    except services.FAILURES as error:  # sent without it; the zip goes on with the others
                        files, problem = [], f"Telegram could not send it ({error})"
                    if files:
                        downloaded.append(row["message"])
                    if problem:
                        problems.append(f"Message #{row['message']}: {problem}.")
                    for file_name, content in files:
                        if file_name not in names:  # the same tweet can be saved in more than one message
                            names.add(file_name)
                            archive.writestr(file_name, content)
                            await response.write(out.take())
                if problems:
                    archive.writestr("not downloaded.txt", f"{heading}\n" + "\n".join(problems) + "\n")
            await response.write(out.take())
            await response.write_eof()
            if mark_downloaded:  # only after the whole zip was sent
                for message in downloaded:
                    live.record_downloaded(message)
            return response
        return send

    async def e621_preview(request):
        post = request.match_info["post"]
        if not post.isdigit():
            raise web.HTTPNotFound()
        if post not in live.previews:
            try:
                live.remember_previews([post], await live.e621.posts([post]))
            except (services.LimitReached, *services.FAILURES):
                raise web.HTTPServiceUnavailable(text="e621 isn't answering. Reload the page later.")
        urls = live.previews[post]
        if not urls:  # e621 leaves deleted posts out of its search
            raise web.HTTPNotFound(text="Deleted from e621")
        url = urls["large" if request.query.get("size") == "large" else "preview"]
        if not url:
            raise web.HTTPNotFound(text="e621 has no picture for this post")
        # Fetched here rather than redirected: e621's image servers refuse a picture another site's page asks for
        # without a Referer, and the page sends none (Fur Affinity needs that).
        try:
            response = await live.http.get(url)
            response.raise_for_status()
        except services.FAILURES:
            raise web.HTTPServiceUnavailable(text="e621 isn't answering. Reload the page later.")
        kind = response.headers.get("content-type", "image/jpeg").split(";")[0]
        return web.Response(body=response.content, content_type=kind, headers={"Cache-Control": "max-age=86400"})

    async def fluffle_thumb(request):
        """A Fluffle thumbnail, fetched here so the browser's blockers can't stop it. Only Fluffle's own host."""
        path = request.match_info["path"]
        if not re.fullmatch(r"[\w/.-]+", path) or ".." in path:
            raise web.HTTPNotFound()
        if path not in live.fluffle_thumbs:
            try:
                response = await live.http.get(f"https://content.fluffle.xyz/{path}")
                response.raise_for_status()
            except services.FAILURES:
                raise web.HTTPNotFound()
            live.fluffle_thumbs[path] = (response.content, response.headers.get("content-type", "image/jpeg"))
        body, kind = live.fluffle_thumbs[path]
        return web.Response(body=body, content_type=kind.split(";")[0], headers={"Cache-Control": "max-age=86400"})

    async def fa_image(request):
        post = request.match_info["post"]
        if not post.isdigit():
            raise web.HTTPNotFound()
        if not live.fa:
            raise web.HTTPNotFound(text="No Fur Affinity login. Log in there, then restart this program.")
        if post not in live.fa_images:
            async with fa_image_turn:  # one page at a time; those waiting see a failure at once
                if time.monotonic() < live.fa_images_down_until:
                    raise web.HTTPServiceUnavailable(text=FA_IMAGE_DOWN)
                if post not in live.fa_images:
                    try:
                        live.fa_images[post] = await live.fa.image_url(post)
                    except (furaffinity.Unavailable, *services.FAILURES):
                        live.fa_images_down_until = time.monotonic() + FA_IMAGE_PAUSE
                        raise web.HTTPServiceUnavailable(text=FA_IMAGE_DOWN)
        if not live.fa_images[post]:
            raise web.HTTPNotFound(text="Fur Affinity has no picture for this submission")
        raise web.HTTPFound(live.fa_images[post])

    def step(action):
        async def handler(request):
            data = await body(request)
            try:
                await action(data)
            except HubError as error:
                raise web.HTTPBadRequest(text=str(error)) from error
            return web.json_response(hub.state())
        return handler

    async def hub_state(_):
        return web.json_response(hub.state())

    async def hub_chats(_):
        try:
            return web.json_response(await hub.chats())
        except (AttributeError, OSError) as error:  # not signed in, or Telegram out of reach
            raise web.HTTPConflict(text="Sign in to Telegram first.") from error

    async def start_over(_):
        hub.start_over()
        return web.json_response(hub.state())

    async def retry(_):
        await hub.retry()
        return web.json_response(hub.state())

    async def log_out(_):
        await hub.log_out()
        return web.json_response(hub.state())

    app = web.Application(middlewares=[guard])
    if hub:
        app.router.add_get("/api/hub", hub_state)
        app.router.add_get("/api/hub/chats", hub_chats)
        app.router.add_get("/api/hub/colors", lambda _: web.json_response(kde_colors()))
        app.router.add_post("/api/hub/keys", step(lambda d: hub.save_keys(
            d.get("api_id", ""), d.get("api_hash", ""), d.get("e621_user", ""), d.get("e621_key", ""),
            d.get("saucenao_key", ""))))
        app.router.add_post("/api/hub/phone", step(lambda d: hub.send_phone(str(d.get("phone", "")))))
        app.router.add_post("/api/hub/code", step(lambda d: hub.send_code(str(d.get("code", "")))))
        app.router.add_post("/api/hub/password", step(lambda d: hub.send_password(str(d.get("password", "")))))
        app.router.add_post("/api/hub/choose", step(lambda d: hub.choose(d.get("ids") or [], d.get("delete_after") is True, d.get("delete_skipped") is True)))
        app.router.add_post("/api/hub/activate", step(lambda d: hub.activate(d.get("id"))))
        app.router.add_post("/api/hub/restart", start_over)
        app.router.add_post("/api/hub/retry", retry)
        app.router.add_post("/api/hub/logout", log_out)
    app.router.add_get("/", index)
    app.router.add_get("/fa-autofav.user.js", userscript)
    app.router.add_get("/api/state", state)
    app.router.add_get("/api/find", find)
    app.router.add_post("/api/start", start)
    app.router.add_post("/api/stop", stop)
    app.router.add_post("/api/choose", choose)
    app.router.add_post("/api/open-fa", open_fa)
    app.router.add_post("/api/zip-selection", zip_selection)
    app.router.add_post("/api/fa-done", fa_done)
    app.router.add_post("/api/delete-duplicate", delete_duplicate)
    app.router.add_post("/api/show-in-telegram", show_in_telegram)
    app.router.add_get(r"/thumb/{message}", thumb)
    app.router.add_get(r"/full/{message}", full)
    app.router.add_get(r"/video/{message}", video)
    app.router.add_get(r"/e621/{post}", e621_preview)
    app.router.add_get(r"/fa/{post}", fa_image)
    app.router.add_get(r"/fluffle/{path:.+}", fluffle_thumb)
    app.router.add_get("/twitter.zip", zip_of("twitter", "twitter.zip", twitter_files,
                                              "Not downloaded from X or Bluesky:"))
    app.router.add_get("/no-match.zip", zip_of("no_match", "no-match.zip", miss_files, "Not downloaded:", mark_downloaded=True))
    if (DIST / "assets").exists():
        app.router.add_static("/assets", DIST / "assets")
    return app


def open_live(client, http, config, chat, name):
    global POINTER
    POINTER = storage.RESULTS.with_name(POINTER.name)  # the chat's own folder, or this one for Saved Messages
    return Live(client, http, config, chat, name)


async def serve(http, open_browser=True, port=None):
    port = port or PORT
    hub = Hub(http, open_live)
    try:
        await hub.load()
    except HubError as error:  # a settings file that can't be read: the page says so
        print(error)
    requests = set()

    @web.middleware
    async def track(request, handler):
        task = asyncio.current_task()
        requests.add(task)
        try:
            return await handler(request)
        finally:
            requests.discard(task)

    app = make_app(Current(hub), secrets.token_urlsafe(24), port, hub)
    app.middlewares.append(track)
    # Open requests get one second to finish on quit; picture previews can queue far longer behind e621's limit.
    runner = web.AppRunner(app, shutdown_timeout=1)
    await runner.setup()
    await web.TCPSite(runner, HOST, port).start()
    url = f"http://{HOST}:{port}"
    print(f"Live page: {url}  (press Ctrl+C here to quit)", flush=True)
    if open_browser:
        webbrowser.open(url)
    # Ctrl+C ends the wait instead of interrupting the loop, so a second press can't cut the shutdown short.
    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    try:
        loop.add_signal_handler(signal.SIGINT, stop.set)
        loop.add_signal_handler(signal.SIGTERM, stop.set)  # the installed app ends the program this way
    except NotImplementedError:  # Windows has no loop signal handlers; a plain one hands the press to the loop
        signal.signal(signal.SIGINT, lambda *_: loop.call_soon_threadsafe(stop.set))
    try:
        await stop.wait()
        print("Stopping…")
    finally:
        # Cancelled here before aiohttp's own shutdown: aiohttp 3.14 crashes when a request ends right
        # as that shutdown's wait runs out.
        for task in requests:
            task.cancel()
        await asyncio.gather(*requests, return_exceptions=True)
        await hub.close()
        await runner.cleanup()
    print("Stopped.")
