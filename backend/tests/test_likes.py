import unittest

import httpx

import likes
from lookup import Lookup


class Numbers(unittest.TestCase):
    def test_a_liked_post_always_gets_the_same_negative_number_that_the_page_can_hold(self):
        number = likes.like_number("https://x.com/i/status/1")
        self.assertEqual(number, likes.like_number("https://x.com/i/status/1"))
        self.assertNotEqual(number, likes.like_number("https://x.com/i/status/2"))
        self.assertTrue(-(2**53) < number < 0)


class Reading(unittest.IsolatedAsyncioTestCase):
    async def lookup(self, liked):
        http = httpx.AsyncClient(transport=httpx.MockTransport(lambda request: httpx.Response(200, content=b"image")))
        return Lookup(liked, http, None, {})

    async def test_a_bluesky_like_reads_the_pictures_it_listed(self):
        found = await self.lookup(likes.Liked("bluesky", "https://bsky.app/profile/a/post/p", None, ["https://cdn/p.jpg"]))
        self.assertTrue(await found.gather())
        self.assertEqual(found.photos, [("https://cdn/p.jpg", b"image")])

    async def test_a_like_without_pictures_makes_no_card(self):
        found = await self.lookup(likes.Liked("bluesky", "https://bsky.app/profile/a/post/p", None))
        self.assertFalse(await found.gather())

    async def test_an_x_like_is_read_as_the_tweet_it_links(self):
        found = await self.lookup(likes.Liked("x", "https://x.com/i/status/5", None))
        self.assertEqual(found.tweets, ["5"])
