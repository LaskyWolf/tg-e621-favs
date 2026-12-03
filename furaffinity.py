"""Fur Affinity favorites, using the login of a Firefox-family browser on this computer.

Fur Affinity has no API: the program acts as your logged-in browser would, reading the `a` and `b`
login cookies from the browser's own cookie file. Only those two cookies are read.
"""
import asyncio
import json
import re
import shutil
import sqlite3
import tempfile
from pathlib import Path
from urllib.parse import urlsplit

import httpx

SITE = "https://www.furaffinity.net"
# Firefox and browsers built on it, installed normally or as a Flatpak.
BROWSER_FOLDERS = [
    "~/.mozilla/firefox", "~/.config/mozilla/firefox",
    "~/.var/app/org.mozilla.firefox/.mozilla/firefox", "~/.var/app/org.mozilla.firefox/config/mozilla/firefox",
    "~/.config/zen", "~/.zen", "~/.var/app/app.zen_browser.zen/.zen", "~/.var/app/app.zen_browser.zen/config/zen",
    "~/.librewolf", "~/.var/app/io.gitlab.librewolf-community/.librewolf",
    "~/.floorp", "~/.var/app/one.ablaze.floorp/.floorp",
]
# Fur Affinity's rule for bots: only act while fewer registered users than this are online.
MAX_USERS_ONLINE = 15000
PAUSE = 1
MAX_REDIRECTS = 5
BROWSER_TIMEOUT = 300
BROWSER_APP = Path(__file__).resolve().parent / "fa-browser"


class Unavailable(Exception):
    """Fur Affinity can't be used right now; the message says why and what to do."""


async def browser_choice(post, action):
    """Run one explicit favorite change in a visible, separate browser session."""
    if not re.fullmatch(r"[0-9]+", post) or action not in ("favorite", "undo"):
        raise Unavailable("Invalid Fur Affinity action.")
    try:
        process = await asyncio.create_subprocess_exec(
            BROWSER_APP / "node_modules" / "electron" / "dist" / "electron", BROWSER_APP / "main.cjs",
            post, action, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL,
        )
    except OSError as error:
        raise Unavailable("Fur Affinity's window is unavailable. Run npm ci --prefix fa-browser, then try again.") from error
    try:
        output, _ = await asyncio.wait_for(process.communicate(), BROWSER_TIMEOUT)
    except (TimeoutError, asyncio.CancelledError):
        if process.returncode is None:
            try:
                process.kill()
            except ProcessLookupError:
                pass
        await process.communicate()
        if asyncio.current_task().cancelling():
            raise
        raise Unavailable("Fur Affinity timed out. Check the submission before trying again.")
    try:
        result = json.loads(output) if process.returncode == 0 else {}
    except ValueError:
        result = {}
    if isinstance(result, dict):
        state = result.get("state")
        if state in (("favorited", "already") if action == "favorite" else ("undone",)):
            return state
        if isinstance(result.get("error"), str):
            raise Unavailable(result["error"])
    raise Unavailable("Fur Affinity's window stopped unexpectedly. Check the submission before trying again.")


def fa_post_id(url):
    if not isinstance(url, str):
        return None
    parts = urlsplit(url)
    if parts.scheme not in ("http", "https") or parts.hostname not in ("furaffinity.net", "www.furaffinity.net"):
        return None
    found = re.fullmatch(r"/(?:view|full)/(\d+)/?", parts.path)
    return found[1] if found else None


def read_cookie_file(path):
    """{"a": ..., "b": ..., "used": last access} from one cookie file, or None without a full login."""
    with tempfile.TemporaryDirectory() as folder:
        # The browser keeps the file locked and recent changes in the -wal file, so read a copy of both.
        copy = Path(folder) / "cookies.sqlite"
        shutil.copy(path, copy)
        if Path(f"{path}-wal").exists():
            shutil.copy(f"{path}-wal", f"{copy}-wal")
        with sqlite3.connect(copy) as db:
            rows = db.execute(
                "SELECT name, value, lastAccessed FROM moz_cookies"
                " WHERE host IN ('.furaffinity.net', 'furaffinity.net', 'www.furaffinity.net')"
                " AND name IN ('a', 'b')"
            ).fetchall()
    found = {name: value for name, value, _ in rows}
    if not (found.get("a") and found.get("b")):
        return None
    return {"a": found["a"], "b": found["b"], "used": max(used for *_, used in rows)}


