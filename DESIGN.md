---
name: tg-e621-favs
description: Local control-and-review page for a run that favorites Telegram Saved Messages matches on e621.
colors:
  sticker-red: "#d8402f"
  red-ink: "#a82a1c"
  sticker-blue: "#3d7be0"
  sticker-yellow: "#e8b931"
  sticker-grey: "#8a8d93"
  pegboard: "#26272b"
  peg-hole: "#121315"
  peg-hole-rim: "#33353a"
  bar: "#1c1d20"
  line: "#3b3d43"
  control: "#34363b"
  control-edge: "#4a4d54"
  wall-text: "#eceae4"
  wall-text-muted: "#a9acb2"
  sheet-paper: "#f4f1ea"
  sheet-rule: "#c9d3e3"
  ink: "#1d1d20"
  ink-muted: "#55575d"
  pin: "#9ea1a8"
typography:
  title:
    fontFamily: "system-ui, sans-serif"
    fontSize: "16px"
    fontWeight: 700
    lineHeight: 1.4
  figure:
    fontFamily: "system-ui, sans-serif"
    fontSize: "22px"
    fontWeight: 700
    lineHeight: 1.4
    fontFeature: "tnum"
  body:
    fontFamily: "system-ui, sans-serif"
    fontSize: "14px"
    fontWeight: 400
    lineHeight: 1.4
    fontFeature: "tnum"
  sheet-line:
    fontFamily: "system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: "24px"
  label:
    fontFamily: "system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: 1.4
rounded:
  pic: "2px"
  paper: "3px"
  track: "4px"
  control: "6px"
  chip: "16px"
  sticker: "50%"
spacing:
  space-1: "4px"
  space-2: "8px"
  space-3: "12px"
  space-4: "16px"
  space-5: "24px"
  space-6: "32px"
components:
  button:
    backgroundColor: "{colors.control}"
    textColor: "{colors.wall-text}"
    rounded: "{rounded.control}"
    padding: "0 16px"
    height: "34px"
  button-primary:
    backgroundColor: "{colors.wall-text}"
    textColor: "{colors.ink}"
    rounded: "{rounded.control}"
    padding: "0 16px"
    height: "34px"
  chip:
    backgroundColor: "{colors.bar}"
    textColor: "{colors.wall-text-muted}"
    rounded: "{rounded.chip}"
    padding: "0 16px"
    height: "30px"
  chip-on:
    backgroundColor: "{colors.wall-text}"
    textColor: "{colors.ink}"
    rounded: "{rounded.chip}"
  counter:
    backgroundColor: "{colors.bar}"
    textColor: "{colors.wall-text-muted}"
    padding: "8px 16px 12px"
  bid-sheet:
    backgroundColor: "{colors.sheet-paper}"
    textColor: "{colors.ink}"
    rounded: "{rounded.paper}"
  undo:
    backgroundColor: "transparent"
    textColor: "{colors.red-ink}"
    rounded: "{rounded.control}"
    padding: "0 12px"
    height: "28px"
  sticker:
    rounded: "{rounded.sticker}"
    size: "34px"
---

# Design System: tg-e621-favs

## Overview

**Creative North Star: "The Con Art Show Wall"**

The page is a convention art-show wall. A dark pegboard holds the run. Every checked message hangs on it as an off-white bid sheet with a push-pin at the top and a coloured dot sticker that names its outcome. The page replaces an admin table with status badges.

The page is an operating surface for one owner. A dark bar at the top holds the controls. Below it sit counters, a progress track, filter chips and the grid of sheets. The wall stays dark and quiet so the paper sheets and their stickers carry the information. Type is one system sans with tabular figures.

Each sheet hangs slightly crooked from its pin (a fixed tilt of up to 1.35deg and a drop of up to 6px, worked out from the message number so it never changes). Hovering or focusing a sheet straightens it and lifts it 6px with a deeper shadow (260ms, `--ease-out`). Other motion is limited to the stickers and to pictures that are still loading. A sticker presses onto its sheet when its outcome arrives, and an undone favorite's sticker peels to a grey ring. A picture that is still loading shows a small spinner in its place.

**Key Characteristics:**
- Dark pegboard ground with a regular hole pattern; paper sheets on top.
- Five sticker colours map five outcomes; two ring marks map two provisional states.
- One sans face, tabular figures, no display tier.
- Depth comes from paper lifted off the board, not from layered UI panels.

## Colors

A dark, neutral wall with paper sheets and four saturated sticker colours used only for outcomes.

