import asyncio
import signal
import socket
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import aiohttp
from aiohttp.test_utils import TestClient, TestServer

import hub as hubmodule
import server
import storage
from tests.test_server import FakeLive

TOKEN = "test-token"
HOST = {"Host": f"{server.HOST}:{server.PORT}"}


class Page(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dist = Path(folder.name)
        for module, name, value in ((storage, "RESULTS", self.dist / "results.jsonl"),
                                    (storage, "PREVIEWS", self.dist / "previews.jsonl"), (server, "DIST", self.dist)):
            patcher = mock.patch.object(module, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)

    async def start(self):
        client = TestClient(TestServer(server.make_app(FakeLive(), TOKEN)))
        await client.start_server()
        self.addAsyncCleanup(client.close)
        return client

    async def test_an_unbuilt_page_says_how_to_build_it(self):
        client = await self.start()
        response = await client.get("/", headers=HOST)
        self.assertEqual(response.status, 500)
        self.assertIn("npm run build", await response.text())

    async def test_the_built_page_carries_the_token_and_its_assets(self):
        (self.dist / "index.html").write_text('<meta name="token" content="__TOKEN__">', encoding="utf-8")
        (self.dist / "assets").mkdir()
        (self.dist / "assets" / "app.js").write_text("run()", encoding="utf-8")
        client = await self.start()
        response = await client.get("/", headers=HOST)
        self.assertEqual(await response.text(), f'<meta name="token" content="{TOKEN}">')
        self.assertEqual(await (await client.get("/assets/app.js", headers=HOST)).text(), "run()")

    async def test_the_fur_affinity_userscript_installs_from_its_own_address(self):
        client = await self.start()
        response = await client.get("/fa-autofav.user.js", headers=HOST)
        self.assertEqual(response.content_type, "text/javascript")
        self.assertIn("==UserScript==", await response.text())

    async def test_the_page_input_is_checked(self):
        client = await self.start()
        self.assertEqual((await client.get("/api/state?after=soon", headers=HOST)).status, 400)
        self.assertEqual((await client.get("/thumb/abc", headers=HOST)).status, 404)
        response = await client.post("/api/start", data="workers=2", headers={**HOST, "X-Token": TOKEN})
        self.assertEqual((response.status, await response.text()), (400, "Send JSON."))
        response = await client.post("/api/start", json=[2], headers={**HOST, "X-Token": TOKEN})
        self.assertEqual((response.status, await response.text()), (400, "Send a JSON object."))


class CurrentChat(unittest.TestCase):
    def test_the_routes_follow_whichever_chat_is_open(self):
        hub = SimpleNamespace(live=SimpleNamespace(workers=4))
        current = server.Current(hub)
        self.assertEqual(current.workers, 4)
        current.workers = 2
        self.assertEqual(hub.live.workers, 2)
        hub.live = SimpleNamespace(workers=8)  # another chat opened
        self.assertEqual(current.workers, 8)


def loop_time():
    return asyncio.get_running_loop().time()


def free_port():
    with socket.socket() as probe:
        probe.bind((server.HOST, 0))
        return probe.getsockname()[1]


class SlowHub(hubmodule.Hub):
    """A hub whose chat list never arrives, like Telegram hanging mid-request."""

    closed = False

    async def chats(self):
        await asyncio.Event().wait()

    async def close(self):
        SlowHub.closed = True
        await super().close()


class Serve(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        data = Path(folder.name)
        for name, value in (("DATA", data), ("CONFIG", data / "config.json"), ("RESULTS", data / "results.jsonl")):
            patcher = mock.patch.object(storage, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)
        SlowHub.closed = False

    async def test_the_page_opens_in_the_browser_and_quits_even_with_a_request_still_open(self):
        port, stop = free_port(), []
        with (mock.patch.object(server, "Hub", SlowHub), mock.patch.object(server, "stop_on_signals", stop.append),
              mock.patch("webbrowser.open") as browser, mock.patch("builtins.print") as printed):
            serving = asyncio.create_task(server.serve(None, port=port))
            while not stop:
                await asyncio.sleep(0.01)
            url = f"http://{server.HOST}:{port}"
            browser.assert_called_once_with(url)
            async with aiohttp.ClientSession() as session:
                async with session.get(f"{url}/api/hub") as response:
                    self.assertEqual((await response.json())["step"], "keys")
                hanging = asyncio.create_task(session.get(f"{url}/api/hub/chats"))
                await asyncio.sleep(0.1)
                stop[0].set()
                started = loop_time()
                await asyncio.wait_for(serving, 5)
                # Cancelled at once, not left to aiohttp's one-second shutdown wait.
                self.assertLess(loop_time() - started, 0.9)
                hanging.cancel()
        self.assertTrue(SlowHub.closed)
        self.assertEqual(printed.call_args_list[-1].args, ("Stopped.",))

    async def test_no_browser_and_a_damaged_settings_file_still_serve_the_page(self):
        storage.CONFIG.write_text("{not json", encoding="utf-8")
        port, stop = free_port(), []
        with (mock.patch.object(server, "stop_on_signals", stop.append),
              mock.patch("webbrowser.open") as browser, mock.patch("builtins.print") as printed):
            serving = asyncio.create_task(server.serve(None, open_browser=False, port=port))
            while not stop:
                await asyncio.sleep(0.01)
            async with aiohttp.ClientSession() as session:
                async with session.get(f"http://{server.HOST}:{port}/api/hub") as response:
                    self.assertEqual(response.status, 200)
            stop[0].set()
            await asyncio.wait_for(serving, 5)
        browser.assert_not_called()
        self.assertIn("config.json", str(printed.call_args_list[0].args[0]))

    @unittest.skipIf(sys.platform == "win32", "Windows has no loop signal handlers")
    async def test_ctrl_c_and_the_installed_apps_quit_ask_for_a_clean_stop(self):
        loop = asyncio.get_running_loop()
        for sent in (signal.SIGINT, signal.SIGTERM):
            stop = asyncio.Event()
            server.stop_on_signals(stop)
            self.addCleanup(loop.remove_signal_handler, sent)
            signal.raise_signal(sent)
            await asyncio.wait_for(stop.wait(), 1)

    async def test_without_loop_signal_handlers_ctrl_c_still_stops_the_page(self):
        stop = asyncio.Event()
        loop = asyncio.get_running_loop()
        with (mock.patch.object(loop, "add_signal_handler", side_effect=NotImplementedError),
              mock.patch("signal.signal") as handlers):
            server.stop_on_signals(stop)
        sent, handler = handlers.call_args.args
        self.assertEqual(sent, signal.SIGINT)
        handler(sent, None)
        await asyncio.wait_for(stop.wait(), 1)


if __name__ == "__main__":
    unittest.main()