def browser_login(folders=BROWSER_FOLDERS):
    """The Fur Affinity login cookies used most recently in any Firefox-family profile."""
    logins = []
    for folder in folders:
        for path in Path(folder).expanduser().glob("*/cookies.sqlite"):
            try:
                login = read_cookie_file(path)
            except (OSError, sqlite3.Error) as error:
                print(f"Skipped the cookies of {path.parent.name}: {error}")
                continue
            if login:
                logins.append(login)
    if not logins:
        raise Unavailable("Log in to furaffinity.net in Firefox or Zen, then restart this program.")
    newest = max(logins, key=lambda login: login["used"])
    return {"a": newest["a"], "b": newest["b"]}


def stats(html):
    """(views, favorites) shown on a submission page, in the beta or the classic theme; None if it shows neither."""
    numbers = []
    for name in ("Views", "Favorites"):
        found = (re.search(rf'title="{name}">\s*<div>\s*([\d,]+)', html)
                 or re.search(rf'<b>{name}:</b>\s*(?:<a[^>]*>)?\s*([\d,]+)', html))
        if not found:
            return None
        numbers.append(int(found[1].replace(",", "")))
    return tuple(numbers)


class Account:
    """Acts on Fur Affinity as the browser's logged-in user, one request at a time."""

    def __init__(self, http, cookies, pause=PAUSE):
        self.http = http
        self.cookies = cookies
        self.pause = pause
        self.lock = asyncio.Lock()

    async def get(self, path):
        # Redirects are followed by hand so the login goes along on every hop, and never leaves Fur Affinity.
        url = httpx.URL(f"{SITE}{path}")
        login = "; ".join(f"{name}={value}" for name, value in self.cookies.items())
        async with self.lock:
            for _ in range(MAX_REDIRECTS + 1):
                if url.host not in ("furaffinity.net", "www.furaffinity.net"):
                    raise Unavailable(f"Fur Affinity sent the request to another site ({url.host}).")
                response = await self.http.get(url, headers={"Cookie": login})
                await asyncio.sleep(self.pause)
                if response.headers.get("cf-mitigated") == "challenge":
                    raise Unavailable("Fur Affinity's protection (Cloudflare) is blocking this program, so it can't "
                                      "favorite there now. Try again later, or press +Fav on the site yourself.")
                if not response.is_redirect:
                    break
                url = url.join(response.headers["Location"])
            else:
                raise Unavailable("Fur Affinity kept redirecting. Try again later.")
        response.raise_for_status()
        return response.text

    async def page(self, post):
        """The submission page, after checking the login and Fur Affinity's rule for bots."""
        html = await self.get(f"/view/{post}/")
        if "/logout" not in html:
            raise Unavailable("Fur Affinity logged you out. Log in again in your browser, then restart this program.")
        online = re.search(r"([\d,]+)\s*<strong>registered</strong>", html)
        if online and int(online[1].replace(",", "")) >= MAX_USERS_ONLINE:
            raise Unavailable(f"Fur Affinity is busy ({online[1]} users online) and asks bots to wait "
                              f"until fewer than {MAX_USERS_ONLINE:,} are. Try again later.")
        return html

    async def favorite(self, post, html=None):
        """True if added now, False if it already was a favorite. `html` is the submission page, if already read."""
        html = html or await self.page(post)
        if f"/unfav/{post}/" in html:
            return False
        link = re.search(rf'href="(/fav/{post}/\?key=\w+)"', html)
        if not link:
            raise Unavailable(f"Fur Affinity shows no +Fav button on submission {post}.")
        await self.get(link[1])
        return True

    async def favorite_if_liked(self, post, liked):
        """Favorites a submission when liked(views, favorites) is true, with one page read.

        Returns (state, (views, favorites) or None): "already" when it is a favorite, "favorited" when added now,
        "would_favorite" when it isn't liked enough or the page shows no counts.
        """
        html = await self.page(post)
        counts = stats(html)
        if f"/unfav/{post}/" in html:
            return "already", counts
        if not counts or not liked(*counts):
            return "would_favorite", counts
        return "favorited" if await self.favorite(post, html) else "already", counts

    async def unfavorite(self, post):
        link = re.search(rf'href="(/unfav/{post}/\?key=\w+)"', await self.page(post))
        if link:
            await self.get(link[1])

    async def image_url(self, post):
        """The full-size image of a submission."""
        found = re.search(r'href="(//d\.furaffinity\.net/art/[^"]+)"', await self.page(post))
        return f"https:{found[1]}" if found else None
