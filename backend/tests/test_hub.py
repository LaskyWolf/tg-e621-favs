import asyncio
import json
import os
import stat
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import httpx
from aiohttp.test_utils import TestClient, TestServer
from telethon.errors import PasswordHashInvalidError, PhoneCodeInvalidError, SessionPasswordNeededError
from telethon.tl.types import User

import desktop_colors
import hub as hubmodule
import server
import storage

KEYS = {"telegram_api_id": 1234567, "telegram_api_hash": "hash", "e621_username": "ann", "e621_api_key": "key"}
HOST = {"Host": f"127.0.0.1:{server.PORT}"}
TOKEN = "t"


class FakeClient:
    """Stands in for Telethon: logged in or not, and a login that asks for a password when it is told to."""

    def __init__(self, authorized=False, password=None):
        self.authorized, self.password = authorized, password
        self.connected = self.logged_out = False
        self.codes = []

    async def connect(self):
        self.connected = True

    async def disconnect(self):
        self.connected = False

    async def is_user_authorized(self):
        return self.authorized

    async def get_me(self):
        return User(id=1, first_name="Ann")

    async def send_code_request(self, phone):
        self.codes.append(phone)

    async def sign_in(self, phone=None, code=None, password=None):
        if password is not None:
            if password != self.password:
                raise PasswordHashInvalidError(None)
        elif code != "12345":
            raise PhoneCodeInvalidError(None)
        elif self.password:
            raise SessionPasswordNeededError(None)
        self.authorized = True

    async def log_out(self):
        self.logged_out, self.authorized = True, False

    async def download_profile_photo(self, entity, file=None):
        self.photo_requests = getattr(self, "photo_requests", []) + [entity]
        return b"jpeg" if entity == -10 else None

    async def iter_dialogs(self, limit=None):
        for dialog in (
            SimpleNamespace(id=5, name="Ann", entity=SimpleNamespace(is_self=False), is_channel=False, is_group=False),
            SimpleNamespace(id=-10, name="Art", entity=SimpleNamespace(), is_channel=True, is_group=False),
            SimpleNamespace(id=-20, name="Friends", entity=SimpleNamespace(), is_channel=True, is_group=True),
            SimpleNamespace(id=1, name="Saved", entity=SimpleNamespace(is_self=True), is_channel=False, is_group=False),
        ):
            yield dialog


class StubLive:
    gifs_marked = True
    fa = None

    def __init__(self, client, http, config, chat, name):
        self.chat, self.name, self.delete_after = chat, name, bool(config.get("delete_after_favorite"))
        self.task = self.auto_task = None

    async def refresh_progress(self):
        pass

    async def fill_looks(self):
        pass


async def fake_chat_of(_client, wanted):
    if wanted == "me":
        return "me", "Saved Messages", None
    return wanted, f"chat {wanted}", storage.DATA / "chats" / str(wanted)


class HubCase(unittest.IsolatedAsyncioTestCase):
    def e621(self, status=200):
        self.e621_calls = []

        def handler(request):
            self.e621_calls.append(request)
            return httpx.Response(status, json=[])

        return httpx.AsyncClient(transport=httpx.MockTransport(handler))

    async def asyncSetUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.data = Path(folder.name)
        for name, value in (("DATA", self.data), ("CONFIG", self.data / "config.json"),
                            ("SESSION", self.data / "telegram"), ("SEEN", self.data / "seen.txt"),
                            ("POSITION", self.data / "position.txt"), ("RESULTS", self.data / "results.jsonl"),
                            ("KEPT", self.data / "kept"), ("chat_of", fake_chat_of)):
            patcher = mock.patch.object(storage, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)
        self.clients = []
        self.http = self.e621()
        self.addAsyncCleanup(self.http.aclose)

    def make(self, **client):
        def make_client(_api_id, _api_hash):
            self.clients.append(FakeClient(**client))
            return self.clients[-1]

        return hubmodule.Hub(self.http, StubLive, make_client)

    def write_config(self, **extra):
        storage.CONFIG.write_text(json.dumps({**KEYS, **extra}), encoding="utf-8")


