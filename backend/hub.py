"""Everything before the board: the settings, the Telegram login and the choice of chats.

The welcome screen of the page talks to a Hub. Once a chat is chosen, the Hub builds the Live of that chat
(see live.py) and the page's board talks to that instead.
"""

import asyncio
import json
import os

import httpx
from telethon import TelegramClient
from telethon.errors import (
    ApiIdInvalidError,
    FloodWaitError,
    PasswordHashInvalidError,
    PhoneCodeExpiredError,
    PhoneCodeInvalidError,
    PhoneNumberInvalidError,
    SessionPasswordNeededError,
)
from telethon.utils import get_display_name

import bluesky
import e621
import furaffinity
import outcomes
import storage
import x_window

SAVED = {"id": "me", "name": "Saved Messages", "kind": "saved"}
MAX_CHATS = 500
KIND_ORDER = {"saved": 0, "channel": 1, "group": 2, "user": 3}


def report_crash(task):
    """Sends an unexpected error of a background task to the log: nothing else awaits these tasks."""
    if not task.cancelled() and task.exception():
        storage.log_error(task.exception())


class HubError(Exception):
    """A refusal the person can act on; the message is shown on the welcome screen as it is."""


def new_client(api_id, api_hash):
    return TelegramClient(str(storage.SESSION), api_id, api_hash,
                          flood_sleep_threshold=3600,  # wait out Telegram's limits instead of crashing
                          request_retries=10, retry_delay=3)  # and its short outages


def kind_of(dialog):
    return "channel" if dialog.is_channel and not dialog.is_group else "group" if dialog.is_group else "user"


def filled_in(api_id, *fields):
    """The keys without surrounding spaces; HubError when the api_id isn't a number or a field is empty."""
    api_id = str(api_id).strip()
    if not api_id.isdigit():
        raise HubError("The Telegram api_id is a number, like 1234567.")
    fields = [field.strip() for field in fields]
    if not all(fields):
        raise HubError("Fill in every field.")
    return api_id, *fields


