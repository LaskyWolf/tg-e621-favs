import asyncio
import contextlib
import io
import json
import random
import tempfile
import time
import unittest
from itertools import pairwise
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import httpx
from PIL import Image, ImageDraw
from telethon.tl.custom.message import Message
from telethon.tl.types import (
    MessageEntityTextUrl,
    MessageEntityUrl,
    MessageMediaPhoto,
    MessageMediaWebPage,
    Photo,
    WebPage,
)

import checks
import e621
import furaffinity
import links
import lookup
import outcomes
import pictures
import searches
import services
import socials
import storage
from tests import test_furaffinity

CONFIG = {"e621_username": "fake-user", "e621_api_key": "fake-key"}


def jpeg():
    out = io.BytesIO()
    Image.new("RGB", (1000, 800), "red").save(out, "JPEG")
    return out.getvalue()


def message(id, mime="image/jpeg", data=None, urls=(), media=None):
    async def download_media(_):
        return data if data is not None else jpeg()

    file = SimpleNamespace(mime_type=mime, size=10) if mime else None
    entities = [(MessageEntityUrl(0, len(url)), url) for url in urls]
    return SimpleNamespace(id=id, date=None, file=file, media=media, download_media=download_media,
                           get_entities_text=lambda: entities)


def e621_post(id, favorited=False, score=0, sources=()):
    return {"id": id, "stats": {"is_favorited": favorited, "score": {"total": score}}, "sources": list(sources),
            "files": {"preview": {"jpg": "p.jpg"}, "sample": {"jpg": "s.jpg"}, "original": {"url": "f.jpg"}}}


def tweet(*photos, code=200):
    media = [{"url": url} for url in photos]
    return {"code": code, "tweet": {"media": {"photos": media}}}


async def stream(items):
    for item in items:
        yield item


def sauce(similarity="96", **data):
    return {"header": {"status": 0, "long_remaining": 42},
            "results": [{"header": {"similarity": similarity}, "data": data}]}


def fluffle(url="https://e621.net/posts/7", match="exact", distance=0.95, platform="e621"):
    return {"results": [{"url": url, "match": match, "distance": distance, "platform": platform}]}


class Parsing(unittest.TestCase):
    def test_post_id_accepts_only_e621_post_pages(self):
        self.assertEqual(links.e621_post_id("https://e621.net/posts/7?q=1"), "7")
        self.assertEqual(links.e621_post_id("https://www.e621.net/posts/7/"), "7")
        for url in ("https://e621.net.evil.example/posts/7", "https://e926.net/posts/7",
                    "https://e621.net/pools/7", "ftp://e621.net/posts/7", None):
            self.assertIsNone(links.e621_post_id(url))

    def test_fluffle_scores_count_up_toward_a_copy(self):
        # Fluffle's answer for a real comic page: the copies score 0.93 and up, the others below 0.55.
        body = {"results": [
            {"url": "https://twitter.com/a/status/1", "match": "exact", "distance": 0.983, "platform": "twitter"},
            {"url": "https://e621.net/posts/2758410", "match": "exact", "distance": 0.933, "platform": "e621"},
            {"url": "https://e621.net/posts/4892774", "match": "unlikely", "distance": 0.489, "platform": "e621"},
            {"url": "https://e621.net/posts/4592908", "match": "unlikely", "distance": 0.292, "platform": "e621"},
        ]}
        found = searches.fluffle_result(body)[0]
        self.assertEqual((found["post"], found["trusted"]), ("2758410", True))

    def test_a_miss_keeps_the_highest_scoring_e621_result(self):
        body = {"results": [
            {"url": "https://e621.net/posts/1", "match": "unlikely", "distance": 0.29, "platform": "e621"},
            {"url": "https://e621.net/posts/2", "match": "unlikely", "distance": 0.49, "platform": "e621"},
        ]}
        self.assertEqual(searches.fluffle_result(body)[1]["post"], "2")

    def test_fluffle_trusts_only_close_exact_e621_matches(self):
        found = searches.fluffle_result(fluffle())[0]
        self.assertEqual((found["post"], found["trusted"]), ("7", True))
        self.assertNotIn("reviewable", found)

    def test_fluffle_offers_probable_and_nearer_exact_matches_for_review(self):
        for body in (fluffle(match="probable"), fluffle(distance=0.6)):
            found = searches.fluffle_result(body)[0]
            self.assertEqual((found["post"], found["trusted"]), ("7", False))

    def test_fluffle_ignores_far_and_unlikely_results_but_keeps_the_closest(self):
        for body in (fluffle(match="unlikely", distance=0.4), fluffle(match="unlikely", distance=0.97)):
            found, closest, _ = searches.fluffle_result(body)
            self.assertIsNone(found)
            self.assertEqual(closest["post"], "7")

    def test_fluffle_names_other_sites_that_have_the_image(self):
        body = {"results": [*fluffle("https://www.furaffinity.net/view/1/", platform="Fur Affinity")["results"],
                            *fluffle("https://x.com/a/status/1", "unlikely", platform="Twitter")["results"],
                            *fluffle("https://bsky.app/1", "unlikely", platform="Bluesky")["results"]]}
        found, closest, elsewhere = searches.fluffle_result(body)
        self.assertEqual((found, closest), (None, None))
        self.assertEqual([row["platform"] for row in elsewhere], ["Fur Affinity"])

    def test_fluffle_picks_the_closest(self):
        body = {"results": [fluffle("https://e621.net/posts/1", distance=0.93)["results"][0],
                            fluffle("https://e621.net/posts/2", distance=0.98)["results"][0]]}
        self.assertEqual(searches.fluffle_result(body)[0]["post"], "2")

    def test_saucenao_needs_90_percent_and_an_e621_post(self):
        self.assertEqual(searches.saucenao_result(sauce(e621_id=7))[0]["post"], "7")
        self.assertEqual(searches.saucenao_result(sauce(ext_urls=["https://e621.net/posts/8"]))[0]["post"], "8")
        found, closest, _ = searches.saucenao_result(sauce("89.9", e621_id=7))
        self.assertIsNone(found)
        self.assertEqual(closest["score"], 89.9)
        self.assertEqual(searches.saucenao_result(sauce(danbooru_id=7)), (None, None, []))

    def test_saucenao_reports_a_tweet_only_at_a_trusted_similarity(self):
        urls = ["https://twitter.com/i/web/status/5"]
        tweets = searches.saucenao_result(sauce("93", ext_urls=urls))[2]
        self.assertEqual([(t["url"], t["via"], t["distance"]) for t in tweets], [(urls[0], "saucenao", 0.93)])
        self.assertEqual(searches.saucenao_result(sauce("80", ext_urls=urls))[2], [])
        with self.assertRaises(ValueError):
            searches.saucenao_result({"header": {"status": -1}})

    def test_tweet_id_covers_x_and_its_embed_sites(self):
        for url in ("https://x.com/a/status/5", "https://twitter.com/a/status/5?s=20",
                    "https://www.fxtwitter.com/a/status/5/photo/2", "https://d.fixupx.com/a/status/5",
                    "https://mobile.twitter.com/a/statuses/5", "https://vxtwitter.com/i/status/5"):
            self.assertEqual(links.tweet_id(url), "5", url)
        for url in ("https://notx.com/a/status/5", "https://x.com.evil.example/a/status/5",
                    "https://x.com/a", "https://example.com/a/status/5"):
            self.assertIsNone(links.tweet_id(url), url)

    def test_links_reads_real_telegram_entities(self):
        text = "see x.com/a/status/5 and this"
        real = Message(id=1, peer_id=None, message=text, entities=[
            MessageEntityUrl(4, 16),
            MessageEntityTextUrl(25, 4, "https://e621.net/posts/7"),
        ])
        self.assertEqual(links.links(real), ["https://x.com/a/status/5", "https://e621.net/posts/7"])

    def test_telegram_exposes_a_link_preview_photo_as_an_image(self):
        photo = Photo(id=1, access_hash=1, file_reference=b"", date=None, sizes=[], dc_id=1)
        page = WebPage(id=1, url="https://example.com", display_url="example.com", hash=0, photo=photo)
        for media in (MessageMediaWebPage(webpage=page), MessageMediaPhoto(photo=photo)):
            real = Message(id=1, peer_id=None, message="", media=media)
            self.assertEqual(real.file.mime_type, "image/jpeg")

    def test_preview_is_a_small_png(self):
        with Image.open(io.BytesIO(pictures.preview(jpeg()))) as picture:
            self.assertEqual(picture.format, "PNG")
            self.assertEqual(max(picture.size), pictures.PREVIEW_SIDE)


