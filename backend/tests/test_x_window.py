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
