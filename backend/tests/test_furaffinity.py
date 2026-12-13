import asyncio
import json
import os
import sqlite3
import sys
import tempfile
import time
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

    def test_a_window_profile_with_its_cookie_file_beside_the_other_files_counts_too(self):
        window = Path(self.folder) / "flat"
        window.mkdir()
        with closing(sqlite3.connect(window / "Cookies")) as db, db:
            db.execute("CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, last_access_utc INTEGER)")
            db.executemany("INSERT INTO cookies VALUES (?, ?, ?, ?)",
                           [(".furaffinity.net", name, f"flat-{name}", fa.CHROMIUM_EPOCH + 5) for name in "ab"])
        self.assertEqual(fa.browser_login([], [window]), {"a": "flat-a", "b": "flat-b"})

    def test_a_half_login_or_none_explains_what_to_do(self):
        browser(self.folder, "half", [(".furaffinity.net", "a", "only-a", 5)])
        with self.assertRaises(fa.Unavailable) as missing:
            fa.browser_login([self.folder], [])
        self.assertIn("Sign in to Fur Affinity", str(missing.exception))

    def test_a_login_still_only_in_the_browsers_wal_file_is_read(self):
        profile = Path(self.folder) / "open"
        profile.mkdir()
        db = sqlite3.connect(profile / "cookies.sqlite")  # left open, like a running browser
        self.addCleanup(db.close)
        db.execute("PRAGMA journal_mode=WAL")
        db.execute("PRAGMA wal_autocheckpoint=0")
        db.execute("CREATE TABLE moz_cookies (name TEXT, value TEXT, host TEXT, lastAccessed INTEGER)")
        db.executemany("INSERT INTO moz_cookies VALUES (?, ?, 'www.furaffinity.net', 3)",
                       [("a", "wal-a"), ("b", "wal-b")])
        db.commit()
        self.assertTrue((profile / "cookies.sqlite-wal").exists())
        self.assertEqual(fa.browser_login([self.folder], []), {"a": "wal-a", "b": "wal-b"})

    def test_a_damaged_cookie_file_is_skipped_and_the_other_logins_still_count(self):
        broken = Path(self.folder) / "broken"
        broken.mkdir()
        (broken / "cookies.sqlite").write_bytes(b"not a database at all" * 100)
        browser(self.folder, "good", [(".furaffinity.net", "a", "good-a", 1), (".furaffinity.net", "b", "good-b", 1)])
        with mock.patch("builtins.print") as printed:
            self.assertEqual(fa.browser_login([self.folder], []), {"a": "good-a", "b": "good-b"})
        self.assertIn("Skipped the cookies of broken", printed.call_args[0][0])

    def test_a_logged_out_window_is_not_a_login(self):
        window = Path(self.folder) / "window"
        (window / "Network").mkdir(parents=True)
        with closing(sqlite3.connect(window / "Network" / "Cookies")) as db, db:
            db.execute("CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, last_access_utc INTEGER)")
            db.execute("INSERT INTO cookies VALUES ('.furaffinity.net', 'a', 'only-a', 1)")
        with self.assertRaises(fa.Unavailable):
            fa.browser_login([], [window])


