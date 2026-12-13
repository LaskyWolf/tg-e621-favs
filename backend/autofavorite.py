"""Favoriting the matches waiting on the page that the automatic rule allows, or all of them."""
import asyncio

import outcomes
from furaffinity import Unavailable
from outcomes import auto_match, decided_again, fa_liked, sure, waits

BATCH = 100  # posts e621 gives the scores of in one request


class AutoFavorite:
    """One pass over the waiting matches: e621 ones with 100 scores per request, then Fur Affinity ones with one
    page read each. `everything` skips the rule and favorites all of them."""

    def __init__(self, live, everything=False):
        self.live = live
        self.everything = everything
        self.added = 0

    async def run(self):
        on_e621, on_fa = self.waiting()
        try:
            for first in range(0, len(on_e621), BATCH):
                await self.on_e621(on_e621[first:first + BATCH])
            await self.on_fa(on_fa)
            self.added += await self.live.auto_like() if not self.everything else 0
            self.live.notice(f"Auto-favorited {self.added} waiting {'match' if self.added == 1 else 'matches'}.")
        except asyncio.CancelledError:
            self.live.notice(f"Stopped auto-favoriting after {self.added}.")
        except Exception as error:  # reason: any crash must reach the page, not die in a task
            self.live.stopped(f"Auto-favoriting stopped after {self.added}", error)

    def waiting(self):
        """(message, post) of the waiting e621 matches and of the waiting Fur Affinity ones."""
        allowed = [(message, found) for message, row in self.live.rows.items() if not row.get("kept")
                   for found in row["matches"] if waits(found, row["matches"])
                   and (self.everything or (auto_match(found, row.get("source")) and not found.get("in_favorites")))]
        on_fa = [(message, found["post"]) for message, found in allowed if found.get("site") == "furaffinity"]
        on_e621 = [(message, found["post"]) for message, found in allowed if found.get("site") != "furaffinity"]
        return on_e621, on_fa

    def unsure_already(self, message, post, state, site=None):
        """Whether the post turned out to be in your favorites already while the match may be another picture: it
        then keeps waiting for you, unless you asked to favorite everything."""
        row = self.live.rows[message]
        found = next(found for found in row["matches"] if found["post"] == post and found.get("site") == site)
        return state == "already" and not self.everything and not sure(found, row.get("source"))

    async def chosen(self, message, post, state, site=None):
        self.live.record_choice(message, post, state, auto=state == "favorited", site=site)
        await self.live.clear_done([message])

    async def on_e621(self, batch):
        asked = list(dict.fromkeys(post for _, post in batch))
        posts = await self.live.e621.posts(asked)
        self.live.remember_previews(asked, posts)
        for message, post in batch:
            if self.live.match_state(message, post) == "would_favorite":  # not chosen on the page while this ran
                await self.e621_match(message, post, posts.get(post))

    async def e621_match(self, message, post, found):
        if not found:
            return
        if found["favorited"]:
            if not self.unsure_already(message, post, "already"):
                await self.chosen(message, post, "already")
        elif self.everything or found["score"] >= outcomes.AUTO_MIN_SCORE:
            new = await self.live.e621.favorite(post)
            found["favorited"] = True  # the same post can wait in two messages
            self.added += new
            await self.chosen(message, post, "favorited" if new else "already")

    async def on_fa(self, waiting):
        if waiting and not self.live.fa:
            self.live.notice(f"Fur Affinity matches wait for you: {self.live.fa_off}")
            return
        decided = {}  # post → state, so a submission saved in several messages is read once
        for message, post in waiting:
            if not self.fa_waits(message, post):
                continue  # chosen on the page, or its e621 copy was just favorited
            try:
                state = await self.fa_state(post, decided)
            except Unavailable as error:
                self.live.notice(f"Fur Affinity matches wait for you: {error}")
                break
            if self.unsure_already(message, post, state, "furaffinity"):
                continue
            if state != "would_favorite" and self.live.match_state(message, post, "furaffinity") == "would_favorite":
                self.added += state == "favorited"
                await self.chosen(message, post, state, "furaffinity")

    def fa_waits(self, message, post):
        matches = self.live.rows[message]["matches"]
        return any(waits(found, matches) for found in matches
                   if found["post"] == post and found.get("site") == "furaffinity")

    async def fa_state(self, post, decided):
        if post in decided:
            return decided_again(decided[post])
        if self.everything:
            state = "favorited" if await self.live.fa.favorite(post) else "already"
        else:
            state, _ = await self.live.fa.favorite_if_liked(post, fa_liked)
        decided[post] = state
        return state
