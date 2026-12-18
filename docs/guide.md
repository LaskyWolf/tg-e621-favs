# Yiff 'Em All: full guide

Gotta fav 'em all.

Reads the images and links in your Telegram Saved Messages, or in another chat of yours, and looks for each one on e621. A live page shows every checked message next to its match, and you choose which matches to add to your e621 favorites.

- Installs as a desktop app on Windows and Linux (Flatpak), or runs from source.
- Searches Fluffle, and SauceNAO when you give it a key; follows e621, Fur Affinity, X and Bluesky links.
- Shows each message as a card next to its match, with Favorite, Skip, Undo and Keep.
- Favorites by itself only the matches that pass a rule you set, or every waiting match when you ask.
- Finds pictures you saved twice, and can delete messages from Telegram once their pictures are in your favorites.
- Downloads the pictures only on Twitter or Bluesky, or found nowhere, as a zip.
- Works with several chats, each with its own progress.

## What it understands

| In the message | What happens |
|---|---|
| Image, photo or image file | Searched |
| Video or GIF | Telegram's preview picture of it is searched; when that finds nothing, a frame from the middle of the video (needs `ffmpeg`; videos over 200 MB are skipped). A video Telegram made no preview for, such as a webm sent as a file, is searched by that frame alone, which also stands in for its picture on the card. Fewer matches than photos: an e621 animation is found only when the frame looks like its preview. **Start check** also searches the videos and GIFs saved before videos were searched |
| e621 post link | Favorited directly, with no search |
| Fur Affinity submission link | Shown as a Fur Affinity card, with no search |
| Link to x.com, twitter.com, fxtwitter.com, fixupx.com, vxtwitter.com or fixvx.com | Every photo of the tweet is searched. Tweet IDs are sent to FxTwitter, which reads them without an X account. When X doesn't give the tweet's photos (it is private, age-restricted or deleted), Telegram's preview image is searched instead |
| Any other link with a Telegram preview image | The preview image is searched |
| Any other link without a preview, or plain text | Ignored |

Videos and GIFs inside tweets and Bluesky posts are ignored: only their photos are searched.

## Install

