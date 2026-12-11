"""The board of one chat: every card the page shows, the choices made on them, and the messages they delete."""
import asyncio
import json
import time
import webbrowser

import bluesky
import furaffinity
import pictures
import storage
from autofavorite import AutoFavorite
from checks import DEFAULT_WORKERS
from duplicates import DuplicateLinks
from e621 import E621Account
from jobs import Jobs
from outcomes import auto_match, auto_rule, done_with, mark_wrong, outcome_of, settle_missed, waits
from searches import SauceNAO
from services import FAILURES
from tweet_likes import TweetLikes

# A choice saved before choices named their site (None for e621): it applies to the post on any site.
ANY_SITE = object()
DELETED_NOTE = "Deleted from Telegram after favoriting or skipping"
FIRST_PAGE = 500  # rows the page gets when it opens; a tab asks for the rest of its own (see /api/rows)
THUMB_CACHE = 3000
FULL_CACHE = 20
FA_TABS = 10  # Fur Affinity tabs open at once while the browser favorites the posts you picked
FA_TAB_WAIT = 120  # seconds after which a tab that never reported gives its place to the next post
COUNTED = ("favorited", "would_favorite", "already", "no_match", "failed", "skipped", "undone", "kept", "twitter",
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


# The page's tab for each outcome (Filter in web/src/view.ts). A miss you said isn't your picture has its own.
TAB_OF = {"would_favorite": "would_favorite", "no_match": "manual", "twitter": "manual", "failed": "failed",
          "favorited": "favorites", "already": "favorites", "skipped": "skipped", "kept": "kept",
          "downloaded": "downloaded", "undone": "undone"}


def card_of(row):
    """What the row found; rows that found the same post, or the same tweet, show as one card (findOf in api.ts)."""
    if row["matches"]:
        found = next((found for found in row["matches"] if found.get("site") != "furaffinity"), row["matches"][0])
        return f"{found.get('site') or 'e621'}:{found['post']}"
    return row["tweets"][0]["url"] if row.get("tweets") else f"message:{row['message']}"


def cards(rows):
    """How many cards All and each tab show."""
    seen = {}
    for row in rows:
        tab = TAB_OF.get(row["outcome"])
        if tab == "manual" and any(found.get("wrong") for found in row["matches"]):
            tab = "not_mine"
        for name in ("all", tab) if tab else ("all",):
            seen.setdefault(name, set()).add(card_of(row))
    return {name: len(found) for name, found in seen.items()}


def listed_matches(row):
    """(site, post, state) of the row's matches the page lists. A card whose picture is already favorited through
    another match isn't listed in To review."""
    for found in row["matches"]:
        if found.get("wrong") or (found["state"] == "would_favorite" and (row["outcome"] != "would_favorite"
                                                                          or not waits(found, row["matches"]))):
            continue
        yield found.get("site"), found["post"], found["state"]


class Live(DuplicateLinks, TweetLikes, Jobs):
    """Everything the page can see. Each row change gets a new sequence number, so the page only
    asks for what changed since its last look."""

    fa_images_down_until = 0.0  # time.monotonic() before which /fa/ answers at once that Fur Affinity is down
    # Counts the choices made, in the order results.jsonl keeps them: a card's "chosen" is the count at its last one,
    # so the page can put the latest choices first, the older ones too. A check that favorites a card, or finds it
    # already favorited or skipped, counts as a choice too.
    choices = 0

    chat, chat_name, delete_after, delete_skipped = "me", "Saved Messages", False, False
    totals = None  # (what they were counted from, counts, messages to clear): see totals_now()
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
        self.bluesky = bluesky.account_from(http, config)
        self.forget_likes()
        try:
            self.fa, self.fa_off = furaffinity.Account(http, furaffinity.browser_login()), None
        except furaffinity.Unavailable as error:
            self.fa, self.fa_off = None, str(error)
        self.fa_images = LimitedDict(THUMB_CACHE)
        self.fluffle_thumbs = LimitedDict(THUMB_CACHE)
        self.sauce = SauceNAO(config.get("saucenao_api_key"))
        self.thumbs = LimitedDict(THUMB_CACHE)
        self.full = LimitedDict(FULL_CACHE)
        # e621's pictures already fetched, so showing one again doesn't wait for e621: many small, few large.
        self.e621_small, self.e621_large = LimitedDict(THUMB_CACHE), LimitedDict(FULL_CACHE)
        # The last pictures read from Telegram as they are, so a card's small and large copies come from one download,
        # and the reads under way, so two requests for one picture share it.
        self.sent_pictures, self.reading_pictures = LimitedDict(FULL_CACHE), {}
        self.notices = []  # before the files are read, since a damaged line in them is reported here
        self.previews = {}
        self.load_previews()
        self.rows = {}
        self.forget_duplicates()
        self.opened = set()  # Fur Affinity posts already opened in the browser, so the next press opens new ones
        self.fa_queue = []  # Fur Affinity posts you picked on the page, waiting for a tab
        self.fa_tabs = {}  # post → time.monotonic() its tab opened, until the browser script reports it
        self.fa_suffix = ""
        self.background = set()  # tasks the page doesn't wait for, kept so they aren't collected half-way
        self.refused = {}  # (site, post) → "skipped" or "undone", so a later find of it isn't favorited
        self.wrong = {}  # (message, site, post) → True for a match you said isn't your picture, False for one you said is
        self.seq = 0
        self.task = None  # a check of messages or misses
        self.auto_task = None  # auto-favoriting the waiting matches; runs beside a check
        self.workers = DEFAULT_WORKERS
        self.total = None
        self.done = None
        if self.fa_off:
            self.notice(f"Fur Affinity automatic favorites are off: {self.fa_off}")
        self.load_history()

    def refresh_fa(self):
        """Looks for a Fur Affinity login again, such as one just made in the program's own window."""
        try:
            self.fa, self.fa_off = furaffinity.Account(self.http, furaffinity.browser_login()), None
        except furaffinity.Unavailable as error:
            self.fa, self.fa_off = None, str(error)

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
            self.number_decided(row)
            self.put(row)
        else:
            self.load_mark(row)

    def load_mark(self, row):
        """A line that marks a card from before as deleted, as a GIF, with its looks, or as another picture than
        a look-alike, or the same one."""
        if row.get("deleted"):
            self.set_deleted(row["message"])
        elif row.get("gif"):
            self.set_gif(row["message"])
        elif "looks" in row:
            self.set_looks(row["message"], row.get("file"), row["looks"])
        elif "different" in row:
            self.set_different(row["message"], row["different"])
        elif "same_as" in row:
            self.set_same(row["message"], row["same_as"])
        elif "kept" in row:
            self.set_kept(row["message"], row["kept"])
        elif "wrong" in row:
            self.set_wrong(row["message"], row["post"], row.get("site"), row["wrong"])
        elif "tweet" in row:
            self.set_like(row["message"], row["tweet"], row["like"])
        else:
            self.put(row)

    def put(self, row):
        if (before := self.rows.get(row["message"])) and "chosen" in before:
            row.setdefault("chosen", before["chosen"])  # a new check of the message keeps when it was chosen
        self.seq += 1
        row["seq"] = self.seq
        if any(found.get("site") == "furaffinity" and found["via"] == "link" for found in row.get("matches", ())):
            # Older checks also searched the preview of a Fur Affinity link, which is often its logo.
            row["matches"] = [found for found in row["matches"]
                              if found.get("site") != "furaffinity" or found["via"] == "link"]
        settle_missed(row)
        self.apply_likes(row)
        for found in row.get("matches", ()):
            if (key := (row["message"], found.get("site"), found["post"])) in self.wrong:  # a new check finds it again
                mark_wrong(found, self.wrong[key])
            found.pop("probable", None)
            if not auto_match(found):  # tells the page that a favorite of it waits for your yes
                found["probable"] = True
        if row.get("matches"):  # recomputed, so saved rows follow the current outcome rules
            row["outcome"] = outcome_of(row["matches"], row.get("tweets", ()))
        before = self.rows.get(row["message"])
        if before is not None and before is not row and "kept" not in row and before.get("kept"):
            row["kept"] = True  # checked again: it stays kept
        if row.get("kept"):  # shown in its own tab; its own outcome comes back when it is put back
            if row["outcome"] != "kept":
                row["kept_from"] = row["outcome"]
            row["outcome"] = "kept"
        self.rows[row["message"]] = row
        self.link_duplicates(row)

    def report(self, row):
        self.number_decided(row)
        self.put(row)

    def number_decided(self, row):
        """Gives a card the check decided, such as one it favorited, its place among the choices, unless the message
        already has one. A number saved in results.jsonl counted another run, so it is never used."""
        row.pop("chosen", None)
        if "chosen" in self.rows.get(row["message"], {}):
            return
        if any(found.get("state", "would_favorite") != "would_favorite" for found in row.get("matches", ())):
            self.choices += 1
            row["chosen"] = self.choices

    def set_looks(self, message, file, looks):
        row = self.rows.get(message)
        if row and "looks" not in row:
            row["file"], row["looks"] = file, looks
            self.put(row)

    def record_different(self, message, other):
        """Saves that two look-alikes are other pictures, and unlinks them."""
        storage.append_rows([{"message": message, "different": other}])
        self.set_different(message, other)

    def record_same(self, message, other):
        """Saves that a look-alike is the same picture as the older card, which it then goes with."""
        storage.append_rows([{"message": message, "same_as": other}])
        self.set_same(message, other)

    def finished(self, row):
        """Whether a card's message is no longer needed in Telegram: its pictures are all in your favorites (or
        skipped, when the chat choice says so), or you called it the same picture as an older card that is."""
        if done_with(row["matches"], row.get("missed", 0), self.delete_skipped):
            return True
        duplicate = row.get("duplicate") or {}
        older = self.rows.get(duplicate["of"]) if duplicate.get("checked") else None
        return bool(older) and done_with(older["matches"], older.get("missed", 0), self.delete_skipped)

    def set_state(self, message, post, state, auto=False, site=ANY_SITE):
        row = self.rows.get(message)
        if not row:
            return
        chosen = [found for found in row["matches"]
                  if found["post"] == post and (site is ANY_SITE or found.get("site") == site)]
        for found in chosen:
            self.set_match_state(found, state, auto)
        if chosen:
            self.choices += 1
            row["chosen"] = self.choices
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

    def set_kept(self, message, kept):
        row = self.rows.get(message)
        if not row or bool(row.get("kept")) == kept:
            return
        row["kept"] = kept
        if not kept:
            row["outcome"] = row.pop("kept_from", row["outcome"])
        self.put(row)

    def record_kept(self, message, kept):
        """Keeps a card in Telegram, or puts it back, with the other messages it shows as one card."""
        row = self.rows[message]
        messages = {message, *(other for found in row["matches"]
                               for other in self.copies(message, found["post"], found.get("site")))}
        storage.append_rows([{"message": number, "kept": kept} for number in sorted(messages)])
        for number in messages:
            self.set_kept(number, kept)

    def set_wrong(self, message, post, site, wrong):
        """Marks the message's match for the post on the site as not your picture, or as your picture."""
        self.wrong[message, site, post] = wrong
        row = self.rows.get(message)
        if not row:
            return
        for found in row["matches"]:
            if found["post"] == post and found.get("site") == site:
                mark_wrong(found, wrong)
        self.put(row)

    def record_wrong(self, message, post, site, wrong):
        """Says the match isn't your picture (or is), for every message the card stands for. One that isn't never
        counts as in your favorites: it isn't favorited by itself and its message stays in Telegram. One that is
        counts even below the automatic rule's similarity, so once in your favorites its message can go."""
        messages = self.copies(message, post, site)
        storage.append_rows([{"message": number, "post": post, "site": site, "wrong": wrong} for number in messages])
        for number in messages:
            self.set_wrong(number, post, site, wrong)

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
        """Deletes a message from Telegram; its card keeps a copy of the picture. A kept card's message stays."""
        if self.rows.get(message, {}).get("kept"):
            return
        await pictures.clear_message(self.client, self.chat, message)
        storage.record_deleted(message)
        self.set_deleted(message)

    async def clear_done(self, messages):
        """Deletes from Telegram the messages whose pictures are now all in your favorites (or skipped, when
        the chat choice says so), and the look-alikes you called the same as them."""
        if not self.delete_after:
            return
        # The look-alikes you called the same as one of these go with it.
        followers = [other for other, row in self.rows.items()
                     if (row.get("duplicate") or {}).get("checked") and row["duplicate"]["of"] in messages]
        for message in [*messages, *followers]:
            row = self.rows.get(message)
            if not row or row.get("deleted") or row.get("kept") or not self.finished(row):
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
                if not row.get("deleted") and not row.get("kept") and self.finished(row)]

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
        sent = await self.client.send_message(self.chat, "↑ found with Merge all like", reply_to=message)
        self.pointer.write_text(f"{sent.id}\n", encoding="utf-8")

    def mark_fa_done(self, post, state="already"):
        """A Fur Affinity post was favorited ("already"), skipped ("skipped") or found deleted ("gone") in the
        browser: every card of it waiting for you takes that state, and so does a skipped one now favorited, or a
        favorite you removed there. Returns the messages that changed."""
        before = {"already": ("would_favorite", "skipped"), "skipped": ("would_favorite", "already"),
                  "gone": ("would_favorite",)}[state]
        self.fa_tabs.pop(post, None)
        self.fill_fa_tabs()
        changed = []
        for message, row in list(self.rows.items()):
            for found in row["matches"]:
                if found.get("site") == "furaffinity" and found["post"] == post and found["state"] in before:
                    self.record_choice(message, post, state, site="furaffinity")
                    changed.append(message)
        return changed

    def favorite_on_fa(self, posts, suffix):
        """Queues the Fur Affinity posts you picked: the browser opens FA_TABS of them at a time, each address
        ending in `suffix`, and its script favorites them. Returns how many were added."""
        waiting = {found["post"] for row in self.rows.values() if not row.get("kept") for found in row["matches"]
                   if found.get("site") == "furaffinity" and waits(found, row["matches"])}
        new = [post for post in dict.fromkeys(posts)
               if post in waiting and post not in self.fa_queue and post not in self.fa_tabs]
        self.fa_queue += new
        self.fa_suffix = suffix
        self.fill_fa_tabs()
        return len(new)

    def fill_fa_tabs(self, now=None):
        """Opens queued posts while fewer than FA_TABS tabs wait for their script. A tab silent for FA_TAB_WAIT
        seconds (closed, or stuck on a check) gives its place up."""
        now = time.monotonic() if now is None else now
        for post, opened in list(self.fa_tabs.items()):
            if now - opened > FA_TAB_WAIT:
                del self.fa_tabs[post]
        while self.fa_queue and len(self.fa_tabs) < FA_TABS:
            post = self.fa_queue.pop(0)
            webbrowser.open_new_tab(f"{furaffinity.SITE}/view/{post}/{self.fa_suffix}")
            self.fa_tabs[post] = now
            self.opened.add(post)

    def stop_fa(self):
        """Forgets the picked posts not opened yet; the open tabs still report what they do."""
        self.fa_queue.clear()
        self.fa_tabs.clear()

    def later(self, job):
        """Runs a coroutine without making the page wait for it."""
        task = asyncio.ensure_future(job)
        self.background.add(task)
        task.add_done_callback(self.background.discard)

        def report(done):
            if not done.cancelled() and done.exception():
                self.notice(f"Removing messages from Telegram stopped: {done.exception()}")
                storage.log_error(done.exception())
        task.add_done_callback(report)

    def open_on_fa(self, count, suffix=""):
        """Opens up to `count` waiting Fur Affinity posts, oldest first, in the browser, each address ending in
        `suffix`. Returns (opened, left)."""
        posts = list(dict.fromkeys(found["post"] for row in self.rows.values() if not row.get("kept")
                                   for found in row["matches"]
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
            if row.get("kept"):
                counts["kept"] += 1
            elif row["outcome"] == "twitter" and row["tweets"][0]["url"] not in counted:
                counted.add(row["tweets"][0]["url"])
                counts["twitter"] += 1
            elif row["outcome"] in ("failed", "no_match", "downloaded"):
                counts[row["outcome"]] += 1
            for key in () if row.get("kept") else listed_matches(row):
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
        goes on; for any other error the traceback goes to log.txt and the terminal too."""
        reason = cause(error)
        if lost_telegram(reason):
            self.notice(f"{text}: Telegram stopped answering ({reason}). Try again in a moment; "
                        "it goes on from where it stopped.")
            return
        self.notice(f"{text} with an error: {reason}")
        storage.log_error(error)

    def totals_now(self):
        """counts(), the cards in each tab and how many messages leftover() finds, counted again only when a row
        changed: every change moves `seq`. The page asks every few seconds, and counting tens of thousands of rows
        each time was most of its wait."""
        made_from = (self.seq, len(self.rows), self.delete_after, self.delete_skipped)
        if not self.totals or self.totals[0] != made_from:
            self.totals = (made_from, self.counts(), cards(self.rows.values()), len(self.leftover()))
        return self.totals[1:]

    def changed_rows(self, after):
        if after and after >= self.seq:  # nothing changed: the usual answer, so it skips going through every row
            return []
        changed = sorted((row for row in self.rows.values() if row["seq"] > after), key=lambda row: row["seq"])
        # The page opens on the newest rows only: with tens of thousands of messages, every waiting match and miss
        # made megabytes the page had to read before it showed anything.
        return changed if after != 0 else changed[-FIRST_PAGE:]

    def state(self, after):
        counts, tabs, to_clear = self.totals_now()
        return {
            "chat": self.chat_name,
            "running": bool(self.task and not self.task.done()),
            "auto_running": bool(self.auto_task and not self.auto_task.done()),
            "workers": self.workers,
            "total": self.total, "done": self.done, "position": storage.read_position(),
            "sauce": {"remaining": self.sauce.remaining, "off": self.sauce.off},
            "counts": counts, "cards": tabs, "notices": self.notices, "to_clear": to_clear,
            "auto_rule": auto_rule(), "job": self.job if self.task and not self.task.done() else None,
            "nuking": bool(self.auto_task and not self.auto_task.done() and self.nuking),
            "seq": self.seq, "rows": self.changed_rows(after), "history": len(self.rows),
            "fa_left": len(self.fa_queue) + len(self.fa_tabs), "bluesky": bool(self.bluesky),
        }