class Config(unittest.TestCase):
    def test_config_with_accents_emoji_and_a_notepad_bom_is_read_as_written(self):
        with tempfile.TemporaryDirectory() as folder:
            config = Path(folder) / "config.json"
            values = {"telegram_api_id": 1, "telegram_api_hash": "h", "e621_username": "u", "e621_api_key": "k",
                      "telegram_chat": "Preferiti àè 🦊"}
            config.write_bytes(b"\xef\xbb\xbf" + json.dumps(values, ensure_ascii=False).encode("utf-8"))
            with mock.patch.object(storage, "CONFIG", config):
                self.assertEqual(storage.load_config()["telegram_chat"], "Preferiti àè 🦊")


class Log(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        patch = mock.patch.object(storage, "RESULTS", Path(folder.name) / "results.jsonl")
        patch.start()
        self.addCleanup(patch.stop)
        self.log = Path(folder.name) / "log.txt"

    def test_an_unexpected_error_leaves_its_traceback_in_the_log_and_the_terminal(self):
        def fail():
            return {}["matches"]

        try:
            fail()
        except KeyError as error:
            with contextlib.redirect_stderr(io.StringIO()) as terminal:
                storage.log_error(error)
        written = self.log.read_text(encoding="utf-8")
        self.assertIn("Details of the error:\nTraceback (most recent call last):", written)
        self.assertIn('in fail\n    return {}["matches"]', written)
        self.assertTrue(written.rstrip().endswith("KeyError: 'matches'"))
        self.assertIn("KeyError: 'matches'", terminal.getvalue())

    def test_notices_are_kept_with_their_time_beside_the_results(self):
        storage.log("Message 5 stays in Telegram: àè 🦊")
        storage.log("Stopped.")
        lines = self.log.read_text(encoding="utf-8").splitlines()
        self.assertEqual([line[20:] for line in lines], ["Message 5 stays in Telegram: àè 🦊", "Stopped."])
        self.assertRegex(lines[0], r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d ")

    def test_a_full_log_moves_aside_so_it_never_grows_without_end(self):
        with mock.patch.object(storage, "LOG_LIMIT", 10):
            storage.log("first line, longer than the limit")
            storage.log("second")
        self.assertIn("first line", self.log.with_name("log.old.txt").read_text(encoding="utf-8"))
        self.assertEqual(self.log.read_text(encoding="utf-8")[20:], "second\n")

    def test_a_log_that_cannot_be_written_never_stops_the_program(self):
        self.log.mkdir()  # a folder where the file should be
        with contextlib.redirect_stderr(io.StringIO()) as terminal:
            storage.log("still running")
        self.assertTrue(terminal.getvalue().startswith("Could not write log.txt:"))


class Flow(unittest.TestCase):
    def go(self, handler, messages, apply=True, workers=4, sauce_key=None, remember=None, auto=False, fa=False,
           refused=None, delete=None, wrong=()):
        self.requests = []
        self.rows = []

        def record(request):
            self.requests.append(request)
            return handler(request)

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(record)) as http:
                self.sauce = searches.SauceNAO(sauce_key, spacing=0, short_wait=0)
                return await checks.run(stream(messages), http, CONFIG, apply, self.seen, self.position,
                                      workers=workers, e621=e621.E621Account(http, CONFIG, pause=0),
                                      sauce=self.sauce, report=self.rows.append,
                                      results_path=self.results, notice=lambda _: None, remember=remember,
                                      auto=auto, fa=furaffinity.Account(http, {"a": "x", "b": "y"}, pause=0) if fa else None,
                                      refused=refused, delete=delete, wrong=wrong)

        return asyncio.run(main())

    def outcomes(self):
        return [row["outcome"] for row in self.rows]

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.seen = Path(folder.name) / "seen.txt"
        self.position = Path(folder.name) / "position.txt"
        self.results = Path(folder.name) / "results.jsonl"

    def favorites(self):
        return [r for r in self.requests if r.url.path == "/favorites.json"]

    def searches(self):
        return sum(r.url.host == "api.fluffle.xyz" for r in self.requests)

    @staticmethod
    def found(request):
        if request.url.host == "api.fluffle.xyz":
            return httpx.Response(200, json=fluffle())
        if request.url.path == "/posts.json":
            return httpx.Response(200, json=[])
        return httpx.Response(201, json={})

    def test_messages_whose_picture_this_run_favorited_are_deleted_copies_too(self):
        deleted = []

        async def delete(number):
            deleted.append(number)

        self.go(self.found, [message(1), message(2)], delete=delete)
        # Messages finish in any order; whichever asks e621 first favorites it, the other finds it there.
        self.assertEqual(sorted(row["matches"][0]["state"] for row in self.rows), ["already", "favorited"])
        self.assertEqual(sorted(deleted), [1, 2])

    def test_a_message_whose_picture_was_already_in_your_favorites_is_deleted(self):
        deleted = []

        async def delete(number):
            deleted.append(number)

        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json=fluffle())
            if request.url.path == "/favorites.json":
                return httpx.Response(422, json={})
            return httpx.Response(200, json=[{"id": 7}])

        self.go(handler, [message(1)], delete=delete)
        self.assertEqual(self.outcomes(), ["already"])
        self.assertEqual(deleted, [1])

    def test_a_dry_run_or_a_miss_deletes_nothing(self):
        deleted = []

        async def delete(number):
            deleted.append(number)

        self.go(self.found, [message(1)], apply=False, delete=delete)
        def missing(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json={"results": []})
            return self.found(request)

        self.go(missing, [message(2)], delete=delete)
        self.assertEqual(deleted, [])

    def test_done_with_needs_every_picture_in_your_favorites(self):
        e621 = {"post": "7", "via": "fluffle", "score": 0.99, "state": "favorited"}
        fa_copy = {"post": "9", "via": "fluffle", "score": 0.99, "site": "furaffinity", "state": "would_favorite"}
        self.assertTrue(outcomes.done_with([e621, fa_copy], 0))  # a Fur Affinity copy isn't needed once on e621
        self.assertFalse(outcomes.done_with([fa_copy], 0))  # only on Fur Affinity, and not favorited there yet
        self.assertTrue(outcomes.done_with([e621, {**fa_copy, "state": "favorited"}], 0))
        self.assertFalse(outcomes.done_with([{**e621, "state": "skipped"}], 0, skips=False))  # skipped stay in Telegram
        self.assertTrue(outcomes.done_with([{**e621, "state": "skipped"}], 0))
        self.assertFalse(outcomes.done_with([e621], 1))  # another picture of the message found nothing
        skipped = {"post": "8", "via": "fluffle", "score": 0.99, "state": "skipped"}  # turned down: deleted just like a favorite
        self.assertTrue(outcomes.done_with([e621, skipped], 0))
        self.assertTrue(outcomes.done_with([skipped], 0))
        self.assertFalse(outcomes.done_with([skipped], 1))  # another picture of the message found nothing
        self.assertFalse(outcomes.done_with([skipped, fa_copy], 0))  # its Fur Affinity copy still waits
        self.assertFalse(outcomes.done_with([e621, {"post": "8", "state": "undone"}], 0))
        self.assertFalse(outcomes.done_with([], 0))
        gone = {**fa_copy, "state": "gone"}  # deleted from Fur Affinity: nothing left to favorite there
        self.assertTrue(outcomes.done_with([e621, gone], 0))
        self.assertFalse(outcomes.done_with([gone], 0))  # nothing was favorited at all

    def test_a_video_is_searched_by_its_preview_then_by_a_frame_from_its_middle(self):
        searches = []

        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                searches.append(request)
                first = len(searches) == 1  # the preview misses, the frame matches
                return httpx.Response(200, json=fluffle(match="unlikely", distance=0.3) if first else fluffle())
            return self.found(request)

        async def download_media(_, thumb=None):
            return jpeg()

        video = SimpleNamespace(id=1, date=None, media=None, download_media=download_media,
                                get_entities_text=lambda: [],
                                file=SimpleNamespace(mime_type="video/mp4", size=10, duration=4))
        with mock.patch.object(pictures, "video_frame", mock.AsyncMock(return_value=jpeg())) as frame:
            self.go(handler, [video], apply=False)
        frame.assert_awaited_once()
        self.assertEqual(len(searches), 2)
        self.assertEqual((self.rows[0]["source"], self.outcomes()), ("video", ["would_favorite"]))
        self.assertEqual(self.rows[0]["images"], ["/thumb/1"])

    def test_a_video_without_a_preview_is_searched_by_a_frame_from_its_middle(self):
        searches = []

        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                searches.append(request)
            return self.found(request)

        async def download_media(_, thumb=None):
            return None  # Telegram made no preview, as for a webm sent as a file

        video = SimpleNamespace(id=1, date=None, media=None, download_media=download_media,
                                get_entities_text=lambda: [],
                                file=SimpleNamespace(mime_type="video/webm", size=10, duration=None))
        with mock.patch.object(pictures, "video_frame", mock.AsyncMock(return_value=jpeg())) as frame:
            self.go(handler, [video], apply=False)
        frame.assert_awaited_once()  # the frame is the still: it isn't fetched again after a miss
        self.assertEqual(len(searches), 1)
        self.assertEqual((self.rows[0]["source"], self.outcomes()), ("video", ["would_favorite"]))
        self.assertEqual(self.rows[0]["images"], ["/thumb/1"])

    def test_a_video_without_a_preview_or_a_frame_counts_as_missed_once(self):
        async def download_media(_, thumb=None):
            return None

        video = SimpleNamespace(id=1, date=None, media=None, download_media=download_media,
                                get_entities_text=lambda: [],
                                file=SimpleNamespace(mime_type="video/webm", size=10, duration=None))
        with mock.patch.object(pictures, "video_frame", mock.AsyncMock(return_value=None)):
            self.go(self.found, [video], apply=False)
        self.assertEqual(self.rows, [])  # nothing to search: the same as before videos had frames

    def test_a_gif_is_told_apart_from_a_video(self):
        gif = SimpleNamespace(media=None, gif=object(), file=SimpleNamespace(mime_type="video/mp4"))
        video = SimpleNamespace(media=None, gif=None, file=SimpleNamespace(mime_type="video/mp4"))
        self.assertEqual([lookup.source_of(m, [], []) for m in (gif, video)], ["gif", "video"])

    def test_the_middle_frame_of_a_real_video(self):
        with tempfile.TemporaryDirectory() as folder:
            clip = Path(folder) / "clip.mp4"
            async def main():
                ffmpeg = await asyncio.create_subprocess_exec(
                    "ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc=duration=2:size=64x64:rate=5", str(clip))
                await ffmpeg.wait()

                async def download_media(path):
                    target = f"{path}.mp4"
                    Path(target).write_bytes(clip.read_bytes())
                    return target

                video = SimpleNamespace(download_media=download_media,
                                        file=SimpleNamespace(size=clip.stat().st_size, duration=2))
                return await pictures.video_frame(video)

            frame = asyncio.run(main())
        with Image.open(io.BytesIO(frame)) as picture:
            self.assertEqual(picture.size, (64, 64))

    def test_the_middle_frame_of_a_real_video_sent_without_its_length(self):
        with tempfile.TemporaryDirectory() as folder:
            clip = Path(folder) / "clip.webm"
            async def main():
                # Black for a second, then white: the middle frame is white only when the length was read.
                ffmpeg = await asyncio.create_subprocess_exec(
                    "ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=black:size=64x64:rate=5:duration=1",
                    "-f", "lavfi", "-i", "color=white:size=64x64:rate=5:duration=3",
                    "-filter_complex", "[0][1]concat=n=2:v=1", str(clip))
                await ffmpeg.wait()

                async def download_media(path):
                    target = f"{path}.webm"
                    Path(target).write_bytes(clip.read_bytes())
                    return target

                video = SimpleNamespace(download_media=download_media,
                                        file=SimpleNamespace(size=clip.stat().st_size, duration=None))
                return await pictures.video_frame(video)

            frame = asyncio.run(main())
        with Image.open(io.BytesIO(frame)) as picture:
            self.assertGreater(picture.convert("L").getpixel((32, 32)), 200)

    def test_dry_run_never_writes_to_e621_or_records_progress(self):
        self.assertEqual(self.go(self.found, [message(1)], apply=False), (1, 0, 0))
        self.assertEqual(self.favorites(), [])
        self.assertTrue(all(r.method == "GET" for r in self.requests if r.url.host == "e621.net"))
        self.assertFalse(self.seen.exists())
        self.assertEqual(self.outcomes(), ["would_favorite"])

    def scored(self, score, favorited=False, distance=0.97):
        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json=fluffle(distance=distance))
            if request.url.path == "/posts.json" and request.url.params["tags"] == "id:7":
                return httpx.Response(200, json=[
                    {"id": 7, "stats": {"is_favorited": favorited, "score": {"total": score}},
                     "files": {"preview": {"jpg": "p.jpg"}, "sample": {"jpg": "s.jpg"}, "original": {"url": "f.jpg"}}}])
            return self.found(request)
        return handler

    def test_auto_favorites_a_near_copy_of_a_well_liked_post(self):
        self.go(self.scored(150), [message(1)], apply=False, auto=True)
        self.assertEqual(self.outcomes(), ["favorited"])
        self.assertEqual((self.rows[0]["matches"][0]["auto"], self.rows[0]["matches"][0]["post_score"]), (True, 150))
        self.assertEqual(self.favorites()[0].content, b"post_id=7")

    def test_a_post_you_turned_down_in_another_message_is_never_favorited_again(self):
        for state in ("skipped", "undone"):
            self.go(self.scored(500), [message(1)], apply=True, auto=True, remember=False,
                    refused={(None, "7"): state})
            self.assertEqual(self.outcomes(), [state])
            self.assertEqual(self.favorites(), [])

    def test_a_match_you_said_is_not_your_picture_is_never_favorited_and_keeps_its_message(self):
        deleted = []

        async def delete(number):
            deleted.append(number)

        self.go(self.scored(500), [message(1)], apply=True, auto=True, remember=False, delete=delete,
                wrong={(1, None, "7"): True})
        self.assertEqual((self.outcomes(), self.rows[0]["matches"][0]["wrong"]), (["no_match"], True))
        self.assertEqual((self.favorites(), deleted), ([], []))

    def test_a_probable_match_already_in_your_favorites_keeps_its_message_until_you_call_it_your_picture(self):
        # Unconfirmed it waits ("would_favorite", flagged in_favorites); called your picture it counts as saved.
        for wrong, state, outcome, gone in (({}, "would_favorite", "would_favorite", []),
                                            ({(1, None, "7"): False}, "already", "already", [1])):
            deleted = []

            async def delete(number, deleted=deleted):
                deleted.append(number)

            def handler(request):
                if request.url.host == "api.fluffle.xyz":
                    return httpx.Response(200, json=fluffle(match="probable", distance=0.6))
                return httpx.Response(200, json=[{"id": 7}])  # already in your favorites

            self.go(handler, [message(1)], remember=False, delete=delete, wrong=wrong)
            self.assertEqual((self.outcomes(), self.rows[0]["matches"][0]["state"], deleted), ([outcome], state, gone))

    def test_done_with_needs_your_yes_for_a_match_below_the_automatic_rule(self):
        probable = {"post": "7", "via": "fluffle", "score": 0.56, "state": "favorited"}
        sure = {"post": "8", "via": "fluffle", "score": 0.99, "state": "already"}
        self.assertTrue(outcomes.unconfirmed(probable))
        self.assertFalse(outcomes.done_with([probable], 0))  # it may be another version of the picture
        self.assertEqual(outcomes.outcome_of([probable]), "would_favorite")  # it waits for your yes
        self.assertTrue(outcomes.done_with([{**probable, "mine": True}], 0))  # you said it is your picture
        self.assertEqual(outcomes.outcome_of([{**probable, "mine": True}]), "favorited")
        self.assertTrue(outcomes.done_with([probable, sure], 0))  # another match saved the picture
        self.assertEqual(outcomes.outcome_of([probable, sure]), "favorited")
        self.assertTrue(outcomes.done_with([{**probable, "via": "link", "score": None}], 0))  # the message links it
        self.assertFalse(outcomes.unconfirmed({**probable, "score": outcomes.AUTO_MIN_MATCH}))
        self.assertTrue(outcomes.unconfirmed({**probable, "via": "saucenao", "score": 80}))

    def test_auto_leaves_low_scores_close_matches_and_dry_runs_for_you(self):
        for handler, auto in ((self.scored(outcomes.AUTO_MIN_SCORE - 1), True),
                              (self.scored(500, distance=outcomes.AUTO_MIN_MATCH - 0.001), True),
                              (self.scored(500), False)):
            self.go(handler, [message(1)], apply=False, auto=auto)
            self.assertEqual(self.outcomes(), ["would_favorite"])
            self.assertEqual(self.favorites(), [])

    def test_e621_requests_start_a_pause_apart_counting_the_answer_time(self):
        starts = []

        async def slow_answer(request):
            starts.append(time.monotonic())
            await asyncio.sleep(0.2)
            return httpx.Response(200, json=[])

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(slow_answer)) as http:
                account = e621.E621Account(http, CONFIG, pause=0.3)
                for _ in range(3):
                    await account.posts(["1"])

        asyncio.run(main())
        gaps = [later - earlier for earlier, later in pairwise(starts)]
        self.assertTrue(all(0.29 < gap < 0.4 for gap in gaps), gaps)

    def test_auto_leaves_a_video_or_gif_for_you_however_close_and_liked(self):
        # Only one frame of it is searched, and another video can start or look the same.
        async def download_media(_, thumb=None):
            return jpeg()

        video = SimpleNamespace(id=1, date=None, media=None, download_media=download_media,
                                get_entities_text=lambda: [],
                                file=SimpleNamespace(mime_type="video/mp4", size=10, duration=4))
        self.go(self.scored(500), [video], apply=False, auto=True)
        self.assertEqual(self.outcomes(), ["would_favorite"])
        self.assertEqual(self.favorites(), [])

    def test_auto_takes_a_match_exactly_at_the_limit(self):
        self.go(self.scored(outcomes.AUTO_MIN_SCORE, distance=outcomes.AUTO_MIN_MATCH), [message(1)], apply=False, auto=True)
        self.assertEqual(self.outcomes(), ["favorited"])

    def test_auto_reports_a_post_you_already_favorited(self):
        self.go(self.scored(500, favorited=True), [message(1)], apply=False, auto=True)
        self.assertEqual(self.outcomes(), ["already"])
        self.assertEqual(self.favorites(), [])

    def test_a_post_saved_in_several_messages_is_asked_about_once(self):
        self.go(self.scored(150), [message(1), message(2), message(3)], apply=False, auto=True)
        self.assertEqual(sum(r.url.path == "/posts.json" for r in self.requests), 1)
        self.assertEqual(len(self.favorites()), 1)
        self.assertEqual(sorted(row["matches"][0]["state"] for row in self.rows), ["already", "already", "favorited"])

    def test_dry_run_reports_posts_already_in_favorites(self):
        def handler(request):
            if request.url.path == "/posts.json":
                return httpx.Response(200, json=[e621_post(7, favorited=True)])
            return self.found(request)

        self.go(handler, [message(1)], apply=False)
        self.assertEqual(self.outcomes(), ["already"])

    def already_favorited(self, match="exact", distance=0.95):
        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json=fluffle(match=match, distance=distance))
            if request.url.path == "/posts.json":
                return httpx.Response(200, json=[e621_post(7, favorited=True, score=900)])
            return self.found(request)
        return handler

    def test_a_probable_match_already_in_favorites_waits_for_you_and_keeps_its_message(self):
        deleted = []

        async def delete(number):
            deleted.append(number)

        for auto in (False, True):
            self.go(self.already_favorited(match="probable", distance=0.88), [message(1)], apply=False, auto=auto,
                    remember=False, delete=delete)
            self.assertEqual(self.outcomes(), ["would_favorite"])
            self.assertTrue(self.rows[0]["matches"][0]["in_favorites"])
        self.assertEqual((deleted, self.favorites()), ([], []))

    def test_a_video_already_in_favorites_waits_for_you(self):
        async def download_media(_, thumb=None):
            return jpeg()

        video = SimpleNamespace(id=1, date=None, media=None, download_media=download_media,
                                get_entities_text=lambda: [],
                                file=SimpleNamespace(mime_type="video/mp4", size=10, duration=4))
        self.go(self.already_favorited(), [video], apply=False, auto=True)
        self.assertEqual((self.outcomes(), self.rows[0]["matches"][0]["in_favorites"]), (["would_favorite"], True))

    def test_a_sure_copy_of_a_post_is_already_saved_even_when_a_probable_one_came_first(self):
        deleted = []

        async def delete(number):
            deleted.append(number)

        searched = []

        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                searched.append(request)
                first = len(searched) == 1  # message 1 finds the post only probably, message 2 surely
                return httpx.Response(200, json=fluffle(match="probable" if first else "exact",
                                                        distance=0.88 if first else 0.97))
            if request.url.path == "/posts.json":
                return httpx.Response(200, json=[e621_post(7, favorited=True)])
            return self.found(request)

        self.go(handler, [message(1), message(2)], apply=False, workers=1, remember=False, delete=delete)
        states = {row["message"]: row["matches"][0]["state"] for row in self.rows}
        self.assertEqual(states, {1: "would_favorite", 2: "already"})
        self.assertEqual(deleted, [2])

    def test_every_result_is_written_to_the_results_file(self):
        self.go(self.found, [message(1)])
        row = json.loads(self.results.read_text())
        self.assertEqual((row["message"], row["outcome"], row["matches"][0]["post"]), (1, "favorited", "7"))
        self.assertEqual(row["images"], ["/thumb/1"])

    def test_apply_favorites_with_credentials_only_for_e621(self):
        self.assertEqual(self.go(self.found, [message(1)]), (1, 0, 0))
        write = self.favorites()[0]
        self.assertEqual(write.content, b"post_id=7")
        self.assertTrue(write.headers["authorization"].startswith("Basic "))
        self.assertIn("fake-user", write.headers["user-agent"])
        search = self.requests[0]
        self.assertNotIn("authorization", search.headers)
        self.assertNotIn("fake-user", search.headers["user-agent"])
        self.assertEqual(self.seen.read_text(), "1\n")

    def test_second_run_skips_finished_messages(self):
        self.go(self.found, [message(1)])
        self.assertEqual(self.go(self.found, [message(1)]), (0, 0, 0))
        self.assertEqual(self.requests, [])

    def test_only_images_and_videos_are_searched(self):
        self.assertEqual(self.go(self.found, [message(1, "application/pdf"), message(2, None)]), (0, 0, 0))
        self.assertEqual(self.requests, [])
        self.assertFalse(self.seen.exists())

    def test_searches_run_together_but_never_above_the_worker_count(self):
        active = peak = 0

        async def handler(request):
            nonlocal active, peak
            active += 1
            peak = max(peak, active)
            await asyncio.sleep(0.01)
            active -= 1
            return httpx.Response(200, json={"results": []})

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(handler)) as http:
                return await checks.run(stream([message(i) for i in range(12)]), http, CONFIG, False,
                                      self.seen, self.position, workers=3,
                                      e621=e621.E621Account(http, CONFIG, pause=0), results_path=self.results,
                                      sauce=searches.SauceNAO(None), report=lambda _: None)

        self.assertEqual(asyncio.run(main()), (0, 12, 0))
        # A slow machine may not fill every worker at once, so only the limit is exact.
        self.assertLessEqual(peak, 3)
        self.assertGreater(peak, 1)

    def test_without_a_seen_file_finished_messages_are_searched_again(self):
        self.seen.write_text("1\n")
        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(self.found)) as http:
                return await checks.run(stream([message(1)]), http, CONFIG, False, None, self.position,
                                      e621=e621.E621Account(http, CONFIG, pause=0), sauce=searches.SauceNAO(None),
                                      report=lambda _: None, results_path=self.results, remember=False)

        self.assertEqual(asyncio.run(main()), (1, 0, 0))
        self.assertEqual(self.seen.read_text(), "1\n")
        self.assertFalse(self.position.exists())

    def test_position_is_the_last_message_of_the_finished_run(self):
        messages = [message(1), message(2, None), message(3)]
        self.go(self.found, messages)
        self.assertEqual(storage.read_position(self.position), 3)

    def test_position_covers_messages_finished_on_an_earlier_run(self):
        self.seen.write_text("1\n2\n")
        self.go(self.found, [message(1), message(2)])
        self.assertEqual(storage.read_position(self.position), 2)
        self.assertEqual(self.requests, [])

    def test_position_stops_before_a_failed_message(self):
        messages = [message(1), message(2, data=b"not an image"), message(3)]
        self.assertEqual(self.go(self.found, messages), (2, 0, 1))
        self.assertEqual(storage.read_position(self.position), 1)
        self.assertEqual(sorted(self.seen.read_text().split()), ["1", "3"])

    def test_position_never_passes_a_slower_older_message(self):
        release = asyncio.Event()
        saved = []

        async def slow_download(_):
            await release.wait()
            return jpeg()

        fast_first = message(1)
        fast_first.download_media = slow_download

        async def fast_download(_):
            saved.append(storage.read_position(self.position))
            release.set()
            return jpeg()

        second = message(2)
        second.download_media = fast_download
        self.go(self.found, [fast_first, second])
        self.assertEqual(saved, [0])
        self.assertEqual(storage.read_position(self.position), 2)

    def test_dry_run_leaves_the_position_alone(self):
        self.go(self.found, [message(1)], apply=False)
        self.assertFalse(self.position.exists())

    def test_page_check_records_progress_but_leaves_favorites_to_you(self):
        self.go(self.found, [message(1)], apply=False, remember=True)
        self.assertEqual(self.favorites(), [])
        self.assertEqual(self.outcomes(), ["would_favorite"])
        self.assertEqual(storage.read_position(self.position), 1)
        self.assertEqual(self.seen.read_text(), "1\n")

    def test_lasting_limit_keeps_the_position_before_the_stopped_message(self):
        answers = [httpx.Response(200, json=fluffle())]

        def handler(request):
            if request.url.host != "api.fluffle.xyz":
                return httpx.Response(201, json={})
            return answers.pop(0) if answers else httpx.Response(429)

        with mock.patch.object(searches, "LIMIT_WAITS", (0,)):
            self.go(handler, [message(1), message(2), message(3)], workers=1)
        self.assertEqual(storage.read_position(self.position), 1)

    def test_missing_position_starts_from_the_oldest_and_a_damaged_one_explains_itself(self):
        self.assertEqual(storage.read_position(self.position), 0)
        self.position.write_text("nonsense")
        with self.assertRaises(SystemExit) as stopped:
            storage.read_position(self.position)
        self.assertIn("Delete it", str(stopped.exception))

    def test_no_match_is_recorded_so_it_is_not_searched_again(self):
        result = self.go(lambda _: httpx.Response(200, json={"results": []}), [message(1)])
        self.assertEqual(result, (0, 1, 0))
        self.assertEqual(self.seen.read_text(), "1\n")

    def test_already_favorited_counts_as_done(self):
        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json=fluffle())
            if request.url.path == "/favorites.json":
                return httpx.Response(422, json={})
            return httpx.Response(200, json=[{"id": 7}])

        self.assertEqual(self.go(handler, [message(1)]), (1, 0, 0))
        self.assertEqual(self.outcomes(), ["already"])

    def test_refused_favorite_is_retried_next_run(self):
        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json=fluffle())
            if request.url.path == "/favorites.json":
                return httpx.Response(422, json={})
            return httpx.Response(200, json=[])

        self.assertEqual(self.go(handler, [message(1)]), (0, 0, 1))
        self.assertFalse(self.seen.exists())

    def test_fluffle_limit_waits_then_continues(self):
        answers = [httpx.Response(429), httpx.Response(200, json=fluffle())]

        def handler(request):
            return answers.pop(0) if request.url.host == "api.fluffle.xyz" else httpx.Response(201, json={})

        with mock.patch.object(searches, "LIMIT_WAITS", (0, 0)):
            self.assertEqual(self.go(handler, [message(1)]), (1, 0, 0))
        self.assertEqual(self.seen.read_text(), "1\n")

    def test_lasting_limit_stops_the_run_and_records_nothing(self):
        with mock.patch.object(searches, "LIMIT_WAITS", (0, 0)):
            result = self.go(lambda _: httpx.Response(429), [message(1), message(2)], workers=1)
        self.assertEqual(result, (0, 0, 0))
        self.assertEqual(self.searches(), 2)
        self.assertFalse(self.seen.exists())

    def test_e621_limit_stops_the_run(self):
        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json=fluffle())
            return httpx.Response(429)

        self.assertEqual(self.go(handler, [message(1)]), (0, 0, 0))
        self.assertFalse(self.seen.exists())

    def test_one_broken_image_does_not_stop_the_others(self):
        result = self.go(self.found, [message(1, data=b"not an image"), message(2)])
        self.assertEqual(result, (1, 0, 1))
        self.assertEqual(self.seen.read_text(), "2\n")

    def test_a_telegram_refusal_fails_only_its_message(self):
        from telethon.errors import FileReferenceExpiredError
        expired = message(1)

        async def refuse(_):
            raise FileReferenceExpiredError(request=None)

        expired.download_media = refuse
        result = self.go(self.found, [expired, message(2)])
        self.assertEqual(result, (1, 0, 1))
        self.assertEqual(self.outcomes().count("failed"), 1)
        self.assertEqual(self.seen.read_text(), "2\n")

    def test_refused_posts_reads_the_last_choice_on_each_post_from_the_results(self):
        lines = [{"message": 1, "matches": [{"post": "7"}, {"post": "8", "site": "furaffinity"}]},
                 {"message": 2, "matches": [{"post": "9"}]},
                 {"message": 1, "post": "7", "state": "skipped"},
                 {"message": 1, "post": "8", "state": "skipped"},
                 {"message": 1, "post": "8", "state": "favorited"},
                 {"message": 2, "undo": "9"},
                 {"message": 3, "post": "5", "state": "skipped"}]  # a row the file doesn't have
        self.results.write_text("\n".join(map(json.dumps, lines)) + "\nnot json\n", encoding="utf-8")
        self.assertEqual(storage.refused_posts(self.results), {(None, "7"): "skipped", (None, "9"): "undone"})
        self.assertEqual(storage.refused_posts(self.results.with_name("missing.jsonl")), {})

    def test_refused_posts_tells_apart_e621_and_fur_affinity_posts_with_the_same_number(self):
        lines = [{"message": 1, "matches": [{"post": "7"}, {"post": "7", "site": "furaffinity"}]},
                 {"message": 1, "post": "7", "site": "furaffinity", "state": "skipped"}]
        self.results.write_text("\n".join(map(json.dumps, lines)) + "\n", encoding="utf-8")
        self.assertEqual(storage.refused_posts(self.results), {("furaffinity", "7"): "skipped"})

    def test_kept_messages_reads_the_last_keep_of_each_message(self):
        lines = [{"message": 1, "kept": True}, {"message": 2, "kept": True}, {"message": 2, "kept": False},
                 {"message": 3, "matches": [], "kept": True}]
        self.results.write_text("\n".join(map(json.dumps, lines)) + "\nnot json\n", encoding="utf-8")
        self.assertEqual(storage.kept_messages(self.results), {1, 3})
        self.assertEqual(storage.kept_messages(self.results.with_name("missing.jsonl")), set())

    def test_the_terminal_names_a_post_turned_down_before(self):
        self.go(self.scored(500), [message(1)], apply=True, remember=False, refused={(None, "7"): "skipped"})
        with mock.patch("builtins.print") as printed:
            checks.print_result(self.rows[0])
        self.assertIn("skipped before", printed.call_args_list[0].args[0])

    def test_the_terminal_links_each_post_on_its_own_site(self):
        result = {"message": 1, "outcome": "would_favorite", "missed": 0, "notes": [],
                  "matches": [{"post": "7", "trusted": True, "state": "favorited"},
                              {"post": "8", "trusted": False, "state": "would_favorite", "site": "furaffinity"},
                              {"post": "9", "trusted": True, "state": "gone", "site": "furaffinity"}]}
        with mock.patch("builtins.print") as printed:
            checks.print_result(result)
        self.assertEqual([call.args[0] for call in printed.call_args_list], [
            "message 1: favorited https://e621.net/posts/7",
            "message 1: would favorite https://www.furaffinity.net/view/8/ (probable, check it)",
            "message 1: no longer on the site https://www.furaffinity.net/view/9/"])

    def test_saucenao_searches_only_what_fluffle_missed(self):
        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json=fluffle(match="unlikely", distance=0.4))
            if request.url.host == "saucenao.com":
                return httpx.Response(200, json=sauce(e621_id=9))
            return self.found(request)

        self.assertEqual(self.go(handler, [message(1)], sauce_key="fake-sauce"), (1, 0, 0))
        search = [r for r in self.requests if r.url.host == "saucenao.com"][0]
        self.assertNotIn("fake-sauce", str(search.url))
        self.assertEqual(self.favorites()[0].content, b"post_id=9")
        self.assertEqual(self.sauce.remaining, 42)

    def test_saucenao_daily_limit_switches_it_off_and_says_so(self):
        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json={"results": []})
            if request.url.host == "saucenao.com":
                return httpx.Response(429, json={"header": {"message": "Daily Search Limit Exceeded."}})
            return self.found(request)

        self.assertEqual(self.go(handler, [message(1), message(2)], sauce_key="k", workers=1), (0, 2, 0))
        self.assertEqual(sum(r.url.host == "saucenao.com" for r in self.requests), 1)
        self.assertIn("daily limit", self.rows[-1]["notes"][-1])

    def test_no_match_keeps_the_closest_candidate(self):
        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json=fluffle("https://e621.net/posts/55", "unlikely", distance=0.45))
            return self.found(request)

        self.go(handler, [message(1)])
        self.assertEqual(self.outcomes(), ["no_match"])
        self.assertEqual((self.rows[0]["closest"]["post"], self.rows[0]["closest"]["score"]), ("55", 0.45))

    def test_apply_leaves_a_probable_match_for_you_to_check(self):
        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json=fluffle(match="probable"))
            return self.found(request)

        self.go(handler, [message(1)])
        self.assertEqual(self.favorites(), [])
        self.assertEqual(self.outcomes(), ["would_favorite"])
        self.assertFalse(self.rows[0]["matches"][0]["trusted"])

    def only_on(self, *rows):
        def handler(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json={"results": list(rows)})
            return self.found(request)
        return handler

    def test_a_picture_only_on_fur_affinity_waits_for_you_even_with_apply(self):
        fa = {"url": "https://www.furaffinity.net/view/42073079/", "match": "exact", "distance": 0.95,
              "platform": "furAffinity", "thumbnail": {"url": "https://t.example/fa.jpg"}}
        self.go(self.only_on(fa), [message(1)])
        self.assertEqual(self.favorites(), [])
        self.assertEqual(self.outcomes(), ["would_favorite"])
        found = self.rows[0]["matches"][0]
        self.assertEqual((found["site"], found["post"], found["thumb"]), ("furaffinity", "42073079", "https://t.example/fa.jpg"))
        self.assertEqual(self.rows[0]["missed"], 0)

    def on_fur_affinity(self, views, faves):
        row = {"url": "https://www.furaffinity.net/view/5/", "match": "exact", "distance": outcomes.AUTO_MIN_MATCH,
               "platform": "furAffinity"}

        def handler(request):
            if request.url.host == "www.furaffinity.net":
                return httpx.Response(200, text=test_furaffinity.page("5", views=views, faves=faves))
            return self.only_on(row)(request)
        return handler

    def fa_favorites(self):
        return [r.url.path for r in self.requests if r.url.path.startswith("/fav/")]

    def test_auto_favorites_a_fur_affinity_post_favorited_by_enough_of_its_views(self):
        self.go(self.on_fur_affinity(views=200, faves=10), [message(1)], apply=False, auto=True, fa=True)
        found = self.rows[0]["matches"][0]
        self.assertEqual((found["state"], found["auto"], found["views"], found["faves"]), ("favorited", True, 200, 10))
        self.assertEqual(self.fa_favorites(), ["/fav/5/"])

    def test_auto_leaves_fur_affinity_posts_too_few_saw_or_liked(self):
        for views, faves in ((outcomes.AUTO_FA_MIN_VIEWS - 1, 50), (1000, 19)):
            self.go(self.on_fur_affinity(views, faves), [message(1)], apply=False, auto=True, fa=True)
            self.assertEqual(self.rows[0]["matches"][0]["state"], "would_favorite")
            self.assertEqual(self.fa_favorites(), [])

    def test_a_picture_on_e621_is_not_also_matched_on_fur_affinity(self):
        fa = {"url": "https://www.furaffinity.net/view/42/", "match": "exact", "distance": 0.95, "platform": "furAffinity"}
        e621 = {"url": "https://e621.net/posts/7", "match": "exact", "distance": 0.95, "platform": "e621"}
        self.go(self.only_on(e621, fa), [message(1)], apply=False)
        self.assertEqual([(m.get("site", "e621"), m["post"]) for m in self.rows[0]["matches"]], [("e621", "7")])

    def test_a_miss_names_the_other_sites_in_plain_words(self):
        tweet = {"url": "https://twitter.com/a/status/1", "match": "exact", "distance": 0.97, "platform": "twitter"}
        self.go(self.only_on(tweet), [message(1)])
        self.assertIn("Found on Twitter, not on e621", self.rows[0]["notes"])

    def test_pictures_missed_on_the_same_sites_say_so_once(self):
        found = lookup.Lookup(message(1), None, None, None)
        tweet = {"url": "https://twitter.com/a/status/1", "match": "exact", "distance": 0.97, "platform": "twitter"}
        for _ in range(2):
            found.miss(None, [tweet])
        self.assertEqual((found.notes, found.missed), (["Found on Twitter, not on e621"], 2))

    def test_a_picture_only_on_twitter_goes_to_the_twitter_list(self):
        tweet = {"url": "https://twitter.com/a/status/1", "match": "exact", "distance": 0.97, "platform": "twitter",
                 "thumbnail": {"url": "https://example.com/t.jpg"}}
        self.go(self.only_on(tweet), [message(1)])
        self.assertEqual(self.outcomes(), ["twitter"])
        self.assertEqual(self.rows[0]["tweets"], [{"url": tweet["url"], "via": "fluffle", "score": 0.97,
                                                   "trusted": True, "thumb": "https://example.com/t.jpg"}])

    def test_a_picture_only_on_bluesky_goes_to_the_same_list(self):
        bluesky = {"url": "https://bsky.app/profile/artist.bsky.social/post/3abc", "match": "exact",
                   "distance": 0.97, "platform": "bluesky"}
        self.go(self.only_on(bluesky), [message(1)])
        self.assertEqual(self.outcomes(), ["twitter"])
        self.assertEqual(self.rows[0]["tweets"][0]["url"], bluesky["url"])

    def test_a_picture_only_on_other_sites_stays_a_miss(self):
        deviantart = {"url": "https://www.deviantart.com/a/art/1", "match": "exact", "distance": 0.97,
                      "platform": "deviantArt"}
        self.go(self.only_on(deviantart), [message(1)])
        self.assertEqual(self.outcomes(), ["no_match"])

    def test_bluesky_pictures_come_from_the_artists_own_server(self):
        def bluesky(request):
            url = request.url
            if url.path.endswith("resolveHandle"):
                return httpx.Response(200, json={"did": "did:plc:abc"})
            if url.host == "plc.directory":
                return httpx.Response(200, json={"service": [{"id": "#atproto_pds", "type": "AtprotoPersonalDataServer",
                                                              "serviceEndpoint": "https://pds.example"}]})
            if url.path.endswith("getRecord"):
                if url.params["rkey"] == "gone":
                    return httpx.Response(400, json={"error": "RecordNotFound"})
                images = [{"image": {"ref": {"$link": cid}, "mimeType": "image/png"}} for cid in ("c1", "c2")]
                return httpx.Response(200, json={"value": {"embed": {"$type": "app.bsky.embed.images", "images": images}}})
            if url.host == "pds.example" and url.path.endswith("getBlob"):
                return httpx.Response(200, content=url.params["cid"].encode())
            return httpx.Response(404)

        async def main(post):
            async with httpx.AsyncClient(transport=httpx.MockTransport(bluesky)) as http:
                return await socials.bsky_photos(http, post)

        self.assertEqual(links.bsky_post("https://bsky.app/profile/artist.bsky.social/post/3abc"),
                         ("artist.bsky.social", "3abc"))
        self.assertEqual(asyncio.run(main(("artist.bsky.social", "3abc"))), [(".png", b"c1"), (".png", b"c2")])
        self.assertEqual(asyncio.run(main(("artist.bsky.social", "gone"))), [])

    def test_a_bluesky_account_cannot_send_downloads_to_this_computer(self):
        def local_server(request):
            if request.url.host == "plc.directory":
                return httpx.Response(200, json={"service": [{"id": "#atproto_pds",
                                                              "serviceEndpoint": "https://127.0.0.1:8621"}]})
            raise AssertionError(f"asked {request.url}")

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(local_server)) as http:
                return await socials.bsky_photos(http, ("did:plc:abc", "3abc"))

        with self.assertRaises(ValueError):
            asyncio.run(main())

    def test_fur_affinity_link_becomes_a_match_without_any_search(self):
        self.go(self.found, [message(1, None, urls=["https://www.furaffinity.net/view/5/"])], apply=False)
        self.assertEqual(self.searches(), 0)
        self.assertEqual((self.rows[0]["source"], self.rows[0]["matches"][0]["site"]), ("furaffinity link", "furaffinity"))

    def test_the_preview_of_a_fur_affinity_link_never_adds_another_fur_affinity_post(self):
        logo = {"url": "https://www.furaffinity.net/view/9/", "match": "exact", "distance": 1.0,
                "platform": "furAffinity"}
        preview = MessageMediaWebPage(webpage=None)
        self.go(self.only_on(logo), [message(1, urls=["https://www.furaffinity.net/view/5/"], media=preview)],
                apply=False)
        self.assertEqual([found["post"] for found in self.rows[0]["matches"]], ["5"])

    def test_e621_link_is_favorited_without_any_search(self):
        result = self.go(self.found, [message(1, None, urls=["https://e621.net/posts/42"])])
        self.assertEqual(result, (1, 0, 0))
        self.assertEqual([r.url.host for r in self.requests], ["e621.net"])
        self.assertEqual(self.favorites()[0].content, b"post_id=42")

    def tweets(self, body, status=200):
        def handler(request):
            if request.url.host == "api.fxtwitter.com":
                return httpx.Response(status, json=body)
            if request.url.host == "pbs.twimg.com":
                return httpx.Response(200, content=jpeg())
            return self.found(request)

        return handler

    def test_every_photo_of_a_tweet_is_searched(self):
        body = tweet("https://pbs.twimg.com/media/a.jpg", "https://pbs.twimg.com/media/b.jpg")
        urls = ["https://fxtwitter.com/a/status/5"]
        self.assertEqual(self.go(self.tweets(body), [message(1, None, urls=urls)]), (1, 0, 0))
        self.assertIn("/status/5", str(self.requests[0].url))
        self.assertEqual(self.searches(), 2)

    def test_tweet_photos_can_ask_for_the_original_size(self):
        body = tweet("https://pbs.twimg.com/media/a.jpg?name=small")

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(self.tweets(body))) as http:
                return await socials.tweet_photos(http, "5", size="orig")

        self.requests = []
        self.assertEqual(asyncio.run(main())[0][0], "https://pbs.twimg.com/media/a.jpg?name=orig")

    def test_tweet_replaces_its_own_link_preview_but_not_an_attached_image(self):
        body = tweet("https://pbs.twimg.com/media/a.jpg")
        urls = ["https://x.com/a/status/5"]
        for media, count in ((MessageMediaWebPage(webpage=None), 1), (None, 2)):
            self.go(self.tweets(body), [message(1, urls=urls, media=media)], apply=False)
            self.assertEqual(self.searches(), count)

    def test_any_other_link_is_searched_through_its_telegram_preview(self):
        media = MessageMediaWebPage(webpage=None)
        result = self.go(self.found, [message(1, urls=["https://example.com/art"], media=media)])
        self.assertEqual(result, (1, 0, 0))
        self.assertEqual(self.requests[0].url.host, "api.fluffle.xyz")

    def test_link_without_a_preview_is_ignored(self):
        self.assertEqual(self.go(self.found, [message(1, None, urls=["https://example.com"])]), (0, 0, 0))
        self.assertEqual(self.requests, [])

    def test_deleted_tweet_or_one_without_photos_is_finished(self):
        urls = ["https://x.com/a/status/5"]
        for body, status in ((tweet(), 200), ({"code": 404}, 200), ({}, 404)):
            self.seen.unlink(missing_ok=True)
            self.assertEqual(self.go(self.tweets(body, status), [message(1, None, urls=urls)]), (0, 1, 0))
            self.assertEqual(self.seen.read_text(), "1\n")

    def test_refused_tweet_falls_back_to_the_telegram_preview(self):
        urls = ["https://x.com/a/status/5"]
        media = MessageMediaWebPage(webpage=None)
        for refusal in ((401, {}), (200, {"code": 401})):
            self.seen.unlink(missing_ok=True)
            result = self.go(self.tweets(refusal[1], refusal[0]), [message(1, urls=urls, media=media)])
            self.assertEqual(result, (1, 0, 0))
            self.assertEqual(self.searches(), 1)
            self.assertIn("used Telegram's preview instead", self.rows[0]["notes"])

    def test_deleted_tweet_falls_back_to_the_telegram_preview(self):
        urls = ["https://x.com/a/status/5"]
        media = MessageMediaWebPage(webpage=None)
        self.assertEqual(self.go(self.tweets({"code": 404}), [message(1, urls=urls, media=media)]), (1, 0, 0))
        self.assertEqual((self.searches(), self.rows[0]["missed"]), (1, 0))
        self.assertIn("used Telegram's preview instead", self.rows[0]["notes"])

    def test_the_telegram_picture_of_a_linked_post_found_nowhere_else_leaves_nothing_missing(self):
        links = (["https://www.furaffinity.net/view/5/"], MessageMediaWebPage(webpage=None)), \
                (["https://e621.net/posts/42"], None)  # an attached picture is searched even with a link
        for urls, media in links:
            self.go(self.only_on(), [message(1, urls=urls, media=media)], apply=False)
            self.assertEqual((self.searches(), self.rows[0]["missed"]), (1, 0))
            self.assertTrue(outcomes.done_with([{**self.rows[0]["matches"][0], "state": "already"}],
                                           self.rows[0]["missed"]))

    def test_refused_tweet_without_a_preview_is_a_finished_miss(self):
        urls = ["https://x.com/a/status/5"]
        self.assertEqual(self.go(self.tweets({}, 401), [message(1, None, urls=urls)]), (0, 1, 0))
        self.assertEqual(self.seen.read_text(), "1\n")
        self.assertIn("X refused", self.rows[0]["notes"][0])

    def test_tweet_error_is_retried_next_run(self):
        urls = ["https://x.com/a/status/5"]
        self.assertEqual(self.go(self.tweets({"code": 500}), [message(1, None, urls=urls)]), (0, 0, 1))
        self.assertFalse(self.seen.exists())

    def test_photo_on_an_unexpected_host_is_never_downloaded(self):
        urls = ["https://x.com/a/status/5"]
        body = tweet("https://evil.example/a.jpg")
        self.assertEqual(self.go(self.tweets(body), [message(1, None, urls=urls)]), (0, 0, 1))
        self.assertNotIn("evil.example", [r.url.host for r in self.requests])


