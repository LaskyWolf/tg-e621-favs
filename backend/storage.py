"""The files the program keeps: settings, each chat's progress and results, and the log."""
import json
import os
import re
import sys
import traceback
from datetime import datetime
from pathlib import Path

from telethon.errors import RPCError
from telethon.utils import get_display_name, get_peer_id

# The program's own files (web/dist, the userscript): the repository root, or the bundle when packaged.
HERE = Path(getattr(sys, "_MEIPASS", Path(__file__).resolve().parent.parent))
# Where settings, the Telegram login and every chat's progress live. The installed app sets TLB_DATA to the
# user's data folder; run from the source folder it is that folder.
DATA = Path(os.environ.get("TLB_DATA") or HERE).resolve()
CONFIG = DATA / "config.json"
SEEN = DATA / "seen.txt"
POSITION = DATA / "position.txt"
RESULTS = DATA / "results.jsonl"
PREVIEWS = DATA / "previews.jsonl"  # e621 image links already asked for, so the page never asks twice
SESSION = DATA / "telegram"
KEPT = DATA / "kept"  # pictures of messages deleted from Telegram, so their cards still show them
THUMBS = DATA / "thumbs"  # the cards' small pictures, so a restart doesn't ask Telegram for them again
DEFAULT = object()  # "the current chat's file", for arguments where None means "no file"
REQUIRED = ("telegram_api_id", "telegram_api_hash", "e621_username", "e621_api_key")
LOG_LIMIT = 1024 * 1024  # past this size log.txt becomes log.old.txt, so the two never pass about 2 MB


def append_rows(rows, path=DEFAULT):
    """Adds each row as one JSON line to `path`, the current chat's results.jsonl by default."""
    path = RESULTS if path is DEFAULT else path
    with path.open("a", encoding="utf-8") as out:
        out.writelines(json.dumps(row) + "\n" for row in rows)


def log(text):
    """Adds a dated line to log.txt beside results.jsonl, so notices outlive the page and a restart.
    A log that can't be written must never stop the program, so the problem only goes to the terminal."""
    path = RESULTS.with_name("log.txt")
    try:
        if path.exists() and path.stat().st_size > LOG_LIMIT:
            os.replace(path, path.with_name("log.old.txt"))
        with path.open("a", encoding="utf-8") as out:
            out.write(f"{datetime.now().isoformat(sep=' ', timespec='seconds')} {text}\n")
    except OSError as error:
        print(f"Could not write {path.name}: {error}", file=sys.stderr)


def log_error(error):
    """Writes an unexpected error with its traceback to log.txt and the terminal. A job's task is never awaited,
    so an error raised there would only show up when the task is thrown away, or not at all."""
    details = "".join(traceback.format_exception(error)).rstrip()
    log(f"Details of the error:\n{details}")
    print(details, file=sys.stderr)


def tell(text):
    """A notice in terminal mode: shown, and kept in the log."""
    print(text, file=sys.stderr)
    log(text)


def record_deleted(number):
    append_rows([{"message": number, "deleted": True}])


def record_gifs(numbers):
    """Marks checked messages as GIFs, which older checks saved as videos, and notes that the marking is done."""
    append_rows([*({"message": number, "gif": True} for number in numbers), {"gifs_marked": True}])


def choice_of(row):
    """The row as a choice line, turning the older {"undo": post} lines into one; None for other lines."""
    if "undo" in row:  # older files wrote undos this way
        return {"message": row["message"], "post": row["undo"], "state": "undone"}
    return row if "state" in row else None


def refused_posts(results_path=DEFAULT):
    """(site, post) → "skipped" or "undone" for the posts last turned down on the page, read from results_path,
    so a terminal --apply doesn't favorite them when another message finds them again."""
    results_path = RESULTS if results_path is DEFAULT else results_path
    refused = {}
    if not results_path.exists():
        return refused
    found_in = {}  # message → the (site, post) of its matches, from the rows checked
    for line in results_path.read_text(encoding="utf-8").splitlines():
        try:
            row = json.loads(line)
            if choice := choice_of(row):
                note_choice(refused, found_in.get(choice["message"], ()), choice)
            elif row.get("matches"):
                found_in[row["message"]] = [(found.get("site"), found["post"]) for found in row["matches"]]
        except (ValueError, KeyError, TypeError, AttributeError):
            continue  # a damaged line; the page reports these
    return refused


