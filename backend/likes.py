"""Posts you liked on Bluesky or X, checked like Telegram messages: each becomes a card with a number of its own."""
import hashlib
from datetime import UTC, datetime, timedelta

from telethon.tl.types import MessageEntityUrl

import bluesky
import x_window

SITES = ("bluesky", "x")


def like_number(link):
    """A card number for a liked post: negative, so it never meets a Telegram message number, and the same post
    always gets the same one (52 bits, which the page's numbers hold exactly)."""
    return -int(hashlib.sha1(link.encode()).hexdigest()[:13], 16)


class Liked:
    """A liked post in the shape the check reads a Telegram message: its link is the text, and the pictures
    Bluesky listed (`images`) are downloaded by the check. A post without pictures makes no card."""

    media = file = photo = gif = entities = None
    only_pictures = True

    def __init__(self, site, link, date, images=()):
        self.site, self.message, self.date, self.images = site, link, date, list(images)
        self.id = like_number(link)

    def get_entities_text(self):
        return [(MessageEntityUrl(offset=0, length=len(self.message)), self.message)]


async def liked_posts(live, site):
    """The posts liked on `site`, newest first, as Liked; Unavailable when that account isn't connected."""
    if site == "bluesky":
        if not live.bluesky:
            raise bluesky.Unavailable("Connect Bluesky from Accounts in the left column first.")
        async for link, liked_at, images in live.bluesky.liked_posts():
            date = datetime.fromisoformat(liked_at.replace("Z", "+00:00")) if liked_at else datetime.now(UTC)
            yield Liked("bluesky", link, date, images)
    else:
        now = datetime.now(UTC)
        place = 0
        async for tweet in x_window.liked_tweets():
            # X doesn't say when a like was made: the import's own time, in X's order, keeps the order.
            yield Liked("x", f"https://x.com/i/status/{tweet}", now - timedelta(seconds=place))
            place += 1