### Primary
- **Sticker Red** (sticker-red): the favorited sticker, the dashed "to review" ring, and the Favorite button. Red means a favorite was made or can be made.
- **Bid-Pen Red** (red-ink): red used on paper: the Undo label, link hover and sheet errors. It is darker than Sticker Red so it stays legible on the sheet.

### Secondary
- **Sticker Blue** (sticker-blue): already in favorites. Also the text selection colour inside a sheet.
- **Sticker Yellow** (sticker-yellow): no match. Also the page's focus outline and text selection colour on the wall.
- **Sticker Grey** (sticker-grey): failed, the undone ring, and the idle status lamp.

### Neutral
- **Pegboard** (pegboard): page ground. **Peg Hole** (peg-hole) and **Hole Rim** (peg-hole-rim) draw the 24px hole grid.
- **Bar Black** (bar): top bar, counters, chips at rest, progress track.
- **Control Grey** (control) and **Control Edge** (control-edge): plain buttons and selects.
- **Wall Text** (wall-text) and **Wall Text Muted** (wall-text-muted): text on the wall. Wall Text is also the fill of selected chips, the selected segment and the dry-run Start button.
- **Sheet Paper** (sheet-paper), **Sheet Rule** (sheet-rule), **Ink** (ink), **Ink Muted** (ink-muted): the bid sheet, its faint blue ruled lines and its text.
- **Pin Grey** (pin): the push-pin at the top of each sheet.

### Named Rules
**The Sticker Code Rule.** Red is favorited, blue is already in favorites, ink black with a paper ring is Twitter only, yellow is no match, grey is failed. A dashed red ring is "to review": a match waiting for a Favorite or Skip choice. A grey ring is skipped, undone or kept in Telegram. These colours carry no other meaning on the wall.

**The Text Beside the Dot Rule.** A sticker colour never stands alone. Every sticker or dot sits next to its outcome written in words: the counter label, or the bold outcome line on the sheet.

## Typography

**Body Font:** system-ui (with sans-serif)

**Character:** One plain system sans across the page. Numbers use tabular figures so counts and progress do not jitter while a run updates.

### Hierarchy
- **Title** (700, 16px): the program name in the bar. The empty-wall heading uses 18px.
- **Figure** (700, 22px, tabular): counter totals. 15px on phones.
- **Body** (400, 14px, 1.4): controls, chips, status, banners.
- **Sheet line** (400, 13px, 24px line): text on a bid sheet. The 24px line height matches the ruled lines.
- **Label** (400, 12px): counter names, progress text, extra-image note, history note.

### Named Rules
**The Ruled Line Rule.** Text on a sheet sits on a 24px baseline that matches the ruled-line pattern. Do not change one without the other.

## Layout

Single column at full width. Top bar, then counters, progress, notice, filter chips, then the sheet grid. Side padding is 32px on desktop and 16px at 720px and below.

The grid uses auto-fill columns with a 280px minimum, 24px row gap and 18px column gap. That gives four sheets across at 1440px and one on a phone. Sheets have a 300px minimum height.

The grid shows one page of at most 100 sheets, with page buttons (‹, numbers, ›) above and below it. New sheets join at the bottom, so a tab opens on its last page, which is full; the first page holds what is left over. Sheets a check adds later fill new pages without moving the one shown. Favorited opens on its first page, latest favorite first.

Spacing uses a 4px-based scale (space-1 to space-6: 4, 8, 12, 16, 24, 32).

At 720px and below:
- The bar is not sticky. It scrolls away with the page.
- The status line takes its own full-width row.
- Counters lose their boxes and become an inline wrapped list of label and number pairs.

### Named Rules
**The One Tally Rule.** The counters are the only totals on the page. Filter chips carry no numbers.

## Elevation & Depth

The wall is flat. Paper is the only thing lifted off it. Sheets and the empty-wall note cast one soft shadow. Stickers and pins cast a smaller one. The bar, counters and chips are flat tonal steps of the dark ground.

### Shadow Vocabulary
- **Paper** (`box-shadow: 0 3px 8px rgba(0, 0, 0, 0.45)`): bid sheets and the empty-wall note.
- **Sticker** (`box-shadow: 0 1px 3px rgba(0, 0, 0, 0.35)`): solid stickers.
- **Pin** (`box-shadow: 0 1px 2px rgba(0, 0, 0, 0.5)`): the push-pin.

### Named Rules
**The Paper Lifts Rule.** Only physical things on the board (sheets, stickers, pins) cast shadows. Controls stay flat.

## Shapes

Paper has nearly square corners (3px). Images on a sheet have 2px corners. Controls use 6px. Filter chips are pills (16px). Stickers, pins, dots and the status lamp are circles. Empty and missing image slots use a dashed or solid hairline frame on the paper.

