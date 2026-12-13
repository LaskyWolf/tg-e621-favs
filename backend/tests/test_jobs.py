import asyncio
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import checks
import jobs
import storage
from tests.test_server import FakeLive

LOST = ValueError("Request was unsuccessful 11 time(s)")  # what Telethon raises when Telegram stops answering


class Client:
    """Telegram with a chat holding messages 1..`count`; `deleted` ones are gone, as get_messages shows them."""

    def __init__(self, count=8, deleted=()):
        self.count, self.deleted = count, set(deleted)
        self.removed = []
        self.hold = None  # an Event delete_messages waits on, to stop a job partway

    def is_connected(self):
        return True

    async def __call__(self, request):
        newer = sum(1 for number in range(1, self.count + 1) if number > request.offset_id - 1)
        return SimpleNamespace(count=self.count, offset_id_offset=newer, messages=[])

    async def iter_messages(self, chat, reverse=False, min_id=0, ids=None):
        if ids is not None:
            for number in ids:
                yield None if number in self.deleted else SimpleNamespace(id=number)
            return
        for number in range(min_id + 1, self.count + 1):
            yield SimpleNamespace(id=number)

    async def get_messages(self, chat, ids):
        return None if ids in self.deleted else SimpleNamespace(id=ids, media=None, file=None)

    async def delete_messages(self, chat, ids):
        if self.hold and self.removed:
            await self.hold.wait()
        self.removed.extend(ids)


def miss(message, notes=()):
    return {"message": message, "date": None, "apply": False, "outcome": "no_match", "source": "photo",
            "images": [], "matches": [], "closest": None, "missed": 1, "notes": list(notes)}


def favorited(message):
    return {"message": message, "date": None, "apply": False, "outcome": "already", "source": "photo",
            "images": [], "closest": None, "missed": 0, "notes": [],
            "matches": [{"post": str(message), "via": "fluffle", "score": 0.99, "trusted": True, "state": "already"}]}


