"""The photos of posts on X (through FxTwitter) and Bluesky."""
import ipaddress
import mimetypes
from urllib.parse import urlsplit

from services import MAX_IMAGE_BYTES, LimitReached, patiently

FXTWITTER = "https://api.fxtwitter.com"
BSKY = "https://public.api.bsky.app"


class TweetUnavailable(Exception):
    """X refused the tweet: it is private, age-restricted or needs a login."""


def tweet_gone(code, tweet):
    """Whether an answer about a tweet says it no longer exists; TweetUnavailable when X refused it."""
    if code in (401, 403):
        raise TweetUnavailable(tweet)
    return code == 404


async def tweet_media(http, tweet):
    """FxTwitter's list of a tweet's photos; empty when it has none or no longer exists."""
    response = await patiently(http.get, f"{FXTWITTER}/status/{tweet}")
    if response.status_code == 429:
        raise LimitReached("FxTwitter reports its request limit")
    if tweet_gone(response.status_code, tweet):
        return []
    response.raise_for_status()
    body = response.json()
    if tweet_gone(body["code"], tweet):
        return []
    if body["code"] != 200:
        raise ValueError(f"FxTwitter answered {body['code']} for tweet {tweet}")
    return (body["tweet"].get("media") or {}).get("photos") or []


async def tweet_like_count(http, tweet):
    """How many likes a tweet has, from FxTwitter; None when it is gone or X won't show it."""
    response = await patiently(http.get, f"{FXTWITTER}/status/{tweet}")
    if response.status_code != 200:
        return None
    body = response.json()
    return body["tweet"].get("likes") if body.get("code") == 200 else None


async def tweet_photo(http, tweet, photo, size):
    """(URL, content) of one photo FxTwitter listed."""
    parts = urlsplit(photo["url"])
    if parts.scheme != "https" or parts.hostname != "pbs.twimg.com":
        raise ValueError(f"FxTwitter gave a photo on another host: {parts.hostname}")
    url = f"{photo['url'].split('?')[0]}?name={size}" if size else photo["url"]
    image = await patiently(http.get, url)
    if image.status_code in (401, 403):
        raise TweetUnavailable(tweet)
    image.raise_for_status()
    if len(image.content) > MAX_IMAGE_BYTES:
        raise ValueError(f"A photo of tweet {tweet} is too large")
    return url, image.content


async def tweet_photos(http, tweet, size=None):
    """URLs and contents of a tweet's photos. Empty when it has none or no longer exists.

    `size` is X's name for a photo size, such as "orig"; without it X sends its default size.
    """
    return [await tweet_photo(http, tweet, photo, size) for photo in await tweet_media(http, tweet)]


async def bsky_did(http, account):
    """The DID of a Bluesky account given as a handle or a DID; None when the handle no longer exists."""
    if account.startswith("did:"):
        return account
    response = await patiently(http.get, f"{BSKY}/xrpc/com.atproto.identity.resolveHandle", params={"handle": account})
    if response.status_code == 400:
        return None
    response.raise_for_status()
    return response.json()["did"]


def did_document(did):
    """The address of the DID document, which names the account's own server."""
    if did.startswith("did:plc:"):
        return f"https://plc.directory/{did}"
    if did.startswith("did:web:"):
        return f"https://{did.removeprefix('did:web:')}/.well-known/did.json"
    raise ValueError(f"Bluesky account {did} is of an unknown kind")


def is_ip(host):
    try:
        ipaddress.ip_address(host)
    except ValueError:
        return False
    return True


def unusual_server(address):
    """Whether a server address is not a public https name."""
    parts = urlsplit(address)
    host = parts.hostname or ""
    if parts.scheme != "https" or is_ip(host):
        return True
    return host == "localhost" or host.endswith(".localhost")


async def bsky_server(http, did):
    """The account's own server (PDS), where the originals live; None when the account is deleted."""
    document = await patiently(http.get, did_document(did))
    if document.status_code in (404, 410):
        return None
    document.raise_for_status()
    pds = next(service["serviceEndpoint"] for service in document.json()["service"]
               if service["id"].endswith("#atproto_pds"))
    # The DID document is written by the account owner, so its server must be a public https name.
    if unusual_server(pds):
        raise ValueError(f"Bluesky account {did} names an unusual server: {pds}")
    return pds


async def post_images(http, pds, did, key):
    """The pictures the record of a Bluesky post lists; empty when the post is deleted."""
    record = await patiently(http.get, f"{pds}/xrpc/com.atproto.repo.getRecord",
                             params={"repo": did, "collection": "app.bsky.feed.post", "rkey": key})
    if record.status_code == 400:
        return []  # the post is deleted
    record.raise_for_status()
    embed = record.json()["value"].get("embed") or {}
    return (embed.get("media") or embed).get("images") or []


async def bsky_photos(http, post):
    """(file extension, content) of each picture of a Bluesky post, as the artist uploaded it.
    Empty when the post has none or no longer exists."""
    account, key = post
    did = await bsky_did(http, account)
    pds = did and await bsky_server(http, did)
    if not pds:
        return []  # the handle or the account no longer exists
    photos = []
    for picture in await post_images(http, pds, did, key):
        image = await patiently(http.get, f"{pds}/xrpc/com.atproto.sync.getBlob",
                                params={"did": did, "cid": picture["image"]["ref"]["$link"]})
        image.raise_for_status()
        if len(image.content) > MAX_IMAGE_BYTES:
            raise ValueError(f"A picture of Bluesky post {key} is too large")
        photos.append((mimetypes.guess_extension(picture["image"].get("mimeType", "")) or ".jpg", image.content))
    return photos
