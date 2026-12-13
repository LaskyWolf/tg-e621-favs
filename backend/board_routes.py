"""The board's buttons: starting and stopping jobs, and the choices made on each card."""
import asyncio

from aiohttp import web

import bluesky
import furaffinity
import likes
import outcomes
from checks import DEFAULT_WORKERS
from live import ANY_SITE, FA_TABS
from outcomes import MOVING
from page_input import body, whole
from services import FAILURES, LimitReached

FLAGS = ("misses", "auto", "nuke", "videos", "clear")
# action: the match states it is allowed from
ALLOWED = {"favorite": ("would_favorite", "skipped", "undone"), "skip": ("would_favorite",),
           "undo": ("favorited",), "done": ("would_favorite",)}


def workers_of(data):
    """The number of messages to handle at once that /api/start asked for, after checking its flags."""
    workers = data.get("workers", DEFAULT_WORKERS)
    if not whole(workers) or not 1 <= workers <= 16:
        raise web.HTTPBadRequest(text="workers must be 1 to 16.")
    if any(not isinstance(data.get(flag, False), bool) for flag in FLAGS):
        raise web.HTTPBadRequest(text="misses, auto, nuke, videos and clear must be true or false.")
    return workers


def match_in(row, post, site):
    """The row's match for the post on the site, any site for ANY_SITE; None without a row or such a match."""
    if not row:
        return None
    return next((found for found in row["matches"]
                 if found["post"] == post and (site is ANY_SITE or found.get("site") == site)), None)


