import asyncio
import os
import sqlite3
import tempfile
import unittest
from contextlib import closing
from pathlib import Path
from unittest import mock

import httpx

import furaffinity as fa


def browser(folder, profile, cookies):
    """A Firefox-style profile whose cookie file holds (host, name, value, lastAccessed) rows."""
    path = Path(folder) / profile
    path.mkdir()
    with closing(sqlite3.connect(path / "cookies.sqlite")) as db, db:  # closed, or Windows can't delete it
        db.execute("CREATE TABLE moz_cookies (name TEXT, value TEXT, host TEXT, lastAccessed INTEGER)")
        db.executemany("INSERT INTO moz_cookies VALUES (?, ?, ?, ?)",
                       [(name, value, host, used) for host, name, value, used in cookies])


def page(post, online="8,118", favorite=False, logged_in=True, views=1000, faves=50):
    button = f'<a href="/{"un" if favorite else ""}fav/{post}/?key=abc123">Fav</a>'
    counts = (f'<div title="Views">\n <div>{views:,}</div>\n <div class="highlight">Views</div></div>'
              f'<div title="Favorites">\n <div>\n {faves:,} </div>\n <div class="highlight">Favorites</div></div>')
    return (f'{"<a href=/logout/>Log out</a>" if logged_in else ""}{button}{counts}'
            f'<a href="//d.furaffinity.net/art/someone/1/pic.png">Download</a>'
            f'{online} <strong>registered</strong>')


