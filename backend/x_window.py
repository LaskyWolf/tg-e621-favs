"""Likes on X through the program's own X window, signed in as you: X's own like call is paid and limited."""
import asyncio
import json
import os
import re

from furaffinity import BROWSER_APP, Unavailable, window_output

X_APP = BROWSER_APP.parent / "x-browser"


def window_command():
    """The command that opens the X window, before its two arguments: TLB_X_COMMAND (a JSON list) in the installed
    app, else the Electron of fa-browser running x-browser from the source folder."""
    if installed := os.environ.get("TLB_X_COMMAND"):
        return json.loads(installed)
    electron = BROWSER_APP / "node_modules" / "electron" / "dist" / ("electron.exe" if os.name == "nt" else "electron")
    return [electron, X_APP / "main.cjs"]


def window_state(output, action):
    """The window's answer ("liked", "already", "gone" or "unliked"); Unavailable when the change didn't go through."""
    try:
        result = json.loads(output) if output is not None else {}
    except ValueError:
        result = {}
    if isinstance(result, dict):
        if result.get("state") in (("liked", "already", "gone") if action == "like" else ("unliked", "gone")):
            return result["state"]
        if isinstance(result.get("error"), str):
            raise Unavailable(result["error"])
    raise Unavailable("The X window stopped unexpectedly. Check the post before trying again.")


async def like_in_window(tweet, action="like"):
    """Opens the X window on a tweet and likes (or unlikes) it; it asks you to sign in the first time."""
    if not re.fullmatch(r"[0-9]+", tweet) or action not in ("like", "unlike"):
        raise Unavailable("Invalid X action.")
    try:
        process = await asyncio.create_subprocess_exec(
            *window_command(), tweet, action, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL)
    except OSError as error:
        raise Unavailable("The X window is unavailable. Run npm ci --prefix fa-browser, then try again.") from error
    output = await window_output(process, "X")
    return window_state(output if process.returncode == 0 else None, action)
