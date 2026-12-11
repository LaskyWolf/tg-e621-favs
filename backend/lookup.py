"""What one message leads to: the posts it links, and where its pictures are found."""
from telethon.tl.types import MessageMediaWebPage

import pictures
import searches
from furaffinity import fa_post_id
from links import bsky_post, e621_post_id, links, tweet_id
from services import patiently
from socials import TweetUnavailable, tweet_photos

# Fluffle's platform names, as people write them.
PLATFORM_NAMES = {"furAffinity": "Fur Affinity", "twitter": "Twitter", "bluesky": "Bluesky",
                  "deviantArt": "DeviantArt", "inkbunny": "Inkbunny", "weasyl": "Weasyl",
                  "furryNetwork": "Furry Network"}
THUMB_SIDE = 240


def source_of(message, posts, tweets, fa_posts=()):
    if tweets:
        return "tweet"
    if posts:
        return "e621 link"
    if fa_posts:
        return "furaffinity link"
    if site := getattr(message, "site", None):  # a liked post
        return "bluesky" if site == "bluesky" else "tweet"
    if isinstance(message.media, MessageMediaWebPage):
        return "link preview"
    if pictures.is_video(message):
        return "gif" if getattr(message, "gif", None) else "video"
    return "photo" if getattr(message, "photo", None) else "image file"


def posts_in(urls, post_of):
    """The posts the links lead to, each once, in the order they come."""
    return list(dict.fromkeys(filter(None, map(post_of, urls))))


def found_elsewhere(row):
    """Where a Fluffle or SauceNAO result found the image, for an image found nowhere else."""
    return {"url": row["url"], "via": row.get("via", "fluffle"), "score": float(row["distance"]),
            "trusted": searches.fluffle_trusted(row), "thumb": (row.get("thumbnail") or {}).get("url")}


