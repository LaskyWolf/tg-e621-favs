import asyncio
import io
import json
import tempfile
import time
import unittest
import zipfile
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import httpx
from aiohttp import ClientPayloadError
from aiohttp.test_utils import TestClient, TestServer
from telethon.errors import ChatWriteForbiddenError, FileReferenceExpiredError, MessageDeleteForbiddenError

import checks
import furaffinity
import jobs
import live
import outcomes
import picture_routes
import pictures
import searches
import server
import storage
import tweet_likes
from tests import test_favs

TOKEN = "test-token"
HOST = {"Host": f"{server.HOST}:{server.PORT}"}


class FakeLive(live.Live):
    def __init__(self):
        self.thumbs, self.full, self.previews, self.rows, self.refused, self.notices = {}, {}, {}, {}, {}, []
        self.wrong, self.bluesky, self.http = {}, None, None
        self.forget_likes()
        self.e621_small, self.e621_large = {}, {}
        self.sent_pictures, self.reading_pictures = {}, {}
        self.seq, self.task, self.auto_task, self.workers = 0, None, None, 4
        self.opened = set()
        self.fa_queue, self.fa_tabs, self.fa_suffix, self.background = [], {}, "", set()
        self.forget_duplicates()
        self.total, self.done = 10, 0
        self.e621_posts = {}
        self.fa_pages = {}
        self.sauce = searches.SauceNAO(None)
        self.calls = []
        self.put({"message": 1, "date": None, "apply": False, "outcome": "would_favorite", "source": "photo",
                  "images": [], "closest": None, "missed": 0, "notes": [],
                  "matches": [{"post": "7", "via": "fluffle", "score": 0.99, "trusted": True,
                               "state": "would_favorite"}]})
        live = self

        class E621:
            async def favorite(self, post):
                live.calls.append(("favorite", post))
                return True

            async def unfavorite(self, post):
                live.calls.append(("unfavorite", post))

            async def posts(self, posts):
                live.calls.append(("posts", tuple(posts)))
                return {post: {"favorited": False, "score": 0, "preview": f"https://static1.e621.net/{post}-small.jpg",
                               "large": f"https://static1.e621.net/{post}-large.jpg", **live.e621_posts.get(post, {})}
                        for post in posts if post != "404"}

        self.e621 = E621()

        class FurAffinity:
            async def favorite_if_liked(self, post, liked):
                live.calls.append(("fa page", post))
                views, faves, favorited = live.fa_pages[post]
                if favorited:
                    return "already", (views, faves)
                return ("favorited" if liked(views, faves) else "would_favorite"), (views, faves)

            async def favorite(self, post):
                live.calls.append(("fa favorite", post))
                return True

            async def image_url(self, post):
                return f"https://d.furaffinity.net/art/someone/{post}.png"

        self.fa, self.fa_off, self.fa_images, self.fluffle_thumbs = FurAffinity(), None, {}, {}

    def put_fa_match(self):
        self.put({"message": 3, "date": None, "apply": False, "outcome": "would_favorite", "source": "photo",
                  "images": [], "closest": None, "missed": 0, "notes": [],
                  "matches": [{"post": "9", "via": "fluffle", "score": 0.95, "trusted": False,
                               "site": "furaffinity", "state": "would_favorite"}]})

    async def reconnect(self):
        pass

    async def run(self):
        self.ran = "messages"
        await asyncio.Event().wait()

    async def recheck(self):
        self.ran = "misses"
        await asyncio.Event().wait()


