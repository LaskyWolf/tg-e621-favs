"""Likes on Bluesky, with the account's handle and an app password (Bluesky: Settings > Privacy and security)."""
from datetime import UTC, datetime
from urllib.parse import urlsplit

from services import patiently
from socials import bsky_did

PDS = "https://bsky.social"
APPVIEW = {"atproto-proxy": "did:web:api.bsky.app#bsky_appview"}
LIKE = "app.bsky.feed.like"
POSTS_AT_ONCE = 25  # what getPosts answers in one call


def account_from(http, config):
    """The saved Bluesky account, or None before one is connected."""
    handle, password = config.get("bluesky_handle"), config.get("bluesky_app_password")
    return Account(http, handle, password) if handle and password else None


class Unavailable(Exception):
    """Bluesky can't be used right now; the message says why and what to do."""


def post_images(post):
    """The full-size picture addresses of a post, including ones in a quote's media; empty for text and videos."""
    embed = post.get("embed") or {}
    images = embed.get("images") or (embed.get("media") or {}).get("images") or []
    return [image["fullsize"] for image in images]


def post_link(url):
    """(account, key) for the Bluesky post a card links, or None."""
    parts = urlsplit(url).path.split("/")
    return (parts[2], parts[4]) if len(parts) >= 5 and parts[1] == "profile" and parts[3] == "post" else None


class Account:
    """Acts on Bluesky as the signed-in account, signing in again when the session expires."""

    def __init__(self, http, handle, password):
        self.http, self.handle, self.password = http, handle, password
        self.session = None

    async def login(self):
        response = await patiently(self.http.post, f"{PDS}/xrpc/com.atproto.server.createSession",
                                   json={"identifier": self.handle, "password": self.password})
        if response.status_code in (400, 401):
            raise Unavailable("Bluesky refused the handle or app password. Make an app password in Bluesky: "
                              "Settings > Privacy and security > App passwords.")
        response.raise_for_status()
        self.session = response.json()

    async def call(self, method, name, headers=None, **options):
        for attempt in range(2):
            if not self.session:
                await self.login()
            response = await patiently(getattr(self.http, method), f"{PDS}/xrpc/{name}",
                                       headers={"Authorization": f"Bearer {self.session['accessJwt']}", **(headers or {})},
                                       **options)
            if response.status_code in (400, 401) and attempt == 0 and "ExpiredToken" in response.text:
                self.session = None
                continue
            response.raise_for_status()
            return response.json()

    async def lookup(self, post):
        """The post as Bluesky shows it to this account, or None when it was deleted."""
        if not self.session:
            await self.login()  # a refused login is reported before anything else is asked
        did = await bsky_did(self.http, post[0])
        if not did:
            return None
        found = await self.call("get", "app.bsky.feed.getPosts", APPVIEW,
                                params={"uris": f"at://{did}/app.bsky.feed.post/{post[1]}"})
        return found["posts"][0] if found["posts"] else None

    async def state(self, post):
        """{"count": likes, "liked": whether this account liked it}, or None when the post is gone."""
        found = await self.lookup(post)
        return found and {"count": found.get("likeCount", 0), "liked": bool((found.get("viewer") or {}).get("like"))}

    async def liked_posts(self):
        """Yields (link, when you liked it, picture addresses) of the posts you liked that hold pictures, newest first."""
        if not self.session:
            await self.login()
        cursor = None
        while True:
            page = await self.call("get", "com.atproto.repo.listRecords", params={
                "repo": self.session["did"], "collection": LIKE, "limit": 100, **({"cursor": cursor} if cursor else {})})
            for start in range(0, len(page["records"]), POSTS_AT_ONCE):
                records = page["records"][start:start + POSTS_AT_ONCE]
                liked_at = {record["value"]["subject"]["uri"]: record["value"].get("createdAt") for record in records}
                found = await self.call("get", "app.bsky.feed.getPosts", APPVIEW, params={"uris": list(liked_at)})
                for post in found["posts"]:
                    if images := post_images(post):
                        link = f"https://bsky.app/profile/{post['author']['did']}/post/{post['uri'].rsplit('/', 1)[-1]}"
                        yield link, liked_at.get(post["uri"]), images
            cursor = page.get("cursor")
            if not cursor or not page["records"]:
                return

    async def like(self, post):
        """True if liked now, False if it already was liked; None when the post is gone."""
        found = await self.lookup(post)
        if not found:
            return None
        if (found.get("viewer") or {}).get("like"):
            return False
        await self.call("post", "com.atproto.repo.createRecord", json={
            "repo": self.session["did"], "collection": LIKE,
            "record": {"$type": LIKE, "subject": {"uri": found["uri"], "cid": found["cid"]},
                       "createdAt": datetime.now(UTC).isoformat().replace("+00:00", "Z")}})
        return True

    async def unlike(self, post):
        found = await self.lookup(post)
        like = found and (found.get("viewer") or {}).get("like")
        if like:
            await self.call("post", "com.atproto.repo.deleteRecord", json={
                "repo": self.session["did"], "collection": LIKE, "rkey": like.rsplit("/", 1)[-1]})