class Retries(unittest.TestCase):
    def setUp(self):
        patch = mock.patch.object(services, "RETRY_WAITS", (0, 0, 0))
        patch.start()
        self.addCleanup(patch.stop)

    def ask(self, answers):
        """Sends one GET whose answers come from `answers` in turn; returns (response or error, tries)."""
        tries = []

        def handler(request):
            tries.append(request)
            answer = answers[min(len(tries), len(answers)) - 1]
            if isinstance(answer, Exception):
                raise answer
            return httpx.Response(answer)

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(handler)) as http:
                try:
                    return await services.patiently(http.get, "https://example.org/")
                except httpx.HTTPError as error:
                    return error

        return asyncio.run(main()), len(tries)

    def test_a_server_error_or_dropped_connection_is_tried_again(self):
        response, tries = self.ask([503, httpx.ConnectError("down"), 200])
        self.assertEqual((response.status_code, tries), (200, 3))

    def test_after_the_last_try_the_error_is_kept(self):
        response, tries = self.ask([500])
        self.assertEqual((response.status_code, tries), (500, 4))
        error, tries = self.ask([httpx.ReadTimeout("slow")])
        self.assertEqual((type(error), tries), (httpx.ReadTimeout, 4))

    def test_other_answers_are_not_tried_again(self):
        for status in (200, 401, 404, 429):
            response, tries = self.ask([status])
            self.assertEqual((response.status_code, tries), (status, 1))

    def test_e621_requests_are_tried_again(self):
        answers = iter([httpx.Response(502), httpx.Response(200, json=[e621_post(7)])])

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(lambda _: next(answers))) as http:
                return await e621.E621Account(http, CONFIG, pause=0).posts(["7"])

        self.assertIn("7", asyncio.run(main()))

    def favorite(self, answers):
        """What E621Account.favorite says when e621 answers `answers` in turn (an exception is raised)."""
        answers = iter(answers)

        def handler(request):
            answer = next(answers)
            if isinstance(answer, Exception):
                raise answer
            return answer

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(handler)) as http:
                return await e621.E621Account(http, CONFIG, pause=0).favorite("7")

        return asyncio.run(main())

    def test_a_favorite_whose_answer_was_lost_still_counts_as_added_by_this_program(self):
        already = httpx.Response(200, json=[e621_post(7)])  # the is_favorite check
        self.assertTrue(self.favorite([httpx.ReadTimeout("slow"), httpx.Response(422), already]))
        self.assertTrue(self.favorite([httpx.Response(502), httpx.Response(422), already]))
        self.assertFalse(self.favorite([httpx.Response(422), already]))  # it was there before

    def test_saucenao_never_repeats_a_search_whose_answer_was_lost(self):
        def search(answers):
            tries = []

            def handler(request):
                tries.append(request)
                answer = answers[len(tries) - 1]
                if isinstance(answer, Exception):
                    raise answer
                return httpx.Response(answer, json=sauce())

            async def main():
                async with httpx.AsyncClient(transport=httpx.MockTransport(handler)) as http:
                    try:
                        return await searches.SauceNAO("key", spacing=0, short_wait=0).search(http, b"png")
                    except httpx.HTTPError as error:
                        return error

            return asyncio.run(main()), len(tries)

        result, tries = search([httpx.ReadTimeout("slow")])
        self.assertEqual((type(result), tries), (httpx.ReadTimeout, 1))  # it may have counted: not sent again
        result, tries = search([httpx.ConnectError("down"), 503, 200])
        self.assertEqual(tries, 3)  # never reached SauceNAO, or SauceNAO failed: tried again


