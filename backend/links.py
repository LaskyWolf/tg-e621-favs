"""The links a message holds, and the posts they lead to on e621, X and Bluesky."""
import re
from urllib.parse import urlsplit

from telethon.tl.types import MessageEntityTextUrl, MessageEntityUrl

TWEET_HOSTS = ("x.com", "twitter.com", "fxtwitter.com", "fixupx.com", "vxtwitter.com", "fixvx.com")


def e621_post_id(url):
    if not isinstance(url, str):
        return None
    parts = urlsplit(url)
    if parts.scheme not in ("http", "https") or parts.hostname not in ("e621.net", "www.e621.net"):
        return None
    found = re.fullmatch(r"/posts/(\d+)/?", parts.path)
    return found[1] if found else None


def bsky_post(url):
    """(account, post key) of a bsky.app post link, or None. The account is a handle or a DID."""
    parts = urlsplit(url)
    if parts.scheme not in ("http", "https") or parts.hostname not in ("bsky.app", "www.bsky.app"):
        return None
    found = re.fullmatch(r"/profile/([^/]+)/post/([\w.~-]+)/?", parts.path)
    return (found[1], found[2]) if found else None


def tweet_id(url):
    parts = urlsplit(url)
    host = parts.hostname or ""
    if parts.scheme not in ("http", "https") or not any(
        host == known or host.endswith(f".{known}") for known in TWEET_HOSTS
    ):
        return None
    found = re.search(r"/status(?:es)?/(\d+)", parts.path)
    return found[1] if found else None


def text_of(message):
    """{"text", "links"} of a Telegram message: its text, and every link Telegram marked in it."""
    return {"text": getattr(message, "message", None) or "",
            "links": list(dict.fromkeys(links(message))) if getattr(message, "entities", None) else []}


def links(message):
    """Every link Telegram detected in the message, including ones hidden behind text."""
    found = []
    for entity, text in message.get_entities_text():
        if isinstance(entity, MessageEntityTextUrl):
            found.append(entity.url)
        elif isinstance(entity, MessageEntityUrl):
            found.append(text if "://" in text else f"https://{text}")
    return found