class Lookup:
    """One message's links and pictures, and what searching them found."""

    def __init__(self, message, http, sauce, thumbs):
        self.message, self.http, self.sauce, self.thumbs = message, http, sauce, thumbs
        self.thumb = f"/thumb/{message.id}"
        urls = links(message)
        self.posts, self.fa_posts, self.tweets = (posts_in(urls, post_of)
                                                  for post_of in (e621_post_id, fa_post_id, tweet_id))
        self.photos = []  # (url the page shows, image bytes)
        self.still = None  # a video's preview picture, searched after the photos
        self.still_is_frame = False  # Telegram made no preview, so the still is already the middle frame
        self.matches = [searches.match(post, "link", None) for post in self.posts]
        self.matches += [searches.match(post, "link", None, False, "furaffinity") for post in self.fa_posts]
        self.notes = []
        self.missed = 0
        self.closest = None
        self.tweets_found = {}  # tweet number or Bluesky post → where the image is, for images found nowhere else

    async def gather(self):
        """Reads the pictures to search; False when the message has neither an image nor a link we understand."""
        unread = await self.read_tweets()
        await self.read_listed()
        if self.wants_telegram_picture(unread):
            await self.read_telegram_picture()
            if unread:
                self.notes.append("used Telegram's preview instead")
        elif unread:
            self.missed += 1
        if pictures.is_video(self.message) and not (self.posts or self.fa_posts or self.tweets):
            await self.read_still()
        if getattr(self.message, "only_pictures", False) and not self.photos:
            return False
        return any((self.posts, self.fa_posts, self.tweets, self.photos, self.still))

    async def read_listed(self):
        """Downloads the pictures a liked post listed (see likes.Liked)."""
        for url in getattr(self.message, "images", ()):
            response = await patiently(self.http.get, url)
            response.raise_for_status()
            self.photos.append((url, response.content))

    async def read_tweets(self):
        """Adds the photos of the linked tweets; True when X didn't give some: refused, deleted, or only a video."""
        unread = False
        for tweet in self.tweets:
            try:
                found = await tweet_photos(self.http, tweet)
            except TweetUnavailable:
                unread = True
                self.notes.append("X refused the tweet (private or age-restricted)")
                continue
            self.photos += [(f"{url.split('?')[0]}?name=small", content) for url, content in found]
            unread = unread or not found
        return unread

    def wants_telegram_picture(self, unread):
        if not pictures.is_image(self.message):
            return False
        # The preview of a link we already understand adds nothing, and can be a collage of its photos.
        # When X doesn't give the tweet's photos, Telegram's preview is the only copy of its image we can get.
        is_preview = isinstance(self.message.media, MessageMediaWebPage)
        return unread or not (is_preview and (self.posts or self.tweets))

    async def read_telegram_picture(self):
        image = await self.message.download_media(bytes)
        self.thumbs[self.message.id] = await pictures.preview_later(image, THUMB_SIDE, "JPEG")
        self.photos.append((self.thumb, image))

    async def read_still(self):
        self.still = await self.message.download_media(bytes, thumb=-1)
        if not self.still:  # no preview, as for a webm sent as a file: the middle frame stands in for it
            self.still = await pictures.video_frame(self.message)
            self.still_is_frame = bool(self.still)
        if self.still:
            self.thumbs[self.message.id] = await pictures.preview_later(self.still, THUMB_SIDE, "JPEG")

    async def search_all(self):
        linked = bool(self.posts or self.fa_posts)
        for url, image in self.photos:
            # Telegram's picture of a linked e621 or Fur Affinity post is that post: it is searched to find an
            # e621 copy of a Fur Affinity submission, but finding none leaves nothing missing.
            await self.search(image, last=not (url == self.thumb and linked))
        if self.still:
            await self.search_video()
        if self.missed and self.sauce.off:
            self.notes.append(f"SauceNAO not used: {self.sauce.off}")

    async def search_video(self):
        if self.still_is_frame:
            await self.search(self.still)
            return
        if await self.search(self.still, last=False):
            return
        # The preview is often a title card or a blurred first frame; the middle of the video is likelier
        # to look like the post's own preview.
        frame = await pictures.video_frame(self.message)
        if frame:
            await self.search(frame)
        else:
            self.missed += 1
            self.notes.append("the video itself could not be searched (too big, or ffmpeg is missing)")

    async def search(self, image, last=True):
        """Searches one image; True when it led to a match. A miss is only counted when it is the `last` try."""
        found, near, elsewhere = await searches.find_post(self.http, self.sauce, await pictures.preview_later(image))
        fa = next((row for row in elsewhere if fa_post_id(row["url"])), None)
        if found:
            self.matches.append(found)
            return True
        if fa and not self.posts and not self.fa_posts:
            # Not on e621: Fur Affinity is the next place to favorite it. A linked submission is already
            # a match, and the preview of a link Fur Affinity hides from guests is its logo.
            self.matches.append(searches.fa_match(fa))
            return True
        if last:
            self.miss(near, elsewhere)
        return False

    def miss(self, near, elsewhere):
        self.missed += 1
        self.closest = self.closest or near
        if elsewhere:
            sites = dict.fromkeys(PLATFORM_NAMES.get(row["platform"], row["platform"]) for row in elsewhere)
            note = f"Found on {', '.join(sites)}, not on e621"
            if note not in self.notes:  # each picture of a message missed may say the same
                self.notes.append(note)
        for row in elsewhere:
            if (post := tweet_id(row["url"]) or bsky_post(row["url"])) and post not in self.tweets_found:
                self.tweets_found[post] = found_elsewhere(row)

    async def result(self):
        searched = [image for _, image in self.photos] + ([self.still] if self.still else [])
        images = [url for url, _ in self.photos] + ([self.thumb] if self.still else [])
        # What tells a message holding a picture already saved in another one; see DuplicateLinks.alike in duplicates.py.
        looks = [found for image in searched if (found := await pictures.look_later(image))]
        return {"source": source_of(self.message, self.posts, self.tweets, self.fa_posts), "images": images,
                "matches": list({(found.get("site"), found["post"]): found for found in self.matches}.values()),
                "closest": self.closest, "missed": self.missed, "notes": self.notes,
                "tweets": list(self.tweets_found.values()),
                "file": pictures.file_key(self.message) if self.thumb in images else None, "looks": looks}


async def look_up(message, http, sauce, thumbs):
    """What a message leads to, or None when it has neither an image nor a link we understand.

    Returns {source, images, matches, closest, missed, notes, tweets, file, looks}. `thumbs` receives a small
    JPEG of each Telegram image so the page can show it without downloading it again.
    """
    found = Lookup(message, http, sauce, thumbs)
    if not await found.gather():
        return None
    await found.search_all()
    return await found.result()
