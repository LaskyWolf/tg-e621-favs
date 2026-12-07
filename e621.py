"""The e621 account the favorites go to."""
import asyncio
import time

from services import LimitReached, patiently

E621 = "https://e621.net"
# e621 allows about 2 requests per second; requests start at least this many seconds apart.
E621_PAUSE = 1


def post_files(found):
    """{"favorited", "score", "preview", "large"} of one post e621 sent."""
    files = found["files"]
    return {"favorited": found["stats"]["is_favorited"], "score": found["stats"]["score"]["total"],
            "preview": files["preview"]["jpg"],
            "large": files["sample"]["jpg"] or files["original"]["url"] or files["preview"]["jpg"]}


class E621Account:
    """Every e621 request goes through here, one at a time and spaced to its limit."""

    def __init__(self, http, config, pause=E621_PAUSE):
        self.http = http
        self.user = config["e621_username"]
        self.auth = (self.user, config["e621_api_key"])
        # e621 asks every client to identify itself and its user.
        self.headers = {"User-Agent": f"tg-e621-favs/1.0 (by {self.user} on e621)"}
        self.pause = pause
        self.turn = asyncio.Lock()
        self.last = 0.0

    async def request(self, method, path, failed=None, **options):
        response = await patiently(self.send, method, path, failed=failed, **options)
        if response.status_code == 429:
            raise LimitReached("e621 reports its request limit")
        return response

    async def send(self, method, path, **options):
        async with self.turn:
            # Counted from the previous start, so the time e621 takes to answer is part of the pause.
            await asyncio.sleep(max(0.0, self.last + self.pause - time.monotonic()))
            self.last = time.monotonic()
            return await self.http.request(method, f"{E621}{path}", auth=self.auth,
                                           headers=self.headers, **options)

    async def is_favorite(self, post):
        response = await self.request("GET", "/posts.json", params={"tags": f"id:{post} fav:{self.user}"})
        response.raise_for_status()
        return bool(response.json())

    async def posts(self, posts):
        """{post: {"favorited", "score", "preview", "large"}} for up to 100 posts. Deleted posts are missing.

        "preview" and "large" are image URLs; either can be None, e.g. for a deleted file.
        """
        response = await self.request("GET", "/posts.json", params={"tags": f"id:{','.join(posts)}", "limit": 100})
        response.raise_for_status()
        return {str(found["id"]): post_files(found) for found in response.json()}

    async def favorite(self, post):
        """True when this added the favorite, False when it was already there."""
        failed = []
        response = await self.request("POST", "/favorites.json", data={"post_id": post}, failed=failed)
        # e621 answers 422 for a post that is already a favorite, and for other refusals.
        if response.status_code == 422 and await self.is_favorite(post):
            # After a try whose answer was lost, the favorite is almost surely that try's own.
            return bool(failed)
        response.raise_for_status()
        return True

    async def unfavorite(self, post):
        response = await self.request("DELETE", f"/favorites/{post}.json")
        if response.status_code != 404:
            response.raise_for_status()
