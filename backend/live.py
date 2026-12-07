"""The board of one chat: every card the page shows, the choices made on them, and the messages they delete."""
import json
import webbrowser

import furaffinity
import pictures
import storage
from autofavorite import AutoFavorite
from checks import DEFAULT_WORKERS
from duplicates import DuplicateLinks
from e621 import E621Account
from jobs import Jobs
from outcomes import auto_rule, done_with, outcome_of, settle_missed, waits
from searches import SauceNAO
from services import FAILURES

# A choice saved before choices named their site (None for e621): it applies to the post on any site.
ANY_SITE = object()
DELETED_NOTE = "Deleted from Telegram after favoriting or skipping"
FIRST_PAGE = 500  # rows the page gets when it opens; older ones stay in results.jsonl
THUMB_CACHE = 3000
FULL_CACHE = 20
COUNTED = ("favorited", "would_favorite", "already", "no_match", "failed", "skipped", "undone", "twitter",
           "downloaded", "gone")


def cause(error):
    """The error worth showing: a task group's own error only says how many it holds, so the first one inside."""
    while isinstance(error, BaseExceptionGroup) and error.exceptions:
        error = error.exceptions[0]
    return error


def lost_telegram(error):
    """Whether Telegram stopped answering: Telethon gives up after its retries with this ValueError."""
    return isinstance(error, ConnectionError) or (isinstance(error, ValueError)
                                                  and str(error).startswith("Request was unsuccessful"))


class LimitedDict(dict):
    """Forgets the oldest entries past `size`, so thumbnails can't fill the memory."""

    def __init__(self, size):
        super().__init__()
        self.size = size

    def __setitem__(self, key, value):
        super().__setitem__(key, value)
        if len(self) > self.size:
            del self[next(iter(self))]


def listed_matches(row):
    """(site, post, state) of the row's matches the page lists. A card whose picture is already favorited through
    another match isn't listed in To review."""
    for found in row["matches"]:
        if found["state"] == "would_favorite" and (row["outcome"] != "would_favorite"
                                                   or not waits(found, row["matches"])):
            continue
        yield found.get("site"), found["post"], found["state"]