class Login(HubCase):
    async def test_a_new_install_starts_by_asking_for_the_keys(self):
        hub = self.make()
        await hub.load()
        self.assertEqual(hub.state()["step"], "keys")

    async def test_keys_are_checked_on_e621_then_kept_private(self):
        hub = self.make()
        await hub.load()
        await hub.save_keys("1234567", " hash ", "ann", "key")
        self.assertEqual(self.e621_calls[0].url.params["limit"], "1")
        self.assertEqual(json.loads(storage.CONFIG.read_text())["telegram_api_hash"], "hash")
        if os.name != "nt":  # Windows reports no Unix file modes
            self.assertEqual(stat.S_IMODE(storage.CONFIG.stat().st_mode), 0o600)
        self.assertEqual(hub.state()["step"], "phone")

    async def test_the_saucenao_key_is_optional(self):
        hub = self.make()
        await hub.load()
        await hub.save_keys("1234567", "hash", "ann", "key")
        self.assertEqual(json.loads(storage.CONFIG.read_text())["saucenao_api_key"], "")
        await hub.save_keys("1234567", "hash", "ann", "key", " sauce ")
        self.assertEqual(json.loads(storage.CONFIG.read_text())["saucenao_api_key"], "sauce")

    async def test_e621_refusing_the_key_keeps_nothing(self):
        self.http = self.e621(401)
        hub = self.make()
        with self.assertRaisesRegex(hubmodule.HubError, "refused"):
            await hub.save_keys("1234567", "hash", "ann", "wrong")
        self.assertFalse(storage.CONFIG.exists())

    async def test_the_api_id_must_be_a_number(self):
        with self.assertRaisesRegex(hubmodule.HubError, "number"):
            await self.make().save_keys("abc", "hash", "ann", "key")

    async def test_phone_then_code_leads_to_the_chats(self):
        self.write_config()
        hub = self.make()
        await hub.load()
        await hub.send_phone(" +390000000000 ")
        self.assertEqual((hub.state()["step"], self.clients[0].codes), ("code", ["+390000000000"]))
        await hub.send_code("12345")
        self.assertEqual((hub.state()["step"], hub.state()["account"]), ("chats", "Ann"))

    async def test_a_wrong_code_can_be_tried_again(self):
        self.write_config()
        hub = self.make()
        await hub.load()
        await hub.send_phone("+39")
        with self.assertRaisesRegex(hubmodule.HubError, "wrong"):
            await hub.send_code("00000")
        self.assertEqual(hub.state()["step"], "code")

    async def test_two_step_password(self):
        self.write_config()
        hub = self.make(password="pw")
        await hub.load()
        await hub.send_phone("+39")
        await hub.send_code("12345")
        self.assertEqual(hub.state()["step"], "password")
        with self.assertRaisesRegex(hubmodule.HubError, "wrong"):
            await hub.send_password("nope")
        await hub.send_password("pw")
        self.assertEqual(hub.state()["step"], "chats")

    async def test_offline_says_so_and_retry_connects_again(self):
        self.write_config()
        hub = self.make()
        original = FakeClient.connect

        async def down(_self):
            raise ConnectionError("no network")

        with mock.patch.object(FakeClient, "connect", down):
            await hub.load()
        self.assertIn("could not be reached", hub.state()["problem"])
        with mock.patch.object(FakeClient, "connect", original):
            await hub.retry()
        self.assertIsNone(hub.state()["problem"])
        self.assertEqual(hub.state()["step"], "phone")


