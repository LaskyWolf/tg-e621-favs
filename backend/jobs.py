"""The long jobs the page starts on a chat: checks, deleting from Telegram, and the one-time upkeep of old cards."""
import asyncio
import contextvars

from telethon.tl.functions.messages import GetHistoryRequest
from telethon.tl.types import InputMessagesFilterGif, InputMessagesFilterVideo

import bluesky
import checks
import furaffinity
import likes
import pictures
import storage
from services import FAILURES

TELEGRAM_NO_COUNT = 2**31 - 1  # what Telegram sends as the message count when it has none to give
BATCH = 100  # messages asked of Telegram at once
SOURCE = contextvars.ContextVar("source", default="chat")  # which of the sources checked together this task counts for



def rechecked(searched, gone):
    """What Check again says once done: the misses it searched, and those already deleted from Telegram."""
    text = f"Checked {searched} {'miss' if searched == 1 else 'misses'} again."
    if gone:
        text += f" {gone} {'was' if gone == 1 else 'were'} already deleted from Telegram."
    return text

class Jobs:
    """The part of Live that runs its jobs. Each job tells the page how it ended through notice() or stopped()."""

    def counter(index):
        """`total` (0) or `done` (1) of the source this task runs for, so sources checked together don't overwrite each other."""
        def read(self):
            return self.__dict__.get("counts_of", {}).get(SOURCE.get(), [None, None])[index]

        def write(self, value):
            self.__dict__.setdefault("counts_of", {}).setdefault(SOURCE.get(), [None, None])[index] = value

        return property(read, write)

    total, done = counter(0), counter(1)
    del counter

    async def check(self, messages, **progress):
        """Looks up `messages` with the page's settings; `progress` says whether and where the run is kept."""
        progress.setdefault("report", self.report)
        progress.setdefault("delete", self.delete_message if self.delete_after else None)
        await checks.run(messages, self.http, self.config, False, workers=self.workers,
                         e621=self.e621, sauce=self.sauce,
                         thumbs=self.thumbs, notice=self.notice, auto=True, fa=self.fa,
                         refused=self.refused, delete_skipped=self.delete_skipped, wrong=self.wrong, **progress)

    async def check_all(self):
        """A check of the new messages, then of the videos and GIFs saved before videos were searched."""
        await self.run()
        if not asyncio.current_task().cancelling():  # run() reports a Stop itself and returns
            await self.check_videos()

    async def check_everything(self):
        """The Telegram chat and your Bluesky and X likes, all at the same time, each counting its own progress. A Stop
        ends all of them; a site that can't be read says why on the page and the others go on."""
        async def source(name, job):
            SOURCE.set(name)
            await job

        await asyncio.gather(source("chat", self.check_all()),
                             *(source(site, self.import_likes(site)) for site in likes.SITES))

    async def run(self):
        try:
            await self.reconnect()
            await self.refresh_progress()
            position = storage.read_position()

            async def messages():
                async for message in self.client.iter_messages(self.chat, reverse=True, min_id=position):
                    self.done += 1
                    yield message

            await self.check(messages(), remember=True)
            self.notice("Run finished.")
        except asyncio.CancelledError:
            self.notice("Stopped. Start again to continue from the same place.")
        except Exception as error:  # reason: any crash must reach the page, not die in a task
            self.stopped("The run stopped", error)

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

    async def recheck(self):
        """Searches the misses again, for example after the matching rules changed. The position
        and seen.txt stay as they are, since these messages were already finished once."""
        # A card whose match you said isn't your picture would only find it again.
        misses = [message for message, row in self.rows.items() if row["outcome"] == "no_match"
                  and not any(found.get("wrong") for found in row["matches"])]
        # Misses another site has are the likeliest to move, for example to the Twitter & Bluesky list.
        misses.sort(key=lambda message: not any("not on e621" in note for note in self.rows[message]["notes"]))

        gone = []  # deleted from the chat since: nothing left to search

        async def messages():
            async for message in self.client.iter_messages(self.chat, ids=misses):
                if message:
                    yield message
                else:
                    gone.append(message)

        try:
            await self.reconnect()
            await self.check(messages(), seen_path=None, remember=False)
            self.notice(rechecked(len(misses) - len(gone), len(gone)))
        except asyncio.CancelledError:
            self.notice("Stopped checking misses.")
        except Exception as error:  # reason: any crash must reach the page, not die in a task
            self.stopped("Checking misses stopped", error)

    async def import_likes(self, site):
        """Checks the posts you liked on Bluesky or X that no earlier import finished. They become cards of this
        chat's board, tagged with `liked_on`; nothing is deleted anywhere."""
        folder = storage.RESULTS.parent
        name = {"bluesky": "Bluesky", "x": "X"}[site]
        self.total = self.done = 0

        def tagged(row):
            row["liked_on"] = site
            self.done += 1
            self.report(row)

        async def messages():
            async for liked in likes.liked_posts(self, site):
                self.total += 1
                yield liked

        try:
            await self.check(messages(), seen_path=folder / f"likes-{site}-seen.txt",
                             position_path=folder / f"likes-{site}-position.txt", remember=True,
                             report=tagged, delete=None)
            self.done = self.total
            self.notice(f"Checked your {name} likes.")
        except asyncio.CancelledError:
            self.notice(f"Stopped checking your {name} likes. Start again to continue.")
        except (bluesky.Unavailable, furaffinity.Unavailable) as error:
            self.notice(str(error))
        except Exception as error:  # reason: any crash must reach the page, not die in a task
            self.stopped(f"Checking your {name} likes stopped", error)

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
            await self.check(messages(), seen_path=None, remember=False)
            self.notice("Checked the saved videos.")
        except asyncio.CancelledError:
            self.notice("Stopped checking videos.")
        except Exception as error:  # reason: any crash must reach the page, not die in a task
            self.stopped("Checking videos stopped", error)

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
        except FAILURES as error:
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
            for first in range(0, len(missing), BATCH):
                await self.fill_batch(missing[first:first + BATCH])
            duplicates = sum(1 for row in self.rows.values() if row.get("duplicate"))
            self.notice(f"Duplicates found: {duplicates} cards hold a picture saved in an older message.")
        except FAILURES as error:
            self.notice(f"Stopped looking for duplicates among the older cards; the next start goes on: {error}")

    async def fill_batch(self, batch):
        await self.reconnect()
        messages = await self.client.get_messages(self.chat, ids=batch)
        for number, message in zip(batch, messages, strict=True):
            file, looks = await file_and_looks(number, message)
            storage.append_rows([{"message": number, "file": file, "looks": looks}])
            self.set_looks(number, file, looks)


async def file_and_looks(number, message):
    """(Telegram file number or None, [look] or []) of a message, or of the copy kept of a deleted one."""
    file, picture = None, None
    kept = storage.KEPT / f"{number}.jpg"
    if message and message.file:
        file, picture = pictures.file_key(message), await pictures.message_picture(message)
    elif kept.exists():
        picture = kept.read_bytes()
    looks = [found] if picture and (found := await pictures.look_later(picture)) else []
    return file, looks
