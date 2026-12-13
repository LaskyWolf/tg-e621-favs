import unittest
import unittest.mock

import httpx

import searches
import services


class FluffleStatus(unittest.IsolatedAsyncioTestCase):
    async def ask(self, handler):
        async with httpx.AsyncClient(transport=httpx.MockTransport(handler)) as http:
            try:
                await searches.fluffle(http, b"png")
            except Exception:  # the status is what these tests read
                pass
        return searches.fluffle_status["state"]

    def setUp(self):
        patcher = unittest.mock.patch.object(services, "RETRY_WAITS", (0, 0))
        patcher.start()
        self.addCleanup(patcher.stop)

    async def test_it_says_online_after_an_answer_limited_on_a_limit_and_offline_when_unreachable(self):
        self.assertEqual(await self.ask(lambda _: httpx.Response(200, json={"results": []})), "online")
        with unittest.mock.patch.object(searches, "LIMIT_WAITS", (0,)):
            self.assertEqual(await self.ask(lambda _: httpx.Response(429)), "limited")
        self.assertEqual(await self.ask(lambda _: httpx.Response(503)), "offline")

        def down(request):
            raise httpx.ConnectError("no route", request=request)

        self.assertEqual(await self.ask(down), "offline")