class Guard(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        for name, file in (("RESULTS", "results.jsonl"), ("PREVIEWS", "previews.jsonl"), ("THUMBS", "thumbs")):
            patcher = mock.patch.object(storage, name, Path(folder.name) / file)
            patcher.start()
            self.addCleanup(patcher.stop)
        self.live = FakeLive()
        self.client = TestClient(TestServer(server.make_app(self.live, TOKEN)))
        await self.client.start_server()
        self.addAsyncCleanup(self.client.close)

    async def post(self, path, body, headers=None):
        return await self.client.post(path, json=body, headers={**HOST, "X-Token": TOKEN, **(headers or {})})

    async def test_other_host_names_are_refused(self):
        response = await self.client.get("/api/state", headers={"Host": "evil.example:8621"})
        self.assertEqual(response.status, 403)

    async def test_commands_without_the_page_token_are_refused(self):
        response = await self.post("/api/start", {}, {"X-Token": "wrong"})
        self.assertEqual(response.status, 403)
        self.assertIsNone(self.live.task)

    async def test_start_checks_its_input(self):
        for body in ({"workers": "4"}, {"workers": True}, {"workers": 0}, {"workers": 99}, {"misses": 1},
                     {"auto": "yes"}, []):
            self.assertEqual((await self.post("/api/start", body)).status, 400, body)

    async def test_start_then_stop(self):
        state = await (await self.post("/api/start", {"workers": 2})).json()
        self.assertTrue(state["running"])
        self.assertEqual((await self.post("/api/start", {})).status, 409)
        state = await (await self.post("/api/stop", {})).json()
        self.assertFalse(state["running"])

    async def test_telegram_not_answering_stops_a_job_with_a_plain_notice(self):
        gave_up = ValueError("Request was unsuccessful 11 time(s)")
        self.live.stopped("The run stopped", ExceptionGroup("unhandled errors in a TaskGroup", [gave_up]))
        self.assertIn("The run stopped: Telegram stopped answering (Request was unsuccessful 11 time(s))",
                      self.live.notices[-1])
        bug = ExceptionGroup("unhandled errors in a TaskGroup", [KeyError("matches")])
        with mock.patch.object(storage, "log_error") as log_error:  # anything else leaves its traceback
            self.live.stopped("The run stopped", bug)
        self.assertEqual(self.live.notices[-1], "The run stopped with an error: 'matches'")
        log_error.assert_called_once_with(bug)

    async def test_each_job_connects_telegram_again_after_it_gave_up(self):
        class Client:
            connected, connects = False, 0

            def is_connected(self):
                return self.connected

            async def connect(self):
                self.connects += 1
                self.connected = True

        self.live.client = Client()
        await live.Live.reconnect(self.live)
        await live.Live.reconnect(self.live)
        self.assertEqual(self.live.client.connects, 1)

    async def test_start_can_check_the_misses_again_instead(self):
        await self.post("/api/start", {"misses": True})
        await asyncio.sleep(0)
        self.assertEqual(self.live.ran, "misses")
        await self.post("/api/stop", {})

    async def test_check_videos_searches_the_saved_videos_and_gifs_not_on_the_page_yet(self):
        class Client:
            async def get_messages(self, chat, limit, filter):
                return SimpleNamespace(total=2 if isinstance(filter, jobs.InputMessagesFilterVideo) else 1)

            async def iter_messages(self, chat, filter):
                ids = [1, 5] if isinstance(filter, jobs.InputMessagesFilterVideo) else [6]
                for number in ids:
                    yield SimpleNamespace(id=number)

        searched = []

        async def run(messages, *args, **kwargs):
            searched.extend([message.id async for message in messages])

        self.live.client, self.live.http, self.live.config, self.live.e621 = Client(), None, {}, None
        with mock.patch.object(checks, "run", run):
            await live.Live.check_videos(self.live)
        self.assertEqual(searched, [5, 6])  # message 1 is already on the page
        self.assertEqual((self.live.total, self.live.done), (3, 3))
        self.assertEqual(self.live.notices[-1], "Checked the saved videos.")

    def video_client(self, content=b"abcdefghij"):
        video = SimpleNamespace(id=9, media=None, document="doc",
                                file=SimpleNamespace(mime_type="video/mp4", size=len(content)))
        photo = SimpleNamespace(id=8, media=None, file=SimpleNamespace(mime_type="image/jpeg", size=6))
        asked = []

        class Client:
            async def get_messages(self, chat, ids):
                return {9: video, 8: photo}.get(ids)

            async def iter_download(self, document, offset=0, file_size=None):
                assert document == "doc" and file_size == len(content)
                asked.append(offset)
                for at in range(offset, len(content), 3):  # Telegram sends the file in pieces
                    yield content[at:at + 3]

        self.live.client = Client()
        return asked

    async def test_a_saved_video_plays_from_telegram_and_a_photo_does_not(self):
        self.video_client()
        response = await self.client.get("/video/9", headers=HOST)
        self.assertEqual((response.status, response.content_type, await response.read()),
                         (200, "video/mp4", b"abcdefghij"))
        self.assertEqual(response.headers["Accept-Ranges"], "bytes")
        self.assertEqual((await self.client.get("/video/8", headers=HOST)).status, 404)

    async def test_the_player_can_jump_ahead_in_a_video(self):
        asked = self.video_client()
        for wanted, part, shown in (("bytes=4-", b"efghij", "4-9"), ("bytes=2-5", b"cdef", "2-5"),
                                    ("bytes=-3", b"hij", "7-9"), ("bytes=8-99", b"ij", "8-9")):
            response = await self.client.get("/video/9", headers={**HOST, "Range": wanted})
            self.assertEqual((response.status, await response.read()), (206, part), wanted)
            self.assertEqual(response.headers["Content-Range"], f"bytes {shown}/10", wanted)
        self.assertEqual(asked, [4, 2, 7, 8])  # Telegram is asked only from where the player wants
        for wanted in ("bytes=10-", "bytes=0-1,4-5", "pages=1"):
            response = await self.client.get("/video/9", headers={**HOST, "Range": wanted})
            self.assertEqual(response.status, 416, wanted)
            self.assertEqual(response.headers["Content-Range"], "bytes */10", wanted)

    async def test_show_in_telegram_replies_to_the_message_and_removes_the_previous_reply(self):
        calls = []

        class Client:
            async def get_messages(self, chat, ids):
                return None if ids == 404 else SimpleNamespace(id=ids)

            async def delete_messages(self, chat, ids):
                calls.append(("delete", ids))

            async def send_message(self, chat, text, reply_to):
                calls.append(("reply", reply_to))
                return SimpleNamespace(id=100 + len(calls))

        self.live.client = Client()
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(self.live, "pointer", Path(folder) / "p.txt", create=True):
            self.assertEqual((await self.post("/api/show-in-telegram", {"message": 9})).status, 200)
            self.assertEqual((await self.post("/api/show-in-telegram", {"message": 10})).status, 200)
            self.assertEqual((await self.post("/api/show-in-telegram", {"message": 404})).status, 404)
            self.assertEqual((await self.post("/api/show-in-telegram", {"message": "9"})).status, 400)
        self.assertEqual(calls, [("reply", 9), ("delete", [101]), ("reply", 10)])

    async def test_show_in_telegram_gets_past_a_damaged_pointer_and_a_reply_it_cannot_delete(self):
        calls = []

        class Client:
            refuse_send = False

            async def get_messages(self, chat, ids):
                return SimpleNamespace(id=ids)

            async def delete_messages(self, chat, ids):
                calls.append(("delete", ids))
                raise MessageDeleteForbiddenError(request=None)

            async def send_message(self, chat, text, reply_to):
                if self.refuse_send:
                    raise ChatWriteForbiddenError(request=None)
                calls.append(("reply", reply_to))
                return SimpleNamespace(id=100 + len(calls))

        self.live.client = Client()
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(self.live, "pointer", Path(folder) / "p.txt", create=True):
            self.live.pointer.write_text("not a number")
            self.assertEqual((await self.post("/api/show-in-telegram", {"message": 9})).status, 200)
            self.assertEqual((await self.post("/api/show-in-telegram", {"message": 10})).status, 200)
            self.live.client.refuse_send = True
            response = await self.post("/api/show-in-telegram", {"message": 11})
            self.assertEqual(response.status, 502)
            self.assertIn("Telegram didn't take it", await response.text())
        self.assertEqual(calls, [("reply", 9), ("delete", [101]), ("reply", 10), ("delete", [103])])

    async def test_a_telegram_refusal_shows_a_missing_picture_or_video_not_a_server_error(self):
        class Client:
            async def get_messages(self, chat, ids):
                raise FileReferenceExpiredError(request=None)

        self.live.client = Client()
        for address in ("/thumb/5", "/full/5", "/video/5"):
            self.assertEqual((await self.client.get(address, headers=HOST)).status, 404, address)

    async def test_a_message_text_comes_from_telegram_and_is_empty_once_deleted(self):
        class Client:
            refuse = False

            async def get_messages(self, chat, ids):
                if self.refuse:
                    raise FileReferenceExpiredError(request=None)
                return {6: SimpleNamespace(message="by an artist 🦊", entities=None)}.get(ids)

        self.live.client = Client()

        async def text(message):
            response = await self.client.get(f"/text/{message}", headers=HOST)
            return response.status, (await response.json()) if response.status == 200 else None

        self.assertEqual(await text(6), (200, {"text": "by an artist 🦊", "links": []}))
        self.assertEqual(await text(7), (200, {"text": "", "links": []}))  # deleted from Telegram
        self.live.client.refuse = True
        self.assertEqual((await text(6))[0], 503)

    async def test_a_cards_small_picture_is_kept_on_disk_so_a_restart_does_not_ask_telegram_again(self):
        out = io.BytesIO()
        pictures.Image.new("RGB", (400, 300), "red").save(out, "JPEG")

        class Client:
            async def get_messages(self, chat, ids):
                async def download_media(_):
                    return out.getvalue()

                return SimpleNamespace(id=ids, media=None, download_media=download_media,
                                       file=SimpleNamespace(mime_type="image/jpeg", size=6))

        self.live.client = Client()
        first = await (await self.client.get("/thumb/5", headers=HOST)).read()
        self.assertEqual((storage.THUMBS / "5.jpg").read_bytes(), first)
        self.assertEqual(list(storage.THUMBS.iterdir()), [storage.THUMBS / "5.jpg"])  # no half-written file left

        class Away:
            async def get_messages(self, chat, ids):
                raise AssertionError("Telegram should not be asked")

        self.live.client, self.live.thumbs = Away(), {}  # as after a restart
        response = await self.client.get("/thumb/5", headers=HOST)
        self.assertEqual((response.status, response.content_type), (200, "image/jpeg"))
        self.assertEqual(await response.read(), first)

    async def test_a_cards_small_and_large_pictures_come_from_one_download_even_when_asked_together(self):
        out = io.BytesIO()
        pictures.Image.new("RGB", (2000, 1000), "red").save(out, "JPEG")
        downloads = []
        go = asyncio.Event()

        class Client:
            async def get_messages(self, chat, ids):
                async def download_media(_):
                    downloads.append(ids)
                    await go.wait()
                    return out.getvalue()

                return SimpleNamespace(id=ids, media=None, download_media=download_media,
                                       file=SimpleNamespace(mime_type="image/jpeg", size=6))

        self.live.client = Client()
        asked = [asyncio.ensure_future(self.client.get(address, headers=HOST))
                 for address in ("/thumb/5", "/full/5", "/full/5")]
        await asyncio.sleep(0.05)
        go.set()
        sizes = []
        for response in await asyncio.gather(*asked):
            with pictures.Image.open(io.BytesIO(await response.read())) as picture:
                sizes.append(picture.size)
        self.assertEqual(sizes, [(240, 120), (1600, 800), (1600, 800)])
        self.live.full = {}
        self.assertEqual((await self.client.get("/full/5", headers=HOST)).status, 200)
        self.assertEqual(downloads, [5])
        self.assertEqual(self.live.reading_pictures, {})

    async def test_a_small_picture_that_cannot_be_kept_on_disk_still_shows(self):
        out = io.BytesIO()
        pictures.Image.new("RGB", (40, 30), "red").save(out, "JPEG")

        class Client:
            async def get_messages(self, chat, ids):
                async def download_media(_):
                    return out.getvalue()

                return SimpleNamespace(id=ids, media=None, download_media=download_media,
                                       file=SimpleNamespace(mime_type="image/jpeg", size=6))

        self.live.client = Client()
        with mock.patch.object(Path, "write_bytes", side_effect=OSError("disk full")):
            response = await self.client.get("/thumb/5", headers=HOST)
        self.assertEqual(response.status, 200)
        self.assertFalse((storage.THUMBS / "5.jpg").exists())

    async def test_a_video_that_telegram_stops_sending_just_ends(self):
        video = SimpleNamespace(id=9, media=None, document="doc", file=SimpleNamespace(mime_type="video/mp4", size=6))

        class Client:
            async def get_messages(self, chat, ids):
                return video

            async def iter_download(self, document, offset=0, file_size=None):
                yield b"abc"
                raise FileReferenceExpiredError(request=None)

        self.live.client = Client()
        response = await self.client.get("/video/9", headers=HOST)
        self.assertEqual(response.status, 200)
        with self.assertRaises(ClientPayloadError):  # the player sees the video end early, the server stays up
            await response.read()
        self.assertEqual((await self.client.get("/api/state", headers=HOST)).status, 200)

    async def test_favoriting_deletes_the_message_from_telegram_and_its_card_keeps_the_picture(self):
        out = io.BytesIO()
        pictures.Image.new("RGB", (40, 30), "red").save(out, "JPEG")
        deleted = []

        class Client:
            async def get_messages(self, chat, ids):
                if deleted:
                    return None

                async def download_media(_):
                    return out.getvalue()

                return SimpleNamespace(id=ids, media=None, download_media=download_media,
                                       file=SimpleNamespace(mime_type="image/jpeg", size=6))

            async def delete_messages(self, chat, ids):
                deleted.append((chat, ids))

        self.live.client, self.live.chat, self.live.delete_after = Client(), "channel", True
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(storage, "KEPT", Path(folder)):
            response = await self.post("/api/choose", {"message": 1, "post": "7", "action": "favorite"})
            self.assertEqual(response.status, 200)
            self.assertEqual(deleted, [("channel", [1])])
            self.assertIn(live.DELETED_NOTE, self.live.rows[1]["notes"])
            self.assertIn('"deleted": true', storage.RESULTS.read_text())
            response = await self.client.get("/thumb/1", headers=HOST)
            self.assertEqual((response.status, response.content_type), (200, "image/jpeg"))

    async def test_skipping_deletes_the_message_from_telegram_too(self):
        deleted = []

        class Client:
            async def get_messages(self, chat, ids):
                return SimpleNamespace(id=ids, media=None, file=None)

            async def delete_messages(self, chat, ids):
                deleted.append(ids)

        self.live.client, self.live.chat, self.live.delete_after = Client(), "channel", True
        self.live.delete_skipped = True
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(storage, "KEPT", Path(folder)):
            response = await self.post("/api/choose", {"message": 1, "post": "7", "action": "skip"})
            self.assertEqual(response.status, 200)
            self.assertEqual(deleted, [[1]])
            self.assertEqual(self.live.rows[1]["matches"][0]["state"], "skipped")

    async def test_a_kept_card_stays_in_telegram_in_its_own_tab_and_can_be_put_back(self):
        deleted = []

        class Client:
            async def delete_messages(self, chat, ids):
                deleted.append(ids)

        self.live.client, self.live.chat, self.live.delete_after = Client(), "channel", True
        self.live.delete_skipped = True
        self.put_miss(2)
        state = await (await self.post("/api/keep", {"message": 1, "kept": True})).json()
        await self.post("/api/keep", {"message": 2, "kept": True})
        self.assertEqual([(row["message"], row["outcome"]) for row in state["rows"]], [(1, "kept")])
        self.assertEqual((state["counts"]["kept"], state["counts"]["would_favorite"]), (1, 0))
        self.assertEqual(self.live.rows[2]["outcome"], "kept")  # a card without a match can be kept too
        response = await self.post("/api/choose", {"message": 1, "post": "7", "action": "skip"})
        self.assertEqual((response.status, deleted), (200, []))  # a skip doesn't delete it...
        self.assertNotIn(1, self.live.leftover())  # ...and neither does anything else
        await self.post("/api/keep", {"message": 2, "kept": False})
        self.assertEqual((self.live.rows[2]["outcome"], self.live.rows[2]["kept"]), ("no_match", False))
        self.assertEqual((await self.post("/api/keep", {"message": 2, "kept": "yes"})).status, 400)
        self.assertEqual((await self.post("/api/keep", {"message": 99, "kept": True})).status, 400)
        lines = [json.loads(line) for line in storage.RESULTS.read_text().splitlines()]
        self.assertIn({"message": 1, "kept": True}, lines)
        self.assertEqual(lines[-1], {"message": 2, "kept": False})

    async def test_a_match_that_is_not_your_picture_leaves_review_and_keeps_its_message(self):
        deleted = []

        class Client:
            async def get_messages(self, chat, ids):
                return SimpleNamespace(id=ids, media=None, file=None)

            async def delete_messages(self, chat, ids):
                deleted.append(ids)

        self.live.client, self.live.chat, self.live.delete_after = Client(), "channel", True
        self.live.delete_skipped = True
        self.live.e621_posts = {"7": {"score": 900}}
        self.live.put({**{key: value for key, value in self.live.rows[1].items() if key != "seq"}, "message": 2,
                       "matches": [{"post": "7", "via": "fluffle", "score": 0.99, "trusted": True,
                                    "state": "would_favorite"}]})  # another message found the same post
        state = await (await self.post("/api/wrong", {"message": 1, "post": "7", "site": None, "wrong": True})).json()
        self.assertEqual(sorted((row["message"], row["outcome"]) for row in state["rows"]),
                         [(1, "no_match"), (2, "no_match")])  # the card stands for both messages
        self.assertEqual((state["counts"]["would_favorite"], state["counts"]["no_match"]), (0, 2))
        await self.live.auto_favorite()
        self.assertEqual(self.live.calls, [])  # never favorited by itself
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(storage, "KEPT", Path(folder)):
            response = await self.post("/api/choose", {"message": 1, "post": "7", "action": "favorite"})
        self.assertEqual(response.status, 200)  # you may still like the post...
        self.assertEqual((self.live.rows[1]["matches"][0]["state"], self.live.rows[1]["outcome"]),
                         ("favorited", "no_match"))
        self.assertEqual((deleted, self.live.leftover()), ([], []))  # ...but your own picture isn't saved
        state = await (await self.post("/api/wrong", {"message": 1, "post": "7", "site": None, "wrong": False})).json()
        self.assertEqual(self.live.rows[1]["outcome"], "favorited")  # your picture after all
        self.assertEqual(sorted(deleted), [[1], [2]])  # so it leaves Telegram

    async def test_a_probable_match_you_favorite_stays_in_telegram_until_you_call_it_your_picture(self):
        deleted = []

        class Client:
            async def get_messages(self, chat, ids):
                return SimpleNamespace(id=ids, media=None, file=None)

            async def delete_messages(self, chat, ids):
                deleted.append(ids)

        self.live.client, self.live.chat, self.live.delete_after = Client(), "channel", True
        self.live.put({**{key: value for key, value in self.live.rows[1].items() if key != "seq"},
                       "matches": [{"post": "7", "via": "fluffle", "score": 0.56, "trusted": False,
                                    "state": "would_favorite"}]})
        storage.append_rows([{key: value for key, value in self.live.rows[1].items() if key not in ("seq", "outcome")}
                             | {"outcome": "would_favorite"}])
        self.assertTrue(self.live.rows[1]["matches"][0]["probable"])  # the page asks for your yes once it's favorited
        await self.live.auto_favorite(everything=True)  # Nuke all review favorites it...
        self.assertEqual(self.live.calls[-1], ("favorite", "7"))
        self.assertEqual((self.live.rows[1]["matches"][0]["state"], self.live.rows[1]["outcome"]),
                         ("favorited", "would_favorite"))  # ...and it waits in To review
        self.assertEqual((deleted, self.live.leftover()), ([], []))
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(storage, "KEPT", Path(folder)):
            state = await (await self.post("/api/wrong", {"message": 1, "post": "7", "site": None,
                                                          "wrong": False})).json()
        self.assertEqual((state["rows"][0]["outcome"], state["rows"][0]["matches"][0]["mine"]), ("favorited", True))
        self.assertEqual(deleted, [[1]])  # your picture: its message goes
        self.assertEqual(storage.wrong_matches(), {(1, None, "7"): False})
        restarted = FakeLive()
        restarted.rows.clear()
        restarted.load_history()
        self.assertEqual(restarted.rows[1]["matches"][0].get("mine"), True)

    async def test_not_your_picture_checks_its_input(self):
        for data in ({"message": 1, "post": "8", "site": None, "wrong": True},
                     {"message": 1, "post": "7", "site": None, "wrong": "yes"},
                     {"message": 1, "post": "7", "site": "x", "wrong": True},
                     {"message": 99, "post": "7", "site": None, "wrong": True}):
            self.assertEqual((await self.post("/api/wrong", data)).status, 400, data)

    async def test_not_your_picture_lasts_after_a_restart_and_a_new_check(self):
        storage.append_rows([{key: value for key, value in self.live.rows[1].items() if key != "seq"}])
        self.live.record_wrong(1, "7", None, True)
        restarted = FakeLive()
        restarted.rows.clear()
        restarted.load_history()
        self.assertEqual((restarted.rows[1]["outcome"], restarted.rows[1]["matches"][0]["wrong"]), ("no_match", True))
        restarted.put({**restarted.rows[1], "matches": [{"post": "7", "via": "fluffle", "score": 0.99,
                                                        "trusted": True, "state": "would_favorite"}]})
        self.assertEqual(restarted.rows[1]["outcome"], "no_match")  # checked again, it found the post again
        self.assertEqual(storage.wrong_matches(), {(1, None, "7"): True})

    async def test_a_kept_card_comes_back_kept_after_a_restart_and_a_new_check(self):
        self.put_miss(5)
        storage.append_rows([{key: value for key, value in self.live.rows[5].items() if key != "seq"}])
        self.live.record_kept(5, True)
        self.live.rows.clear()
        self.live.load_history()
        self.assertEqual(self.live.rows[5]["outcome"], "kept")
        self.put_miss(5)  # checked again
        self.assertEqual((self.live.rows[5]["outcome"], self.live.rows[5]["kept_from"]), ("kept", "no_match"))

    async def test_skipping_keeps_the_message_when_only_favorites_are_deleted(self):
        deleted = []

        class Client:
            async def delete_messages(self, chat, ids):
                deleted.append(ids)

        self.live.client, self.live.chat, self.live.delete_after = Client(), "channel", True
        self.live.delete_skipped = False
        response = await self.post("/api/choose", {"message": 1, "post": "7", "action": "skip"})
        self.assertEqual((response.status, deleted), (200, []))

    async def test_nothing_is_deleted_unless_config_asks(self):
        class Client:
            async def get_messages(self, chat, ids):
                raise AssertionError("Telegram should not be asked")

        self.live.client = Client()
        self.assertEqual((await self.post("/api/choose", {"message": 1, "post": "7", "action": "favorite"})).status, 200)
        self.assertNotIn("deleted", self.live.rows[1])

    async def test_checked_messages_already_in_your_favorites_can_be_deleted_later(self):
        deleted = []

        class Client:
            async def get_messages(self, chat, ids):
                return SimpleNamespace(id=ids, media=None, file=None)

            async def delete_messages(self, chat, ids):
                deleted.append(ids)

        self.live.put({"message": 2, "date": None, "apply": False, "outcome": "already", "source": "photo",
                       "images": [], "closest": None, "missed": 0, "notes": [],
                       "matches": [{"post": "8", "via": "fluffle", "score": 0.99, "trusted": True, "state": "already"}]})
        self.live.put({"message": 4, "date": None, "apply": False, "outcome": "already", "source": "photo",
                       "images": [], "closest": None, "missed": 1, "notes": [],  # one picture found nothing
                       "matches": [{"post": "5", "via": "fluffle", "score": 0.99, "trusted": True, "state": "already"}]})
        self.assertEqual((await self.post("/api/start", {"clear": True})).status, 409)  # config.json says no
        self.live.client, self.live.delete_after = Client(), True
        self.assertEqual((await (await self.client.get("/api/state", headers=HOST)).json())["to_clear"], 1)
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(storage, "KEPT", Path(folder)):
            await self.post("/api/start", {"clear": True})
            await self.live.task
        self.assertEqual(deleted, [[2]])
        self.assertTrue(self.live.rows[2]["deleted"])
        self.assertEqual(self.live.leftover(), [])

    async def test_a_tab_gets_every_card_with_its_outcomes_however_old(self):
        with mock.patch.object(live, "FIRST_PAGE", 1):
            for message, outcome in ((2, "favorited"), (3, "skipped"), (4, "already"), (5, "no_match")):
                self.live.put({"message": message, "date": None, "apply": True, "outcome": outcome, "source": "photo",
                               "images": [], "closest": None, "missed": 0, "notes": [], "matches": []})
                self.live.rows[message]["outcome"] = outcome
            first = (await (await self.client.get("/api/state", headers=HOST)).json())["rows"]
            self.assertNotIn(2, [row["message"] for row in first])  # too old to come with the page
        found = await (await self.client.get("/api/rows?outcomes=favorited,already", headers=HOST)).json()
        self.assertEqual([row["message"] for row in found["rows"]], [2, 4])
        every = await (await self.client.get("/api/rows?outcomes=all", headers=HOST)).json()
        self.assertEqual([row["message"] for row in every["rows"]], [1, 2, 3, 4, 5])
        none = await (await self.client.get("/api/rows?outcomes=", headers=HOST)).json()
        self.assertEqual(none["rows"], [])

    async def test_the_totals_are_counted_again_only_after_a_change(self):
        async def state(after=0):
            return await (await self.client.get(f"/api/state?after={after}", headers=HOST)).json()

        first = await state()
        with mock.patch.object(self.live, "counts", wraps=self.live.counts) as counts:
            again = await state(first["seq"])
            self.assertEqual((again["counts"], again["rows"]), (first["counts"], []))
            self.assertEqual(counts.call_count, 0)  # nothing changed since
            self.live.put({"message": 9, "date": None, "apply": False, "outcome": "no_match", "source": "photo",
                           "images": [], "closest": None, "missed": 0, "notes": [], "matches": []})
            later = await state(first["seq"])
            self.assertEqual(counts.call_count, 1)
        self.assertEqual(later["counts"]["no_match"], first["counts"]["no_match"] + 1)
        self.assertEqual([row["message"] for row in later["rows"]], [9])

    def test_each_tab_counts_its_cards_once_and_a_miss_you_said_isnt_yours_has_its_own(self):
        def row(message, outcome, matches=(), tweets=()):
            return {"message": message, "outcome": outcome, "matches": list(matches), "tweets": list(tweets)}

        mine = {"post": "7", "state": "would_favorite"}
        tweet = {"url": "https://x.com/a/status/1"}
        self.assertEqual(live.cards([
            row(1, "would_favorite", [mine]), row(2, "would_favorite", [mine]),  # the same post: one card
            row(3, "no_match"), row(4, "twitter", tweets=[tweet]), row(5, "twitter", tweets=[tweet]),
            row(6, "no_match", [{"post": "8", "state": "would_favorite", "wrong": True}]),
            row(7, "favorited", [{"post": "9", "site": "furaffinity", "state": "favorited"}]),
            row(8, "already", [{"post": "9", "site": "furaffinity", "state": "already"}]),
        ]), {"all": 5, "would_favorite": 1, "manual": 2, "not_mine": 1, "favorites": 1})

    async def test_find_looks_up_a_message_or_post_number_among_every_card(self):
        found = await (await self.client.get("/api/find?q=%237", headers=HOST)).json()  # post 7 of message 1
        self.assertEqual([row["message"] for row in found["rows"]], [1])
        found = await (await self.client.get("/api/find?q=1", headers=HOST)).json()
        self.assertEqual([row["message"] for row in found["rows"]], [1])
        self.assertEqual((await (await self.client.get("/api/find?q=2", headers=HOST)).json())["rows"], [])
        self.assertEqual((await self.client.get("/api/find?q=cat", headers=HOST)).status, 400)

    async def test_e621_pictures_come_in_two_sizes_through_the_program(self):
        asked = []

        async def get(url):
            asked.append(url)
            return httpx.Response(200, content=b"jpeg", headers={"content-type": "image/jpeg"},
                                  request=httpx.Request("GET", url))

        self.live.http = SimpleNamespace(get=get)
        for query in ("", "?size=large", "", "?size=large"):
            response = await self.client.get(f"/e621/7{query}", headers=HOST, allow_redirects=False)
            self.assertEqual((response.status, response.content_type, await response.read()),
                             (200, "image/jpeg", b"jpeg"))
        # The second time, both sizes come from the program's memory without asking e621.
        self.assertEqual(asked, ["https://static1.e621.net/7-small.jpg", "https://static1.e621.net/7-large.jpg"])

    async def test_an_e621_picture_that_failed_is_asked_for_again(self):
        answers = [httpx.Response(503), httpx.Response(200, content=b"jpeg", headers={"content-type": "image/jpeg"})]

        async def get(url):
            answer = answers.pop(0)
            answer.request = httpx.Request("GET", url)
            return answer

        self.live.http = SimpleNamespace(get=get)
        self.assertEqual((await self.client.get("/e621/7", headers=HOST)).status, 503)
        self.assertEqual((await self.client.get("/e621/7", headers=HOST)).status, 200)

    async def test_e621_picture_links_are_asked_once_even_across_restarts(self):
        for post in ("7", "404", "7", "404"):
            await self.client.get(f"/e621/{post}", headers=HOST, allow_redirects=False)
        self.assertEqual(self.live.calls, [("posts", ("7",)), ("posts", ("404",))])
        restarted = FakeLive()
        restarted.load_previews()
        self.assertEqual(restarted.previews, {"7": {"preview": "https://static1.e621.net/7-small.jpg",
                                                    "large": "https://static1.e621.net/7-large.jpg"}, "404": None})

    async def test_a_fur_affinity_match_is_favorited_on_fur_affinity(self):
        self.live.put_fa_match()
        with mock.patch.object(furaffinity, "browser_choice", return_value="favorited") as browser:
            state = await (await self.choose("favorite", 3, "9")).json()
            browser.assert_awaited_once_with("9", "favorite")
        self.assertEqual(state["rows"][0]["outcome"], "favorited")
        self.assertEqual(self.live.calls, [])

    async def test_fur_affinity_large_image(self):
        response = await self.client.get("/fa/9", headers=HOST, allow_redirects=False)
        self.assertEqual(response.headers["Location"], "https://d.furaffinity.net/art/someone/9.png")

    async def test_a_deleted_e621_post_says_so_instead_of_showing_a_picture(self):
        response = await self.client.get("/e621/404", headers=HOST, allow_redirects=False)
        self.assertEqual(response.status, 404)
        self.assertEqual(await response.text(), "Deleted from e621")

    async def test_after_fur_affinity_fails_a_picture_the_others_fail_at_once_for_a_while(self):
        refused = mock.AsyncMock(side_effect=furaffinity.Unavailable("logged out"))
        with mock.patch.object(self.live.fa, "image_url", refused):
            for post in ("9", "10"):
                response = await self.client.get(f"/fa/{post}", headers=HOST, allow_redirects=False)
                self.assertEqual(response.status, 503)
                self.assertEqual(await response.text(), picture_routes.FA_IMAGE_DOWN)
        refused.assert_awaited_once_with("9")
        self.live.fa_images_down_until = 0.0  # the pause is over
        response = await self.client.get("/fa/10", headers=HOST, allow_redirects=False)
        self.assertEqual(response.headers["Location"], "https://d.furaffinity.net/art/someone/10.png")

    async def test_without_a_fur_affinity_login_the_browser_can_open_and_cancel_without_saving(self):
        self.live.put_fa_match()
        self.live.fa, self.live.fa_off = None, "Log in to furaffinity.net in Firefox or Zen."
        with mock.patch.object(furaffinity, "browser_choice",
                               side_effect=furaffinity.Unavailable("Fur Affinity window closed.")) as browser:
            response = await self.choose("favorite", 3, "9")
            browser.assert_awaited_once_with("9", "favorite")
        self.assertEqual(response.status, 503)
        self.assertIn("window closed", await response.text())
        self.assertEqual(self.live.match_state(3, "9", "furaffinity"), "would_favorite")
        self.assertEqual((await self.choose("skip", 3, "9")).status, 200)

    def put_twitter_find(self, message, tweet):
        self.live.put({"message": message, "date": None, "apply": False, "outcome": "twitter", "source": "photo",
                       "images": [], "closest": None, "missed": 1, "notes": [], "matches": [],
                       "tweets": [{"url": f"https://twitter.com/artist/status/{tweet}", "via": "fluffle",
                                   "score": 0.97, "trusted": True, "thumb": None}]})

    async def test_twitter_finds_download_as_one_zip_of_originals_without_the_left_out_ones(self):
        def x(request):
            if request.url.host == "api.fxtwitter.com":
                if request.url.path.endswith("/404"):
                    return httpx.Response(404)
                photos = [{"url": f"https://pbs.twimg.com/media/{name}.jpg?name=large"} for name in "ab"]
                return httpx.Response(200, json={"code": 200, "tweet": {"media": {"photos": photos}}})
            return httpx.Response(200, content=request.url.query)

        class File:
            mime_type, ext = "image/jpeg", ".jpg"

        class Message:
            file = File()

            async def download_media(self, _):
                return b"telegram copy"

        class Client:
            async def get_messages(self, chat, ids):
                return Message()

        self.live.http = httpx.AsyncClient(transport=httpx.MockTransport(x))
        self.addAsyncCleanup(self.live.http.aclose)
        self.live.client = Client()
        for message, tweet in ((10, 5), (11, 404), (12, 6), (13, 5)):
            self.put_twitter_find(message, tweet)
        selection = (await (await self.post("/api/zip-selection", {"skip": [12]})).json())["selection"]
        response = await self.client.get(f"/twitter.zip?selection={selection}", headers=HOST)
        self.assertEqual(response.headers["Content-Type"], "application/zip")
        archive = zipfile.ZipFile(io.BytesIO(await response.read()))
        self.assertEqual(archive.namelist(), ["artist_5_1.jpg", "artist_5_2.jpg", "telegram_11.jpg", "not downloaded.txt"])
        self.assertEqual(archive.read("artist_5_1.jpg"), b"name=orig")
        self.assertEqual(archive.read("telegram_11.jpg"), b"telegram copy")
        self.assertIn("Message #11: the post is deleted", archive.read("not downloaded.txt").decode())

    async def test_misses_download_as_one_zip_of_the_pictures_you_saved(self):
        asked = []

        def x(request):
            asked.append(request.url.host)
            return httpx.Response(200, content=request.url.query)

        class File:
            mime_type, ext = "image/jpeg", ".jpg"

        class Message:
            file = File()

            async def download_media(self, _):
                return b"telegram copy"

        class Client:
            async def get_messages(self, chat, ids):
                return Message()

        self.live.http = httpx.AsyncClient(transport=httpx.MockTransport(x))
        self.addAsyncCleanup(self.live.http.aclose)
        self.live.client = Client()
        for message, images in ((20, ["https://pbs.twimg.com/media/a.jpg?name=small"]), (21, ["/thumb/21"]),
                                (22, []), (23, ["/thumb/23"]), (24, ["https://example.com/a.jpg"])):
            self.live.put({"message": message, "date": None, "apply": False, "outcome": "no_match",
                           "source": "photo", "images": images, "matches": [], "closest": None, "missed": 1,
                           "notes": []})
        left_out = list(range(1000, 6000)) + [23]  # far more numbers than an address can hold
        selection = await (await self.post("/api/zip-selection", {"skip": left_out})).json()
        response = await self.client.get(f"/no-match.zip?selection={selection['selection']}", headers=HOST)
        archive = zipfile.ZipFile(io.BytesIO(await response.read()))
        self.assertEqual(archive.namelist(), ["tweet_20_1.jpg", "telegram_21.jpg", "not downloaded.txt"])
        self.assertEqual(archive.read("tweet_20_1.jpg"), b"name=orig")
        problems = archive.read("not downloaded.txt").decode()
        self.assertIn("Message #22: the check had no picture to search", problems)
        self.assertIn("Message #24: picture 1 is not on X", problems)
        self.assertEqual(asked, ["pbs.twimg.com"])  # never a site named by the saved results
        # Only the pictures that went into the zip move to Downloaded, and that survives a restart.
        states = {m: self.live.rows[m]["outcome"] for m in (20, 21, 22, 23, 24)}
        self.assertEqual(states, {20: "downloaded", 21: "downloaded", 22: "no_match", 23: "no_match", 24: "no_match"})
        self.assertEqual(self.live.counts()["downloaded"], 2)
        again = FakeLive()
        again.rows = {m: {**row, "outcome": "no_match"} for m, row in self.live.rows.items()}
        again.load_history()
        self.assertEqual({m: again.rows[m]["outcome"] for m in (20, 21, 22)},
                         {20: "downloaded", 21: "downloaded", 22: "no_match"})

    async def test_a_download_selection_must_be_known_and_well_formed(self):
        self.assertEqual((await self.post("/api/zip-selection", {"skip": "1,2"})).status, 400)
        self.assertEqual((await self.client.get("/no-match.zip?selection=nope", headers=HOST)).status, 400)

    async def test_a_zip_needs_a_selection_the_page_made_so_other_sites_cannot_start_one(self):
        self.live.put({"message": 20, "date": None, "apply": False, "outcome": "no_match", "source": "photo",
                       "images": ["/thumb/20"], "matches": [], "closest": None, "missed": 1, "notes": []})
        for address in ("/no-match.zip", "/no-match.zip?skip=1", "/twitter.zip"):
            self.assertEqual((await self.client.get(address, headers=HOST)).status, 400, address)
        self.assertEqual(self.live.rows[20]["outcome"], "no_match")

    async def test_a_telegram_refusal_leaves_only_that_message_out_of_a_zip(self):
        class File:
            mime_type, ext = "image/jpeg", ".jpg"

        class Message:
            file = File()

            def __init__(self, number):
                self.number = number

            async def download_media(self, _):
                if self.number == 21:
                    raise FileReferenceExpiredError(request=None)
                return b"telegram copy"

        class Client:
            async def get_messages(self, chat, ids):
                return Message(ids)

        self.live.client = Client()
        for message in (20, 21, 22):
            self.live.put({"message": message, "date": None, "apply": False, "outcome": "no_match",
                           "source": "photo", "images": [f"/thumb/{message}"], "matches": [], "closest": None,
                           "missed": 1, "notes": []})
        selection = (await (await self.post("/api/zip-selection", {"skip": []})).json())["selection"]
        response = await self.client.get(f"/no-match.zip?selection={selection}", headers=HOST)
        archive = zipfile.ZipFile(io.BytesIO(await response.read()))
        self.assertEqual(archive.namelist(), ["telegram_20.jpg", "telegram_22.jpg", "not downloaded.txt"])
        self.assertIn("Message #21: Telegram could not send it", archive.read("not downloaded.txt").decode())
        self.assertEqual({m: self.live.rows[m]["outcome"] for m in (20, 21, 22)},
                         {20: "downloaded", 21: "no_match", 22: "downloaded"})

    async def test_auto_favorites_the_waiting_near_copies_of_well_liked_posts(self):
        self.live.e621_posts = {"30": {"favorited": False, "score": 150},
                                "31": {"favorited": False, "score": outcomes.AUTO_MIN_SCORE - 1},
                                "32": {"favorited": True, "score": 900}, "35": {"favorited": False, "score": 900}}
        for message, post, score in ((30, "30", 0.97), (31, "31", 0.97), (32, "32", 0.97), (33, "30", 0.97),
                                     (34, "34", outcomes.AUTO_MIN_MATCH - 0.001), (35, "35", 0.97)):
            self.live.put({"message": message, "date": None, "apply": False, "outcome": "would_favorite",
                           "source": "photo", "images": [], "closest": None, "missed": 0, "notes": [],
                           "matches": [{"post": post, "via": "fluffle", "score": score, "trusted": True,
                                        "state": "would_favorite"}]})
        ask = self.live.e621.posts

        async def ask_then_skip_on_the_page(posts):
            found = await ask(posts)
            self.live.set_state(35, "35", "skipped")  # you choose on the page while the job waits for e621
            return found

        self.live.e621.posts = ask_then_skip_on_the_page
        await self.live.auto_favorite()
        self.assertEqual(self.live.calls, [("posts", ("7", "30", "31", "32", "35")), ("favorite", "30")])  # 7: e621 has no score for it
        states = {message: self.live.rows[message]["matches"][0] for message in range(30, 36)}
        self.assertEqual({m: (f["state"], f.get("auto", False)) for m, f in states.items()},
                         {30: ("favorited", True), 31: ("would_favorite", False), 32: ("already", False),
                          33: ("already", False), 34: ("would_favorite", False), 35: ("skipped", False)})
        self.assertIn('"auto": true', storage.RESULTS.read_text())
        self.assertIn("31", self.live.previews)  # the scores came with the picture links

    async def test_auto_favoriting_leaves_videos_and_gifs_for_you_unless_their_message_links_the_post(self):
        self.live.e621_posts = {post: {"favorited": False, "score": 900} for post in ("40", "41", "42")}
        for message, source, via in ((40, "video", "fluffle"), (41, "gif", "fluffle"), (42, "video", "link")):
            self.live.put({"message": message, "date": None, "apply": False, "outcome": "would_favorite",
                           "source": source, "images": [], "closest": None, "missed": 0, "notes": [],
                           "matches": [{"post": str(message), "via": via, "score": 0.99, "trusted": True,
                                        "state": "would_favorite"}]})
        await self.live.auto_favorite()
        self.assertEqual({m: self.live.rows[m]["matches"][0]["state"] for m in (40, 41, 42)},
                         {40: "would_favorite", 41: "would_favorite", 42: "favorited"})

    async def test_auto_favoriting_leaves_a_match_that_may_be_another_picture_waiting_when_its_post_is_saved(self):
        self.live.e621_posts = {post: {"favorited": True, "score": 900} for post in ("50", "51", "52")}
        for message, trusted, in_favorites in ((50, False, False), (51, False, True), (52, True, False)):
            self.live.put({"message": message, "date": None, "apply": False, "outcome": "would_favorite",
                           "source": "photo", "images": [], "closest": None, "missed": 0, "notes": [],
                           "matches": [{"post": str(message), "via": "fluffle", "score": 0.88, "trusted": trusted,
                                        "state": "would_favorite", **({"in_favorites": True} if in_favorites else {})}]})
        await self.live.auto_favorite()
        self.assertEqual({m: self.live.rows[m]["matches"][0]["state"] for m in (50, 51, 52)},
                         {50: "would_favorite", 51: "would_favorite", 52: "already"})
        # 7 is the fixture's own waiting match; 51 was found in your favorites already
        self.assertEqual(self.live.calls, [("posts", ("7", "50", "52"))])

    def bluesky_card(self, message, post_key, score=0.95, trusted=True):
        self.live.put({"message": message, "date": None, "apply": False, "outcome": "twitter", "source": "photo",
                       "images": [], "closest": None, "missed": 1, "notes": [], "matches": [],
                       "tweets": [{"url": f"https://bsky.app/profile/artist.bsky.social/post/{post_key}",
                                   "via": "fluffle", "score": score, "trusted": trusted, "thumb": None}]})

    def fake_bluesky(self, likes):
        calls, live = [], self.live

        class Bluesky:
            async def state(self, post):
                return {"count": likes[post[1]], "liked": ("liked", post[1]) in calls}

            async def like(self, post):
                calls.append(("liked", post[1]))
                return True

        live.bluesky = Bluesky()
        return calls

    async def test_auto_likes_trusted_bluesky_posts_that_enough_people_liked(self):
        for message, key, score, trusted in ((60, "popular", 0.95, True), (61, "quiet", 0.95, True),
                                            (62, "weak", 0.5, True), (63, "unsure", 0.95, False)):
            self.bluesky_card(message, key, score, trusted)
        calls = self.fake_bluesky({"popular": 50, "quiet": 2, "weak": 99, "unsure": 99})
        await self.live.auto_favorite()
        self.assertEqual(calls, [("liked", "popular")])
        shown = {m: self.live.rows[m]["tweets"][0].get("like") for m in (60, 61, 62, 63)}
        self.assertEqual(shown, {60: {"count": 50, "liked": True}, 61: {"count": 2, "liked": False}, 62: None, 63: None})

    async def test_a_like_survives_a_new_check_and_a_restart(self):
        self.bluesky_card(60, "popular")
        storage.append_rows([{k: v for k, v in self.live.rows[60].items() if k != "seq"}])
        self.fake_bluesky({"popular": 50})
        await self.live.auto_favorite()
        again = {**self.live.rows[60], "tweets": [{k: v for k, v in self.live.rows[60]["tweets"][0].items() if k != "like"}]}
        self.live.put(again)
        self.assertTrue(self.live.rows[60]["tweets"][0]["like"]["liked"])
        restarted = FakeLive()
        restarted.rows.clear()
        restarted.load_history()
        self.assertEqual(restarted.rows[60]["tweets"][0]["like"], {"count": 50, "liked": True})

    async def test_the_page_can_like_a_bluesky_post_and_is_told_when_it_is_not_connected(self):
        self.bluesky_card(60, "popular")
        url = self.live.rows[60]["tweets"][0]["url"]
        refused = await self.post("/api/like", {"message": 60, "url": url, "liked": True})
        self.assertEqual(refused.status, 409)
        self.fake_bluesky({"popular": 50})
        state = await (await self.post("/api/like", {"message": 60, "url": url, "liked": True})).json()
        self.assertEqual([r["tweets"][0]["like"] for r in state["rows"] if r["message"] == 60], [{"count": 50, "liked": True}])
        elsewhere = await self.post("/api/like", {"message": 60, "url": "https://example.com/x", "liked": True})
        self.assertEqual(elsewhere.status, 400)

    async def test_the_page_can_like_a_tweet_through_the_x_window(self):
        self.live.put({"message": 70, "date": None, "apply": False, "outcome": "twitter", "source": "photo",
                       "images": [], "closest": None, "missed": 1, "notes": [], "matches": [],
                       "tweets": [{"url": "https://x.com/artist/status/555", "via": "fluffle", "score": 0.9,
                                   "trusted": True, "thumb": None}]})
        opened = []

        async def window(tweet, action="like"):
            opened.append((tweet, action))
            return "liked"

        async def count(http, tweet):
            return 321

        with mock.patch.object(tweet_likes.x_window, "like_in_window", window), \
                mock.patch.object(tweet_likes, "tweet_like_count", count):
            state = await (await self.post("/api/like", {"message": 70, "url": "https://x.com/artist/status/555",
                                                         "liked": True})).json()
        self.assertEqual(opened, [("555", "like")])
        self.assertEqual([r["tweets"][0]["like"] for r in state["rows"] if r["message"] == 70],
                         [{"count": 321, "liked": True}])

    async def test_auto_favorites_waiting_fur_affinity_matches_liked_by_enough_of_their_views(self):
        self.live.fa_pages = {"40": (500, 30, False), "41": (500, 9, False), "42": (500, 30, True)}
        for message, post in ((40, "40"), (41, "41"), (42, "42")):
            self.live.put({"message": message, "date": None, "apply": False, "outcome": "would_favorite",
                           "source": "photo", "images": [], "closest": None, "missed": 0, "notes": [],
                           "matches": [{"post": post, "via": "fluffle", "score": 0.9, "trusted": True,
                                        "site": "furaffinity", "state": "would_favorite"}]})
        await self.live.auto_favorite()
        self.assertNotIn(("posts", ("40", "41", "42")), self.live.calls)  # never sent to e621
        states = {m: self.live.rows[m]["matches"][0]["state"] for m in (40, 41, 42)}
        self.assertEqual(states, {40: "favorited", 41: "would_favorite", 42: "already"})
        self.assertEqual(self.live.notices[-1], "Auto-favorited 1 waiting match.")

    async def test_opens_the_waiting_fur_affinity_posts_in_the_browser_a_few_at_a_time(self):
        for message, post in ((40, "40"), (41, "41"), (42, "42")):
            self.live.put({"message": message, "date": None, "apply": False, "outcome": "would_favorite",
                           "source": "photo", "images": [], "closest": None, "missed": 0, "notes": [],
                           "matches": [{"post": post, "via": "fluffle", "score": 0.9, "trusted": True,
                                        "site": "furaffinity", "state": "would_favorite"}]})
        with mock.patch.object(live.webbrowser, "open_new_tab") as browser:
            await self.post("/api/open-fa", {"count": 2})
            await self.post("/api/open-fa", {"count": 2})
            bad = await self.post("/api/open-fa", {"count": 0})
        self.assertEqual([call.args[0] for call in browser.call_args_list],
                         [f"https://www.furaffinity.net/view/{post}/#tg-fav={TOKEN}&port={server.PORT}" for post in ("40", "41", "42")])
        self.assertEqual(bad.status, 400)
        self.assertEqual(self.live.notices[-1], "Opened 1 Fur Affinity post in your browser, 0 left.")

    async def test_a_fur_affinity_post_you_favorited_yourself_can_be_marked_done_without_asking_the_site(self):
        self.live.put({"message": 50, "date": None, "apply": False, "outcome": "would_favorite", "source": "photo",
                       "images": [], "closest": None, "missed": 0, "notes": [],
                       "matches": [{"post": "50", "via": "fluffle", "score": 0.9, "trusted": True,
                                    "site": "furaffinity", "state": "would_favorite"}]})
        self.live.fa = None  # Fur Affinity is blocked: nothing may be sent to it
        self.assertEqual((await self.post("/api/choose", {"message": 1, "post": "7", "action": "done"})).status, 400)
        response = await self.post("/api/choose", {"message": 50, "post": "50", "action": "done"})
        self.assertEqual(response.status, 200)
        self.assertEqual(self.live.rows[50]["matches"][0]["state"], "already")
        self.assertEqual(self.live.calls, [])

    async def test_a_placeholder_message_count_from_telegram_is_not_shown_as_the_total(self):
        async def ask(request):
            return mock.Mock(count=2**31 - 1, offset_id_offset=40, messages=[])

        self.live.client = ask
        with mock.patch.object(storage, "read_position", return_value=100):
            await live.Live.refresh_progress(self.live)
        self.assertEqual((self.live.total, self.live.done), (40, 0))

    async def test_nuke_favorites_every_waiting_match_whatever_its_score(self):
        self.live.e621_posts = {"7": {"favorited": False, "score": 1}}  # far below the automatic rule
        self.live.put({"message": 60, "date": None, "apply": False, "outcome": "would_favorite", "source": "photo",
                       "images": [], "closest": None, "missed": 0, "notes": [],
                       "matches": [{"post": "60", "via": "fluffle", "score": 0.5, "trusted": False,
                                    "site": "furaffinity", "state": "would_favorite"}]})
        self.live.fa_pages = {"60": (50, 0, False)}  # too few views and favorites for the rule
        await self.live.auto_favorite()
        self.assertEqual(self.live.rows[1]["matches"][0]["state"], "would_favorite")
        await self.live.auto_favorite(everything=True)
        self.assertEqual(self.live.rows[1]["matches"][0]["state"], "favorited")
        self.assertEqual(self.live.rows[60]["matches"][0]["state"], "favorited")

    async def test_the_browser_script_reports_a_post_it_favorited(self):
        self.live.put({"message": 70, "date": None, "apply": False, "outcome": "would_favorite", "source": "photo",
                       "images": [], "closest": None, "missed": 0, "notes": [],
                       "matches": [{"post": "70", "via": "fluffle", "score": 0.9, "trusted": True,
                                    "site": "furaffinity", "state": "would_favorite"}]})
        self.assertEqual((await self.post("/api/fa-done", {"post": "x"})).status, 400)
        self.assertEqual((await self.post("/api/fa-done", {"post": "70"})).status, 200)
        self.assertEqual(self.live.rows[70]["matches"][0]["state"], "already")
        self.assertEqual(self.live.rows[1]["matches"][0]["state"], "would_favorite")

    def put_fa(self, message, post):
        self.live.put({"message": message, "date": None, "apply": False, "outcome": "would_favorite",
                       "source": "photo", "images": [], "closest": None, "missed": 0, "notes": [],
                       "matches": [{"post": post, "via": "fluffle", "score": 0.9, "trusted": True,
                                    "site": "furaffinity", "state": "would_favorite"}]})

    async def test_the_browser_script_reports_a_post_skipped_then_favorited_then_removed(self):
        self.put_fa(71, "71")
        self.assertEqual((await self.post("/api/fa-skip", {"post": "x"})).status, 400)
        self.assertEqual((await self.post("/api/fa-skip", {"post": "71"})).status, 200)
        self.assertEqual(self.live.rows[71]["matches"][0]["state"], "skipped")
        # +Fav pressed after Skip: it is in your favorites after all.
        self.assertEqual((await self.post("/api/fa-done", {"post": "71"})).status, 200)
        self.assertEqual(self.live.rows[71]["matches"][0]["state"], "already")
        # -Fav pressed on the site after that: you don't want it.
        self.assertEqual((await self.post("/api/fa-skip", {"post": "71"})).status, 200)
        self.assertEqual(self.live.rows[71]["matches"][0]["state"], "skipped")

    async def test_picked_posts_open_ten_tabs_at_a_time_and_the_next_when_one_reports(self):
        for number in range(12):
            self.put_fa(100 + number, str(500 + number))
        with mock.patch.object(live.webbrowser, "open_new_tab") as opened:
            # "7" waits on e621, not on Fur Affinity, and "999" isn't on any card: neither opens.
            posts = [str(500 + number) for number in range(12)] + ["7", "999", "500"]
            self.assertEqual((await self.post("/api/fa-favorite", {"posts": posts})).status, 200)
            self.assertEqual(opened.call_count, live.FA_TABS)
            self.assertTrue(opened.call_args_list[0].args[0].endswith(f"/view/500/#tg-fav={TOKEN}&port={server.PORT}&auto=1"))
            self.assertEqual(self.live.state(0)["fa_left"], 12)
            await self.post("/api/fa-done", {"post": "500"})
            self.assertEqual(opened.call_count, live.FA_TABS + 1)
            await self.post("/api/fa-gone", {"post": "501"})
            self.assertEqual(self.live.rows[101]["matches"][0]["state"], "gone")
            self.assertEqual(opened.call_count, 12)
            self.assertEqual(self.live.state(0)["fa_left"], 10)
            # A tab that never reports gives its place up.
            self.live.fill_fa_tabs(now=time.monotonic() + live.FA_TAB_WAIT + 1)
            self.assertEqual(self.live.state(0)["fa_left"], 0)
            self.assertEqual((await self.post("/api/fa-favorite", {"posts": ["x"]})).status, 400)

    async def test_stop_forgets_the_picked_posts_not_opened_yet(self):
        for number in range(12):
            self.put_fa(100 + number, str(500 + number))
        with mock.patch.object(live.webbrowser, "open_new_tab") as opened:
            await self.post("/api/fa-favorite", {"posts": [str(500 + number) for number in range(12)]})
            await self.post("/api/fa-stop", {})
            await self.post("/api/fa-done", {"post": "500"})
        self.assertEqual(opened.call_count, live.FA_TABS)
        self.assertEqual(self.live.state(0)["fa_left"], 0)

    async def test_the_page_skips_several_fur_affinity_posts_at_once(self):
        self.put_fa(100, "500")
        self.put_fa(101, "501")
        self.assertEqual((await self.post("/api/fa-skip", {"posts": ["500", "501"]})).status, 200)
        await asyncio.gather(*self.live.background)
        self.assertEqual([self.live.rows[m]["matches"][0]["state"] for m in (100, 101)], ["skipped", "skipped"])
        self.assertEqual((await self.post("/api/fa-skip", {"posts": "500"})).status, 400)

    async def test_the_browser_script_can_be_installed_from_the_program(self):
        response = await self.client.get("/fa-autofav.user.js", headers=HOST)
        self.assertEqual(response.status, 200)
        self.assertIn("==UserScript==", await response.text())

    async def test_to_review_counts_only_the_cards_listed_there(self):
        before = self.live.counts()["would_favorite"]  # the card made by FakeLive
        self.live.put({"message": 80, "date": None, "apply": False, "outcome": "favorited", "source": "photo",
                       "images": [], "closest": None, "missed": 0, "notes": [],
                       "matches": [{"post": "80", "via": "fluffle", "score": 0.9, "trusted": True, "state": "favorited"},
                                   {"post": "81", "via": "fluffle", "score": 0.9, "trusted": False,
                                    "state": "would_favorite"}]})
        self.assertEqual(self.live.rows[80]["outcome"], "favorited")
        self.assertEqual(self.live.counts()["would_favorite"], before)

    async def test_a_submission_deleted_from_fur_affinity_does_not_break_the_counts(self):
        self.live.put({"message": 92, "date": None, "apply": False, "outcome": "favorited", "source": "photo",
                       "images": [], "closest": None, "missed": 0, "notes": [],
                       "matches": [{"post": "92", "via": "fluffle", "score": 0.9, "trusted": True, "state": "favorited"},
                                   {"post": "93", "via": "fluffle", "score": 0.95, "trusted": True,
                                    "site": "furaffinity", "state": "gone"}]})
        self.assertEqual(self.live.counts()["gone"], 1)

    async def test_a_fur_affinity_copy_stops_waiting_once_the_picture_is_in_e621_favorites(self):
        e621 = {"post": "7", "via": "fluffle", "score": 0.88, "trusted": False, "state": "favorited"}
        fa = {"post": "8", "via": "link", "score": None, "trusted": False, "site": "furaffinity",
              "state": "would_favorite"}
        self.assertEqual(outcomes.outcome_of([{**e621, "state": "already"}, fa]), "already")
        before = self.live.counts()["would_favorite"]
        self.live.put({"message": 50, "date": None, "apply": False, "outcome": "would_favorite",
                       "source": "photo", "images": [], "closest": None, "missed": 0, "notes": [],
                       "matches": [e621, fa]})
        self.assertEqual(self.live.counts()["would_favorite"], before)
        await self.live.auto_favorite()
        self.assertNotIn(("fa page", "8"), self.live.calls)
        await self.choose("undo", 50, "7")
        self.assertEqual(self.live.rows[50]["outcome"], "would_favorite")

    async def test_remembers_the_posts_you_turned_down_for_later_checks(self):
        await self.choose("skip", 1, "7")
        self.assertEqual(self.live.refused, {(None, "7"): "skipped"})
        await self.choose("favorite", 1, "7")
        self.assertEqual(self.live.refused, {})

    async def test_one_choice_applies_to_every_message_with_the_same_post(self):
        for message in (20, 21):
            self.live.put({"message": message, "date": None, "apply": False, "outcome": "would_favorite",
                           "source": "photo", "images": [], "closest": None, "missed": 0, "notes": [],
                           "matches": [{"post": "7", "via": "fluffle", "score": 0.97, "trusted": True,
                                        "state": "would_favorite"}]})
        self.live.put_fa_match()
        self.live.rows[3]["matches"][0]["post"] = "7"  # the same number on Fur Affinity is another picture
        self.assertEqual(self.live.counts()["would_favorite"], 2)
        await self.choose("favorite", 20, "7")
        self.assertEqual(self.live.calls, [("favorite", "7")])
        self.assertEqual([self.live.match_state(m, "7", site) for m, site in
                          ((1, None), (20, None), (21, None), (3, "furaffinity"))],
                         ["favorited", "favorited", "favorited", "would_favorite"])
        self.assertEqual(self.live.counts()["favorited"], 1)

    async def test_auto_favoriting_runs_beside_a_check_and_stops_on_its_own(self):
        self.live.auto_favorite = lambda *_: asyncio.Event().wait()
        state = await (await self.post("/api/start", {"auto": True})).json()
        self.assertEqual((state["auto_running"], state["running"]), (True, False))
        self.assertIn("Auto-favoriting", state["notices"][-1])
        self.assertEqual((await self.post("/api/start", {"auto": True})).status, 409)
        state = await (await self.post("/api/start", {"workers": 2})).json()
        self.assertEqual((state["auto_running"], state["running"]), (True, True))
        state = await (await self.post("/api/stop", {"auto": True})).json()
        self.assertEqual((state["auto_running"], state["running"]), (False, True))
        state = await (await self.post("/api/stop", {})).json()
        self.assertFalse(state["running"])

    async def test_auto_favoriting_can_take_a_new_rule_and_nuking_says_so(self):
        before = outcomes.auto_rule()
        self.addCleanup(outcomes.set_auto_rule, before)
        self.live.auto_favorite = lambda *_: asyncio.Event().wait()
        response = await self.post("/api/start", {"auto": True, "rule": {**before, "match": 2}})
        self.assertEqual((response.status, outcomes.auto_rule()), (400, before))  # refused: nothing changes
        rule = {"match": 0.9, "score": 100, "fa_ratio": 0.05, "fa_views": 50}
        state = await (await self.post("/api/start", {"auto": True, "rule": rule})).json()
        self.assertEqual((state["auto_rule"], state["nuking"]), (rule, False))
        await self.post("/api/stop", {"auto": True})
        state = await (await self.post("/api/start", {"nuke": True})).json()
        self.assertTrue(state["nuking"])
        await self.post("/api/stop", {"auto": True})

    async def test_the_page_learns_which_job_runs(self):
        self.live.check_all = self.live.recheck = lambda: asyncio.Event().wait()
        state = await (await self.post("/api/start", {})).json()
        self.assertEqual(state["job"], "check")
        state = await (await self.post("/api/stop", {})).json()
        self.assertIsNone(state["job"])
        state = await (await self.post("/api/start", {"misses": True})).json()
        self.assertEqual(state["job"], "recheck")
        await self.post("/api/stop", {})

    async def choose(self, action, message=1, post="7"):
        return await self.post("/api/choose", {"message": message, "post": post, "action": action})

    async def test_a_match_waits_until_you_favorite_it_then_can_be_undone(self):
        self.assertEqual(self.live.calls, [])
        state = await (await self.choose("favorite")).json()
        self.assertEqual(state["rows"][0]["outcome"], "favorited")
        state = await (await self.choose("undo")).json()
        self.assertEqual(state["rows"][0]["outcome"], "undone")
        self.assertEqual(self.live.calls, [("favorite", "7"), ("unfavorite", "7")])

    async def test_skip_touches_nothing_on_e621_and_survives_a_restart(self):
        state = await (await self.choose("skip")).json()
        self.assertEqual(state["rows"][0]["outcome"], "skipped")
        self.assertEqual(self.live.calls, [])
        restarted = FakeLive()
        restarted.load_history()
        self.assertEqual(restarted.rows[1]["outcome"], "skipped")

    async def test_each_card_remembers_the_order_of_its_last_choice_even_after_a_restart_or_a_new_check(self):
        second = {"message": 2, "date": None, "apply": False, "outcome": "would_favorite", "source": "photo",
                  "images": [], "closest": None, "missed": 0, "notes": [],
                  "matches": [{"post": "8", "via": "fluffle", "score": 0.95, "trusted": True,
                               "state": "would_favorite"}]}
        self.live.put(dict(second, matches=[dict(second["matches"][0])]))
        self.assertNotIn("chosen", self.live.rows[1])
        await self.choose("favorite")
        await self.choose("skip", message=2, post="8")
        await self.choose("undo")
        await self.choose("favorite", message=1, post="404")  # no such match: not a choice of this card
        chosen = {message: row["chosen"] for message, row in self.live.rows.items()}
        self.assertGreater(chosen[1], chosen[2])
        restarted = FakeLive()
        restarted.put(dict(second, matches=[dict(second["matches"][0])]))
        restarted.load_history()
        self.assertEqual({message: row["chosen"] for message, row in restarted.rows.items()}, chosen)
        restarted.report(dict(second, matches=[dict(second["matches"][0])]))  # checked again
        self.assertEqual(restarted.rows[2]["chosen"], chosen[2])

    async def test_a_card_the_check_favorited_takes_its_place_among_the_choices_when_it_was_checked(self):
        def card(message, state):
            return {"message": message, "date": None, "apply": True, "outcome": state, "source": "photo",
                    "images": [], "closest": None, "missed": 0, "notes": [], "chosen": 999,
                    "matches": [{"post": str(message), "via": "fluffle", "score": 0.95, "trusted": True,
                                 "state": state}]}

        storage.append_rows([card(5, "favorited"), card(6, "would_favorite"),
                             {"message": 6, "post": "6", "state": "skipped"}, card(7, "favorited"),
                             card(5, "favorited")])  # message 5 checked again later
        restarted = FakeLive()
        restarted.load_history()
        self.assertEqual([restarted.rows[message].get("chosen") for message in (1, 5, 6, 7)], [None, 1, 2, 3])
        restarted.report(card(8, "already"))  # found by a running check
        self.assertEqual(restarted.rows[8]["chosen"], 4)

    async def test_gifs_saved_as_videos_are_marked_once_and_stay_marked_after_a_restart(self):
        for message in (2, 3, 4):
            self.live.put({**self.live.rows[1], "message": message, "source": "video"})

        class Client:
            async def iter_messages(self, chat, filter):
                assert isinstance(filter, jobs.InputMessagesFilterGif)
                for number in (1, 2, 4, 99):  # 1 is a photo card, 99 has no card
                    yield SimpleNamespace(id=number)

        self.live.client = Client()
        await self.live.mark_gifs()
        self.assertEqual([self.live.rows[m]["source"] for m in (1, 2, 3, 4)], ["photo", "gif", "video", "gif"])
        self.assertTrue(self.live.gifs_marked)
        restarted = FakeLive()
        for message in (2, 3, 4):
            restarted.put({**restarted.rows[1], "message": message, "source": "video"})
        restarted.load_history()
        self.assertTrue(restarted.gifs_marked)
        self.assertEqual([restarted.rows[m]["source"] for m in (2, 3, 4)], ["gif", "video", "gif"])

    async def test_gifs_are_marked_again_at_the_next_start_when_telegram_failed(self):
        class Client:
            async def iter_messages(self, chat, filter):
                raise OSError("offline")
                yield

        self.live.client = Client()
        await self.live.mark_gifs()
        self.assertFalse(self.live.gifs_marked)
        self.assertIn("next start tries again", self.live.notices[-1])
        self.assertFalse(storage.RESULTS.exists())

    async def test_a_choice_changes_only_the_match_on_its_site_when_e621_and_fa_share_a_number(self):
        e621_seven = self.live.rows[1]["matches"][0]
        self.live.rows[1]["matches"].append({**e621_seven, "site": "furaffinity"})
        self.live.put({**self.live.rows[1], "message": 2,
                       "matches": [{**e621_seven, "site": "furaffinity"}]})  # a copy, only on Fur Affinity
        response = await self.post("/api/choose", {"message": 1, "post": "7", "site": "furaffinity", "action": "skip"})
        self.assertEqual(response.status, 200)
        self.assertEqual([(m.get("site"), m["state"]) for m in self.live.rows[1]["matches"]],
                         [(None, "would_favorite"), ("furaffinity", "skipped")])
        self.assertEqual(self.live.match_state(2, "7", "furaffinity"), "skipped")
        self.assertEqual(self.live.refused, {("furaffinity", "7"): "skipped"})
        restarted = FakeLive()
        restarted.rows = {m: {**row, "matches": [{**found, "state": "would_favorite"} for found in row["matches"]]}
                          for m, row in self.live.rows.items()}
        restarted.load_history()
        self.assertEqual([m["state"] for m in restarted.rows[1]["matches"]], ["would_favorite", "skipped"])
        bad = await self.post("/api/choose", {"message": 1, "post": "7", "site": "twitter", "action": "skip"})
        self.assertEqual(bad.status, 400)

    async def test_choices_that_do_not_fit_the_match_are_refused(self):
        for action, message, post in (("undo", 1, "7"), ("favorite", 1, "8"), ("favorite", 2, "7"), ("burn", 1, "7")):
            self.assertEqual((await self.choose(action, message, post)).status, 400, action)
        await self.choose("skip")
        self.assertEqual((await self.choose("skip")).status, 400)
        self.assertEqual(self.live.calls, [])

    async def test_the_page_opens_on_the_newest_rows_only_however_they_ended(self):
        with mock.patch.object(live, "FIRST_PAGE", 1):
            self.live.put({**self.live.rows[1], "message": 2, "outcome": "no_match", "matches": []})
            self.live.put({**self.live.rows[1], "message": 3, "outcome": "failed", "matches": []})
            first = await (await self.client.get("/api/state?after=0", headers=HOST)).json()
        self.assertEqual([row["message"] for row in first["rows"]], [3])  # the tabs ask for the others

    async def test_state_sends_only_rows_changed_since_the_last_look(self):
        first = await (await self.client.get("/api/state?after=0", headers=HOST)).json()
        self.assertEqual(len(first["rows"]), 1)
        later = await (await self.client.get(f"/api/state?after={first['seq']}", headers=HOST)).json()
        self.assertEqual(later["rows"], [])

    def put_miss(self, message, file=None, looks=(), images=None):
        row = {"message": message, "date": None, "apply": False, "outcome": "no_match", "source": "photo",
               "images": [f"/thumb/{message}"] if images is None else images, "matches": [], "closest": None,
               "missed": 1, "notes": []}
        if looks is not None:
            row["file"], row["looks"] = file, list(looks)
        self.live.put(row)

    async def test_an_older_card_whose_only_miss_was_telegrams_picture_of_its_link_can_be_deleted(self):
        self.live.delete_after = True
        link = {"post": "5", "via": "link", "score": None, "trusted": False, "site": "furaffinity",
                "state": "already"}
        self.live.put({"message": 90, "date": None, "apply": False, "source": "furaffinity link",
                       "images": ["/thumb/90"], "matches": [dict(link)], "closest": None, "missed": 1, "notes": []})
        # a tweet with two photos, one of them in no favorites yet, stays
        self.live.put({"message": 91, "date": None, "apply": False, "source": "tweet",
                       "images": ["https://pbs.twimg.com/media/a.jpg", "https://pbs.twimg.com/media/b.jpg"],
                       "matches": [{**link, "site": None, "via": "fluffle", "score": 0.99, "trusted": True}],
                       "closest": None, "missed": 1, "notes": []})
        self.assertEqual((self.live.rows[90]["missed"], self.live.rows[91]["missed"]), (0, 1))
        self.assertIn(90, self.live.leftover())
        self.assertNotIn(91, self.live.leftover())

    async def test_a_later_message_with_the_same_picture_is_marked_a_duplicate_of_the_oldest(self):
        self.put_miss(30, "photo:1", ["f0f0f0f0f0f0f0f0"])
        self.put_miss(31, "photo:1", ["f0f0f0f0f0f0f0f0"])
        self.put_miss(32, "photo:2", ["f0f0f0f0f0f0f0f3"])  # 2 points apart: looks the same
        self.put_miss(33, "photo:3", ["f0f0f0f0f0f0f00f"])  # 4 points apart: another picture
        self.put_miss(34, "photo:4", ["0f0f0f0f0f0f0f0f"])
        duplicates = {m: self.live.rows[m].get("duplicate") for m in range(30, 35)}
        self.assertEqual(duplicates, {30: None, 31: {"of": 30, "same": True}, 32: {"of": 30, "same": False},
                                      33: None, 34: None})

    async def test_a_video_that_only_looks_alike_cannot_be_called_the_same(self):
        # Only a frame of a deleted video is kept, so a video must never go because of what one frame looks like.
        self.put_miss(60, "document:1", ["f0f0f0f0f0f0f0f0"])
        self.put_miss(61, "document:2", ["f0f0f0f0f0f0f0f1"])
        for message in (60, 61):
            self.live.rows[message]["source"] = "video"
        response = await self.post("/api/same", {"message": 61})
        self.assertEqual(response.status, 400)
        self.assertEqual(self.live.rows[61]["duplicate"], {"of": 60, "same": False})

    def put_found(self, message, file, looks, *posts):
        """A card that found these posts, each "post" for e621 or "fa:post" for Fur Affinity."""
        row = {"message": message, "date": None, "apply": False, "source": "photo",
               "images": [f"/thumb/{message}"], "closest": None, "missed": 0, "notes": [],
               "file": file, "looks": list(looks),
               "matches": [{"post": post.removeprefix("fa:"), "via": "fluffle", "score": 0.99, "trusted": True,
                            "state": "already", **({"site": "furaffinity"} if post.startswith("fa:") else {})}
                           for post in posts]}
        self.live.put(row)

    async def test_look_alikes_that_found_other_posts_on_the_same_site_are_other_pictures(self):
        self.put_found(130, "photo:1", ["f0f0f0f0f0f0f0f0"], "100")
        self.put_found(131, "photo:2", ["f0f0f0f0f0f0f0f1"], "100")  # the same post: the same picture
        self.put_found(132, "photo:3", ["f0f0f0f0f0f0f0f1"], "101")  # the next page of a set
        self.put_found(133, "photo:4", ["f0f0f0f0f0f0f0f1"], "fa:7")  # the same picture on another site
        self.put_found(134, "photo:3", ["f0f0f0f0f0f0f0f1"], "102")  # the same file is the same picture
        duplicates = {m: self.live.rows[m].get("duplicate") for m in range(130, 135)}
        self.assertEqual(duplicates, {130: None, 131: {"of": 130, "same": False}, 132: None,
                                      133: {"of": 130, "same": False}, 134: {"of": 132, "same": True}})

    async def test_a_card_that_finds_another_post_when_checked_again_is_no_longer_a_copy(self):
        self.put_found(140, "photo:1", ["f0f0f0f0f0f0f0f0"], "100")
        self.put_miss(141, "photo:2", ["f0f0f0f0f0f0f0f1"])
        self.assertEqual(self.live.rows[141]["duplicate"], {"of": 140, "same": False})
        self.put_found(141, "photo:2", ["f0f0f0f0f0f0f0f1"], "101")
        self.assertNotIn("duplicate", self.live.rows[141])
        # and the other way round: the original finds another post than its copy
        self.put_miss(150, "photo:5", ["0f0f0f0f0f0f0f0f"])
        self.put_found(151, "photo:6", ["0f0f0f0f0f0f0f0e"], "200")
        seq = self.live.rows[151]["seq"]
        self.put_found(150, "photo:5", ["0f0f0f0f0f0f0f0f"], "201")
        self.assertNotIn("duplicate", self.live.rows[151])
        self.assertGreater(self.live.rows[151]["seq"], seq)

    async def test_pictures_of_almost_one_color_are_compared_only_by_their_file(self):
        self.put_miss(160, "photo:1", ["0000000000000000"])
        self.put_miss(161, "photo:2", ["0000000000000001"])
        self.put_miss(162, "photo:3", ["fffffffffffffffe"])
        self.put_miss(163, "photo:1", ["0000000000000000"])
        duplicates = {m: self.live.rows[m].get("duplicate") for m in range(160, 164)}
        self.assertEqual(duplicates, {160: None, 161: None, 162: None, 163: {"of": 160, "same": True}})

    async def test_an_older_message_found_later_becomes_the_original_and_the_page_hears_of_it(self):
        self.put_miss(41, "photo:1", [])
        seq = self.live.rows[41]["seq"]
        self.assertNotIn("duplicate", self.live.rows[41])
        self.put_miss(40, "photo:1", [])
        self.assertEqual(self.live.rows[41]["duplicate"], {"of": 40, "same": True})
        self.assertGreater(self.live.rows[41]["seq"], seq)

    async def test_a_duplicate_of_the_same_file_is_not_downloaded_again_but_a_look_alike_is(self):
        class File:
            mime_type, ext = "image/jpeg", ".jpg"

        class Message:
            file = File()

            async def download_media(self, _):
                return b"telegram copy"

        class Client:
            async def get_messages(self, chat, ids):
                return Message()

        self.live.client = Client()
        self.put_miss(50, "photo:1", ["f0f0f0f0f0f0f0f0"])
        self.put_miss(51, "photo:1", ["f0f0f0f0f0f0f0f0"])
        self.put_miss(52, "photo:2", ["f0f0f0f0f0f0f0f1"])
        selection = (await (await self.post("/api/zip-selection", {"skip": []})).json())["selection"]
        response = await self.client.get(f"/no-match.zip?selection={selection}", headers=HOST)
        archive = zipfile.ZipFile(io.BytesIO(await response.read()))
        self.assertEqual(archive.namelist(), ["telegram_50.jpg", "telegram_52.jpg"])

    async def test_only_a_duplicate_still_in_telegram_can_be_deleted_from_the_page(self):
        self.live.client = SimpleNamespace(is_connected=lambda: True)
        self.put_miss(60, "photo:1", [])
        self.put_miss(61, "photo:1", [])
        with mock.patch.object(pictures, "clear_message", mock.AsyncMock(return_value=True)) as clear:
            self.assertEqual((await self.post("/api/delete-duplicate", {"message": 60})).status, 400)
            self.assertEqual((await self.post("/api/delete-duplicate", {"message": True})).status, 400)
            state = await (await self.post("/api/delete-duplicate", {"message": 61})).json()
            self.assertEqual((await self.post("/api/delete-duplicate", {"message": 61})).status, 400)
        clear.assert_awaited_once_with(self.live.client, self.live.chat, 61)
        self.assertTrue(self.live.rows[61]["deleted"])
        self.assertEqual([row["message"] for row in state["rows"]], [61])

    async def test_a_look_alike_called_different_is_unlinked_for_good(self):
        self.put_miss(70, "photo:1", ["f0f0f0f0f0f0f0f0"])
        self.put_miss(71, "photo:2", ["f0f0f0f0f0f0f0f1"])
        self.put_miss(72, "photo:3", ["f0f0f0f0f0f0f0f3"])
        self.put_miss(73, "photo:1", ["f0f0f0f0f0f0f0f0"])
        storage.append_rows([{key: value for key, value in self.live.rows[m].items() if key != "seq"}
                             for m in range(70, 74)])
        self.assertEqual((await self.post("/api/different", {"message": 73})).status, 400)  # the same file
        self.assertEqual((await self.post("/api/different", {"message": 70})).status, 400)  # no duplicate
        state = await (await self.post("/api/different", {"message": 71})).json()
        self.assertEqual([row["message"] for row in state["rows"]], [71])
        self.assertNotIn("duplicate", self.live.rows[71])
        self.assertEqual(self.live.rows[72]["duplicate"], {"of": 70, "same": False})  # the others stay linked
        self.live.rows.clear()
        self.live.forget_duplicates()
        self.live.load_history()  # after a restart...
        self.put_miss(71, "photo:2", ["f0f0f0f0f0f0f0f1"])  # ...and a new check
        self.assertNotIn("duplicate", self.live.rows[71])
        self.assertEqual(self.live.rows[72]["duplicate"], {"of": 70, "same": False})

    async def test_a_look_alike_called_the_same_goes_with_the_older_card_once_that_one_is_done(self):
        self.live.client, self.live.delete_after = SimpleNamespace(is_connected=lambda: True), True
        self.put_found(80, "photo:1", ["f0f0f0f0f0f0f0f0"], "500")  # already in your favorites
        self.put_miss(81, "photo:2", ["f0f0f0f0f0f0f0f1"])
        self.put_miss(82, "photo:3", ["0f0f0f0f0f0f0f0f"])  # no match: it can't be favorited or skipped
        self.put_miss(83, "photo:4", ["0f0f0f0f0f0f0f0e"])
        storage.append_rows([{key: value for key, value in self.live.rows[m].items() if key != "seq"}
                             for m in range(80, 84)])
        self.assertEqual(self.live.leftover(), [80])  # nothing happens to a look-alike on its own
        state = await (await self.post("/api/same", {"message": 81})).json()
        await self.post("/api/same", {"message": 83})
        self.assertEqual(state["rows"][0]["duplicate"], {"of": 80, "same": True, "checked": True})
        self.assertEqual((await self.post("/api/same", {"message": 81})).status, 400)  # already the same
        self.assertEqual(sorted(self.live.leftover()), [80, 81])  # 83 waits for 82
        with mock.patch.object(pictures, "clear_message", mock.AsyncMock(return_value=True)) as clear:
            await self.live.clear_done([80])
        self.assertEqual([call.args[2] for call in clear.await_args_list], [80, 81])
        self.live.rows.clear()
        self.live.forget_duplicates()
        self.live.load_history()  # the choice is remembered after a restart
        self.assertTrue(self.live.rows[83]["duplicate"]["checked"])

    async def test_a_video_duplicate_goes_only_while_an_older_copy_of_the_same_file_is_in_telegram(self):
        self.live.client = SimpleNamespace(is_connected=lambda: True)
        for message, file, look in ((70, "file:1", "f0f0f0f0f0f0f0f0"), (71, "file:2", "f0f0f0f0f0f0f0f1"),
                                    (72, "file:1", "f0f0f0f0f0f0f0f0"), (73, "file:1", "f0f0f0f0f0f0f0f0")):
            self.put_miss(message, file, [look])
            self.live.rows[message]["source"] = "video"
        with mock.patch.object(pictures, "clear_message", mock.AsyncMock(return_value=True)) as clear:
            self.assertEqual((await self.post("/api/delete-duplicate", {"message": 71})).status, 400)  # looks like
            self.assertEqual((await self.post("/api/delete-duplicate", {"message": 72})).status, 200)
            self.live.rows[70]["deleted"] = True  # only a frame of the older copy is left
            self.assertEqual((await self.post("/api/delete-duplicate", {"message": 73})).status, 400)
        clear.assert_awaited_once_with(self.live.client, self.live.chat, 72)

    async def test_cards_checked_before_get_their_look_once_from_telegram_or_the_kept_copy(self):
        picture = test_favs.drawing()

        class Message:
            file = SimpleNamespace(mime_type="image/jpeg", size=10)
            photo, media = SimpleNamespace(id=9), None

            async def download_media(self, _, thumb=None):
                return picture

        asked = []

        class Client:
            def is_connected(self):
                return True

            async def get_messages(self, chat, ids):
                asked.append(ids)
                return [Message() if number == 70 else None for number in ids]

        self.live.client = Client()
        self.put_miss(70, looks=None)
        self.put_miss(71, looks=None)  # deleted from Telegram, with a copy kept
        self.put_miss(72, looks=None)  # deleted, without a copy
        self.put_miss(73, looks=None, images=["https://pbs.twimg.com/media/a.jpg?name=small"])
        self.put_miss(74, "photo:9", [pictures.look(picture)])
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(storage, "KEPT", Path(folder)):
            (Path(folder) / "71.jpg").write_bytes(picture)
            await self.live.fill_looks()
            await self.live.fill_looks()  # nothing left to do
        self.assertEqual(asked, [[70, 71, 72]])
        found = {m: (self.live.rows[m].get("file"), self.live.rows[m].get("looks")) for m in (70, 71, 72, 73)}
        self.assertEqual(found, {70: ("photo:9", [pictures.look(picture)]), 71: (None, [pictures.look(picture)]),
                                 72: (None, []), 73: (None, None)})
        self.assertEqual(self.live.rows[74]["duplicate"], {"of": 70, "same": True})
        self.assertEqual(self.live.rows[71]["duplicate"], {"of": 70, "same": False})
        again = FakeLive()  # the next start reads what was found from results.jsonl
        again.rows = {}
        for m in (70, 71, 72, 73, 74):
            again.put({key: value for key, value in self.live.rows[m].items()
                       if key not in ("file", "looks", "duplicate") or m == 74})
        again.load_history()
        self.assertEqual(again.without_looks(), [])
        self.assertEqual(again.rows[74]["duplicate"], {"of": 70, "same": True})


class Progress(unittest.TestCase):
    def counted(self, position, newer):
        live = FakeLive()

        class Client:
            async def __call__(self, request):
                live.asked = request
                return mock.Mock(count=19233, offset_id_offset=newer, messages=[])

        live.client = Client()
        with mock.patch.object(storage, "read_position", return_value=position):
            asyncio.run(live.refresh_progress())
        return live

    def test_checked_counts_the_messages_up_to_the_saved_position(self):
        live = self.counted(730338, newer=7000)
        self.assertEqual((live.total, live.done), (19233, 12233))
        self.assertEqual(live.asked.offset_id, 730339)

    def test_nothing_is_checked_before_the_first_run(self):
        self.assertEqual(self.counted(0, newer=None).done, 0)


if __name__ == "__main__":
    unittest.main()
