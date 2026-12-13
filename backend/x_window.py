"""Likes on X through the program's own X window, signed in as you: X's own like call is paid and limited."""
import asyncio
import contextlib
import json
import os
import re
import shutil
import sqlite3
import tempfile
from pathlib import Path

from furaffinity import BROWSER_APP, Unavailable, chromium_cookie_file, window_output

LIKES_TIMEOUT = 1800  # scrolling a long Likes page takes minutes
X_APP = BROWSER_APP.parent / "x-browser"
# The X window keeps its login here, beside the Fur Affinity one: on Linux, then Windows.
WINDOW_FOLDERS = [
    str(Path(os.environ.get("XDG_CONFIG_HOME") or "~/.config") / "tg-e621-favs-x"),
    str(Path(os.environ.get("APPDATA") or "~/AppData/Roaming") / "tg-e621-favs-x"),
]


def window_command():
    """The command that opens the X window, before its two arguments: TLB_X_COMMAND (a JSON list) in the installed
    app, else the Electron of fa-browser running x-browser from the source folder."""
    if installed := os.environ.get("TLB_X_COMMAND"):
        return json.loads(installed)
    electron = BROWSER_APP / "node_modules" / "electron" / "dist" / ("electron.exe" if os.name == "nt" else "electron")
    return [electron, X_APP / "main.cjs"]


def signed_in(folders=None):
    """Whether the X window kept a login: its cookie file holds X's `auth_token`. Only the names are looked at."""
    for folder in folders or WINDOW_FOLDERS:
        path = chromium_cookie_file(folder)
        if not path:
            continue
        with tempfile.TemporaryDirectory() as copy_folder:
            copy = Path(copy_folder) / "Cookies"
            shutil.copy(path, copy)
            with contextlib.closing(sqlite3.connect(copy)) as db:
                if db.execute("SELECT 1 FROM cookies WHERE name = 'auth_token' AND host_key LIKE '%x.com'").fetchone():
                    return True
    return False


def window_state(output, action):
    """The window's answer ("liked", "already", "gone" or "unliked"); Unavailable when the change didn't go through."""
    try:
        result = json.loads(output) if output is not None else {}
    except ValueError:
        result = {}
    if isinstance(result, dict):
        answers = {"like": ("liked", "already", "gone"), "unlike": ("unliked", "gone"), "login": ("signed_in",)}
        if result.get("state") in answers[action]:
            return result["state"]
        if isinstance(result.get("error"), str):
            raise Unavailable(result["error"])
    raise Unavailable("The X window stopped unexpectedly. Check the post before trying again.")


async def open_window(tweet, action, timeout):
    """Runs the X window with a tweet number and an action; what it printed, or None when it failed."""
    try:
        process = await asyncio.create_subprocess_exec(
            *window_command(), tweet, action, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL)
    except OSError as error:
        raise Unavailable("The X window is unavailable. Run npm ci --prefix fa-browser, then try again.") from error
    output = await window_output(process, "X", timeout)
    return output if process.returncode == 0 else None


async def like_in_window(tweet, action="like"):
    """Opens the X window on a tweet and likes (or unlikes) it; it asks you to sign in the first time."""
    if not re.fullmatch(r"[0-9]+", tweet) or action not in ("like", "unlike", "login"):
        raise Unavailable("Invalid X action.")
    return window_state(await open_window(tweet, action, None), action)


async def liked_tweets():
    """Yields the numbers of the tweets on your Likes page, newest first, as the X window scrolls it. Stopping
    the iteration closes the window."""
    try:
        process = await asyncio.create_subprocess_exec(
            *window_command(), "0", "likes", stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL)
    except OSError as error:
        raise Unavailable("The X window is unavailable. Run npm ci --prefix fa-browser, then try again.") from error
    finished = False
    try:
        async with asyncio.timeout(LIKES_TIMEOUT):
            async for line in process.stdout:
                try:
                    result = json.loads(line)
                except ValueError:
                    continue
                if not isinstance(result, dict):
                    continue
                if isinstance(result.get("error"), str):
                    raise Unavailable(result["error"])
                for tweet in result.get("tweets") or []:
                    if isinstance(tweet, str) and tweet.isdigit():
                        yield tweet
                finished = finished or result.get("state") == "likes_done"
    finally:
        if process.returncode is None:
            with contextlib.suppress(ProcessLookupError):  # it closed on its own in the meantime
                process.kill()
        await process.wait()
    if not finished:
        raise Unavailable("The X window closed before it read all your likes. Import again to continue.")


async def sign_in():
    """Opens the X window on X's login page; it closes once you are signed in."""
    return await like_in_window("0", "login")