class Chats(HubCase):
    async def signed_in(self, **config):
        self.write_config(**config)
        hub = self.make(authorized=True)
        await hub.load()
        return hub

    async def test_someone_who_used_the_program_before_goes_straight_to_saved_messages(self):
        hub = await self.signed_in()
        state = hub.state()
        self.assertEqual((state["step"], state["active"], state["chats"][0]["id"]), ("ready", "me", "me"))
        self.assertEqual((hub.live.chat, hub.live.name), ("me", "Saved Messages"))

    async def test_the_old_telegram_chat_line_becomes_the_chosen_chat(self):
        hub = await self.signed_in(telegram_chat="-10")
        self.assertEqual(hub.state()["active"], -10)

    async def test_the_list_has_saved_messages_then_channels_groups_and_people(self):
        hub = await self.signed_in()
        found = await hub.chats()
        self.assertEqual([chat["kind"] for chat in found], ["saved", "channel", "group", "user"])
        self.assertEqual([chat["name"] for chat in found], ["Saved Messages", "Art", "Friends", "Ann"])

    async def test_a_chosen_chats_profile_picture_is_fetched_once_and_others_have_none(self):
        hub = await self.signed_in()
        await hub.choose([-10, -20], False)
        self.assertEqual(await hub.chat_photo(-10), b"jpeg")
        await hub.chat_photo(-10)
        self.assertEqual(hub.client.photo_requests, [-10])
        self.assertIsNone(await hub.chat_photo(-20))  # a chat without a picture
        self.assertIsNone(await hub.chat_photo(5))  # not one of the chosen chats
        self.assertIsNone(await hub.chat_photo("me"))

    async def test_choosing_keeps_the_chats_and_opens_the_first(self):
        hub = await self.signed_in()
        await hub.choose([-10, -20], True)
        saved = json.loads(storage.CONFIG.read_text())
        self.assertEqual([chat["id"] for chat in saved["chats"]], [-10, -20])
        self.assertTrue(saved["delete_after_favorite"])
        self.assertEqual((hub.active, hub.live.chat), (-10, -10))

    async def test_skipped_pictures_are_deleted_only_when_asked_and_with_favorites(self):
        hub = await self.signed_in()
        await hub.choose([-10], False, True)
        self.assertEqual(json.loads(storage.CONFIG.read_text())["delete_after_skip"], False)
        await hub.choose([-10], True, True)
        self.assertEqual(json.loads(storage.CONFIG.read_text())["delete_after_skip"], True)
        self.assertEqual((hub.state()["delete_after"], hub.state()["delete_skipped"]), (True, True))

    async def test_choosing_nothing_or_an_unknown_chat_is_refused(self):
        hub = await self.signed_in()
        with self.assertRaisesRegex(hubmodule.HubError, "at least one"):
            await hub.choose([999], False)

    async def test_switching_chats_stops_the_check_of_the_one_left(self):
        hub = await self.signed_in()
        await hub.choose([-10, -20], False)
        hub.live.task = asyncio.create_task(asyncio.sleep(60))
        running = hub.live.task
        await hub.activate(-20)
        self.assertTrue(running.cancelled())
        self.assertEqual(hub.live.chat, -20)
        self.assertEqual(storage.RESULTS, self.data / "chats" / "-20" / "results.jsonl")

    async def test_a_chat_outside_the_list_cannot_be_opened(self):
        hub = await self.signed_in()
        with self.assertRaisesRegex(hubmodule.HubError, "not in your list"):
            await hub.activate(-20)

    async def test_logging_out_forgets_the_chats_but_not_the_keys(self):
        hub = await self.signed_in()
        client = self.clients[0]
        await hub.log_out()
        self.assertTrue(client.logged_out)
        saved = json.loads(storage.CONFIG.read_text())
        self.assertNotIn("chats", saved)
        self.assertEqual(saved["e621_username"], "ann")
        self.assertEqual((hub.state()["step"], hub.live), ("phone", None))


