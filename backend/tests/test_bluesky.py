import json
import unittest

import httpx

import bluesky


def server(liked=None, likes=7, expired_once=False):
    """A fake Bluesky: records the calls it gets."""
    seen = {"calls": [], "expired": expired_once}

    def handle(request):
        path = request.url.path
        seen["calls"].append(path.rsplit(".", 1)[-1])
        if path.endswith("resolveHandle"):
            return httpx.Response(200, json={"did": "did:plc:artist"})
        if path.endswith("createSession"):
            return httpx.Response(200, json={"accessJwt": "jwt", "did": "did:plc:me"})
        if seen["expired"] and request.headers["authorization"] == "Bearer jwt":
            seen["expired"] = False
            return httpx.Response(400, json={"error": "ExpiredToken"})
        if path.endswith("getPosts"):
            viewer = {"like": liked} if liked else {}
            return httpx.Response(200, json={"posts": [{"uri": "at://did:plc:artist/app.bsky.feed.post/k1", "cid": "c1",
                                                         "likeCount": likes, "viewer": viewer}]})
        if path.endswith("createRecord"):
            seen["record"] = json.loads(request.content)
            return httpx.Response(200, json={"uri": "at://did:plc:me/app.bsky.feed.like/r9"})
        if path.endswith("deleteRecord"):
            seen["deleted"] = json.loads(request.content)
            return httpx.Response(200, json={})
        return httpx.Response(404)

    return httpx.AsyncClient(transport=httpx.MockTransport(handle)), seen


class Likes(unittest.IsolatedAsyncioTestCase):
    async def test_reads_the_like_count_and_whether_you_liked_it(self):
        http, seen = server(liked="at://did:plc:me/app.bsky.feed.like/r1", likes=42)
        state = await bluesky.Account(http, "me.bsky.social", "pw").state(("artist.bsky.social", "k1"))
        self.assertEqual((state["count"], state["liked"]), (42, True))

    async def test_likes_the_post_it_found_and_can_undo_it(self):
        http, seen = server()
        account = bluesky.Account(http, "me.bsky.social", "pw")
        await account.like(("artist.bsky.social", "k1"))
        self.assertEqual(seen["record"]["record"]["subject"], {"uri": "at://did:plc:artist/app.bsky.feed.post/k1", "cid": "c1"})
        self.assertEqual((seen["record"]["repo"], seen["record"]["collection"]), ("did:plc:me", "app.bsky.feed.like"))
        http, seen = server(liked="at://did:plc:me/app.bsky.feed.like/r1")
        await bluesky.Account(http, "me.bsky.social", "pw").unlike(("artist.bsky.social", "k1"))
        self.assertEqual(seen["deleted"], {"repo": "did:plc:me", "collection": "app.bsky.feed.like", "rkey": "r1"})

    async def test_an_already_liked_post_is_not_liked_twice(self):
        http, seen = server(liked="at://did:plc:me/app.bsky.feed.like/r1")
        self.assertFalse(await bluesky.Account(http, "me.bsky.social", "pw").like(("artist.bsky.social", "k1")))
        self.assertNotIn("createRecord", seen["calls"])

    async def test_signs_in_again_when_the_session_expired(self):
        http, seen = server(likes=3, expired_once=True)
        state = await bluesky.Account(http, "me.bsky.social", "pw").state(("artist.bsky.social", "k1"))
        self.assertEqual(state["count"], 3)
        self.assertEqual(seen["calls"].count("createSession"), 2)

    async def test_a_refused_login_says_what_to_do(self):
        http = httpx.AsyncClient(transport=httpx.MockTransport(lambda r: httpx.Response(401 if r.url.path.endswith("createSession") else 200, json={"error": "AuthenticationRequired", "did": "d"})))
        with self.assertRaisesRegex(bluesky.Unavailable, "app password"):
            await bluesky.Account(http, "me", "wrong").state(("artist.bsky.social", "k1"))


if __name__ == "__main__":
    unittest.main()


class LikedPosts(unittest.IsolatedAsyncioTestCase):
    async def test_lists_the_liked_posts_with_pictures_newest_first_and_skips_the_rest(self):
        def handle(request):
            path = request.url.path
            if path.endswith("createSession"):
                return httpx.Response(200, json={"accessJwt": "jwt", "did": "did:plc:me"})
            if path.endswith("listRecords"):
                subjects = ["at://did:plc:a/app.bsky.feed.post/p1", "at://did:plc:a/app.bsky.feed.post/p2"]
                return httpx.Response(200, json={"records": [
                    {"value": {"subject": {"uri": uri}, "createdAt": f"2026-01-0{n}T00:00:00Z"}}
                    for n, uri in enumerate(subjects, 1)]})
            posts = [{"uri": "at://did:plc:a/app.bsky.feed.post/p1", "author": {"did": "did:plc:a"},
                      "embed": {"images": [{"fullsize": "https://cdn/p1.jpg"}]}},
                     {"uri": "at://did:plc:a/app.bsky.feed.post/p2", "author": {"did": "did:plc:a"}, "embed": None}]
            return httpx.Response(200, json={"posts": posts})

        account = bluesky.Account(httpx.AsyncClient(transport=httpx.MockTransport(handle)), "me", "pw")
        self.assertEqual([found async for found in account.liked_posts()], [
            ("https://bsky.app/profile/did:plc:a/post/p1", "2026-01-01T00:00:00Z", ["https://cdn/p1.jpg"])])