class Jobs(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.data = Path(folder.name)
        for name, file in (("RESULTS", "results.jsonl"), ("PREVIEWS", "previews.jsonl"),
                           ("POSITION", "position.txt"), ("KEPT", "kept")):
            patcher = mock.patch.object(storage, name, self.data / file)
            patcher.start()
            self.addCleanup(patcher.stop)
        self.live = FakeLive()
        self.live.client, self.live.http, self.live.config = Client(), None, {}
        self.searched, self.options = [], {}

    async def search(self, messages, *args, **kwargs):
        """Stands in for checks.run: notes which messages a job asked about and how."""
        self.options = kwargs
        self.searched.extend([message.id async for message in messages])

    def searching(self, run=None):
        return mock.patch.object(checks, "run", run or self.search)

    async def test_a_run_goes_on_after_the_saved_position_and_counts_what_came_before(self):
        storage.POSITION.write_text("5", encoding="utf-8")
        with self.searching():
            await jobs.Jobs.run(self.live)
        self.assertEqual(self.searched, [6, 7, 8])
        self.assertTrue(self.options["remember"])
        self.assertEqual((self.live.total, self.live.done), (8, 8))  # 5 before the position, 3 checked now
        self.assertEqual(self.live.notices[-1], "Run finished.")

    async def test_stopping_a_run_says_it_continues_from_the_same_place(self):
        async def endless(messages, *args, **kwargs):
            await asyncio.Event().wait()

        with self.searching(endless):
            task = asyncio.create_task(jobs.Jobs.run(self.live))
            await asyncio.sleep(0)
            task.cancel()
            await task
        self.assertEqual(self.live.notices[-1], "Stopped. Start again to continue from the same place.")

    async def test_a_run_that_loses_telegram_says_so_and_a_bug_still_reaches_the_terminal(self):
        async def lost(*args, **kwargs):
            raise LOST

        async def bug(*args, **kwargs):
            raise KeyError("matches")

        with self.searching(lost):
            await jobs.Jobs.run(self.live)
        self.assertIn("The run stopped: Telegram stopped answering", self.live.notices[-1])
        with self.searching(bug), mock.patch.object(storage, "log_error") as log_error:
            await jobs.Jobs.run(self.live)
        self.assertEqual(self.live.notices[-1], "The run stopped with an error: 'matches'")
        self.assertIsInstance(log_error.call_args.args[0], KeyError)  # its traceback goes to the log

    async def test_check_everything_runs_the_chat_and_each_site_together_with_their_own_counts(self):
        started = []
        release = asyncio.Event()

        async def chat():
            started.append("chat")
            await release.wait()

        async def site(name):
            started.append(name)
            await release.wait()

        live = SimpleNamespace(check_all=chat, import_likes=site, counts_of={})
        task = asyncio.create_task(jobs.Jobs.check_everything(live))
        await asyncio.sleep(0)
        await asyncio.sleep(0)
        self.assertEqual(sorted(started), ["bluesky", "chat", "x"])  # none waited for another
        release.set()
        await task

    async def test_sources_checked_together_each_keep_their_own_total_and_done(self):
        live = SimpleNamespace(counts_of={})
        for name, total in (("chat", 10), ("x", 5)):
            jobs.SOURCE.set(name)
            jobs.Jobs.total.fset(live, total)
            jobs.Jobs.done.fset(live, total - 1)
        jobs.SOURCE.set("chat")
        self.assertEqual((jobs.Jobs.total.fget(live), jobs.Jobs.done.fget(live)), (10, 9))
        jobs.SOURCE.set("chat")

    async def test_check_all_checks_the_videos_after_the_new_messages_but_not_after_a_stop(self):
        order = []

        async def videos():
            order.append("videos")

        async def messages():
            order.append("messages")

        self.live.run, self.live.check_videos = messages, videos
        await jobs.Jobs.check_all(self.live)
        self.assertEqual(order, ["messages", "videos"])

        order.clear()

        async def stopped_run():
            await jobs.Jobs.run(self.live)
            order.append("messages")

        async def endless(messages, *args, **kwargs):
            await asyncio.Event().wait()

        self.live.run = stopped_run
        with self.searching(endless):
            task = asyncio.create_task(jobs.Jobs.check_all(self.live))
            await asyncio.sleep(0)
            task.cancel()
            await task
        self.assertEqual(order, ["messages"])

    async def test_misses_are_checked_again_those_on_other_sites_first_and_deleted_ones_left_out(self):
        self.live.client = Client(deleted={4})
        self.live.put(miss(2))
        self.live.put(miss(3, ["Found on Fur Affinity, not on e621"]))
        self.live.put(miss(4))
        with self.searching():
            await jobs.Jobs.recheck(self.live)
        self.assertEqual(self.searched, [3, 2])  # message 1 is a match, not a miss
        self.assertIsNone(self.options["seen_path"])
        self.assertFalse(self.options["remember"])
        self.assertEqual(self.live.notices[-1], "Checked 2 misses again. 1 was already deleted from Telegram.")

    def test_check_again_says_how_many_it_searched_and_how_many_were_gone(self):
        self.assertEqual(jobs.rechecked(1, 0), "Checked 1 miss again.")
        self.assertEqual(jobs.rechecked(10, 0), "Checked 10 misses again.")
        self.assertEqual(jobs.rechecked(0, 2), "Checked 0 misses again. 2 were already deleted from Telegram.")

    async def test_checking_misses_reports_a_stop_and_a_lost_telegram(self):
        async def endless(messages, *args, **kwargs):
            await asyncio.Event().wait()

        with self.searching(endless):
            task = asyncio.create_task(jobs.Jobs.recheck(self.live))
            await asyncio.sleep(0)
            task.cancel()
            await task
        self.assertEqual(self.live.notices[-1], "Stopped checking misses.")

        async def lost(*args, **kwargs):
            raise LOST

        with self.searching(lost):
            await jobs.Jobs.recheck(self.live)
        self.assertIn("Checking misses stopped: Telegram stopped answering", self.live.notices[-1])

    async def test_checking_videos_reports_a_stop_and_a_lost_telegram(self):
        async def endless():
            await asyncio.Event().wait()

        async def count(chat, limit, filter):
            await endless()

        self.live.client.get_messages = count
        task = asyncio.create_task(jobs.Jobs.check_videos(self.live))
        await asyncio.sleep(0)
        task.cancel()
        await task
        self.assertEqual(self.live.notices[-1], "Stopped checking videos.")

        async def lost(chat, limit, filter):
            raise LOST

        self.live.client.get_messages = lost
        await jobs.Jobs.check_videos(self.live)
        self.assertIn("Checking videos stopped: Telegram stopped answering", self.live.notices[-1])

    async def test_clearing_deletes_only_the_oldest_finished_messages_asked_for(self):
        self.live.delete_after = True
        for message in (12, 10, 11):
            self.live.put(favorited(message))
        self.live.put(miss(13))  # nothing found, so it stays
        await jobs.Jobs.clear_leftover(self.live, limit=2)
        self.assertEqual(self.live.client.removed, [10, 11])
        self.assertEqual((self.live.total, self.live.done), (2, 2))
        self.assertEqual(self.live.notices[-1], "Deleted 2 messages from Telegram.")
        await jobs.Jobs.clear_leftover(self.live)
        self.assertEqual(self.live.notices[-1], "Deleted 1 message from Telegram.")

    async def test_stopping_a_clear_says_how_many_were_deleted(self):
        self.live.delete_after = True
        for message in (10, 11, 12):
            self.live.put(favorited(message))
        self.live.client.hold = asyncio.Event()
        task = asyncio.create_task(jobs.Jobs.clear_leftover(self.live))
        for _ in range(10):
            await asyncio.sleep(0)
        task.cancel()
        await task
        self.assertEqual(self.live.client.removed, [10])
        self.assertEqual(self.live.notices[-1], "Stopped after deleting 1 message.")

    async def test_a_clear_that_cannot_reach_telegram_says_how_many_were_deleted(self):
        self.live.delete_after = True
        self.live.put(favorited(10))

        async def offline():
            raise ConnectionError("offline")

        self.live.reconnect = offline
        await jobs.Jobs.clear_leftover(self.live)
        self.assertIn("Deleting stopped after 0 messages: Telegram stopped answering", self.live.notices[-1])
        self.assertEqual(self.live.client.removed, [])

    async def test_looking_for_older_duplicates_stops_quietly_when_telegram_fails_and_goes_on_next_start(self):
        self.live.put({**miss(20), "images": ["/thumb/20"]})

        async def refused(chat, ids):
            raise OSError("offline")

        self.live.client.get_messages = refused
        await self.live.fill_looks()
        self.assertIn("Stopped looking for duplicates among the older cards; the next start goes on: offline",
                      self.live.notices[-1])
        self.assertEqual(self.live.without_looks(), [20])


if __name__ == "__main__":
    unittest.main()