class Window(unittest.TestCase):
    def test_the_installed_app_names_its_own_window_command(self):
        with mock.patch.dict(os.environ, {"TLB_FA_COMMAND": '["/opt/app/bin", "--fa-window"]'}):
            self.assertEqual(fa.browser_command(), ["/opt/app/bin", "--fa-window"])

    def test_from_the_source_folder_it_is_the_electron_in_fa_browser(self):
        with mock.patch.dict(os.environ, clear=False):
            os.environ.pop("TLB_FA_COMMAND", None)
            self.assertEqual(fa.browser_command()[1].name, "main.cjs")

    def choose(self, script, post="42", action="favorite"):
        """browser_choice with a window that runs `script` in Python; the post and action are its arguments."""
        with mock.patch.dict(os.environ, {"TLB_FA_COMMAND": json.dumps([sys.executable, "-c", script])}):
            return asyncio.run(fa.browser_choice(post, action))

    def test_the_window_says_how_the_choice_went(self):
        said = "import json, sys; print(json.dumps({'state': 'favorited' if sys.argv[2] == 'favorite' else 'undone'}))"
        self.assertEqual(self.choose(said), "favorited")
        self.assertEqual(self.choose(said, action="undo"), "undone")

    def test_the_windows_own_error_reaches_the_page(self):
        with self.assertRaises(fa.Unavailable) as refused:
            self.choose("print('{\"error\": \"Sign in on Fur Affinity first.\"}')")
        self.assertEqual(str(refused.exception), "Sign in on Fur Affinity first.")

    def test_a_window_that_crashes_or_answers_nonsense_is_reported(self):
        for script in ("import sys; print('{\"state\": \"favorited\"}'); sys.exit(1)",
                       "print('not json')", "print('[1, 2]')"):
            with self.assertRaises(fa.Unavailable) as refused:
                self.choose(script)
            self.assertIn("stopped unexpectedly", str(refused.exception), script)
        with self.assertRaises(fa.Unavailable):  # a state that doesn't belong to the action
            self.choose("print('{\"state\": \"favorited\"}')", action="undo")

    def test_only_a_submission_number_and_a_known_action_open_the_window(self):
        for post, action in (("42; rm -rf /", "favorite"), ("42", "delete")):
            with self.assertRaises(fa.Unavailable) as refused:
                asyncio.run(fa.browser_choice(post, action))
            self.assertEqual(str(refused.exception), "Invalid Fur Affinity action.")

    def test_a_missing_window_program_says_how_to_install_it(self):
        with mock.patch.dict(os.environ, {"TLB_FA_COMMAND": '["/nowhere/fa-window"]'}):
            with self.assertRaises(fa.Unavailable) as refused:
                asyncio.run(fa.browser_choice("42", "favorite"))
        self.assertIn("npm ci --prefix fa-browser", str(refused.exception))

    def test_a_window_left_open_too_long_is_closed(self):
        with mock.patch.object(fa, "BROWSER_TIMEOUT", 0.2), self.assertRaises(fa.Unavailable) as refused:
            self.choose("import time; time.sleep(30)")
        self.assertIn("timed out", str(refused.exception))

    def test_cancelling_the_request_closes_the_window(self):
        async def main():
            command = json.dumps([sys.executable, "-c", "import time; time.sleep(30)"])
            with mock.patch.dict(os.environ, {"TLB_FA_COMMAND": command}):
                task = asyncio.create_task(fa.browser_choice("42", "favorite"))
                await asyncio.sleep(0.3)
                task.cancel()
                started = time.monotonic()
                with self.assertRaises(asyncio.CancelledError):
                    await task
                return time.monotonic() - started

        self.assertLess(asyncio.run(main()), 5)  # killed, not waited out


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

    def test_a_page_without_a_fav_button_is_refused(self):
        with self.assertRaises(fa.Unavailable) as refused:
            self.act('<a href="/logout/">Log out</a>', "favorite")
        self.assertIn("no +Fav button", str(refused.exception))

    def test_endless_redirects_give_up(self):
        async def main():
            loop = httpx.MockTransport(lambda request: httpx.Response(302, headers={"Location": "/view/42/"}))
            async with httpx.AsyncClient(transport=loop) as http:
                await fa.Account(http, {"a": "x", "b": "y"}, pause=0).favorite("42")

        with self.assertRaises(fa.Unavailable) as refused:
            asyncio.run(main())
        self.assertIn("kept redirecting", str(refused.exception))


if __name__ == "__main__":
    unittest.main()


class SignIn(unittest.IsolatedAsyncioTestCase):
    async def run_window(self, script):
        with mock.patch.dict(os.environ, {"TLB_FA_COMMAND": json.dumps([sys.executable, "-c", script])}):
            await fa.sign_in()

    async def test_signing_in_runs_the_window_in_login_mode(self):
        await self.run_window("import json, sys; print(json.dumps({'state': 'signed_in' if sys.argv[1:] == ['0', 'login'] else 'bad'}))")

    async def test_a_window_closed_before_signing_in_says_so(self):
        with self.assertRaisesRegex(fa.Unavailable, "closed before"):
            await self.run_window("import json; print(json.dumps({'error': 'The Fur Affinity window closed before you signed in.'}))")
