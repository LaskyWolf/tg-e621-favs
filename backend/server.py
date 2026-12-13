"""The live page: serves the built web app, runs checks, and favorites or skips each match on request."""
import asyncio
import secrets
import signal
import webbrowser

from aiohttp import web

import storage
from board_routes import add_board_routes
from desktop_colors import kde_colors
from downloads import add_download_routes
from hub import Hub, HubError
from live import Live
from page_input import body
from picture_routes import add_picture_routes

HOST = "127.0.0.1"
PORT = 8621
DIST = storage.HERE / "web" / "dist"
# What the page can open before a chat is chosen.
OPEN_PATHS = ("/", "/fa-autofav.user.js")
OPEN_PREFIXES = ("/assets", "/api/hub")


class Current:
    """Stands in for the Live of the chat being checked, so the routes keep using one name while the chat changes."""

    def __init__(self, hub):
        object.__setattr__(self, "_hub", hub)

    def __getattr__(self, name):
        return getattr(self._hub.live, name)

    def __setattr__(self, name, value):
        setattr(self._hub.live, name, value)


def needs_chat(hub, path):
    """Whether a request is for the board while the welcome screen still has no chat."""
    if not hub or hub.live:
        return False
    return not path.startswith(OPEN_PREFIXES) and path not in OPEN_PATHS


def add_hub_routes(app, hub):
    def step(action):
        async def handler(request):
            data = await body(request)
            try:
                await action(data)
            except HubError as error:
                raise web.HTTPBadRequest(text=str(error)) from error
            return web.json_response(hub.state())
        return handler

    async def hub_state(_):
        return web.json_response(hub.state())

    async def hub_chats(_):
        try:
            return web.json_response(await hub.chats())
        except (AttributeError, OSError) as error:  # not signed in, or Telegram out of reach
            raise web.HTTPConflict(text="Sign in to Telegram first.") from error

    async def chat_photo(request):
        try:
            chat_id = int(request.match_info["id"])
            photo = await hub.chat_photo(chat_id)
        except (ValueError, AttributeError, OSError):  # not a chat id, not signed in, or Telegram out of reach
            photo = None
        if photo is None:
            raise web.HTTPNotFound()
        return web.Response(body=photo, content_type="image/jpeg", headers={"Cache-Control": "private, max-age=3600"})

    async def start_over(_):
        hub.start_over()
        return web.json_response(hub.state())

    async def retry(_):
        await hub.retry()
        return web.json_response(hub.state())

    async def log_out(_):
        await hub.log_out()
        return web.json_response(hub.state())

    async def colors(_):
        return web.json_response(kde_colors())

    app.router.add_get("/api/hub", hub_state)
    app.router.add_get("/api/hub/chats", hub_chats)
    app.router.add_get("/api/hub/colors", colors)
    app.router.add_get("/api/hub/chat/{id}/photo", chat_photo)
    app.router.add_post("/api/hub/keys", step(lambda d: hub.save_keys(
        d.get("api_id", ""), d.get("api_hash", ""), d.get("e621_user", ""), d.get("e621_key", ""),
        d.get("saucenao_key", ""))))
    app.router.add_post("/api/hub/bluesky", step(lambda d: hub.connect_bluesky(
        str(d.get("handle", "")), str(d.get("password", "")))))
    app.router.add_post("/api/hub/fa", step(lambda d: hub.connect_fa()))
    app.router.add_post("/api/hub/x", step(lambda d: hub.connect_x()))
    app.router.add_post("/api/hub/phone", step(lambda d: hub.send_phone(str(d.get("phone", "")))))
    app.router.add_post("/api/hub/code", step(lambda d: hub.send_code(str(d.get("code", "")))))
    app.router.add_post("/api/hub/password", step(lambda d: hub.send_password(str(d.get("password", "")))))
    app.router.add_post("/api/hub/choose", step(lambda d: hub.choose(d.get("ids") or [], d.get("delete_after") is True, d.get("delete_skipped") is True)))
    app.router.add_post("/api/hub/activate", step(lambda d: hub.activate(d.get("id"))))
    app.router.add_post("/api/hub/restart", start_over)
    app.router.add_post("/api/hub/retry", retry)
    app.router.add_post("/api/hub/logout", log_out)