Download the installer from the [latest release](https://github.com/LaskyWolf/yiff-em-all/releases/latest):

- **Windows**: run `Yiff-Em-All-Setup.exe`. It installs for your user and needs no administrator rights. The installer is not code-signed, so SmartScreen may warn: choose **More info**, then **Run anyway**.
- **Linux**: `flatpak install --user Yiff-Em-All.flatpak`, then open *Yiff 'Em All* from the menu.

The app opens a window with the [welcome screen](#welcome-screen). Closing the window quits the program. Your data lives in the app's own folder, not next to the program: the folders are listed in [app/README.md](../app/README.md#where-your-data-lives), together with how to build the packages yourself.

`ffmpeg` is optional and not included. Without it, videos are searched by Telegram's preview picture only.

The window follows your desktop: on Linux it takes the colours of your KDE theme, on Windows the Windows 11 look.

## Setup (from source)

[app/README.md](../app/README.md#run-from-source) lists what to install and how to start the app from source.

The page asks for everything else the first time you open it (see [Welcome screen](#welcome-screen)). Nothing needs editing by hand.

## Welcome screen

The first time, the page walks through three steps:

1. **Accounts**: your Telegram `api_id` and `api_hash` (create an app at [my.telegram.org](https://my.telegram.org), any name), and your e621 username and API key (Account > Manage API Access). The page checks the e621 key before it goes on.
   Optionally, a SauceNAO API key (from your SauceNAO account page). SauceNAO then searches the pictures Fluffle could not match, and can find some that were resized or retouched, which Fluffle looks for only as near-exact copies. Leave it empty to search with Fluffle only.
2. **Telegram**: your phone number, the code Telegram sends to its app, and your two-step password if the account has one.
3. **Chats**: pick one or several chats to check, Saved Messages included. Tick *Delete a message from Telegram after I favorite its picture* to turn on [deleting](#deleting-favorited-messages). *Also delete it when I skip the picture* is a second choice under it; leave it off to keep skipped pictures.

Each chat keeps its own progress in `chats/<number>/` (Saved Messages keeps the files in the main folder). The cards' small pictures are kept there too, in `thumbs/`, so after a restart they show at once instead of being asked of Telegram again. Deleting that folder is safe: the pictures come back from Telegram. The rail beside the board switches between your chosen chats, reopens the picker (**Choose chats**) and signs out. The arrow at its top folds it to a thin strip; the page remembers your choice. If Telegram can't be reached, the page says so and offers **Try again**.

The keys are saved in `config.json` and the Telegram login in the `telegram` folder, locked with `telegram.key`, all readable only by you. Someone who ran the program before goes straight to the board.

## Live page

The board opens in the app's window once you are signed in.

- **Start check** looks up your new messages, then the older videos and GIFs. With **Start check reads my likes** ticked under **Accounts** (off at first), it also reads your likes on the accounts you connected, Bluesky and X once you signed in on X, and each liked post becomes a card. Left off, only Telegram is checked: Bluesky stays connected, for searching and the **Like** button. An account you never connected is left out, so no X window opens by itself. It never favorites anything by itself. The menu beside it sets how many it checks at once: 2, 4 or 8. While a check runs, the button becomes **Stop**.
- Three lamps at the right of the toolbar show what runs: green while checking, teal while auto-favoriting (red while **Nuke all review** runs), yellow while checking again. The words beside them say the same; when the window is narrow, hover the lamps to read them.
- The tabs above the cards: **To review**, **Favorited** (new favorites and pictures already in your favorites), **Manual review** (no match, and pictures only on Twitter or Bluesky), **Skipped**, **Downloaded**, **Failed** and **Undone**. A tab with no cards is hidden.
- The cards come in pages of 100, with page numbers above and below them. New cards join at the bottom, so each tab opens on its last page; the numbers bring back earlier ones. **Favorited** is the exception: your latest favorite comes first.
- The page opens with the newest 500 cards only, so it stays quick however long the chat. Every other tab fetches all its cards, however old, the first time you open it, and so does **All** once you pick a type or an order. Meanwhile the bottom of the page says "Loading the older cards…".
- **Sort** changes the order of every tab: your latest choice first (Favorite, Skip, Undo or Did it on FA, yours or Auto-favorite's, older ones included; a card a check favorited, or found already favorited or skipped, counts from when it was checked; in **Favorited** that is the pictures you saved last, in **Skipped** the ones you skipped last), newest or oldest message, highest e621 score, most similar match, or the pictures saved most often in Telegram. Cards without that number go last. The page remembers your choice.
- Each checked message hangs as a card with a sticker: red favorited, blue already in favorites, black Twitter & Bluesky only, yellow no match, grey failed. A dashed red ring means "to review": a match waiting for your choice.
- On a card to review, **Favorite on e621** adds the post to your e621 favorites and **Skip e621** leaves it out. Each button names its site, and hovering it explains it. A skipped card keeps its **Favorite** button in case you change your mind. The card changes at once and e621 is updated in the background, so in **To review** the next card's buttons land under your pointer. If e621 refuses, the card comes back and a message at the bottom says why.
- **Undo** removes a favorite you made from the page.
- A post you skip or undo is never favorited by a later check or by Auto-favorite, even when a new message finds it. It shows up as skipped or undone. Press **Favorite** on it to change your mind.
- The **To review** filter shows only the cards waiting for you. They stay on the page after a restart.
- Click the pictures on a card to see your image and the e621 one side by side, full size. Esc closes them.
- In that large view, double-click a picture to zoom both pictures 3× on the same spot, and double-click again to go back. Ctrl + mouse wheel or a touchpad pinch zooms between 1× and 8×; move the pointer to look around. The ‹ and › buttons at the sides, or the left and right arrow keys, open the previous and next card.
- The large view has the card's own buttons under the pictures: **Favorite**, **Skip**, **Undo**. After a Favorite or Skip it opens the next card by itself, so you can go through the cards without closing it. While a card is open there, the next card's large pictures already load, so it opens without waiting.
- The buttons at the bottom of a card open the post on its site: e621, Fur Affinity, X or Bluesky, each with the site's icon.
- Under each picture, a small line says where it comes from: Telegram, e621, Fur Affinity, Twitter or Bluesky, and "Fluffle preview" when the picture is Fluffle's copy of it. When a Fur Affinity picture can't load, the card shows the e621 post of the same picture and says so.
- A spinner stands in for a picture while it loads. A picture that fails is asked for once more after 3 seconds. When no picture can be shown, the card says why: "Deleted from e621", "Fur Affinity isn't answering…", "Telegram didn't send this picture." After Fur Affinity fails one picture, the page's other Fur Affinity pictures say so at once for 5 minutes instead of each waiting to fail.
- A card marked "Probable, check it" is a likely match that Fluffle is not sure about. Compare the two pictures before you press Favorite.
- A card that says "Already in your favorites: check it's your picture" found a post you already favorited, but the match may be another picture: a probable match, or a video found by one frame. It waits in **To review** instead of counting as saved, so its message isn't deleted before you look. **Favorite** says it is your picture (e621 doesn't change, the post is there already); **Skip** leaves it out.
- Fluffle and SauceNAO can find another version of your drawing, the same picture with a hand added or another text, and even call it exact. So when the post found has other versions on e621, the check compares your picture with the small preview of each, on a 32×32 grey grid: your own version is about 1 apart, another one with a part changed 4 or more. When one is clearly nearest, the card gets that post, and a note says "e621 has other versions of this drawing: #N is the one like your picture, not #M". When none is clearly nearest, the match isn't trusted: it waits for you in **To review**, the note says to check it, and the card is never grouped with other messages as one picture.
- A video or GIF is checked without opening it first: the card says whether e621's post is a video too, lasts as long (within a second) and has the same shape, for example "✓ Same length (0:08) · ✓ same shape" or "✗ Lasts 0:12, yours 0:08 · ✓ same shape". A match that is a still picture, another length or another shape isn't trusted and waits in **To review**. When e621 links other versions, the one as long and shaped as your video becomes the match. When several fit, three frames of your video (at a quarter, half and three quarters) are compared with the same frames of each version, read from e621's small 480p copy (needs `ffmpeg`).
- A card with no match names the closest e621 post and how far it was, and which other sites Fluffle found the picture on. "Found on Fur Affinity, not on e621" means nobody has uploaded it to e621.
- The small **Wrong match** button under a card says its match is another picture than yours, for example another video that starts the same. The card leaves **To review** for **Manual review**, nothing favorites the post by itself, and the message stays in Telegram, since your own picture isn't in your favorites. The card then offers no **Add** or **Skip**, since the post isn't your picture. On an e621 match it offers **Find the right version** instead: e621 links the versions of one drawing (with or without text, other colors...) as a parent and its children, and the button shows them beside your picture, the match you called wrong too ("the match found"), in case Wrong match was a mistake. In the large view, **Wrong match** stays on the card and opens this window once the program has it. **This one** under the right version makes it the card's match, adds it to your favorites and deletes the message from Telegram. When none of them is your picture, or e621 links no other version, the bottom of the window offers **Keep in Telegram** (the message stays for good) and **Delete from Telegram** (it goes, after asking, with nothing favorited; the card keeps a copy of the picture). A video or GIF isn't deleted like that, since only a frame of it would be kept. **Right match after all** takes the wrong match back. A new check of the message remembers it. It applies to every message the card stands for, and the large view has it too.
- A match that isn't trusted (an exact copy at 90% or more), or that is below the automatic rule's similarity (85% unless you changed it), may be another version of your picture: the same drawing with or without an edit, for example. Once it is in your favorites, whether you pressed **Favorite**, used **Nuke all review**, or it was there already, the card stays in **To review** with "In your favorites, but is it your picture?" and two buttons: **Same picture** counts it as saved and deletes the message, **Not the same picture** keeps the message in Telegram. Until you answer, the message stays. A message already deleted from Telegram has nothing to protect, so its card doesn't ask: if you pressed **Skip** by mistake, **Add** still favorites the picture and the card goes to **Favorited**. A link to the post in the message, or another match that already saved the picture, needs no answer.
- The small **Keep** button under any card still in Telegram, with or without a match, keeps its message there for good, whatever the delete options say. The card moves to the **Kept** tab and its matches stop waiting: nothing favorites them, and no button asks about them. **Put back** in that tab returns it where it was.
- Messages that found the same post, or the same tweet, show as one card that says "Also saved in message #N", with "(same file)" when it holds the same Telegram file and "(looks alike)" when its picture only looks the same. A message whose picture an older message already holds says so; see [Duplicates](#duplicates). Favorite, Skip and Undo apply to all of them, and the totals count the post once. A check asks e621 or Fur Affinity about a post once, however many messages hold it.
- A card whose picture is not on e621 but is on Fur Affinity shows the Fur Affinity submission instead, with **Favorite on FA**. See [Fur Affinity](#fur-affinity).
- A card whose picture Fluffle or SauceNAO found only on Twitter or Bluesky goes to the **Manual review** tab, marked Twitter & Bluesky only. See [Twitter downloads](#twitter-downloads).
- **Check again** searches every card without a match once more, for example after SauceNAO's daily limit resets.
- In **Manual review**, the no-match cards have the same picking and their own **Download as zip** as the [Twitter downloads](#twitter-downloads), as `no-match.zip`. It holds the pictures the check searched: a tweet's in the original size from X (`tweet_<message>_<picture>.jpg`), anything else as you saved it in Telegram (`telegram_<message>.jpg`). `not downloaded.txt` lists what could not be fetched. Once the zip is sent, the pictures that went into it move to the **Downloaded** tab, so the next zip only holds new ones. A picture that could not be fetched stays in **Manual review**.
- **Stop** is always safe. Start again to continue from the same place.

Keep the terminal open while you use the page. Press Ctrl+C there to quit. (An installed copy has no terminal: close its window.)

## Duplicates

The same picture is often saved in more than one message. A check keeps, for each picture from Telegram, the number Telegram gives its file and a small fingerprint of how it looks: 64 points telling where a grey 9×8 copy of it gets lighter or darker. A later message is a duplicate of the oldest earlier one that has:

- **the same file**: it was forwarded or sent again. The card says "Same file as #N".
- **the same look**: at most 3 of the 64 points differ. A smaller or recompressed copy differs by 0 to 2 points, another picture by about 30. The card says "Looks like #N: it may be another version", because two versions of a drawing with other colors can look the same this way.

Two cards that look the same but found other posts on the same site are not duplicates: they are usually pages of one set, or a version with another face, uploaded one after the other. A card checked again that finds another post stops being a duplicate. A picture of almost one color, such as a black video frame, has nearly the same fingerprint as any other of that color, so it is compared only by its file.

The card shows the older message's picture beside its number. Click the number to open that card. Click the small picture, or **Compare**, to see the two pictures large, side by side, with zoom. On top it says whether they are the same file, so the copy can go, or only look alike, so you check them. If anything differs, **They are different** keeps both and treats the two cards as unrelated from then on: no duplicate line, no delete button, and a new check doesn't link them again. For videos and GIFs the window plays both, side by side and in step, since two videos can start alike and differ later; two videos whose lengths differ by more than a second are never linked. **They are the same** (for a video, only while both are still in Telegram) does nothing at once: the card then says "Same picture as #N (you checked)", isn't downloaded again, and its message goes from Telegram with the older card's, once you favorite or skip that one (or with **Delete finished messages from Telegram** if it already is). If the older card found nothing, the copy stays until you press **Delete**. Neither button can be undone. Its **Delete** button, or **Delete from Telegram** on the card, deletes the duplicate after asking, and keeps its picture in `kept/` like any deleted message. Its card then says "Deleted from Telegram" and has no **Compare** any more. A video or GIF is offered only when it is the same file, and goes only while the older message is still in Telegram (or once it is in your favorites), since only a frame of it is kept. Before deleting a duplicate, the program asks Telegram whether the older message is still there: if you deleted it by hand, this message is the only copy left, so it stays, the older card says "Deleted from Telegram", and the duplicate line goes. Nothing is deleted on its own.

A card that stands for several messages has a **Copies (N)** button. It shows them all side by side, large, with zoom. If one isn't the same picture, press **Not the same picture** under it: that message leaves the card, isn't favorited with the others and stays in Telegram, with a card of its own that says it isn't your picture. **Add** on the card then favorites and deletes only the messages left on it.

In the zip tabs, a duplicate of the same file is not downloaded again, and neither is a look-alike you called the same or a duplicate you deleted. A look-alike stays in the zip: **Leave out look-alikes** leaves them all out at once, and **Put back** picks again the ones that are another version.

Cards checked before duplicates were looked for get their fingerprint once, in the background, when the program starts: from Telegram, or from the copy in `kept/` for a message already deleted. Each one is saved as it is done, so stopping the program loses nothing. Pictures that only came from X or Bluesky are compared only in new checks.

## Deleting favorited messages

With the delete option on in **Choose chats** (`"delete_after_favorite": true` in `config.json`), a message is deleted from Telegram as soon as every picture of it is in your favorites: one just added (by **Favorite on e621**, **Favorite on FA**, a tab the userscript watches, an automatic favorite or **Nuke all review**), or one that was already there when the message was checked. **Skip** deletes it the same way only when *Also delete it when I skip the picture* is on (`"delete_after_skip": true`): then a picture you turned down counts as done. Otherwise a message with a skipped picture stays. A card you **Keep** always stays, and so does one whose match you called **Wrong match**, and one whose match isn't trusted, or is below the automatic rule's similarity, and that you haven't called **Same picture** yet. A tweet with one picture still waiting or without a match stays, and so does a message whose favorite you **Undo**. Telegram's own picture of an e621 or Fur Affinity link is the linked post: it is searched to find an e621 copy, but finding none doesn't keep the message.

Messages that hold the same post are deleted together.

A post already in your favorites counts by itself only for a sure match: a trusted match of a picture, or a link to the post. A probable match or a video's match waits for you in **To review**, since it may be another picture.

Messages checked before this was on, or before it covered posts already in your favorites or skipped ones, stay until you press **Delete finished messages from Telegram** on the page. The button shows how many there are and appears only when there is something to delete.

Every delete from Telegram waits 3 seconds first. A box at the bottom of the window counts down "Deleting #N from Telegram in 3 s" with an **Undo** button: pressing it keeps those messages in Telegram, with their cards marked **Kept in Telegram** (**Put back** on the card undoes that). Deletes that come due together go to Telegram as one request. **Delete finished messages from Telegram** doesn't wait.

Before deleting, the program keeps a copy of the picture in `kept/` (or `chats/<number>/kept/`), so the card still shows it, with "Deleted from Telegram" under its number. **Undo** still removes the favorite, but the message does not come back to Telegram. In a channel, your account must be allowed to delete messages there.

What is kept of a deleted message:

| In the message | Kept |
|---|---|
| Image | The file as it was sent, in `kept/originals/`, and a copy up to 1600 px in `kept/` for the card. If the original can't be saved, the message stays in Telegram. If the file can't be read as a picture, only the original is kept and the card shows no picture |
| Video or GIF | Only its preview picture, or the frame from its middle when Telegram made no preview: the video itself is on e621 or Fur Affinity. If that picture can't be read, the message stays |
| Image over 50 MB | Nothing: it is too large to be searched, so its message is deleted only when a link in it is in your favorites |

## Fur Affinity

**Favorite on FA** and **Undo** open a Fur Affinity browser window. Complete the Cloudflare check if it appears. On your first use, sign in to Fur Affinity in that window. It keeps its own login for later. The card updates after the window confirms the change. Close the window to stop waiting.

- Automatic favorites and previews use the login of that window, or your Fur Affinity login from Firefox, Zen, LibreWolf or Floorp, whichever was used last. Use the same account in both if you use automatic favorites.
- One Fur Affinity window opens at a time, since two can't share the saved login. It closes by itself when the program stops.
- When Fur Affinity no longer has a submission ("not in our database"), the card says it was deleted from the site instead of waiting for you.
- Fur Affinity asks bots to act only while fewer than 15,000 registered users are online. The program checks this before each action and tells you when to try again.
- Fur Affinity is only used from the page: by your clicks, or by [Automatic favorites](#automatic-favorites).
- A Fur Affinity link in a message becomes a Fur Affinity card without any search.
- To favorite by hand, use **Open the next 10 on Fur Affinity** on the **To review** tab. Press **+Fav** on the site, then **Did it on FA** on the card to record it with one click. **Favorite on FA** works too: it opens the window, finds the favorite you made and records it as already in favorites.
- To choose from the tabs themselves, open [fa-autofav.user.js](https://github.com/LaskyWolf/yiff-em-all/raw/main/fa-autofav.user.js) and confirm the install in Violentmonkey or Tampermonkey. The tabs the program opens tell the script where to find it, so it works with the installed app and from source. In Chrome, Edge or Brave, also turn on *Allow User Scripts* in the extension's details. The script acts only on the tabs the program opened, and never presses +Fav itself in those that button opened. A bar at the bottom of the tab tells you what to do: press **+Fav** on a picture you like, and the program moves its card to **Favorited**; press **Skip** in the bar on one you don't, and the card is skipped. A post already in your favorites is recorded as soon as its tab opens; press **-Fav** there if you don't want it, and it is skipped. Pressing +Fav after Skip still counts as a favorite. A submission Fur Affinity no longer has is recorded as deleted from the site.
- To choose many at once, press **Pick Fur Affinity cards** on the **To review** tab: it shows only the Fur Affinity cards. Click the sheets you want, or **Pick all on this page**, then **Favorite on FA**. With the script installed, your browser opens the picked posts 10 at a time; in each tab the script checks that fewer than 15,000 users are online, presses +Fav after a few seconds, tells the program and closes the tab. A tab stuck on a Cloudflare check or a login waits for you, and after two minutes the next post takes its place. **Stop** opens no more. **Skip the … not picked** skips the cards on the page you left unpicked. The script runs in your own logged-in browser, and Fur Affinity's rules on automation still apply to you.

## Likes on Twitter and Bluesky

A card in **Manual review** that is only on Twitter or Bluesky has a **Like** button.

You can also connect both accounts from **Accounts** in the left column, and disconnect Bluesky there.

- **Bluesky:** the first press asks for your handle and an [app password](https://bsky.app/settings/app-passwords). The program checks them with Bluesky and keeps them in `config.json`. After that the button shows how many people liked the post and likes it as you. Each automatic favorites run also likes the Bluesky posts that are a trusted match of at least the automatic rule's similarity and have 10 or more likes.
- **Twitter (X):** the button opens the program's own X window on the tweet. Sign in there once; it keeps the login in its own folder and presses X's heart for you. The count comes from FxTwitter. Nothing is liked automatically: X can restrict accounts that automate likes, so each tweet needs your press.

## Twitter downloads

The **Manual review** tab lists, among others, the pictures that are on Twitter or Bluesky but not on e621 or Fur Affinity.

- Click a card's paper to leave it out of the download: it turns grey and says so. Click it again, or press **Put back**, to pick it again. **Select all** and **Deselect all** change every card at once. The page remembers your choice after a reload.
- **Twitter & Bluesky only: Download as zip** saves one `twitter.zip` with the original-size pictures of each picked post, named `artist_post_picture.jpg`. A post with several pictures gives all of them. Bluesky originals come from the artist's own Bluesky server, as uploaded.
- When a post is deleted, private or out of reach, the zip holds your Telegram copy instead (`telegram_<message>.jpg`) and lists why in `not downloaded.txt`.
- The zip is made while it downloads, so a long list takes a while: X and Bluesky are asked for one post at a time.
- Older misses only have a note such as "Found on Bluesky, not on e621". Press **Check again** to move them here: it checks those misses first, so you can press **Stop** once they have moved.

## Stopping and continuing

Messages are handled from oldest to newest. The next check continues from where the last one stopped, then picks up anything you saved since.

- `position.txt` holds the message to continue after. It stops before a message that failed, so the next run retries it.
- When Telegram stops answering for a while (about half a minute of retries), the check stops with the notice "Telegram stopped answering". Press **Start** again a moment later: it connects to Telegram again and continues from the same place, without restarting the program.
- `seen.txt` lists finished messages, so nothing is searched twice.
- `results.jsonl` records what happened to every message and every Favorite, Skip, Keep and Undo. The page reads it to show earlier runs. It only grows, and is read whole at each start: a few MB are read in a moment. Compacting it, with a backup first, is a possible future improvement for chats of tens of thousands of messages.
- `log.txt` keeps every notice the page or the terminal showed, with its time, so you can read later what happened during a long check. When a job stops on an unexpected error, the error's full details (its traceback) follow the notice, here and in the terminal, ready to report. Past 1 MB it becomes `log.old.txt`.
- `--limit 5` means the next 5 messages after the position.
- To start again from the oldest message, delete `position.txt`. To also search everything again, delete `seen.txt`.
- The large view shows the message's own text and links under the pictures, such as the artist's name or the source, as Telegram has it. Links open in a new tab. The text isn't kept, so a message deleted from Telegram shows none.
- **Show in Telegram** in the large view replies to the saved message in its own chat. Open that chat and tap the quote in the newest message to jump to the original. The next press deletes the previous reply; `telegram-pointer.txt` remembers which one it is.

## Speed and limits

It handles 4 messages at once. Change that on the page, or with `--workers` without it.

- Fluffle is searched first. When it reports its limit, the program waits and tries again, up to 4 times, then stops.
- SauceNAO only searches images Fluffle could not match. A free account allows 100 searches a day and 4 every 30 seconds. When the daily limit runs out, SauceNAO switches off until you restart the program, and the page says so.
- e621 gets one request at a time, 1 second apart.
- Telegram's own waits can take up to an hour and are not errors.

## Matching rules

- Fluffle, trusted: labeled `exact` and at least 90% similar.
- Fluffle, probable: any other result labeled `exact` or `probable`. Shown for you to check, never favorited by itself.
- SauceNAO, trusted: similarity of at least 90%.

All of them must point to an e621 post. Fluffle returns up to 32 results from all the sites it knows, so copies on other sites don't hide the e621 one.

### Automatic favorites

Checks started from the page favorite a match without asking when both are true:

- it is at least 85% similar (Fluffle or SauceNAO), or the message links the post directly;
- people like the post:
  - on e621, its score is at least 50 (upvotes minus downvotes);
  - on Fur Affinity, at least 2% of its views became favorites, and it has at least 100 views. Below 100 views the share says too little.

Fluffle calls a match under 90% only probable, so a near-copy from 85% to 90% may be a different version of the picture. Such a match can still be favorited by itself, but its message stays in Telegram until you press **Same picture**: only a trusted match deletes it without asking. Check **Favorited** after a run and use **Undo** on the wrong ones. A match under the rule's similarity is never favorited by itself, and when you favorite one, its message waits for your **Same picture** too.

A video or GIF is never favorited this way, however close and liked: only one frame of it is searched, and another video can start or look the same. It waits in **To review**, where the large view plays it. The exception is a message that links the post. **Nuke all review** still favorites them.

Everything else waits in **To review**. **Auto-favorites** opens a window with the rule's values (closeness, e621 score, Fur Affinity favorites per view and views), already filled in. Change them if you like, then apply them to the matches already waiting; the program keeps the new values. It asks e621 for 100 scores at a time, then opens each waiting Fur Affinity submission, one page a second. It runs beside **Start check** or **Check again**, and **Stop auto-favoriting** stops only it. Both share e621's limit of about one request per second, so each goes a little slower while the other runs. An automatic favorite says "Favorited automatically" with the score, or the favorites and views, and keeps its **Undo** button.

Hold **Ctrl+Shift** and **Auto-favorites** becomes **Nuke all review** (red). It skips the rule and favorites every match waiting in **To review**, after a confirmation. Use it only when you accept the matches you haven't looked at; each card keeps its **Undo**.

## Keep private

`config.json`, the `telegram` folder and `telegram.key` give access to your accounts. Together, the `telegram` folder and `telegram.key` log in as you with full access to your Telegram account. Never share or commit them. To cut off access, end the session in Telegram under Settings > Devices.

On Windows the program doesn't restrict who can open these two files: depending on the folder's permissions, other accounts on the same computer may be able to read them. Keep the project in a folder only you can open, or be careful who uses your computer. Restricting them automatically (with `icacls`) is a possible future improvement.

The page only answers this computer, and only accepts commands from itself.

### Before every commit

This repository is public. Everyone who changes this program must check what they are about to commit (`git diff --staged`) and leave out personal data: names, emails, phone numbers, chat names or numbers, usernames, tokens, API keys, local paths, and numbers about their own favorites, chats or computer. Tests and examples use made-up data only.

## Project layout and tests

[app/README.md](../app/README.md) lists the folders, the tests and how to build the packages. `cd web && npm run coverage` also shows which lines of the page the tests run.