class Live(DuplicateLinks, Jobs):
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
        # The reply that "Show in Telegram" left in the chat, kept in the chat's own folder.
        self.pointer = storage.RESULTS.with_name("telegram-pointer.txt")
        self.delete_after = bool(config.get("delete_after_favorite"))
        # Before this was a separate choice, deleting also covered skipped pictures.
        self.delete_skipped = bool(config.get("delete_after_skip", self.delete_after))
        self.e621 = E621Account(http, config)
        try:
            self.fa, self.fa_off = furaffinity.Account(http, furaffinity.browser_login()), None
        except furaffinity.Unavailable as error:
            self.fa, self.fa_off = None, str(error)
        self.fa_images = LimitedDict(THUMB_CACHE)
        self.fluffle_thumbs = LimitedDict(THUMB_CACHE)
        self.sauce = SauceNAO(config.get("saucenao_api_key"))
        self.thumbs = LimitedDict(THUMB_CACHE)
        self.full = LimitedDict(FULL_CACHE)
        self.notices = []  # before the files are read, since a damaged line in them is reported here
        self.previews = {}
        self.load_previews()
        self.rows = {}
        self.forget_duplicates()
        self.opened = set()  # Fur Affinity posts already opened in the browser, so the next press opens new ones
        self.refused = {}  # (site, post) → "skipped" or "undone", so a later find of it isn't favorited
        self.seq = 0
        self.task = None  # a check of messages or misses
        self.auto_task = None  # auto-favoriting the waiting matches; runs beside a check
        self.workers = DEFAULT_WORKERS
        self.total = None
        self.done = None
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
        storage.append_rows(({"post": post, "urls": self.previews[post]} for post in new), storage.PREVIEWS)

    def load_history(self):
        if not storage.RESULTS.exists():
            return
        for line in storage.RESULTS.read_text(encoding="utf-8").splitlines():
            try:
                row = json.loads(line)
            except ValueError:
                self.notice(f"Skipped a damaged line in {storage.RESULTS.name}")
                continue
            self.load_row(row)

    def load_row(self, row):
        if choice := storage.choice_of(row):
            self.set_state(choice["message"], choice["post"], choice["state"], choice.get("auto", False),
                           choice["site"] if "site" in choice else ANY_SITE)
        elif row.get("downloaded"):
            self.set_downloaded(row["message"])
        elif row.get("gifs_marked"):
            self.gifs_marked = True
        elif "matches" in row:  # a whole card, which can carry "deleted" and "gif" too
            self.put(row)
        else:
            self.load_mark(row)

    def load_mark(self, row):
        """A line that marks a card from before as deleted, as a GIF, or with its looks."""
        if row.get("deleted"):
            self.set_deleted(row["message"])
        elif row.get("gif"):
            self.set_gif(row["message"])
        elif "looks" in row:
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
        settle_missed(row)
        if row.get("matches"):  # recomputed, so saved rows follow the current outcome rules
            row["outcome"] = outcome_of(row["matches"], row.get("tweets", ()))
        self.rows[row["message"]] = row
        self.link_duplicates(row)

    def report(self, row):
        self.put(row)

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
                self.set_match_state(found, state, auto)
        row["outcome"] = outcome_of(row["matches"], row.get("tweets", ()))
        self.put(row)

    def set_match_state(self, found, state, auto):
        found["state"] = state
        if state in ("skipped", "undone"):
            self.refused[found.get("site"), found["post"]] = state
        else:
            self.refused.pop((found.get("site"), found["post"]), None)
        found.pop("auto", None)
        if auto:
            found["auto"] = True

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

    def record_downloaded(self, message):
        storage.append_rows([{"message": message, "downloaded": True}])
        self.set_downloaded(message)

    def record_choice(self, message, post, state, auto=False, site=None):
        storage.append_rows([{"message": message, "post": post, "site": site, "state": state,
                              **({"auto": True} if auto else {})}])
        self.set_state(message, post, state, auto, site)

    def match_state(self, message, post, site=None):
        """The state of the message's match for this post on this site (None for e621)."""
        return next((found["state"] for found in self.rows[message]["matches"]
                     if found["post"] == post and found.get("site") == site), None)

    def copies(self, message, post, site=None):
        """The messages, this one included, holding a match for the same post on the same site."""
        return [other for other, row in self.rows.items()
                if any(found["post"] == post and found.get("site") == site for found in row["matches"])]

    async def auto_favorite(self, everything=False):
        """Favorites the waiting matches that the automatic rule allows; `everything` favorites all of them."""
        await AutoFavorite(self, everything).run()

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
            if not row or row.get("deleted") or not done_with(row["matches"], row.get("missed", 0), self.delete_skipped):
                continue
            try:
                await self.delete_message(message)
            except FAILURES as error:
                self.notice(f"Message #{message} stays in Telegram: {error}")

    def leftover(self):
        """Messages already checked whose pictures are all in your favorites but that are still in Telegram."""
        if not self.delete_after:
            return []
        return [message for message, row in self.rows.items()
                if not row.get("deleted") and done_with(row["matches"], row.get("missed", 0), self.delete_skipped)]

    async def show_in_telegram(self, message):
        """Replies to a saved message in its own chat, so tapping the quote in Telegram jumps to it.
        The previous reply is deleted first, so they don't pile up."""
        if not await self.client.get_messages(self.chat, ids=message):
            raise LookupError(f"Telegram no longer has message {message}")
        try:
            previous = int(self.pointer.read_text(encoding="utf-8"))
        except (OSError, ValueError):  # no reply yet, or a damaged file: it is written again below
            previous = None
        if previous:
            try:
                await self.client.delete_messages(self.chat, [previous])
            except FAILURES as error:  # already deleted by hand, for example; the new reply still goes out
                storage.log(f"The previous reply to Show in Telegram stays in {self.chat_name}: {error}")
        sent = await self.client.send_message(self.chat, "↑ found with Telegram Like bot", reply_to=message)
        self.pointer.write_text(f"{sent.id}\n", encoding="utf-8")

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
        posts = list(dict.fromkeys(found["post"] for row in self.rows.values() for found in row["matches"]
                                   if found.get("site") == "furaffinity" and waits(found, row["matches"])
                                   and found["post"] not in self.opened))
        for post in posts[:count]:
            webbrowser.open_new_tab(f"{furaffinity.SITE}/view/{post}/{suffix}")
            self.opened.add(post)
        return min(count, len(posts)), max(0, len(posts) - count)

    def notice(self, text):
        self.notices = (self.notices + [text])[-5:]
        storage.log(text)

    def counts(self):
        counts = dict.fromkeys(COUNTED, 0)
        counted = set()  # a post saved in several messages is one card, so it counts once
        for row in self.rows.values():
            if row["outcome"] == "twitter" and row["tweets"][0]["url"] not in counted:
                counted.add(row["tweets"][0]["url"])
                counts["twitter"] += 1
            elif row["outcome"] in ("failed", "no_match", "downloaded"):
                counts[row["outcome"]] += 1
            for key in listed_matches(row):
                if key not in counted:
                    counted.add(key)
                    counts[key[2]] += 1
        return counts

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

    def changed_rows(self, after):
        changed = sorted((row for row in self.rows.values() if row["seq"] > after), key=lambda row: row["seq"])
        if after != 0:
            return changed
        # Matches still waiting for a choice and the rows of the zip tabs always come along, however
        # old, so the page can review all of them and pick what goes into each download.
        waiting = [row for row in changed[:-FIRST_PAGE]
                   if row["outcome"] in ("would_favorite", "twitter", "no_match", "downloaded")]
        return waiting + changed[-FIRST_PAGE:]

    def state(self, after):
        return {
            "chat": self.chat_name,
            "running": bool(self.task and not self.task.done()),
            "auto_running": bool(self.auto_task and not self.auto_task.done()),
            "workers": self.workers,
            "total": self.total, "done": self.done, "position": storage.read_position(),
            "sauce": {"remaining": self.sauce.remaining, "off": self.sauce.off},
            "counts": self.counts(), "notices": self.notices, "to_clear": len(self.leftover()),
            "auto_rule": auto_rule(), "job": self.job if self.task and not self.task.done() else None,
            "nuking": bool(self.auto_task and not self.auto_task.done() and self.nuking),
            "seq": self.seq, "rows": self.changed_rows(after), "history": len(self.rows),
        }