class Keeping(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        patch = mock.patch.object(storage, "KEPT", Path(folder.name) / "kept")
        patch.start()
        self.addCleanup(patch.stop)
        self.deleted = []

    def clear(self, found):
        client = SimpleNamespace(get_messages=mock.AsyncMock(return_value=found),
                                 delete_messages=mock.AsyncMock(side_effect=lambda _, ids: self.deleted.extend(ids)))
        return asyncio.run(pictures.clear_message(client, "chat", 5))

    def test_an_image_keeps_its_original_and_a_copy_for_the_card(self):
        original = jpeg()
        self.assertTrue(self.clear(message(5, data=original)))
        self.assertEqual((storage.KEPT / "originals" / "5.jpg").read_bytes(), original)
        with Image.open(storage.KEPT / "5.jpg") as card:
            self.assertEqual(card.size, (1000, 800))
        self.assertEqual(self.deleted, [5])

    def test_a_message_stays_when_its_original_cannot_be_kept(self):
        (storage.KEPT / "originals").parent.mkdir()
        (storage.KEPT / "originals").write_text("a file where the folder should be")
        with self.assertRaises(OSError):
            self.clear(message(5))
        self.assertEqual(self.deleted, [])

    def test_an_unreadable_image_goes_once_its_original_is_kept(self):
        self.assertTrue(self.clear(message(5, data=b"not a picture")))
        self.assertEqual((storage.KEPT / "originals" / "5.jpg").read_bytes(), b"not a picture")
        self.assertFalse((storage.KEPT / "5.jpg").exists())
        self.assertEqual(self.deleted, [5])

    def test_a_video_stays_when_its_picture_cannot_be_read(self):
        async def download_media(_, thumb=None):
            return b"not a picture"

        video = SimpleNamespace(id=5, file=SimpleNamespace(mime_type="video/mp4", size=10), media=None,
                                download_media=download_media)
        with self.assertRaisesRegex(OSError, "^its picture can't be read$"):
            self.clear(video)
        self.assertEqual(self.deleted, [])
        self.assertFalse((storage.KEPT / "originals").exists())



def drawing(seed=0, side=600, quality=95):
    """A JPEG of rectangles in many shades, the same for the same `seed`; another seed draws another picture."""
    shapes = random.Random(seed)
    picture = Image.new("RGB", (600, 600), "white")
    pen = ImageDraw.Draw(picture)
    for _ in range(30):
        x, y = shapes.randrange(500), shapes.randrange(500)
        pen.rectangle((x, y, x + shapes.randrange(40, 200), y + shapes.randrange(40, 200)),
                      fill=tuple(shapes.randrange(256) for _ in range(3)))
    out = io.BytesIO()
    picture.resize((side, side)).save(out, "JPEG", quality=quality)
    return out.getvalue()


class Duplicates(unittest.TestCase):
    def test_a_smaller_recompressed_copy_looks_the_same_and_another_picture_does_not(self):
        def apart(other):
            return (int(pictures.look(drawing()), 16) ^ int(pictures.look(other), 16)).bit_count()

        self.assertLessEqual(apart(drawing(side=100, quality=30)), pictures.SAME_LOOK)
        self.assertGreater(apart(drawing(seed=1)), 10)
        self.assertIsNone(pictures.look(b"not a picture"))

    def test_the_file_number_names_a_photo_or_a_file(self):
        self.assertEqual(pictures.file_key(SimpleNamespace(photo=SimpleNamespace(id=5), document=None)), "photo:5")
        self.assertEqual(pictures.file_key(SimpleNamespace(photo=None, document=SimpleNamespace(id=6))), "file:6")
        self.assertIsNone(pictures.file_key(SimpleNamespace()))

    def test_a_check_keeps_the_look_and_file_number_of_a_telegram_picture(self):
        def missing(request):
            if request.url.host == "api.fluffle.xyz":
                return httpx.Response(200, json={"results": []})
            return httpx.Response(200, json=[])

        found = {}

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(missing)) as http:
                photo = message(1, data=drawing())
                photo.photo = SimpleNamespace(id=55)
                found["photo"] = await lookup.look_up(photo, http, searches.SauceNAO(None), {})
                link = message(2, mime=None, urls=["https://e621.net/posts/7"])
                link.photo = SimpleNamespace(id=56)  # a link's preview isn't searched, so it isn't kept
                found["link"] = await lookup.look_up(link, http, searches.SauceNAO(None), {})

        asyncio.run(main())
        self.assertEqual(found["photo"]["file"], "photo:55")
        self.assertEqual(found["photo"]["looks"], [pictures.look(drawing())])
        self.assertEqual((found["link"]["file"], found["link"]["looks"]), (None, []))


if __name__ == "__main__":
    unittest.main()
