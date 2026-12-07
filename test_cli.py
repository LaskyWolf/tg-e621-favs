import asyncio
import io
import json
import os
import stat
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

from telethon.errors import UsernameInvalidError
from telethon.tl.types import User

import checks
import favs
import server
import storage

KEYS = {"telegram_api_id": "1234567", "telegram_api_hash": "hash", "e621_username": "ann", "e621_api_key": "key"}


def arguments(*argv):
    with mock.patch.object(sys, "argv", ["favs.py", *argv]):
        return favs.arguments()


class Telegram:
    """Stands in for TelegramClient: logs in by writing its session file, and holds `count` messages."""

    made = []
    chats = {}  # @name → entity, for chats other than Saved Messages

    def __init__(self, session, api_id, api_hash, **options):
        self.session, self.api_id, self.options = session, api_id, options
        self.asked = None
        Telegram.made.append(self)

    async def __aenter__(self):
        Path(f"{self.session}.session").write_text("login", encoding="utf-8")
        return self

    async def __aexit__(self, *_):
        return False

    async def get_messages(self, chat, limit=None, ids=None):
        if ids is not None:
            return None  # already gone, so deleting it keeps no copy
        return SimpleNamespace(total=3)

    def iter_messages(self, chat, limit=None, reverse=False, min_id=0):
        self.asked = {"chat": chat, "limit": limit, "reverse": reverse, "min_id": min_id}
        return iter(())

    async def delete_messages(self, chat, ids):
        pass

    async def get_entity(self, wanted):
        return self.chats[wanted]

    async def get_input_entity(self, entity):
        return ("input", entity.id)


class Folder(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.data = Path(folder.name)
        for name, value in (("DATA", self.data), ("CONFIG", self.data / "config.json"),
                            ("SESSION", self.data / "telegram"), ("SEEN", self.data / "seen.txt"),
                            ("POSITION", self.data / "position.txt"), ("RESULTS", self.data / "results.jsonl"),
                            ("KEPT", self.data / "kept")):
            patcher = mock.patch.object(storage, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)

    def write_config(self, **extra):
        storage.CONFIG.write_text(json.dumps({**KEYS, **extra}), encoding="utf-8")


class Arguments(unittest.TestCase):
    def test_a_plain_start_is_a_dry_run_in_the_terminal(self):
        args = arguments()
        self.assertEqual((args.apply, args.ui, args.limit, args.workers), (False, False, None, checks.DEFAULT_WORKERS))

    def test_options_are_read_as_given(self):
        args = arguments("--apply", "--limit", "20", "--workers", "2", "--ui", "--no-browser", "--port", "9000")
        self.assertEqual((args.apply, args.limit, args.workers, args.ui, args.no_browser, args.port),
                         (True, 20, 2, True, True, 9000))

    def test_fewer_than_one_worker_or_a_word_for_a_number_is_refused(self):
        for argv, words in ((("--workers", "0"), "--workers must be at least 1"), (("--limit", "ten"), "invalid int")):
            with redirect_stderr(io.StringIO()) as said, self.assertRaises(SystemExit) as refused:
                arguments(*argv)
            self.assertEqual(refused.exception.code, 2, argv)
            self.assertIn(words, said.getvalue())


class CheckHere(Folder):
    def check(self, *argv, run=None):
        Telegram.made.clear()
        found = {}

        async def fake_run(messages, http, config, apply, **options):
            found.update(messages=messages, config=config, apply=apply, **options)
            if options["delete"]:
                await options["delete"](2)
            return 1, 2, 0

        with (mock.patch.object(favs, "TelegramClient", Telegram), mock.patch.object(favs, "run", run or fake_run),
              redirect_stdout(io.StringIO()) as said):
            asyncio.run(favs.check_here(arguments(*argv)))
        return found, said.getvalue()

    def test_a_dry_run_reports_what_it_would_do_and_keeps_the_login_private(self):
        self.write_config()
        found, said = self.check("--limit", "5")
        self.assertFalse(found["apply"])
        self.assertIsNone(found["delete"])
        self.assertEqual(Telegram.made[-1].asked, {"chat": "me", "limit": 5, "reverse": True, "min_id": 0})
        self.assertEqual(Telegram.made[-1].api_id, 1234567)
        self.assertIn("3 messages in Saved Messages", said)
        self.assertIn("1 matched, 2 without a match, 0 failed", said)
        self.assertIn("Dry run: nothing was favorited", said)
        for path in (storage.CONFIG, Path(f"{storage.SESSION}.session")):
            if os.name != "nt":
                self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600, path)

    def test_apply_goes_on_after_the_saved_position_and_deletes_only_when_config_asks(self):
        self.write_config(delete_after_favorite=True, delete_after_skip=False)
        storage.POSITION.write_text("40", encoding="utf-8")
        found, said = self.check("--apply")
        self.assertTrue(found["apply"])
        self.assertFalse(found["delete_skipped"])
        self.assertEqual(Telegram.made[-1].asked["min_id"], 40)
        self.assertIn("Continuing after message 40", said)
        self.assertIn("message 2: deleted from Saved Messages", said)
        self.assertNotIn("Dry run", said)
        self.assertIn('{"message": 2, "deleted": true}', storage.RESULTS.read_text(encoding="utf-8"))

    def test_apply_without_delete_after_favorite_deletes_nothing(self):
        self.write_config()
        found, _ = self.check("--apply")
        self.assertIsNone(found["delete"])
        self.assertTrue(found["delete_skipped"])  # its default, for when deleting is turned on

    def test_another_chat_keeps_its_progress_in_its_own_folder(self):
        self.write_config(telegram_chat="@art")
        with mock.patch.object(Telegram, "chats", {"@art": User(id=77, first_name="Art")}):
            _, said = self.check()
        self.assertEqual(storage.RESULTS, self.data / "chats" / "77" / "results.jsonl")
        self.assertTrue((self.data / "chats" / "77").is_dir())
        self.assertEqual(Telegram.made[-1].asked["chat"], ("input", 77))
        self.assertIn("3 messages in Art", said)


