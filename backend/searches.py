"""Searching an image on Fluffle and SauceNAO for its e621 post, or for the other sites that have it."""
import asyncio
import sys
import time

from furaffinity import fa_post_id
from links import e621_post_id, tweet_id
from services import LimitReached, patiently

FLUFFLE = "https://api.fluffle.xyz/exact-search-by-file"
SAUCENAO = "https://saucenao.com/search.php"
# Despite its name, Fluffle's "distance" grows toward 1 as an image gets closer to a copy: real
# copies score about 0.93 and up, other images 0.55 and below. Below this score even an "exact"
# label is only shown for a person to decide on.
MIN_FLUFFLE_SCORE = 0.9
# Results Fluffle returns across all its sites (8 to 32), so other sites' copies can't crowd out e621.
FLUFFLE_LIMIT = 32
MIN_SAUCENAO_SIMILARITY = 90.0
# Seconds to wait each time Fluffle reports its limit, before giving up on this run.
LIMIT_WAITS = (30, 60, 120, 300)
# SauceNAO allows 4 searches every 30 seconds on a free account.
SAUCE_SPACING = 8
SAUCE_SHORT_WAIT = 30


def match(post, via, score, trusted=True, site="e621"):
    found = {"post": post, "via": via, "score": score, "trusted": trusted}
    if site != "e621":
        found["site"] = site
    return found


def fluffle_trusted(row):
    """Whether a Fluffle result is a copy close enough to favorite without a person checking it."""
    return row["match"] == "exact" and float(row["distance"]) >= MIN_FLUFFLE_SCORE


def fa_match(row):
    """A Fur Affinity match from a Fluffle result."""
    found = match(fa_post_id(row["url"]), "fluffle", float(row["distance"]), fluffle_trusted(row), "furaffinity")
    found["thumb"] = (row.get("thumbnail") or {}).get("url")
    return found


def likely(row):
    return row["match"] in ("exact", "probable")


def fluffle_result(body):
    """(match or None, closest e621 candidate or None, likely results from other sites, best first).

    The match is trusted, or untrusted when it is only close enough for a person to check.
    """
    rows = body["results"]
    candidates = [(match(post, "fluffle", float(row["distance"]), fluffle_trusted(row)), likely(row))
                  for row in rows if (post := e621_post_id(row["url"]))]
    candidates.sort(key=lambda pair: (not pair[0]["trusted"], not pair[1], -pair[0]["score"]))
    best, reviewable = candidates[0] if candidates else (None, False)
    elsewhere = sorted((row for row in rows if not e621_post_id(row["url"]) and likely(row)),
                       key=lambda row: -float(row["distance"]))
    return (best if reviewable else None), best, elsewhere


def saucenao_post(data):
    """The e621 post of a SauceNAO result, or None."""
    post = str(data.get("e621_id") or "")
    if post.isdigit():
        return post
    return next(filter(None, (e621_post_id(url) for url in data.get("ext_urls") or [])), None)


def saucenao_tweet(row, score):
    """The tweet of a SauceNAO result in Fluffle's result shape, or None below a trusted similarity."""
    tweet = next(filter(tweet_id, row["data"].get("ext_urls") or []), None)
    if not tweet or score < MIN_SAUCENAO_SIMILARITY:
        return None
    return {"platform": "twitter", "url": tweet, "match": "exact", "distance": score / 100,
            "via": "saucenao", "thumbnail": {"url": row["header"].get("thumbnail")}}


def saucenao_result(body):
    """(trusted match or None, closest e621 candidate or None, tweets) from a SauceNAO answer.

    Tweets come in Fluffle's result shape, and only at a trusted similarity.
    """
    if body["header"]["status"] < 0:
        raise ValueError("SauceNAO could not search this image")
    scored = [(row, float(row["header"]["similarity"])) for row in body.get("results") or []]
    tweets = [tweet for row, score in scored if (tweet := saucenao_tweet(row, score))]
    best = max((match(post, "saucenao", score, score >= MIN_SAUCENAO_SIMILARITY)
                for row, score in scored if (post := saucenao_post(row["data"]))),
               key=lambda found: found["score"], default=None)
    return (best if best and best["trusted"] else None), best, tweets


class SauceNAO:
    """Searches spaced to the free account's limits; switches off for the run at the daily limit."""

    def __init__(self, key, spacing=SAUCE_SPACING, short_wait=SAUCE_SHORT_WAIT):
        self.key = key or None
        self.off = None if self.key else "no API key in config.json"
        self.remaining = None
        self.spacing = spacing
        self.short_wait = short_wait
        self.turn = asyncio.Lock()
        self.last = 0.0

    async def search(self, http, png):
        if self.off:
            return None, None, []
        async with self.turn:
            response = await self.send(http, png)
            if response is None:
                return None, None, []
            if response.status_code in (401, 403):
                self.off = "SauceNAO refused the API key"
                return None, None, []
            response.raise_for_status()
            body = response.json()
            remaining = body["header"].get("long_remaining")
            if remaining is not None:
                self.remaining = int(remaining)
            return saucenao_result(body)

    async def send(self, http, png):
        """SauceNAO's answer, asked again once after its short limit; None when its daily limit switched it off."""
        for attempt in range(2):
            await asyncio.sleep(max(0.0, self.last + self.spacing - time.monotonic()))
            self.last = time.monotonic()
            fields = {"output_type": "2", "numres": "6", "db": "999", "dedupe": "2", "api_key": self.key}
            # A search whose answer was lost still counts toward the daily limit, so it isn't sent again.
            response = await patiently(http.post, SAUCENAO, files={"file": ("image.png", png, "image/png")},
                                       data=fields, lost_answers=False)
            if response.status_code != 429:
                return response
            message = response.json().get("header", {}).get("message") or ""
            if "Daily" in message or attempt:
                self.off = "daily limit reached, back tomorrow"
                return None
            await asyncio.sleep(self.short_wait)


fluffle_status = {"state": None}  # "online", "limited" or "offline" after Fluffle's last answer; None before any


async def fluffle(http, png):
    for wait in LIMIT_WAITS:
        try:
            response = await patiently(
                http.post, FLUFFLE, files={"File": ("image.png", png, "image/png")}, data={"Limit": str(FLUFFLE_LIMIT)}
            )
        except Exception:  # reason: any failure to reach Fluffle shows on the page, then goes on to the caller
            fluffle_status["state"] = "offline"
            raise
        if response.status_code != 429:
            fluffle_status["state"] = "online" if response.is_success else "offline"
            response.raise_for_status()
            return fluffle_result(response.json())
        fluffle_status["state"] = "limited"
        print(f"Fluffle reports its limit, waiting {wait} seconds", file=sys.stderr)
        await asyncio.sleep(wait)
    raise LimitReached("Fluffle keeps reporting its request limit")


async def find_post(http, sauce, png):
    """(match or None, closest candidate or None, other sites that have the image, best first).

    SauceNAO only searches images without a trusted Fluffle match; a trusted SauceNAO match wins
    over an untrusted Fluffle one.
    """
    found, closest, elsewhere = await fluffle(http, png)
    if found and found["trusted"]:
        return found, None, []
    sauce_found, sauce_closest, sauce_tweets = await sauce.search(http, png)
    if sauce_found or found:
        return sauce_found or found, None, []
    return None, closest or sauce_closest, elsewhere + sauce_tweets
