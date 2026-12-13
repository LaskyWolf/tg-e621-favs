import json
import os
import sys
import unittest
from unittest import mock

import furaffinity
import x_window


class Window(unittest.IsolatedAsyncioTestCase):
    def test_reads_the_windows_answer(self):
        self.assertEqual(x_window.window_state(b'{"state": "liked"}', "like"), "liked")
        self.assertEqual(x_window.window_state(b'{"state": "unliked"}', "unlike"), "unliked")
        with self.assertRaisesRegex(furaffinity.Unavailable, "sign"):
            x_window.window_state(b'{"error": "please sign in"}', "like")
        with self.assertRaisesRegex(furaffinity.Unavailable, "stopped"):
            x_window.window_state(None, "like")
        with self.assertRaises(furaffinity.Unavailable):
            x_window.window_state(b'{"state": "unliked"}', "like")  # not the answer to a like

    async def test_runs_the_window_program_with_the_tweet_and_action(self):
        script = "import json, sys; print(json.dumps({'state': 'liked' if sys.argv[1:] == ['123', 'like'] else 'bad'}))"
        with mock.patch.dict(os.environ, {"TLB_X_COMMAND": json.dumps([sys.executable, "-c", script])}):
            self.assertEqual(await x_window.like_in_window("123"), "liked")

    async def test_refuses_a_tweet_that_is_not_a_number(self):
        with self.assertRaises(furaffinity.Unavailable):
            await x_window.like_in_window("1; rm -rf")

    async def test_says_what_to_do_when_the_window_cannot_start(self):
        with mock.patch.dict(os.environ, {"TLB_X_COMMAND": json.dumps(["/no/such/program"])}):
            with self.assertRaisesRegex(furaffinity.Unavailable, "unavailable"):
                await x_window.like_in_window("123")


class SignedIn(unittest.TestCase):
    def cookies(self, folder, rows):
        import sqlite3
        from contextlib import closing
        from pathlib import Path
        path = Path(folder) / "Network"
        path.mkdir()
        with closing(sqlite3.connect(path / "Cookies")) as db, db:
            db.execute("CREATE TABLE cookies (name TEXT, host_key TEXT)")
            db.executemany("INSERT INTO cookies VALUES (?, ?)", rows)

    def test_a_login_cookie_of_x_means_signed_in(self):
        import tempfile
        with tempfile.TemporaryDirectory() as folder:
            self.cookies(folder, [("auth_token", ".x.com"), ("lang", ".x.com")])
            self.assertTrue(x_window.signed_in([folder]))

    def test_other_cookies_or_no_window_folder_mean_signed_out(self):
        import tempfile
        with tempfile.TemporaryDirectory() as folder:
            self.cookies(folder, [("lang", ".x.com"), ("auth_token", ".example.com")])
            self.assertFalse(x_window.signed_in([folder]))
            self.assertFalse(x_window.signed_in([folder + "/missing"]))