## Components

### Buttons
- **Shape:** gently rounded (6px), 34px tall, 16px side padding.
- **Plain:** Control Grey fill with a Control Edge border. Hover lightens both.
- **Primary (Start checking):** Wall Text fill with Ink text, weight 600. Red is kept for the Favorite button on the sheets, because Start never favorites.
- **Disabled:** 45% opacity.
- **Focus:** 2px Sticker Yellow outline, 2px offset, on every focusable element.

### Chips
- **Style:** Bar Black pills, 30px tall, muted text, no border.
- **State:** the selected chip is Wall Text with Ink text, weight 600. Chips for outcomes with zero results are hidden, except the selected one.
- **Sort:** a muted "Sort" label and a Bar Black pill select, 30px tall with a hairline border, pushed to the right of the chips beside the search.

### Counters
- **Desktop:** Bar Black boxes, minimum 140px wide. A 12px muted label with a 10px dot, then the figure. The SauceNAO quota sits at the right end.
- **Phone:** no box. Label and number on one line, wrapped with the other counters.

### Bid Sheet (signature)
- **Paper:** Sheet Paper with 3px corners and the Paper shadow. A 10px Pin Grey push-pin sits centred on the top edge.
- **Content:** your image, an arrow, the e621 match. Below, ruled lines carry the message number and date, source, outcome in bold, and how it matched. The choice buttons sit right under the pictures, so they keep the same place on every card in a column: Favorite (or "Favorite on FA" for a Fur Affinity match) and Skip on a card to review, Favorite on a skipped or undone card, Undo on a favorited one. The footer holds "Open on e621", a small **Wrong match** pen button (**Right match after all** once pressed), and a small **Keep** pen button (22px tall, 12px text), or **Put back** on a kept card, which shows no choice buttons. The footer wraps when they don't fit. Wrong match lives in the footer, not with the choices, so Favorite and Skip keep their place; in the large view it sits with the choices and opens the next card. A match you called not your picture says so in a ruled line: "Not your picture: the message stays in Telegram". A match below the automatic rule's similarity that is in your favorites asks instead, in a ruled line ("In your favorites, but is it your picture? The message stays in Telegram until you say"), with full-size **Same picture** and **Not the same picture** buttons in place of Add and Skip, since that answer is what the card waits for. Choice errors float at the bottom of the window and never push the sheets.
- **Choice buttons** (`.pen`): 28px tall, hairline border, ink label on paper. Favorite is filled Sticker Red with a white label. Undo uses a Bid-Pen Red label.

### Twitter tab
- A bar above the grid: "N of M picked", **Select all**, **Deselect all**, **Leave out look-alikes (N)** when some sheets look like an older message's, and **Download N as zip** (primary, pushed to the right).
- Clicking a sheet's paper leaves it out: 45% opacity and greyscale, back in full colour while pointed at or focused, plus the line "Left out of the download". The footer's **Leave out** / **Put back** pen button does the same from the keyboard.
- A duplicate of the same file can't be picked: it has no Leave out button, and its duplicate line ends with "Not downloaded again".