def kept_messages(results_path=DEFAULT):
    """The messages you keep in Telegram, read from results_path, so a terminal --apply never deletes them."""
    results_path = RESULTS if results_path is DEFAULT else results_path
    kept = set()
    if not results_path.exists():
        return kept
    for line in results_path.read_text(encoding="utf-8").splitlines():
        try:
            row = json.loads(line)
            if "kept" in row:
                (kept.add if row["kept"] else kept.discard)(row["message"])
        except (ValueError, KeyError, TypeError):
            continue  # a damaged line; the page reports these
    return kept


def wrong_matches(results_path=DEFAULT):
    """(message, site, post) → True for the matches you said aren't your picture, False for the ones you said are,
    read from results_path, so a terminal --apply doesn't favorite the first nor delete their message, and counts the
    second as your picture."""
    results_path = RESULTS if results_path is DEFAULT else results_path
    wrong = {}
    if not results_path.exists():
        return wrong
    for line in results_path.read_text(encoding="utf-8").splitlines():
        try:
            row = json.loads(line)
            if "wrong" in row:
                wrong[row["message"], row.get("site"), row["post"]] = bool(row["wrong"])
        except (ValueError, KeyError, TypeError):
            continue  # a damaged line; the page reports these
    return wrong


def note_choice(refused, matches, choice):
    """Updates `refused` with one choice among a message's (site, post) matches."""
    for site, post in matches:
        # Older lines don't name the site, and apply to the post on any site.
        if post != choice["post"] or ("site" in choice and choice["site"] != site):
            continue
        if choice["state"] in ("skipped", "undone"):
            refused[site, post] = choice["state"]
        else:
            refused.pop((site, post), None)


def read_position(path=None):
    """The newest message with everything up to it finished, or 0 to start from the oldest."""
    path = path or POSITION
    if not path.exists():
        return 0
    try:
        return int(path.read_text(encoding="utf-8"))
    except ValueError:
        sys.exit(f"{path.name} should hold one message number. Delete it to start from the oldest message.")


def use_folder(folder):
    """Keeps the progress of a chat other than Saved Messages in its own folder: message numbers belong to one chat."""
    global SEEN, POSITION, RESULTS, KEPT, THUMBS
    folder.mkdir(parents=True, exist_ok=True)
    SEEN, POSITION, RESULTS, KEPT = (folder / "seen.txt", folder / "position.txt", folder / "results.jsonl",
                                     folder / "kept")
    THUMBS = folder / "thumbs"


async def dialog_named(client, wanted):
    """The chat of yours whose number or exact title is `wanted`, or None."""
    async for dialog in client.iter_dialogs():
        if wanted in (dialog.id, dialog.name):
            return dialog.entity
    return None


async def chat_of(client, wanted):
    """(chat to read, its name, folder for its progress or None) from config's telegram_chat: empty for Saved
    Messages, otherwise a chat you are in, as its number, @name, t.me link or exact title."""
    if not wanted or wanted == "me":
        return "me", "Saved Messages", None
    if isinstance(wanted, str) and re.fullmatch(r"-?\d+", wanted.strip()):
        wanted = int(wanted)
    try:
        entity = await client.get_entity(wanted)
    except (ValueError, RPCError):
        # A private chat this session hasn't met yet: Telegram only gives it in the list of your chats.
        entity = await dialog_named(client, wanted)
        if entity is None:
            sys.exit(f"telegram_chat in config.json: none of your chats is {wanted!r}. "
                     "Use its number, @name, link or exact title.")
    return await client.get_input_entity(entity), get_display_name(entity), DATA / "chats" / str(get_peer_id(entity))


def load_config():
    try:
        config = json.loads(CONFIG.read_text(encoding="utf-8-sig"))  # -sig: Notepad may start it with a BOM
    except FileNotFoundError:
        sys.exit("config.json is missing. Copy config.example.json to config.json and fill it in.")
    except ValueError as error:
        sys.exit(f"config.json is not valid JSON: {error}")
    missing = [key for key in REQUIRED if not config.get(key)]
    if missing:
        sys.exit(f"config.json needs a value for: {', '.join(missing)}")
    return config