class Routes(HubCase):
    async def asyncSetUp(self):
        await super().asyncSetUp()
        self.write_config()
        self.hub = self.make()
        await self.hub.load()
        self.client = TestClient(TestServer(server.make_app(server.Current(self.hub), TOKEN, hub=self.hub)))
        await self.client.start_server()
        self.addAsyncCleanup(self.client.close)

    async def post(self, path, body):
        return await self.client.post(path, json=body, headers={**HOST, "X-Token": TOKEN})

    async def test_the_board_asks_to_sign_in_first(self):
        self.assertEqual((await self.client.get("/api/state", headers=HOST)).status, 409)
        self.assertEqual((await self.client.get("/api/hub", headers=HOST)).status, 200)

    async def test_a_refusal_reaches_the_page_as_text(self):
        response = await self.post("/api/hub/phone", {"phone": ""})
        self.assertEqual(response.status, 400)
        self.assertIn("phone", await response.text())

    async def test_the_steps_need_the_page_token(self):
        response = await self.client.post("/api/hub/phone", json={"phone": "+39"}, headers={**HOST, "X-Token": "x"})
        self.assertEqual(response.status, 403)

    async def test_a_mistyped_phone_can_be_entered_again(self):
        state = await (await self.post("/api/hub/phone", {"phone": "+39 123"})).json()
        self.assertEqual(state["step"], "code")
        self.assertEqual(self.clients[-1].codes, ["+39 123"])
        state = await (await self.post("/api/hub/restart", {})).json()
        self.assertEqual(state["step"], "phone")

    async def test_retry_connects_with_a_new_telegram_client(self):
        first = self.clients[-1]
        state = await (await self.post("/api/hub/retry", {})).json()
        self.assertEqual(state["step"], "phone")
        self.assertFalse(first.connected)
        self.assertEqual(len(self.clients), 2)
        self.assertTrue(self.clients[-1].connected)

    async def test_logging_out_signs_out_of_telegram_and_waits_for_a_new_phone(self):
        state = await (await self.post("/api/hub/logout", {})).json()
        self.assertEqual(state["step"], "phone")
        self.assertTrue(self.clients[0].logged_out)
        self.assertTrue(self.clients[-1].connected)  # ready for the next login

    async def test_the_chats_list_says_to_sign_in_when_telegram_is_out_of_reach(self):
        chats = await (await self.client.get("/api/hub/chats", headers=HOST)).json()
        self.assertEqual([chat["name"] for chat in chats][1:], ["Art", "Friends", "Ann"])

        async def offline(limit=None):
            raise ConnectionError("offline")
            yield

        self.clients[-1].iter_dialogs = offline
        response = await self.client.get("/api/hub/chats", headers=HOST)
        self.assertEqual(response.status, 409)
        self.assertEqual(await response.text(), "Sign in to Telegram first.")

    async def test_the_page_gets_the_desktop_colors_before_a_chat_is_chosen(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "kdeglobals"
            path.write_text("[Colors:Window]\nBackgroundNormal=1,2,3\n", encoding="utf-8")
            with mock.patch.object(server, "kde_colors", lambda: desktop_colors.kde_colors(path)):
                response = await self.client.get("/api/hub/colors", headers=HOST)
        self.assertEqual((await response.json())["--chrome-bg"], "rgba(1,2,3,1)")


class BackgroundCrash(unittest.IsolatedAsyncioTestCase):
    async def test_a_background_task_that_crashes_leaves_its_traceback_but_a_stopped_one_does_not(self):
        async def bug():
            raise KeyError("looks")

        crashed, stopped = asyncio.create_task(bug()), asyncio.create_task(asyncio.Event().wait())
        stopped.cancel()
        await asyncio.gather(crashed, stopped, return_exceptions=True)
        with mock.patch.object(storage, "log_error") as log_error:
            hubmodule.report_crash(crashed)
            hubmodule.report_crash(stopped)
        log_error.assert_called_once_with(crashed.exception())


class DesktopColors(unittest.TestCase):
    def test_the_kde_scheme_becomes_css_variables(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "kdeglobals"
            path.write_text("[Colors:Window]\nBackgroundNormal=34,34,34\nForegroundNormal=239,240,241\n"
                            "[Colors:Selection]\nBackgroundNormal=13,160,142\nForegroundNormal=bad\n", encoding="utf-8")
            colors = desktop_colors.kde_colors(path)
        self.assertEqual(colors["--chrome-bg"], "rgba(34,34,34,1)")
        self.assertEqual(colors["--chrome-toolbar"], "rgba(34,34,34,1)")  # no header colors: the window's
        self.assertEqual(colors["--chrome-hover"], "rgba(13,160,142,0.25)")
        self.assertNotIn("--chrome-select-text", colors)

    def test_no_kde_means_the_default_look(self):
        self.assertEqual(desktop_colors.kde_colors(Path("/nowhere/kdeglobals")), {})