class Hub:
    def __init__(self, http, make_live, make_client=new_client):
        """`make_live(client, http, config, chat, name)` builds the board's Live for a chat."""
        self.http = http
        self.make_client = make_client
        self.make_live = make_live
        self.config = {}
        self.client = None
        self.photos = {}  # chat id -> profile picture bytes, or None
        self.account = None
        self.pending = None  # "code" or "password" while a login is half done
        self.phone = None
        self.live = None
        self.active = None
        self.background = []
        self.problem = None  # why Telegram could not be reached, shown with a Try again button

    # --- settings ---------------------------------------------------------------------------------

    def read_config(self):
        try:
            self.config = json.loads(storage.CONFIG.read_text(encoding="utf-8-sig"))  # -sig: Notepad may add a BOM
        except FileNotFoundError:
            self.config = {}
        except ValueError as error:
            raise HubError(f"config.json is not valid JSON: {error}") from error

    def save_config(self):
        storage.CONFIG.parent.mkdir(parents=True, exist_ok=True)
        temporary = storage.CONFIG.with_suffix(".tmp")
        temporary.write_text(json.dumps(self.config, indent=2), encoding="utf-8")
        os.chmod(temporary, 0o600)  # it holds the keys
        os.replace(temporary, storage.CONFIG)

    def has_keys(self):
        return all(self.config.get(key) for key in storage.REQUIRED)

    # --- start and stop ---------------------------------------------------------------------------

    def use_saved_rule(self):
        if "auto_rule" not in self.config:
            return
        try:
            outcomes.set_auto_rule(self.config["auto_rule"])
        except ValueError as error:
            print(f"The saved automatic-favorite rule is ignored: {error}")

    async def load(self):
        """Reads the settings and, when a login is saved, connects: someone who used the program before
        goes straight to the board."""
        self.read_config()
        self.use_saved_rule()
        self.problem = None
        if not self.has_keys():
            return
        try:
            await self.connect()
            if not await self.authorized():
                return
            await self.remember_account()
        except OSError as error:
            self.problem = f"Telegram could not be reached ({type(error).__name__}). Check the connection."
            return
        if not self.config.get("chats"):
            await self.adopt_old_choice()
        chats = self.config.get("chats") or []
        wanted = self.config.get("active_chat")
        if chats:
            await self.activate(wanted if wanted in [c["id"] for c in chats] else chats[0]["id"])

    async def adopt_old_choice(self):
        """Before the welcome screen the chat was one line of config.json: telegram_chat, empty for Saved Messages."""
        wanted = self.config.get("telegram_chat")
        if not wanted:
            chosen = SAVED
        else:
            _, name, folder = await storage.chat_of(self.client, wanted)
            chosen = {"id": int(folder.name), "name": name, "kind": "channel"}
        self.config["chats"] = [chosen]
        self.save_config()

    async def retry(self):
        """Tries Telegram again after a problem such as being offline."""
        if self.client:
            await self.client.disconnect()
            self.client = None
        await self.load()

    async def close(self):
        await self.stop_live()
        if self.client:
            await self.client.disconnect()

    async def connect(self):
        self.client = self.make_client(int(self.config["telegram_api_id"]), self.config["telegram_api_hash"])
        await self.client.connect()

    async def authorized(self):
        ok = await self.client.is_user_authorized()
        if ok and os.path.exists(f"{storage.SESSION}.session"):
            os.chmod(f"{storage.SESSION}.session", 0o600)  # it logs in as you, like your phone does
        return ok

    async def remember_account(self):
        me = await self.client.get_me()
        self.account = get_display_name(me) or "your account"

    # --- the welcome screen's steps ---------------------------------------------------------------

    def state(self):
        if not self.has_keys():
            step = "keys"
        elif self.pending:
            step = self.pending
        elif self.account is None:
            step = "phone"
        else:
            step = "chats" if not self.config.get("chats") else "ready"
        return {"step": step, "problem": self.problem, "account": self.account, "chats": self.config.get("chats", []),
                "active": self.active, "delete_after": bool(self.config.get("delete_after_favorite")),
                "delete_skipped": bool(self.config.get("delete_after_skip", self.config.get("delete_after_favorite"))),
                "e621_user": self.config.get("e621_username"),
                "bluesky": self.config.get("bluesky_handle") or None, "x": x_window.signed_in(), "fa": bool(self.live and self.live.fa)}

    async def save_keys(self, api_id, api_hash, e621_user, e621_key, saucenao_key=""):
        """Check and keep the accounts' keys. An empty SauceNAO key, the optional one, turns SauceNAO off."""
        api_id, api_hash, e621_user, e621_key = filled_in(api_id, api_hash, e621_user, e621_key)
        await self.check_e621(e621_user, e621_key)
        changed = (str(self.config.get("telegram_api_id")), self.config.get("telegram_api_hash")) != (api_id, api_hash)
        self.config.update(telegram_api_id=int(api_id), telegram_api_hash=api_hash,
                           e621_username=e621_user, e621_api_key=e621_key,
                           saucenao_api_key=str(saucenao_key or "").strip())
        self.save_config()
        if changed or self.client is None:
            if self.client:
                await self.client.disconnect()
            await self.connect()

    async def connect_bluesky(self, handle, password):
        """Checks a Bluesky handle and app password and keeps them; both empty disconnects."""
        handle, password = handle.strip().lstrip("@"), password.strip()
        account = bluesky.Account(self.http, handle, password) if handle and password else None
        if account:
            try:
                await account.login()
            except bluesky.Unavailable as error:
                raise HubError(str(error)) from error
            except httpx.HTTPError as error:
                raise HubError(f"Bluesky did not answer ({type(error).__name__}). Try again in a moment.") from error
        self.config.update(bluesky_handle=handle if account else "", bluesky_app_password=password if account else "")
        self.save_config()
        if self.live:
            self.live.bluesky = account

    async def connect_fa(self):
        """Opens the Fur Affinity window to sign in, then starts using the login."""
        try:
            await furaffinity.sign_in()
        except furaffinity.Unavailable as error:
            raise HubError(str(error)) from error
        if self.live:
            self.live.refresh_fa()

    async def connect_x(self):
        """Opens the X window to sign in; the login stays in the window's own folder."""
        try:
            await x_window.sign_in()
        except furaffinity.Unavailable as error:
            raise HubError(str(error)) from error

    async def check_e621(self, user, key):
        try:
            response = await self.http.get(f"{e621.E621}/favorites.json", params={"limit": 1}, auth=(user, key),
                                           headers={"User-Agent": f"tg-e621-favs/1.0 (by {user} on e621)"})
        except httpx.HTTPError as error:
            raise HubError(f"e621 did not answer ({type(error).__name__}). Check the connection and try again.") from error
        if response.status_code in (401, 403):
            raise HubError("e621 refused this username and API key. The key is on e621: Account > Manage API Access.")
        if response.status_code >= 400:
            raise HubError(f"e621 answered with an error ({response.status_code}). Try again in a moment.")

    async def send_phone(self, phone):
        phone = phone.strip()
        if not phone:
            raise HubError("Enter your phone number, with the country code.")
        try:
            await self.client.send_code_request(phone)
        except PhoneNumberInvalidError as error:
            raise HubError("Telegram does not accept this phone number. Include the country code, like +39.") from error
        except ApiIdInvalidError as error:
            raise HubError("Telegram refused the api_id and api_hash. Check them at my.telegram.org.") from error
        except FloodWaitError as error:
            raise HubError(f"Telegram asks you to wait {error.seconds} seconds before another code.") from error
        self.phone, self.pending = phone, "code"

    async def send_code(self, code):
        try:
            await self.client.sign_in(self.phone, code.strip())
        except SessionPasswordNeededError:
            self.pending = "password"
            return
        except PhoneCodeInvalidError as error:
            raise HubError("That code is wrong. Check the Telegram app and try again.") from error
        except PhoneCodeExpiredError as error:
            self.pending = None
            raise HubError("That code expired. Ask for a new one.") from error
        await self.finish_login()

    async def send_password(self, password):
        try:
            await self.client.sign_in(password=password)
        except PasswordHashInvalidError as error:
            raise HubError("That password is wrong.") from error
        await self.finish_login()

    async def finish_login(self):
        self.pending = None
        await self.authorized()
        await self.remember_account()

    def start_over(self):
        """Back to asking for the phone number, for example after a mistyped one."""
        self.pending = None

    async def chats(self):
        """Every chat the account is in, Saved Messages first, then channels, groups and people."""
        found = [SAVED]
        async for dialog in self.client.iter_dialogs(limit=MAX_CHATS):
            if dialog.entity is not None and getattr(dialog.entity, "is_self", False):
                continue
            found.append({"id": dialog.id, "name": dialog.name or "(no name)", "kind": kind_of(dialog)})
        return sorted(found, key=lambda chat: KIND_ORDER[chat["kind"]])  # a stable sort: Telegram's order stays

    async def chat_photo(self, chat_id):
        """The Telegram profile picture of one of the chosen chats as JPEG bytes, or None when it has none (Saved
        Messages never does). Kept for the session: a picture rarely changes."""
        if chat_id not in [chat["id"] for chat in self.config.get("chats", [])] or chat_id == "me":
            return None
        if chat_id not in self.photos:
            self.photos[chat_id] = await self.client.download_profile_photo(chat_id, file=bytes)
        return self.photos[chat_id]

    async def choose(self, ids, delete_after, delete_skipped=False):
        """Keeps these chats as the ones to check and opens the first (or the one already open)."""
        available = {chat["id"]: chat for chat in await self.chats()}
        chosen = [available[i] for i in ids if i in available]
        if not chosen:
            raise HubError("Pick at least one chat.")
        self.config["chats"] = chosen
        delete_skipped = bool(delete_after and delete_skipped)  # skipped ones are only deleted along with favorites
        self.config["delete_after_favorite"] = bool(delete_after)
        self.config["delete_after_skip"] = delete_skipped
        self.save_config()
        if self.live:
            self.live.delete_after, self.live.delete_skipped = bool(delete_after), delete_skipped
        keep = self.active if self.active in [chat["id"] for chat in chosen] else chosen[0]["id"]
        await self.activate(keep)

    async def activate(self, chat_id):
        """Opens the board of one of the chosen chats; a check still going in the previous one is stopped."""
        if chat_id not in [chat["id"] for chat in self.config.get("chats", [])]:
            raise HubError("That chat is not in your list.")
        await self.stop_live()
        try:
            chat, name, folder = await storage.chat_of(self.client, chat_id)
        except SystemExit as error:  # chat_of stops the command-line program with the reason
            raise HubError(str(error)) from error
        storage.use_folder(folder or storage.DATA)
        live = self.make_live(self.client, self.http, self.config, chat, name)
        await live.refresh_progress()
        # Runs beside the page, which shows the GIFs and duplicates as they are found.
        upkeep = [live.fill_looks()] if live.gifs_marked else [live.mark_gifs(), live.fill_looks()]
        for job in upkeep:
            task = asyncio.create_task(job)
            task.add_done_callback(report_crash)
            self.background.append(task)
        self.live, self.active = live, chat_id
        self.config["active_chat"] = chat_id
        self.save_config()

    async def stop_live(self):
        jobs = (getattr(self.live, "task", None), getattr(self.live, "auto_task", None))
        tasks = [*self.background, *(task for task in jobs if task)]
        self.background = []
        for task in tasks:
            task.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)
        self.live = None

    async def log_out(self):
        await self.stop_live()
        if self.client:
            await self.client.log_out()
            await self.client.disconnect()
        self.client, self.account, self.pending, self.active = None, None, None, None
        self.config.pop("chats", None)
        self.config.pop("active_chat", None)
        self.save_config()
        await self.connect()
