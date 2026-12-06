# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

React with a build step (Vite), served on localhost by the Python program. The Python program does the work; the page only shows it and sends start, stop and undo commands.

## Users

One person, the owner, on their own Linux laptop. They keep years of art in their Telegram Saved Messages and want the matching posts in their e621 favorites.

## Product Purpose

Find the e621 post behind each image or link in Saved Messages and favorite it. Success: the owner can see which messages were checked, which matched, which were already favorites, which found nothing and why, and can undo a wrong favorite on the spot.

The second goal is an emptier chat: with `delete_after_favorite` on, each message whose pictures are all in the favorites, newly or from before, is deleted from Telegram, and its card keeps a copy of the picture. Each photo of an album is its own message, so it goes on its own. A message with a picture that found nothing, or still waits for a choice, stays.

## Operating Context

- A run takes hours. The owner starts it, leaves it, and checks back now and then while it works.
- Sources: Telegram photos and image files, e621 links, tweet links (read through FxTwitter), and other links through Telegram's preview image.
- Search: Fluffle first, then SauceNAO, only when a SauceNAO API key is given and while its daily quota lasts (100 searches per day, 4 per 30 seconds).
- A run stops and resumes from a saved position. Progress lives in `position.txt` and `seen.txt`.

## Capabilities and Constraints

- Matching is strict on purpose: a Fluffle match must be exact with distance 0.05 or less; a SauceNAO match must be 90% similar or more. Near misses are shown, never favorited.
- Dry run by default; favoriting needs an explicit choice.
- Images are adult content and are shown unblurred, by the owner's choice.
- Runs only on localhost for one user. No accounts, no sharing.

## Evidence on Hand

Real data comes from the owner's account at run time. No sample data ships with the project.

## Product Principles

- Never favorite on a guess: show doubt instead of acting on it.
- Every message has a visible outcome, including the boring ones.
- Stopping is always safe and loses nothing.
- Fixing a mistake takes one action.