def add_board_routes(app, live, token, port, hub=None):
    # The installed app runs on a free port, so the tabs it opens tell the userscript where to report.
    tab = f"#tg-fav={token}&port={port}"
    fa_choice = asyncio.Lock()

    def answer():
        return web.json_response(live.state(live.seq))

    async def start(request):
        data = await body(request)
        workers = workers_of(data)
        if data.get("auto") is True or data.get("nuke") is True:
            start_auto(data)
            return answer()
        if live.task and not live.task.done():
            raise web.HTTPConflict(text="A run is already going.")
        live.workers = workers
        live.task = asyncio.create_task(job(data, workers))
        return answer()

    def start_auto(data):
        """Starts auto-favoriting, of every waiting match with "nuke", with the "rule" sent when there is one."""
        if live.auto_task and not live.auto_task.done():
            raise web.HTTPConflict(text="Auto-favoriting is already going.")
        everything = data.get("nuke") is True
        if "rule" in data:
            use_rule(data["rule"])
        live.nuking = everything
        live.notice("Favoriting every waiting match." if everything else "Auto-favoriting the waiting matches.")
        live.auto_task = asyncio.create_task(live.auto_favorite(everything))

    def use_rule(rule):
        """Makes `rule` the automatic-favorite rule, and keeps it in the settings for the next start."""
        try:
            outcomes.set_auto_rule(rule)
        except ValueError as error:
            raise web.HTTPBadRequest(text=str(error)) from error
        if hub:
            hub.config["auto_rule"] = outcomes.auto_rule()
            hub.save_config()

    def job(data, workers):
        """The job /api/start asked for, announced on the page."""
        live.counts_of = {}  # a new job counts from zero, not on top of the sources of the last one
        if data.get("clear") is True:
            return clearing(data.get("limit"))
        if data.get("everything") is True:
            live.job = "check"
            live.notice(f"Started checking the chat and your likes with {workers} at once.")
            return live.check_everything()
        if data.get("likes") in likes.SITES:
            live.job = "check"
            live.notice(f"Checking your {data['likes']} likes with {workers} at once.")
            return live.import_likes(data["likes"])
        if data.get("videos") is True:
            live.job = "check"
            live.notice(f"Checking the saved videos with {workers} at once.")
            return live.check_videos()
        if data.get("misses") is True:
            live.job = "recheck"
            live.notice(f"Checking {live.counts()['no_match']} misses again with {workers} at once.")
            return live.recheck()
        live.job = "check"
        live.notice(f"Started checking with {workers} at once.")
        return live.check_all()

    def clearing(limit):
        if not live.delete_after:
            raise web.HTTPConflict(text="Turn on deleting from Telegram in Choose chats first.")
        if limit is not None and not (whole(limit) and limit >= 1):
            raise web.HTTPBadRequest(text="limit must be a whole number of 1 or more.")
        count = min(len(live.leftover()), limit or len(live.leftover()))
        live.job = "clear"
        live.notice(f"Deleting {count} messages from Telegram.")
        return live.clear_leftover(limit)

    async def stop(request):
        """Stops the check, or with {"auto": true} the auto-favoriting."""
        data = await body(request)
        if not isinstance(data.get("auto", False), bool):
            raise web.HTTPBadRequest(text="auto must be true or false.")
        task = live.auto_task if data.get("auto") else live.task
        if task and not task.done():
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)
        return answer()

    async def open_fa(request):
        count = (await body(request)).get("count", 10)
        if not whole(count) or not 1 <= count <= 20:
            raise web.HTTPBadRequest(text="count must be 1 to 20.")
        opened, left = live.open_on_fa(count, tab)
        live.notice(f"Opened {opened} Fur Affinity {'post' if opened == 1 else 'posts'} in your browser, {left} left."
                    if opened else "No Fur Affinity post is waiting to be opened.")
        return answer()

    async def find(request):
        """Up to 50 cards whose message number, or one of whose post numbers, is ?q= (a leading # is fine)."""
        wanted = request.query.get("q", "").strip().lstrip("#")
        if not wanted.isdigit():
            raise web.HTTPBadRequest(text="Search for a number, like #123456.")
        rows = [row for message, row in live.rows.items()
                if str(message) == wanted or any(found["post"] == wanted for found in row["matches"])]
        return web.json_response({"rows": rows[:50]})

    async def tab_rows(request):
        """Every card with one of the outcomes in ?outcomes= (comma-separated), or every card for "all", oldest change
        first. The page asks for them when a tab opens whose older cards didn't come with the page, such as Favorited,
        or when All is filtered or sorted."""
        wanted = set(request.query.get("outcomes", "").split(","))
        rows = sorted((row for row in live.rows.values() if "all" in wanted or row["outcome"] in wanted),
                      key=lambda row: row["seq"])
        return web.json_response({"rows": rows})

    async def show_in_telegram(request):
        message = (await body(request)).get("message")
        if not whole(message):
            raise web.HTTPBadRequest(text="message must be a message number.")
        try:
            await live.show_in_telegram(message)
        except LookupError as error:
            raise web.HTTPNotFound(text=str(error))
        except FAILURES as error:
            raise web.HTTPBadGateway(text=f"Telegram didn't take it: {error}")
        live.notice(f"Open {live.chat_name} in Telegram and tap the quote in the newest message.")
        return answer()

    async def delete_duplicate(request):
        """Deletes from Telegram a message whose picture an older message holds; its card keeps a copy."""
        message = (await body(request)).get("message")
        row = live.rows.get(message) if whole(message) else None
        if not row or not row.get("duplicate") or row.get("deleted"):
            raise web.HTTPBadRequest(text="Only a duplicate still in Telegram can be deleted here. Reload the page.")
        if row.get("kept"):
            raise web.HTTPBadRequest(text="This card is kept in Telegram. Put it back first.")
        original = live.rows.get(row["duplicate"]["of"], {})
        if (row.get("source") in MOVING and not outcomes.done_with(row["matches"], row.get("missed", 0), skips=False)
                and not (row["duplicate"]["same"] and original and not original.get("deleted"))):
            raise web.HTTPBadRequest(text="Only a frame of a video is kept, so it goes only when it is in your "
                                          "favorites, or when an older message still in Telegram has the same file.")
        try:
            await live.reconnect()
            await live.delete_message(message)
        except FAILURES as error:
            raise web.HTTPBadGateway(text=f"Telegram didn't delete it: {error}")
        live.notice(f"Deleted message #{message} from Telegram, a duplicate of #{row['duplicate']['of']}.")
        return web.json_response(live.state(live.seq - 1))

    def look_alike(message):
        """The message number of a look-alike's older card, or a 400."""
        row = live.rows.get(message) if whole(message) else None
        duplicate = row and row.get("duplicate")
        if not duplicate or duplicate["same"]:
            raise web.HTTPBadRequest(text="Only a look-alike can be marked like that. Reload the page.")
        return duplicate["of"]

    async def different(request):
        """A look-alike you compared is another picture than the older message: the two are no longer linked."""
        message = (await body(request)).get("message")
        older, before = look_alike(message), live.seq
        live.record_different(message, older)
        return web.json_response(live.state(before))

    async def same(request):
        """A look-alike you compared is the same picture: it goes from Telegram with the older card."""
        message = (await body(request)).get("message")
        older, before = look_alike(message), live.seq
        if live.rows[message].get("source") in MOVING:
            raise web.HTTPBadRequest(text="Only a frame of a video is kept, so two videos can't be called the same "
                                          "from their pictures.")
        live.record_same(message, older)
        return web.json_response(live.state(before))

    async def keep(request):
        """Keeps a card's message in Telegram ("kept": true), or puts the card back where it was ("kept": false)."""
        data = await body(request)
        message, kept = data.get("message"), data.get("kept")
        row = live.rows.get(message) if whole(message) else None
        if not row or not isinstance(kept, bool) or row.get("deleted"):
            raise web.HTTPBadRequest(text="Only a card still in Telegram can be kept. Reload the page.")
        live.record_kept(message, kept)
        return web.json_response(live.state(live.seq - 1))

    async def wrong(request):
        """Says a card's match isn't your picture ("wrong": true), or is ("wrong": false): then a match below the
        automatic rule's similarity counts as saved once favorited, and its messages leave Telegram."""
        data = await body(request)
        message, wrong = data.get("message"), data.get("wrong")
        site = data.get("site")
        found = match_in(live.rows.get(message) if whole(message) else None, data.get("post"), site)
        if not found or not isinstance(wrong, bool) or site not in (None, "furaffinity") or found["state"] == "gone":
            raise web.HTTPBadRequest(text="That match isn't on this card any more. Reload the page.")
        before = live.seq
        live.record_wrong(message, found["post"], site, wrong)
        if not wrong:
            await live.clear_done(live.copies(message, found["post"], site))
        return web.json_response(live.state(before))

    async def like(request):
        """Likes ("liked": true) or unlikes a Bluesky post a card found, which "url" names."""
        data = await body(request)
        message, url, liked = data.get("message"), data.get("url"), data.get("liked")
        if not whole(message) or not isinstance(liked, bool) or not live.tweet_of(message, url):
            raise web.HTTPBadRequest(text="That post isn't on this card any more. Reload the page.")
        before = live.seq
        try:
            await live.like_tweet(message, url, liked)
        except (bluesky.Unavailable, furaffinity.Unavailable) as error:
            raise web.HTTPConflict(text=str(error)) from error
        return web.json_response(live.state(before))

    async def fa_posts(request):
        """The Fur Affinity post numbers a request names: one as "post", or several as "posts"."""
        data = await body(request)
        posts = data["posts"] if "posts" in data else [data.get("post")]
        if not isinstance(posts, list) or not all(isinstance(post, str) and post.isdigit() for post in posts):
            raise web.HTTPBadRequest(text="post must be a Fur Affinity post number.")
        return posts

    def fa_mark(state):
        """What the browser script reports for a Fur Affinity post: you favorited it there, skipped it, or the
        site no longer has it. The page skips several at once; their messages leave Telegram in the background."""
        async def mark(request):
            posts = await fa_posts(request)
            changed = [message for post in posts for message in live.mark_fa_done(post, state)]
            if len(posts) == 1:
                await live.clear_done(changed)
            else:
                live.later(live.clear_done(changed))
            return answer()  # the page's next poll brings the changed cards
        return mark

    async def fa_favorite(request):
        added = live.favorite_on_fa(await fa_posts(request), f"{tab}&auto=1")
        live.notice(f"Favoriting {added} Fur Affinity {'post' if added == 1 else 'posts'} in your browser, "
                    f"{FA_TABS} tabs at a time." if added else "None of those Fur Affinity posts is waiting.")
        return answer()

    async def fa_stop(_):
        live.stop_fa()
        live.notice("Stopped favoriting on Fur Affinity. The tabs still open finish what they do.")
        return answer()

    def chosen_match(data):
        """The match a choice is about, when the choice fits it."""
        message, action = data.get("message"), data.get("action")
        # The site tells apart an e621 and a Fur Affinity post with the same number; a page from before sends none.
        site = data["site"] if "site" in data else ANY_SITE
        if site not in (ANY_SITE, None, "furaffinity"):
            raise web.HTTPBadRequest(text="site must be null or furaffinity.")
        found = match_in(live.rows.get(message) if isinstance(message, int) else None, data.get("post"), site)
        if action not in ALLOWED or not found or found["state"] not in ALLOWED[action]:
            raise web.HTTPBadRequest(text="That choice doesn't fit this match any more. Reload the page.")
        return found

    async def state_after(action, post, on_fa):
        """The match's state once the site took the choice."""
        try:
            if on_fa and action in ("favorite", "undo"):
                async with fa_choice:
                    return await furaffinity.browser_choice(post, action)
            return await e621_choice(action, post)
        except furaffinity.Unavailable as error:
            raise web.HTTPServiceUnavailable(text=str(error))
        except (LimitReached, *FAILURES) as error:
            raise web.HTTPBadGateway(text=f"{'Fur Affinity' if on_fa else 'e621'} didn't take it: {error}")

    async def e621_choice(action, post):
        if action == "favorite":
            return "favorited" if await live.e621.favorite(post) else "already"
        if action == "undo":
            await live.e621.unfavorite(post)
            return "undone"
        # "done": favorited by hand on the site, so there is nothing to ask Fur Affinity
        return "already" if action == "done" else "skipped"

    async def choose(request):
        data = await body(request)
        message, post, action = data.get("message"), data.get("post"), data.get("action")
        found = chosen_match(data)
        on_fa = found.get("site") == "furaffinity"
        if action == "done" and not on_fa:
            raise web.HTTPBadRequest(text="Only Fur Affinity posts can be marked done by hand.")
        if on_fa and fa_choice.locked():
            raise web.HTTPConflict(text="Finish or close the current Fur Affinity window first.")
        state = await state_after(action, post, on_fa)
        site = found.get("site")
        copies = live.copies(message, post, site)
        for copy in copies:  # the page shows them all as one card
            live.record_choice(copy, post, state, site=site)
        if action in ("favorite", "done", "skip"):
            await live.clear_done(copies)
        return web.json_response(live.state(live.seq - 1))

    app.router.add_get("/api/find", find)
    app.router.add_get("/api/rows", tab_rows)
    app.router.add_post("/api/start", start)
    app.router.add_post("/api/stop", stop)
    app.router.add_post("/api/choose", choose)
    app.router.add_post("/api/open-fa", open_fa)
    app.router.add_post("/api/fa-done", fa_mark("already"))
    app.router.add_post("/api/fa-skip", fa_mark("skipped"))
    app.router.add_post("/api/fa-gone", fa_mark("gone"))
    app.router.add_post("/api/fa-favorite", fa_favorite)
    app.router.add_post("/api/fa-stop", fa_stop)
    app.router.add_post("/api/delete-duplicate", delete_duplicate)
    app.router.add_post("/api/different", different)
    app.router.add_post("/api/same", same)
    app.router.add_post("/api/keep", keep)
    app.router.add_post("/api/wrong", wrong)
    app.router.add_post("/api/like", like)
    app.router.add_post("/api/show-in-telegram", show_in_telegram)
