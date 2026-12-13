"""Fur Affinity favorites, using the login of a Firefox-family browser on this computer.

Fur Affinity has no API: the program acts as your logged-in browser would, reading the `a` and `b`
login cookies from the browser's own cookie file. Only those two cookies are read.
"""
import asyncio
import contextlib
import json
import os
import re
import shutil
import sqlite3
import tempfile
from pathlib import Path
from urllib.parse import urlsplit

import httpx

SITE = "https://www.furaffinity.net"
# Firefox and browsers built on it: on Linux installed normally or as a Flatpak, then on Windows.
BROWSER_FOLDERS = [
    "~/.mozilla/firefox", "~/.config/mozilla/firefox",
    "~/.var/app/org.mozilla.firefox/.mozilla/firefox", "~/.var/app/org.mozilla.firefox/config/mozilla/firefox",
    "~/.config/zen", "~/.zen", "~/.var/app/app.zen_browser.zen/.zen", "~/.var/app/app.zen_browser.zen/config/zen",
    "~/.librewolf", "~/.var/app/io.gitlab.librewolf-community/.librewolf",
    "~/.floorp", "~/.var/app/one.ablaze.floorp/.floorp",
    "~/AppData/Roaming/Mozilla/Firefox/Profiles", "~/AppData/Roaming/zen/Profiles",
    "~/AppData/Roaming/librewolf/Profiles", "~/AppData/Roaming/Floorp/Profiles",
]
# The program's own Fur Affinity window (fa-browser) keeps its login here, unencrypted: on Linux, then Windows.
WINDOW_FOLDERS = [
    str(Path(os.environ.get("XDG_CONFIG_HOME") or "~/.config") / "tg-e621-favs-fur-affinity"),  # a Flatpak sets its own
    str(Path(os.environ.get("APPDATA") or "~/AppData/Roaming") / "tg-e621-favs-fur-affinity"),
]
CHROMIUM_EPOCH = 11644473600 * 1_000_000  # Chromium counts microseconds from 1601, Firefox from 1970
# Fur Affinity's rule for bots: only act while fewer registered users than this are online.
MAX_USERS_ONLINE = 15000
MISSING = "not in our database"  # Fur Affinity's page for a deleted submission
PAUSE = 1
MAX_REDIRECTS = 5
BROWSER_TIMEOUT = 300
BROWSER_APP = Path(__file__).resolve().parent.parent / "fa-browser"


class Unavailable(Exception):
    """Fur Affinity can't be used right now; the message says why and what to do."""


def browser_command():
    """The command that opens the Fur Affinity window, before its two arguments. The installed app sets
    TLB_FA_COMMAND (a JSON list) to run its own program in window mode; from the source folder it is the
    Electron in fa-browser."""
    installed = os.environ.get("TLB_FA_COMMAND")
    if installed:
        return json.loads(installed)
    electron = BROWSER_APP / "node_modules" / "electron" / "dist" / ("electron.exe" if os.name == "nt" else "electron")
    return [electron, BROWSER_APP / "main.cjs"]


async def browser_choice(post, action):
    """Run one explicit favorite change in a visible, separate browser session."""
    if not re.fullmatch(r"[0-9]+", post) or action not in ("favorite", "undo"):
        raise Unavailable("Invalid Fur Affinity action.")
    try:
        process = await asyncio.create_subprocess_exec(
            *browser_command(), post, action, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL,
        )
    except OSError as error:
        raise Unavailable("Fur Affinity's window is unavailable. Run npm ci --prefix fa-browser, then try again.") from error
    output = await window_output(process)
    return chosen_state(output if process.returncode == 0 else None, action)


async def sign_in():
    """Opens the Fur Affinity window on its login page; it closes once you are signed in."""
    try:
        process = await asyncio.create_subprocess_exec(
            *browser_command(), "0", "login", stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL)
    except OSError as error:
        raise Unavailable("Fur Affinity's window is unavailable. Run npm ci --prefix fa-browser, then try again.") from error
    output = await window_output(process)
    try:
        result = json.loads(output) if process.returncode == 0 else {}
    except ValueError:
        result = {}
    if result.get("state") != "signed_in":
        raise Unavailable(result.get("error") or "Fur Affinity's window closed before you signed in.")