class Login(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = folder.name

    def test_takes_the_most_recently_used_login_and_only_its_two_cookies(self):
        browser(self.folder, "old", [(".furaffinity.net", "a", "old-a", 1), (".furaffinity.net", "b", "old-b", 1)])
        browser(self.folder, "new", [(".furaffinity.net", "a", "new-a", 9), (".furaffinity.net", "b", "new-b", 9),
                                     (".furaffinity.net", "sfw", "1", 9), (".example.com", "a", "other", 99)])
        self.assertEqual(fa.browser_login([self.folder], []), {"a": "new-a", "b": "new-b"})

    def test_the_programs_own_fur_affinity_window_counts_as_a_login(self):
        browser(self.folder, "old", [(".furaffinity.net", "a", "fox-a", 1), (".furaffinity.net", "b", "fox-b", 1)])
        window = Path(self.folder) / "window"
        (window / "Network").mkdir(parents=True)
        with closing(sqlite3.connect(window / "Network" / "Cookies")) as db, db:
            db.execute("CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, last_access_utc INTEGER)")
            db.executemany("INSERT INTO cookies VALUES (?, ?, ?, ?)",
                           [(".furaffinity.net", name, f"window-{name}", fa.CHROMIUM_EPOCH + 5) for name in "ab"])
        self.assertEqual(fa.browser_login([self.folder], [window]), {"a": "window-a", "b": "window-b"})

    def test_a_half_login_or_none_explains_what_to_do(self):
        browser(self.folder, "half", [(".furaffinity.net", "a", "only-a", 5)])
        with self.assertRaises(fa.Unavailable) as missing:
            fa.browser_login([self.folder], [])
        self.assertIn("Log in to furaffinity.net", str(missing.exception))


class Window(unittest.TestCase):
    def test_the_installed_app_names_its_own_window_command(self):
        with mock.patch.dict(os.environ, {"TLB_FA_COMMAND": '["/opt/app/bin", "--fa-window"]'}):
            self.assertEqual(fa.browser_command(), ["/opt/app/bin", "--fa-window"])

    def test_from_the_source_folder_it_is_the_electron_in_fa_browser(self):
        with mock.patch.dict(os.environ, clear=False):
            os.environ.pop("TLB_FA_COMMAND", None)
            self.assertEqual(fa.browser_command()[1].name, "main.cjs")


class Favorites(unittest.TestCase):
    def act(self, html, action, post="42"):
        self.requests = []

        def handler(request):
            self.requests.append(request)
            return httpx.Response(200, text=html)

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(handler)) as http:
                account = fa.Account(http, {"a": "x", "b": "y"}, pause=0)
                return await getattr(account, action)(post)

        return asyncio.run(main())

    def paths(self):
        return [request.url.raw_path.decode() for request in self.requests]

    def test_favorite_follows_the_pages_own_fav_link_with_the_login(self):
        self.assertTrue(self.act(page("42"), "favorite"))
        self.assertEqual(self.paths(), ["/view/42/", "/fav/42/?key=abc123"])
        self.assertIn("a=x", self.requests[1].headers["cookie"])

    def test_an_existing_favorite_is_left_alone(self):
        self.assertFalse(self.act(page("42", favorite=True), "favorite"))
        self.assertEqual(self.paths(), ["/view/42/"])

    def test_undo_follows_the_unfav_link(self):
        self.act(page("42", favorite=True), "unfavorite")
        self.assertEqual(self.paths(), ["/view/42/", "/unfav/42/?key=abc123"])

    def test_reads_views_and_favorites_in_either_theme(self):
        self.assertEqual(fa.stats(page("42", views=12345, faves=678)), (12345, 678))
        classic = '<b>Views:</b> 1,234<br/><b>Comments:</b> 5<br/><b>Favorites:</b> <a href="/favslist/1">56</a>'
        self.assertEqual(fa.stats(classic), (1234, 56))
        self.assertIsNone(fa.stats("<p>No counts here</p>"))

    def test_favorites_only_what_the_rule_likes_with_one_page_read(self):
        def liked(views, faves):
            return faves >= views / 20

        for html, state, paths in ((page("42", views=1000, faves=50), "favorited", ["/view/42/", "/fav/42/?key=abc123"]),
                                   (page("42", views=1000, faves=49), "would_favorite", ["/view/42/"]),
                                   (page("42", views=1000, faves=0, favorite=True), "already", ["/view/42/"])):
            self.requests = []

            async def main(html):
                async with httpx.AsyncClient(transport=httpx.MockTransport(
                        lambda request: self.requests.append(request) or httpx.Response(200, text=html))) as http:
                    return await fa.Account(http, {"a": "x", "b": "y"}, pause=0).favorite_if_liked("42", liked)

            self.assertEqual(asyncio.run(main(html))[0], state)
            self.assertEqual(self.paths(), paths)

    def test_a_deleted_submission_is_gone(self):
        missing = ('<a href="/logout/">Log out</a><p class="redirect-message">'
                   "The submission you are trying to find is not in our database.</p>")

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(
                    lambda request: httpx.Response(200, text=missing))) as http:
                return await fa.Account(http, {"a": "x", "b": "y"}, pause=0).favorite_if_liked("42", lambda *_: True)

        self.assertEqual(asyncio.run(main()), ("gone", None))

    def test_waits_while_fur_affinity_is_busy_and_says_so_when_logged_out(self):
        for html, words in ((page("42", online="15,200"), "busy"), (page("42", logged_in=False), "logged you out")):
            with self.assertRaises(fa.Unavailable) as refused:
                self.act(html, "favorite")
            self.assertIn(words, str(refused.exception))
            self.assertEqual(self.paths(), ["/view/42/"])

    def test_a_cloudflare_challenge_says_the_site_is_blocking_the_program(self):
        async def main():
            blocked = httpx.Response(403, headers={"cf-mitigated": "challenge"}, text="Just a moment...")
            async with httpx.AsyncClient(transport=httpx.MockTransport(lambda request: blocked)) as http:
                await fa.Account(http, {"a": "x", "b": "y"}, pause=0).favorite("42")

        with self.assertRaises(fa.Unavailable) as refused:
            asyncio.run(main())
        self.assertIn("Cloudflare", str(refused.exception))

    def redirected(self, target):
        self.requests = []

        def handler(request):
            self.requests.append(request)
            if request.url.path == "/view/42/" and len(self.requests) == 1:
                return httpx.Response(302, headers={"Location": target})
            return httpx.Response(200, text=page("42"))

        async def main():
            async with httpx.AsyncClient(transport=httpx.MockTransport(handler)) as http:
                return await fa.Account(http, {"a": "x", "b": "y"}, pause=0).favorite("42")

        return asyncio.run(main())

    def test_the_login_survives_a_redirect_within_fur_affinity(self):
        self.assertTrue(self.redirected("/view/42/?refresh=1"))
        self.assertTrue(all("a=x" in request.headers.get("cookie", "") for request in self.requests))

    def test_the_login_is_never_sent_to_another_site(self):
        with self.assertRaises(fa.Unavailable):
            self.redirected("https://evil.example/view/42/")
        self.assertEqual([request.url.host for request in self.requests], ["www.furaffinity.net"])

    def test_full_image_link(self):
        self.assertEqual(self.act(page("42"), "image_url"), "https://d.furaffinity.net/art/someone/1/pic.png")

    def test_post_id_accepts_only_fur_affinity_submissions(self):
        self.assertEqual(fa.fa_post_id("https://www.furaffinity.net/view/42073079/"), "42073079")
        self.assertEqual(fa.fa_post_id("https://furaffinity.net/full/7"), "7")
        for url in ("https://www.furaffinity.net/user/someone/", "https://furaffinity.net.evil.example/view/1/", None):
            self.assertIsNone(fa.fa_post_id(url))


if __name__ == "__main__":
    unittest.main()