### Duplicate line
- On a sheet whose picture an older message holds, a line in Bid-Pen Red: a 44px square of the older picture (cover, 1px hairline #c8c2b4), then "Same file as #N" or "Looks like #N: it may be another version", and a **Compare** text button. It spans two ruled lines.
- The number is a text button (`button.link`): no fill or border, weight 600, underlined 3px below, Ink on hover. It opens that message's sheet.
- The small picture is a bare button too (zoom-in cursor, its hairline turns Bid-Pen Red on hover). It and Compare open the comparison: the viewer's dark dialog with, on top, "**Same file.** …this copy can go" or "**They only look alike.** …" with what each button does (that heading in a light red, #ff8a7a), or "**The same picture, as you said.**" once you called it the same, the two pictures side by side ("This card · message #X" and "The older message #N", zoom as in the viewer; for a video or GIF both play, in step, with controls), and under them **Delete #X from Telegram** (light red label, red border on hover), with **Not now** for the same file or **They are different** and **They are the same** for a look-alike: the first unlinks the two cards for good, the second makes the copy go with the older card (its line then says "Same picture as #N (you checked): it goes with that card"). Once the duplicate is deleted there is nothing left to choose: Compare is gone and the small picture is no button.
- **Deleted message:** any sheet whose message left Telegram says **Deleted from Telegram** in bold, right under its number and date.
- **Find the right version:** a red-ink pen button beside the choices of a sheet whose e621 match you called wrong (it has no Add or Skip then). It opens the same dark dialog: your picture first, then every version e621 links to the post, the one called wrong too (its caption ends with "· the match found"), each with **This one** under it. The large view shows the same button beside its choices, and opens the dialog by itself after its own Wrong match. While e621 answers, the top line says it is asking; with no other version, it says the message stays. Under the top line, "None of these:" with **Keep in Telegram** and **Delete from Telegram** (light red, like the comparison's delete), which asks first.
- **Copies (N):** a pen button in the footer of a sheet that stands for several messages. It opens the viewer's dark dialog with all of them side by side (the sheet's own first, "#N · this card", then "#N · same file" or "looks alike"), zoom as in the viewer, and under each one still in Telegram a **Not the same picture** button that takes it out of the sheet.
- The footer gets a **Delete from Telegram** pen button with a Bid-Pen Red label, which turns its border red on hover, like Undo. It asks before deleting. A video or GIF that only looks like another gets no such button.

### Sticker (signature)
- **Solid stickers** (favorited, already, Twitter only, no match, failed): 34px circles that overhang the sheet's top-right corner by 9px. The Twitter-only sticker is Ink with a 3px Sheet Paper ring, so its edge shows on the dark wall.
- **Video fit line:** on a video or GIF's sheet, a ruled line under how it matched: "✓ Same length (0:08) · ✓ same shape", in ink and semibold when both hold, in Bid-Pen Red when one fails ("✗ Lasts 0:12, yours 0:08"), or "✗ e621's post is a still picture, not a video". The ✓ and ✗ carry the meaning; the colour only helps.
- **Undo toast:** a delete from Telegram floats at the bottom centre for 3 seconds as "Deleting #N from Telegram in 3 s" with an **Undo** button, in the toolbar's dark bar colour with a hairline border, since it is no error.
- **Ring marks** (to review: 3px dashed red; skipped, kept or undone: 3px solid grey): pen marks, so they stay inside the paper, 6px from the corner, with a 2px paper-coloured outline.
- **Press:** a sticker presses on (scale 1.5 and -14deg to rest, 380ms, overshoot easing `--ease-press`) only when an outcome arrives after page load. Each message and outcome pair presses once per tab, so filtering, "Show older" or "Show more" does not replay it.
- **Peel:** on a fresh undo the mark turns from a red, rotated ring to the grey ring (380ms, `--ease-out`).
- **Viewer text:** under the pictures, the message's own text in 14px and its links as a list, each opening in a new tab. At most 8 lines tall, so the pictures stay large; a longer text scrolls. Nothing shows for a message without text or one deleted from Telegram, and a muted line says so when Telegram doesn't send it.
- **Viewer zoom:** in the larger view, a double-click magnifies both pictures 3x around the pointer, and a second one resets them. Ctrl + wheel or a touchpad pinch zooms between 1x and 8x. Moving the pointer looks around the magnified pictures, and both always show the same spot.
- **Viewer controls:** the card's choice buttons sit centred under the pictures, drawn light on the dark viewer, with Favorite still red. A favorite or skip there opens the next card; an undo stays. Narrow ‹ and › buttons sit at the middle of the left and right edges, each shown only when there is a card that way.
- **Reduced motion:** press and peel are off, a hovered sheet straightens without moving, the progress bar does not animate, and a loading picture shows a still dot instead of the spinner.

### Loading picture
A picture stays hidden until it has loaded, so the browser's broken-image icon and alt text never show. In its place sits a box in the picture background (#e2ddd2) with a 20px spinner at the centre: a 2px ring (#c9c3b6) whose top quarter is Ink Muted, turning once every 800ms. The spinner stays while a failed picture waits for its retry. When no picture loads, the box says why.

### Status lamp
An 8px circle in the bar. Grey when stopped. Green (#6fc58a) with a soft halo while running. The status text beside it always states the mode.

## Do's and Don'ts

### Do:
- **Do** show every outcome as a sticker on a sheet plus its name in words.
- **Do** keep the five sticker colours for outcomes only.
- **Do** keep ring marks inside the paper and let only solid stickers overhang.
- **Do** press a sticker only for an outcome that arrives while the page is open, once per message and outcome.
- **Do** use tabular figures for every count.
- **Do** keep totals in the counters only.

### Don't:
- **Don't** use status badges or table rows for results. Results hang as sheets.
- **Don't** put counts on filter chips.
- **Don't** replay sticker motion on filter changes, pagination or page load.
- **Don't** add shadows to bar, counters, chips or buttons.
- **Don't** make the bar sticky on phones.