async def window_output(process, site="Fur Affinity", timeout=None):
    """What the Fur Affinity window printed once it closed. A window still open after BROWSER_TIMEOUT, or
    when the request is cancelled, is closed first."""
    try:
        output, _ = await asyncio.wait_for(process.communicate(), timeout or BROWSER_TIMEOUT)
    except (TimeoutError, asyncio.CancelledError):
        if process.returncode is None:
            with contextlib.suppress(ProcessLookupError):  # it closed on its own in the meantime
                process.kill()
        await process.communicate()
        if asyncio.current_task().cancelling():
            raise
        raise Unavailable(f"{site} timed out. Check the post before trying again.")
    return output


def chosen_state(output, action):
    """The match's state from the window's JSON output (None when the window failed); Unavailable when the
    choice didn't go through."""
    try:
        result = json.loads(output) if output is not None else {}
    except ValueError:
        result = {}
    if isinstance(result, dict):
        state = result.get("state")
        # "gone": Fur Affinity no longer has the submission
        if state in (("favorited", "already", "gone") if action == "favorite" else ("undone",)):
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
        # closing(): sqlite3's own `with` only commits, and Windows can't delete a file left open.
        with contextlib.closing(sqlite3.connect(copy)) as db:
            rows = db.execute(
                "SELECT name, value, lastAccessed FROM moz_cookies"
                " WHERE host IN ('.furaffinity.net', 'furaffinity.net', 'www.furaffinity.net')"
                " AND name IN ('a', 'b')"
            ).fetchall()
    found = {name: value for name, value, _ in rows}
    if not (found.get("a") and found.get("b")):
        return None
    return {"a": found["a"], "b": found["b"], "used": max(used for *_, used in rows)}


def read_window_cookies(path):
    """Like read_cookie_file, for the Chromium cookie file of the program's own Fur Affinity window."""
    with tempfile.TemporaryDirectory() as folder:
        copy = Path(folder) / "Cookies"
        shutil.copy(path, copy)
        with contextlib.closing(sqlite3.connect(copy)) as db:
            rows = db.execute(
                "SELECT name, value, last_access_utc FROM cookies"
                " WHERE host_key IN ('.furaffinity.net', 'furaffinity.net', 'www.furaffinity.net')"
                " AND name IN ('a', 'b')"
            ).fetchall()
    found = {name: value for name, value, _ in rows}
    if not (found.get("a") and found.get("b")):
        return None  # logged out, or the window keeps its cookies encrypted
    return {"a": found["a"], "b": found["b"], "used": max(used for *_, used in rows) - CHROMIUM_EPOCH}


def chromium_cookie_file(folder):
    """The cookie file of an Electron window's profile folder, or None. Newer Chromium keeps it in Network/, the
    Electron the program ships with beside the profile's other files."""
    return next((path for name in ("Network/Cookies", "Cookies") if (path := Path(folder).expanduser() / name).exists()), None)


def browser_login(folders=BROWSER_FOLDERS, windows=WINDOW_FOLDERS):
    """The Fur Affinity login cookies used most recently in any Firefox-family profile or the program's own
    Fur Affinity window."""
    sources = [(read_cookie_file, path) for folder in folders
               for path in Path(folder).expanduser().glob("*/cookies.sqlite")]
    sources += [(read_window_cookies, path) for folder in windows if (path := chromium_cookie_file(folder))]
    logins = []
    for read, path in sources:
        try:
            login = read(path)
        except (OSError, sqlite3.Error) as error:
            print(f"Skipped the cookies of {path.parent.name}: {error}")
            continue
        if login:
            logins.append(login)
    if not logins:
        raise Unavailable("Sign in to Fur Affinity from Accounts in the left column, or log in to furaffinity.net "
                          "in Firefox or Zen and restart this program.")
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
        "would_favorite" when it isn't liked enough or the page shows no counts, "gone" when Fur Affinity no
        longer has it.
        """
        html = await self.page(post)
        if MISSING in html and f"/fav/{post}/" not in html and f"/unfav/{post}/" not in html:
            return "gone", None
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
