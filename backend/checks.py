"""A check: every message looked up, its matches decided, and the progress kept so the next check goes on."""
import asyncio
import os
import sys
from collections import Counter, deque

import outcomes
import storage
from e621 import E621, E621Account
from furaffinity import SITE as FA_SITE
from furaffinity import Unavailable
from lookup import look_up
from outcomes import (
    auto_match,
    check_already,
    decided_again,
    done_with,
    fa_liked,
    in_e621_favorites,
    mark_wrong,
    outcome_of,
)
from searches import SauceNAO
from services import FAILURES, LimitReached
from storage import DEFAULT

DEFAULT_WORKERS = 4
WORDS = {"favorited": "favorited", "would_favorite": "would favorite", "already": "already in favorites",
         "skipped": "skipped before, left alone", "undone": "undone before, left alone",
         "gone": "no longer on the site"}


def print_result(result):
    number = result["message"]
    if result["outcome"] == "failed":
        print(f"message {number}: failed, will retry next run ({result['error']})", file=sys.stderr)
        return
    for found in result["matches"]:
        probable = "" if found["trusted"] else " (probable, check it)"
        on_fa = found.get("site") == "furaffinity"
        url = f"{FA_SITE}/view/{found['post']}/" if on_fa else f"{E621}/posts/{found['post']}"
        print(f"message {number}: {WORDS[found['state']]} {url}{probable}")
    if result["missed"]:
        print(f"message {number}: {result['missed']} without a trusted e621 match")
    for note in result["notes"]:
        print(f"message {number}: {note}")


class Progress:
    """Which messages are finished: seen.txt lists each one, and position.txt the newest with every older one
    finished too, so the next check starts after it."""

    def __init__(self, seen_path, position_path, remember):
        self.seen_path = storage.SEEN if seen_path is DEFAULT else seen_path
        self.position_path = storage.POSITION if position_path is DEFAULT else position_path
        self.remember = remember
        exists = self.seen_path and self.seen_path.exists()
        self.seen = set(self.seen_path.read_text(encoding="utf-8").split()) if exists else set()
        self.waiting = deque()
        self.finished = set()

    def skips(self, message_id):
        """Queues the message in order; True when an earlier check finished it already."""
        self.waiting.append(message_id)
        if str(message_id) not in self.seen:
            return False
        self.finish(message_id)
        return True

    def done(self, message_id):
        if self.remember:
            with self.seen_path.open("a", encoding="utf-8") as out:
                out.write(f"{message_id}\n")
        self.finish(message_id)

    def finish(self, message_id):
        # Messages finish out of order, so the position only moves over an unbroken run of them.
        if not self.remember:
            return
        self.finished.add(message_id)
        last = None
        while self.waiting and self.waiting[0] in self.finished:
            last = self.waiting.popleft()
            self.finished.remove(last)
        if last is not None:
            temporary = self.position_path.with_suffix(".tmp")
            temporary.write_text(f"{last}\n", encoding="utf-8")
            os.replace(temporary, self.position_path)  # a crash mid-write can't damage the position


