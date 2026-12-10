import asyncio
import io
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import httpx
from aiohttp.test_utils import TestClient, TestServer
from PIL import Image
from telethon.errors import MessageDeleteForbiddenError

import furaffinity
import live
import server
import storage
from tests import test_favs
from tests.test_server import FakeLive

TOKEN = "test-token"
HOST = {"Host": f"{server.HOST}:{server.PORT}"}


def card(message, *matches, outcome="would_favorite", tweets=None):
    row = {"message": message, "date": None, "apply": False, "outcome": outcome, "source": "photo", "images": [],
           "closest": None, "missed": 0, "notes": [], "matches": list(matches)}
    if tweets is not None:
        row["tweets"] = tweets
    return row


def match(post, site=None, score=0.97, state="would_favorite"):
    return {"post": post, "via": "fluffle", "score": score, "trusted": True, "state": state,
            **({"site": site} if site else {})}


class BoardCase(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.data = Path(folder.name)
        for name, file in (("RESULTS", "results.jsonl"), ("PREVIEWS", "previews.jsonl"), ("KEPT", "kept"),
                           ("THUMBS", "thumbs")):
            patcher = mock.patch.object(storage, name, self.data / file)
            patcher.start()
            self.addCleanup(patcher.stop)
        self.live = FakeLive()
        self.client = TestClient(TestServer(server.make_app(self.live, TOKEN)))
        await self.client.start_server()
        self.addAsyncCleanup(self.client.close)

    async def get(self, path):
        return await self.client.get(path, headers=HOST, allow_redirects=False)


class Restart(BoardCase):
    def start_live(self, config=None, login=None):
        """A real Live as the program makes it at start, with Fur Affinity's login found or not."""
        found = mock.patch.object(furaffinity, "browser_login", return_value=login) if login else mock.patch.object(
            furaffinity, "browser_login", side_effect=furaffinity.Unavailable("Log in to furaffinity.net."))
        with found:
            return live.Live(None, None, {"e621_username": "ann", "e621_api_key": "key", **(config or {})})

    def test_a_restart_rebuilds_every_card_and_skips_damaged_lines(self):
        lines = [
            card(1, match("7")), card(2, match("8")), card(3, match("9")),
            {"message": 1, "post": "7", "site": None, "state": "skipped"},
            {"message": 99, "post": "1", "site": None, "state": "skipped"},  # a card no longer on the board
            {"message": 2, "deleted": True}, {"message": 3, "gif": True},
            {"message": 4, "date": None, "outcome": "failed", "notes": ["e621 timed out"]},  # an older failed line
        ]
        storage.RESULTS.write_text("\n".join([*map(json.dumps, lines), "{damaged"]) + "\n", encoding="utf-8")
        storage.PREVIEWS.write_text('{"post": "7", "urls": null}\n["damaged"]\n', encoding="utf-8")
        board = self.start_live()
        self.assertEqual(board.rows[1]["outcome"], "skipped")
        self.assertEqual(board.refused, {(None, "7"): "skipped"})
        self.assertTrue(board.rows[2]["deleted"])
        self.assertIn(live.DELETED_NOTE, board.rows[2]["notes"])
        self.assertEqual(board.rows[3]["source"], "photo")  # only a video card becomes a GIF
        self.assertEqual(board.rows[4]["outcome"], "failed")
        self.assertNotIn(99, board.rows)
        self.assertEqual(board.previews, {"7": None})
        for file in ("previews.jsonl", "results.jsonl"):
            self.assertIn(f"Skipped a damaged line in {file}", board.notices)

    def test_without_a_fur_affinity_login_the_board_says_its_automatic_favorites_are_off(self):
        board = self.start_live()
        self.assertIsNone(board.fa)
        self.assertEqual(board.notices, ["Fur Affinity automatic favorites are off: Log in to furaffinity.net."])
        board = self.start_live(login={"a": "x", "b": "y"})
        self.assertEqual(board.fa.cookies, {"a": "x", "b": "y"})
        self.assertEqual(board.notices, [])

    def test_deleting_skipped_pictures_follows_deleting_favorites_unless_config_says_otherwise(self):
        for config, skipped in (({"delete_after_favorite": True}, True),
                                ({"delete_after_favorite": True, "delete_after_skip": False}, False),
                                ({}, False)):
            self.assertEqual(self.start_live(config).delete_skipped, skipped, config)

    def test_the_picture_caches_forget_the_oldest_past_their_size(self):
        cache = live.LimitedDict(2)
        for key in "abc":
            cache[key] = key
        self.assertEqual(list(cache), ["b", "c"])


class Counts(BoardCase):
    async def test_a_tweet_saved_in_two_messages_counts_once(self):
        tweet = [{"url": "https://twitter.com/a/status/1", "via": "fluffle"}]
        for message in (10, 11):
            self.live.put(card(message, outcome="twitter", tweets=tweet))
        self.live.put(card(12, outcome="twitter", tweets=[{"url": "https://twitter.com/a/status/2", "via": "fluffle"}]))
        self.assertEqual(self.live.counts()["twitter"], 2)


class Deleting(BoardCase):
    async def test_a_message_telegram_refuses_to_delete_stays_with_a_notice(self):
        self.live.delete_after = True
        self.live.put(card(5, match("50", state="already")))

        class Client:
            async def get_messages(self, chat, ids):
                return SimpleNamespace(id=ids, media=None, file=None)

            async def delete_messages(self, chat, ids):
                raise MessageDeleteForbiddenError(request=None)

        self.live.client = Client()
        await self.live.clear_done([5])
        self.assertFalse(self.live.rows[5].get("deleted"))
        self.assertTrue(self.live.notices[-1].startswith("Message #5 stays in Telegram:"))


class AutoFavorite(BoardCase):
    async def test_a_post_e621_deleted_stays_waiting(self):
        self.live.put(card(20, match("404")))
        await self.live.auto_favorite()
        self.assertEqual(self.live.rows[20]["matches"][0]["state"], "would_favorite")
        self.assertNotIn(("favorite", "404"), self.live.calls)

    async def test_without_a_fur_affinity_login_its_matches_wait_and_e621_ones_still_go(self):
        self.live.e621_posts = {"30": {"score": 900}}
        self.live.put(card(30, match("30")))
        self.live.put(card(31, match("31", "furaffinity")))
        self.live.fa, self.live.fa_off = None, "Log in to furaffinity.net."
        await self.live.auto_favorite()
        self.assertEqual(self.live.rows[30]["matches"][0]["state"], "favorited")
        self.assertEqual(self.live.rows[31]["matches"][0]["state"], "would_favorite")
        self.assertEqual(self.live.notices[-2:], ["Fur Affinity matches wait for you: Log in to furaffinity.net.",
                                                  "Auto-favorited 1 waiting match."])

    async def test_a_submission_saved_twice_is_read_once_and_the_second_copy_is_already_there(self):
        self.live.fa_pages = {"40": (500, 30, False)}
        self.live.put(card(40, match("40", "furaffinity")))
        self.live.put(card(41, match("40", "furaffinity")))
        await self.live.auto_favorite()
        self.assertEqual(self.live.calls.count(("fa page", "40")), 1)
        self.assertEqual([self.live.rows[m]["matches"][0]["state"] for m in (40, 41)], ["favorited", "already"])

    async def test_a_fur_affinity_copy_of_a_picture_just_favorited_on_e621_is_left_alone(self):
        self.live.e621_posts = {"50": {"score": 900}}
        self.live.fa_pages = {"51": (500, 30, False)}
        self.live.put(card(50, match("50"), match("51", "furaffinity")))
        await self.live.auto_favorite()
        self.assertNotIn(("fa page", "51"), self.live.calls)
        self.assertEqual([found["state"] for found in self.live.rows[50]["matches"]], ["favorited", "would_favorite"])

    async def test_fur_affinity_going_away_stops_its_matches_but_keeps_what_was_done(self):
        self.live.fa_pages = {"60": (500, 30, False)}
        self.live.put(card(60, match("60", "furaffinity")))
        self.live.put(card(61, match("61", "furaffinity")))
        self.live.put(card(62, match("62", "furaffinity")))
        read = self.live.fa.favorite_if_liked

        async def busy_after_one(post, liked):
            if post != "60":
                raise furaffinity.Unavailable("Fur Affinity is busy.")
            return await read(post, liked)

        self.live.fa.favorite_if_liked = busy_after_one
        await self.live.auto_favorite()
        self.assertEqual([self.live.rows[m]["matches"][0]["state"] for m in (60, 61, 62)],
                         ["favorited", "would_favorite", "would_favorite"])
        self.assertEqual(self.live.notices[-2:], ["Fur Affinity matches wait for you: Fur Affinity is busy.",
                                                  "Auto-favorited 1 waiting match."])

    async def test_stopping_or_losing_the_connection_says_how_many_were_favorited(self):
        self.live.put(card(70, match("70")))

        async def endless(posts):
            await asyncio.Event().wait()

        self.live.e621.posts = endless
        task = asyncio.create_task(self.live.auto_favorite())
        await asyncio.sleep(0)
        task.cancel()
        await task
        self.assertEqual(self.live.notices[-1], "Stopped auto-favoriting after 0.")

        async def offline(posts):
            raise ConnectionError("offline")

        self.live.e621.posts = offline
        await self.live.auto_favorite()
        self.assertIn("Auto-favoriting stopped after 0: Telegram stopped answering", self.live.notices[-1])


def picture_bytes():
    out = io.BytesIO()
    Image.new("RGB", (400, 300), "blue").save(out, "PNG")
    return out.getvalue()


class TelegramPictures(BoardCase):
    def telegram(self, messages):
        asked, downloads = [], []

        class Message:
            def __init__(self, mime, media=None):
                self.file, self.media = SimpleNamespace(mime_type=mime, size=10), media

            async def download_media(self, _, thumb=None):
                downloads.append(thumb)
                return picture_bytes()

        built = {number: Message(mime) for number, mime in messages.items()}

        class Client:
            async def get_messages(self, chat, ids):
                asked.append(ids)
                return built.get(ids)

        self.live.client = Client()
        return asked, downloads

    async def test_a_photo_and_a_videos_preview_picture_show_and_are_asked_of_telegram_once(self):
        asked, downloads = self.telegram({1: "image/png", 2: "video/mp4"})
        for path in ("/thumb/1", "/thumb/1", "/full/1", "/thumb/2"):
            response = await self.get(path)
            self.assertEqual((response.status, response.content_type), (200, "image/jpeg"), path)
            self.assertEqual(Image.open(io.BytesIO(await response.read())).format, "JPEG")
        self.assertEqual(asked, [1, 2])  # the large picture of 1 came from the same download as its thumbnail
        self.assertEqual(downloads, [None, -1])  # a video gives its preview picture, not the video

    async def test_a_message_without_a_picture_has_none_to_show(self):
        self.telegram({3: "application/pdf"})
        for path in ("/thumb/3", "/thumb/4"):  # a document, and a message deleted from Telegram
            self.assertEqual((await self.get(path)).status, 404, path)

    async def test_a_kept_copy_shows_without_asking_telegram(self):
        asked, _ = self.telegram({})
        storage.KEPT.mkdir()
        (storage.KEPT / "5.jpg").write_bytes(test_favs.jpeg())
        self.assertEqual((await self.get("/thumb/5")).status, 200)
        self.assertEqual(asked, [])


class WebPictures(BoardCase):
    def web(self, status=200, content=b"picture", kind="image/png"):
        asked = []

        def handler(request):
            asked.append(str(request.url))
            return httpx.Response(status, content=content, headers={"content-type": kind})

        self.live.http = httpx.AsyncClient(transport=httpx.MockTransport(handler))
        self.addAsyncCleanup(self.live.http.aclose)
        return asked

    async def test_only_post_numbers_reach_e621_and_fur_affinity(self):
        for path in ("/e621/abc", "/fa/abc"):
            self.assertEqual((await self.get(path)).status, 404, path)
        self.assertEqual(self.live.calls, [])

    async def test_e621_not_answering_asks_to_reload_later(self):
        async def offline(posts):
            raise httpx.ConnectError("offline")

        self.live.e621.posts = offline
        response = await self.get("/e621/7")
        self.assertEqual((response.status, await response.text()),
                         (503, "e621 isn't answering. Reload the page later."))
        self.assertNotIn("7", self.live.previews)  # asked again next time

    async def test_a_post_without_a_large_picture_says_so(self):
        self.live.previews["8"] = {"preview": "https://static1.e621.net/8.jpg", "large": None}
        response = await self.get("/e621/8?size=large")
        self.assertEqual((response.status, await response.text()), (404, "e621 has no picture for this post"))

    async def test_fluffle_thumbnails_come_through_the_program_once_and_only_from_fluffle(self):
        asked = self.web(content=b"thumb", kind="image/webp; charset=binary")
        for _ in range(2):
            response = await self.get("/fluffle/thumbnails/ab/cd.webp")
            self.assertEqual((response.status, response.content_type, await response.read()),
                             (200, "image/webp", b"thumb"))
        self.assertEqual(asked, ["https://content.fluffle.xyz/thumbnails/ab/cd.webp"])
        for path in ("/fluffle/a/../../secret", "/fluffle/a%3Fb"):
            self.assertEqual((await self.get(path)).status, 404, path)
        self.assertEqual(len(asked), 1)

    async def test_a_fluffle_thumbnail_it_does_not_have_is_missing(self):
        self.web(status=404)
        self.assertEqual((await self.get("/fluffle/thumbnails/gone.webp")).status, 404)
        self.assertEqual(self.live.fluffle_thumbs, {})

    async def test_fur_affinity_pictures_need_a_login_and_a_picture(self):
        self.live.fa = None
        response = await self.get("/fa/9")
        self.assertEqual(response.status, 404)
        self.assertIn("No Fur Affinity login", await response.text())
        self.live.fa = SimpleNamespace(image_url=mock.AsyncMock(return_value=None))
        response = await self.get("/fa/9")
        self.assertEqual((response.status, await response.text()),
                         (404, "Fur Affinity has no picture for this submission"))

    async def test_pages_asking_for_the_same_fur_affinity_picture_at_once_read_it_once(self):
        reading = asyncio.Event()

        async def image_url(post):
            await reading.wait()
            return f"https://d.furaffinity.net/art/someone/{post}.png"

        self.live.fa = SimpleNamespace(image_url=mock.AsyncMock(side_effect=image_url))
        both = asyncio.gather(self.get("/fa/9"), self.get("/fa/9"))
        await asyncio.sleep(0.05)
        reading.set()
        for response in await both:
            self.assertEqual(response.headers["Location"], "https://d.furaffinity.net/art/someone/9.png")
        self.live.fa.image_url.assert_awaited_once_with("9")


if __name__ == "__main__":
    unittest.main()