def make_app(live, token, port=PORT, hub=None):
    allowed_hosts = {f"{HOST}:{port}", f"localhost:{port}"}

    @web.middleware
    async def guard(request, handler):
        # Only this computer's browser, through this page: blocks DNS rebinding and other sites
        # posting to localhost, since they can't read the token or send a custom header.
        if request.host not in allowed_hosts:
            raise web.HTTPForbidden(text=f"Open the page at http://{HOST}:{port}")
        if request.method == "POST" and not secrets.compare_digest(request.headers.get("X-Token", ""), token):
            raise web.HTTPForbidden(text="Reload the page and try again.")
        if needs_chat(hub, request.path):
            raise web.HTTPConflict(text="Sign in and choose a chat first.")
        return await handler(request)

    async def index(_):
        page = DIST / "index.html"
        if not page.exists():
            return web.Response(status=500, text="The page isn't built yet. Run: cd web && npm install && npm run build")
        return web.Response(text=page.read_text(encoding="utf-8").replace("__TOKEN__", token), content_type="text/html")

    async def userscript(_):
        # A .user.js address is what makes Violentmonkey offer to install it.
        return web.Response(text=(storage.HERE / "fa-autofav.user.js").read_text(encoding="utf-8"),
                            content_type="text/javascript")

    async def state(request):
        try:
            after = int(request.query.get("after", "0"))
        except ValueError:
            raise web.HTTPBadRequest(text="after must be a number")
        live.fill_fa_tabs()  # the page asks often, so a silent Fur Affinity tab gives its place up in time
        return web.json_response(live.state(after))

    app = web.Application(middlewares=[guard])
    if hub:
        add_hub_routes(app, hub)
    app.router.add_get("/", index)
    app.router.add_get("/fa-autofav.user.js", userscript)
    app.router.add_get("/api/state", state)
    add_board_routes(app, live, token, port, hub)
    add_picture_routes(app, live)
    add_download_routes(app, live)
    if (DIST / "assets").exists():
        app.router.add_static("/assets", DIST / "assets")
    return app


def stop_on_signals(stop):
    """Ctrl+C sets `stop` instead of interrupting the loop, so a second press can't cut the shutdown short."""
    loop = asyncio.get_running_loop()
    try:
        loop.add_signal_handler(signal.SIGINT, stop.set)
        loop.add_signal_handler(signal.SIGTERM, stop.set)  # the installed app ends the program this way
    except NotImplementedError:  # Windows has no loop signal handlers; a plain one hands the press to the loop
        signal.signal(signal.SIGINT, lambda *_: loop.call_soon_threadsafe(stop.set))


async def serve(http, open_browser=True, port=None):
    port = port or PORT
    hub = Hub(http, Live)
    try:
        await hub.load()
    except HubError as error:  # a settings file that can't be read: the page says so
        print(error)
    requests = set()

    @web.middleware
    async def track(request, handler):
        task = asyncio.current_task()
        requests.add(task)
        try:
            return await handler(request)
        finally:
            requests.discard(task)

    app = make_app(Current(hub), secrets.token_urlsafe(24), port, hub)
    app.middlewares.append(track)
    # Open requests get one second to finish on quit; picture previews can queue far longer behind e621's limit.
    runner = web.AppRunner(app, shutdown_timeout=1)
    await runner.setup()
    await web.TCPSite(runner, HOST, port).start()
    url = f"http://{HOST}:{port}"
    print(f"Live page: {url}  (press Ctrl+C here to quit)", flush=True)
    if open_browser:
        webbrowser.open(url)
    stop = asyncio.Event()
    stop_on_signals(stop)
    try:
        await stop.wait()
        print("Stopping…")
    finally:
        # Cancelled here before aiohttp's own shutdown: aiohttp 3.14 crashes when a request ends right
        # as that shutdown's wait runs out.
        for task in requests:
            task.cancel()
        await asyncio.gather(*requests, return_exceptions=True)
        await hub.close()
        await runner.cleanup()
    print("Stopped.")