class Main(unittest.TestCase):
    def test_ui_opens_the_live_page_with_the_options_given(self):
        for argv, browser, port in ((("--ui",), True, None), (("--ui", "--no-browser", "--port", "9000"), False, 9000)):
            with (mock.patch.object(sys, "argv", ["favs.py", *argv]),
                  mock.patch.object(server, "serve", mock.AsyncMock()) as serve):
                asyncio.run(favs.main())
            self.assertEqual(serve.await_args.kwargs, {"open_browser": browser, "port": port})

    def test_without_ui_it_checks_here(self):
        with (mock.patch.object(sys, "argv", ["favs.py", "--limit", "1"]),
              mock.patch.object(favs, "check_here", mock.AsyncMock()) as check_here,
              mock.patch.object(server, "serve", mock.AsyncMock()) as serve):
            asyncio.run(favs.main())
        self.assertEqual(check_here.await_args.args[0].limit, 1)
        serve.assert_not_awaited()


class Config(Folder):
    def exit_message(self):
        with self.assertRaises(SystemExit) as stopped:
            storage.load_config()
        return str(stopped.exception.code)

    def test_a_missing_damaged_or_incomplete_config_says_what_to_do(self):
        self.assertIn("Copy config.example.json to config.json", self.exit_message())
        storage.CONFIG.write_text("{", encoding="utf-8")
        self.assertIn("config.json is not valid JSON", self.exit_message())
        storage.CONFIG.write_text(json.dumps({**KEYS, "e621_api_key": "", "telegram_api_hash": None}), encoding="utf-8")
        self.assertEqual(self.exit_message(), "config.json needs a value for: telegram_api_hash, e621_api_key")


class ChatOf(Folder):
    class Client:
        def __init__(self, entities=None, dialogs=()):
            self.entities, self.dialogs, self.asked = entities or {}, dialogs, []

        async def get_entity(self, wanted):
            self.asked.append(wanted)
            if wanted not in self.entities:
                raise UsernameInvalidError(request=None) if isinstance(wanted, str) else ValueError(wanted)
            return self.entities[wanted]

        async def get_input_entity(self, entity):
            return ("input", entity.id)

        async def iter_dialogs(self):
            for dialog in self.dialogs:
                yield dialog

    def chat_of(self, client, wanted):
        return asyncio.run(storage.chat_of(client, wanted))

    def test_nothing_or_me_is_saved_messages(self):
        for wanted in (None, "", "me"):
            self.assertEqual(self.chat_of(self.Client(), wanted), ("me", "Saved Messages", None))

    def test_a_chat_number_written_as_text_is_looked_up_as_a_number(self):
        group = User(id=-100123, first_name="Group")
        client = self.Client({-100123: group})
        chat, name, folder = self.chat_of(client, " -100123 ")
        self.assertEqual(client.asked, [-100123])
        self.assertEqual((chat, name, folder.parent), (("input", -100123), "Group", self.data / "chats"))

    def test_a_private_chat_is_found_by_its_exact_title_among_your_chats(self):
        friend = User(id=55, first_name="Friends")
        client = self.Client(dialogs=[SimpleNamespace(id=9, name="Other", entity=None),
                                      SimpleNamespace(id=55, name="Friends", entity=friend)])
        self.assertEqual(self.chat_of(client, "Friends"), (("input", 55), "Friends", self.data / "chats" / "55"))

    def test_an_unknown_chat_explains_how_to_name_one(self):
        with self.assertRaises(SystemExit) as stopped:
            self.chat_of(self.Client(), "nobody")
        self.assertIn("none of your chats is 'nobody'", str(stopped.exception.code))


class Tell(Folder):
    def test_a_terminal_notice_is_shown_and_kept_in_the_log(self):
        with redirect_stderr(io.StringIO()) as said:
            storage.tell("Run finished.")
        self.assertEqual(said.getvalue(), "Run finished.\n")
        self.assertTrue((self.data / "log.txt").read_text(encoding="utf-8").endswith(" Run finished.\n"))


if __name__ == "__main__":
    unittest.main()
