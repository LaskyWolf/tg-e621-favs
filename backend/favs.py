#!/usr/bin/env python3
"""Favorite on e621 the images and links found in your Telegram Saved Messages, or another chat of yours.

Only reports what it would do unless you pass --apply. Add --ui for the live page.
"""
import argparse
import asyncio
import os

import httpx
from telethon import TelegramClient

import storage
from checks import DEFAULT_WORKERS, run
from pictures import clear_message


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apply", action="store_true", help="really favorite on e621")
    parser.add_argument("--limit", type=int, help="look at only the next N messages")
    parser.add_argument("--workers", type=int, default=DEFAULT_WORKERS,
                        help=f"messages to handle at once (default {DEFAULT_WORKERS})")
    parser.add_argument("--ui", action="store_true", help="open the live page instead of running here")
    parser.add_argument("--no-browser", action="store_true", help="with --ui: do not open the page in a browser")
    parser.add_argument("--port", type=int, help="with --ui: the page's port (default 8621)")
    args = parser.parse_args()
    if args.workers < 1:
        parser.error("--workers must be at least 1")
    return args


async def check_here(args):
    """A check in the terminal, on the chat config.json names."""
    config = storage.load_config()
    os.chmod(storage.CONFIG, 0o600)
    client = TelegramClient(str(storage.SESSION), int(config["telegram_api_id"]), config["telegram_api_hash"],
                            flood_sleep_threshold=3600,  # wait out Telegram's limits instead of crashing
                            request_retries=10, retry_delay=3)  # and its short outages: ~30 s instead of ~5 s
    async with client:
        # The session file logs in as you, like your phone does.
        os.chmod(f"{storage.SESSION}.session", 0o600)
        async with httpx.AsyncClient(headers={"User-Agent": "tg-e621-favs/1.0"}, timeout=60) as http:
            chat, name, folder = await storage.chat_of(client, config.get("telegram_chat"))
            if folder:
                storage.use_folder(folder)
            total = (await client.get_messages(chat, limit=0)).total
            print(f"{total} messages in {name}")
            position = storage.read_position()
            if position:
                print(f"Continuing after message {position}")

            kept = storage.kept_messages()

            async def delete(number):
                if number in kept:  # you pressed Keep on its card
                    return
                await clear_message(client, chat, number)
                storage.record_deleted(number)
                print(f"message {number}: deleted from {name}")

            # Oldest first, so messages saved later simply come at the end.
            messages = client.iter_messages(chat, limit=args.limit, reverse=True, min_id=position)
            matched, unmatched, failed = await run(
                messages, http, config, args.apply, workers=args.workers, refused=storage.refused_posts(), wrong=storage.wrong_matches(),
                delete=delete if args.apply and config.get("delete_after_favorite") else None,
                delete_skipped=bool(config.get("delete_after_skip", True)))
    print(f"{matched} matched, {unmatched} without a match, {failed} failed")
    if not args.apply:
        print("Dry run: nothing was favorited. Add --apply to do it, or use --ui to choose each one.")


async def main():
    args = arguments()
    if not args.ui:
        await check_here(args)
        return
    import server
    async with httpx.AsyncClient(headers={"User-Agent": "tg-e621-favs/1.0"}, timeout=60) as http:
        await server.serve(http, open_browser=not args.no_browser, port=args.port)


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        print("Stopped.")