class Decider:
    """Gives each match its state. A post saved in several messages is decided once, and the others follow."""

    def __init__(self, e621, fa, notice, apply=False, auto=False, refused=None):
        self.e621, self.fa, self.notice = e621, fa, notice
        self.apply, self.auto = apply, auto
        self.refused = {} if refused is None else refused
        self.asked = {}  # (site, post) → the task deciding it

    async def settle(self, matches, source=None):
        """Decides the matches of one message; `source` is what it holds, such as "video"."""
        # e621 first: a Fur Affinity copy of a picture already in your e621 favorites is left alone
        for item in sorted(matches, key=lambda item: item.get("site") == "furaffinity"):
            if item.get("site") == "furaffinity" and in_e621_favorites(matches):
                item["state"] = "would_favorite"
                continue
            key = (item.get("site"), item["post"])
            if key not in self.asked:
                self.asked[key] = asyncio.ensure_future(self.decide(item, source))
                await self.asked[key]
                check_already(item, source)
                continue
            first = await self.asked[key]
            item.update({name: first[name] for name in ("post_score", "views", "faves") if name in first})
            # The first message's match may wait for you while this one is sure to be the picture.
            item["state"] = decided_again("already" if first.get("in_favorites") else first["state"])
            check_already(item, source)

    async def decide(self, item, source=None):
        if state := self.refused.get((item.get("site"), item["post"])):
            item["state"] = state
        elif item.get("wrong"):  # not your picture: only whether the post is in your favorites already
            on_fa = item.get("site") == "furaffinity"
            item["state"] = "would_favorite" if on_fa or not await self.e621.is_favorite(item["post"]) else "already"
        elif item.get("site") == "furaffinity":
            await self.decide_on_fa(item, source)
        elif self.apply and item["trusted"]:
            item["state"] = await self.favorite(item["post"])
        elif self.auto and auto_match(item, source):
            await self.decide_by_score(item)
        else:
            item["state"] = "already" if await self.e621.is_favorite(item["post"]) else "would_favorite"
        return item

    async def favorite(self, post):
        return "favorited" if await self.e621.favorite(post) else "already"

    async def decide_on_fa(self, item, source=None):
        item["state"] = "would_favorite"
        if not (self.auto and self.fa and auto_match(item, source)):
            return
        try:
            item["state"], shown = await self.fa.favorite_if_liked(item["post"], fa_liked)
        except Unavailable as error:
            self.notice(f"Fur Affinity matches wait for you for the rest of this check: {error}")
            self.fa = None
            return
        if shown:
            item["views"], item["faves"] = shown
        if item["state"] == "favorited":
            item["auto"] = True

    async def decide_by_score(self, item):
        post = (await self.e621.posts([item["post"]])).get(item["post"])
        item["state"] = "would_favorite"
        if not post:
            return
        item["post_score"] = post["score"]
        if post["favorited"]:
            item["state"] = "already"
        elif post["score"] >= outcomes.AUTO_MIN_SCORE:
            item["state"] = await self.favorite(item["post"])
            item["auto"] = True


async def run(messages, http, config, apply, seen_path=DEFAULT, position_path=DEFAULT,
              workers=DEFAULT_WORKERS, e621=None, sauce=None, report=print_result,
              results_path=DEFAULT, thumbs=None, notice=storage.tell,
              remember=None, auto=False, fa=None, refused=None, delete=None, delete_skipped=True, wrong=None):
    """Handles messages given oldest first and returns (matched, unmatched, failed).

    Without `apply`, matches are only marked "would_favorite" for someone to decide on later, except
    that `auto` favorites the ones auto_match allows when their post is liked enough: an e621 score of
    at least AUTO_MIN_SCORE, or on Fur Affinity (through the `fa` account) fa_liked views and favorites.
    Progress is recorded when `remember` is true (default: same as `apply`), so a terminal dry run
    stays a preview. The position stops before a message that failed, so the next run returns to
    it; seen_path keeps later finished messages from being searched again. With seen_path None,
    every message given is searched. `refused` maps (site, post) to "skipped" or "undone" for posts
    turned down in another message; a new find of one of them takes that state instead of being decided.
    `wrong` maps the (message, site, post) of matches you said aren't your picture to True: never favorited, and they
    keep their message; and of the ones you said are to False: they count as saved even below the automatic rule.
    Every finished message is passed to `report` and appended to results_path. `delete(message number)`, when
    given, is awaited for each message whose pictures are all in your favorites, newly or from before.
    """
    remember = apply if remember is None else remember
    wrong = {} if wrong is None else wrong
    progress = Progress(seen_path, position_path, remember)
    decider = Decider(e621 or E621Account(http, config), fa, notice, apply, auto, refused)
    sauce = sauce or SauceNAO(config.get("saucenao_api_key"))
    thumbs = {} if thumbs is None else thumbs
    counts = Counter()
    slots = asyncio.Semaphore(workers)

    def record(message, result):
        result = {"message": message.id, "date": message.date.isoformat() if message.date else None,
                  "apply": apply, **result}
        report(result)
        if results_path:
            storage.append_rows([result], results_path)

    async def handle(message):
        try:
            found = await look_up(message, http, sauce, thumbs)
            for item in found["matches"] if found else ():
                if (key := (message.id, item.get("site"), item["post"])) in wrong:
                    mark_wrong(item, wrong[key])
            if found is None:
                progress.finish(message.id)
                return
            await decider.settle(found["matches"], found.get("source"))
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
        progress.done(message.id)

    try:
        async with asyncio.TaskGroup() as group:
            async for message in messages:
                if progress.skips(message.id):
                    continue
                await slots.acquire()
                group.create_task(handle(message))
    except* LimitReached as limits:
        notice(f"Stopped: {limits.exceptions[0]}. Run again later to continue.")
    return counts["matched"], counts["unmatched"], counts["failed"]
