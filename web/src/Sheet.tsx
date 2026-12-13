import { memo, useEffect, useState, type CSSProperties } from "react";
import blueskyIcon from "./icons/bluesky.svg";
import e621Icon from "./icons/e621.svg";
import faIcon from "./icons/furaffinity.svg";
import xIcon from "./icons/x.svg";
import { unconfirmed, type Choice, type Copy, type Match, type Outcome, type Row } from "./api";
import LikeButton from "./LikeButton";
import { Picture, picturesOf, Slot, tweetPicture } from "./Pictures";
import Lines, { outcomeLabel } from "./SheetLines";
import { foundOf, onFa, pageOf, place, siteName, type Found } from "./sites";
import Viewer, { Compare, largePictures } from "./Viewer";

const siteIcons: Record<string, string> = { e621: e621Icon, "Fur Affinity": faIcon, Twitter: xIcon, Bluesky: blueskyIcon };

/** A link to the post on its site, drawn as a button with the site's icon. */
function SiteLink({ href, site }: { href: string; site: string }) {
  return (
    <a className="site-link" href={href} target="_blank" rel="noreferrer">
      <span className="site-icon" style={{ maskImage: `url("${siteIcons[site]}")` }} aria-hidden="true" />
      Open on {site}
    </a>
  );
}

// Stickers already pressed in this tab, so a filter switch or "Show more" does not replay them.
const pressed = new Set<string>();

function Sticker({ stamp, kind, fresh }: { stamp: string; kind: Outcome; fresh: boolean }) {
  const [press] = useState(() => fresh && !pressed.has(stamp));
  useEffect(() => {
    pressed.add(stamp);
  }, [stamp]);
  return <span className={`sticker sticker-${kind}${press ? " sticker-press" : ""}`} aria-hidden="true" />;
}

/** The right half of the picture pair: what the card found, or why there is nothing. */
function FoundSlot({ matches, main, tweet }: Found) {
  if (main) return <Picture pics={picturesOf(main, matches)} alt={`${siteName(main)} post ${main.post}`} />;
  if (tweet?.thumb) return <Picture pics={[tweetPicture(tweet)]} alt={`The copy on ${place(tweet)}`} />;
  return <Slot><span className="pic pic-empty">{tweet ? `On ${place(tweet)}` : "No match"}</span></Slot>;
}

/** The person's picture next to what it found; a click shows both larger. */
function Pair({ row, found, onOpen }: { row: Row; found: Found; onOpen: () => void }) {
  const mine = row.images[0];
  return (
    <button
      className="pics"
      onClick={onOpen}
      disabled={!mine && !found.main}
      aria-label={`Show the pictures of message ${row.message} larger`}
      data-large={JSON.stringify(largePictures(mine, found.matches[0], found.matches))}
    >
      {mine ? (
        <Picture pics={[{ src: mine, from: row.liked_on ? "Likes" : "Telegram" }]} alt={`Your image from message ${row.message}`} />
      ) : (
        <Slot><span className="pic pic-empty">{row.source?.endsWith(" link") ? "Link only" : "No image"}</span></Slot>
      )}
      <svg className="arrow" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M2 8h11M9 4l4 4-4 4" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
      <FoundSlot {...found} />
    </button>
  );
}

type OnChoose = (message: number, post: string, site: Match["site"], action: Choice) => void;
type OnWrong = (message: number, post: string, site: Match["site"], wrong: boolean) => void;

const choicesFor: Partial<Record<Outcome, Choice[]>> = {
  would_favorite: ["favorite", "skip"],
  skipped: ["favorite"],
  undone: ["favorite"],
  favorited: ["undo"],
};

/** The choices a match offers. A Fur Affinity favorite made on the site by hand is recorded with one click, without
 * opening anything. */
function choicesOf(m: Match): Choice[] {
  const state = m.state ?? "would_favorite";
  return [...(choicesFor[state] ?? []), ...(onFa(m) && state === "would_favorite" ? ["done" as const] : [])];
}

/** What a choice button says, naming its site, and the longer explanation shown on hover. */
function choiceText(action: Choice, m: Match, sameSite: boolean): { label: string; title: string } {
  const site = onFa(m) ? "FA" : "e621";
  const which = sameSite ? ` #${m.post}` : "";
  const texts: Record<Choice, { label: string; title: string }> = {
    favorite: onFa(m)
      ? { label: `Favorite on FA${which} ↗`, title: "Opens the Fur Affinity window and adds this submission to your FA favorites" }
      : { label: `Favorite on e621${which}`, title: "Adds this post to your e621 favorites" },
    skip: { label: `Skip ${site}${which}`, title: `Leaves this ${site} match out: it is never favorited, and the message is deleted from Telegram like a favorited one` },
    undo: { label: `Undo ${site} favorite${which}`, title: `Removes it from your ${site} favorites. A deleted message does not come back` },
    done: { label: `Did it on FA${which}`, title: "Records it as already in your FA favorites without opening anything, after you pressed +Fav on the site yourself" },
  };
  return texts[action];
}

/** "Not my picture" on a match, or "My picture after all" on one you said isn't. A match in your favorites that may be
 * another version asks with Add and Skip instead (see Choices). */
function WrongButton({ message, m, several, inViewer, small, onWrong }: {
  message: number;
  m: Match;
  several: boolean;
  inViewer: boolean;
  /** In the card's footer, small like Keep. */
  small: boolean;
  onWrong: OnWrong;
}) {
  const which = several ? ` #${m.post}` : "";
  const size = small ? " pen-keep" : "";
  const notMine = (
    <button className={`pen pen-wrong${size}`}
            title="The post isn't your picture: it stops waiting, the message stays in Telegram, and you can still favorite the post if you like it"
            data-next={inViewer ? "" : undefined} onClick={() => onWrong(message, m.post, m.site, true)}>
      Not my picture{which}
    </button>
  );
  return m.wrong ? (
    <button className={`pen pen-wrong${size}`} title="It is your picture after all: the match counts again"
            onClick={() => onWrong(message, m.post, m.site, false)}>
      My picture after all{which}
    </button>
  ) : notMine;
}

/** One line of a menu on a card. */
interface Entry {
  key: string;
  label: string;
  title: string;
  disabled?: boolean;
  /** In the large view, choosing it also opens the next card. */
  next: boolean;
  run: () => void;
}

/** A button that opens a small list of entries above it; choosing one, Escape or clicking elsewhere closes it. */
function Menu({ name, label, entries }: { name: string; label?: string; entries: Entry[] }) {
  const [open, setOpen] = useState(false);
  return (
    <span className="other" role="presentation"
          onBlur={(event) => !event.currentTarget.contains(event.relatedTarget) && setOpen(false)}
          onKeyDown={(event) => event.key === "Escape" && setOpen(false)}>
      <button className="pen pen-other" aria-label={label} aria-expanded={open} aria-haspopup="true"
              onClick={() => setOpen(!open)}>
        {name}
      </button>
      {open && (
        <span className="other-menu" role="presentation" onClick={() => setOpen(false)}>
          {entries.map((entry) => (
            <button key={entry.key} className="pen" disabled={entry.disabled} title={entry.title}
                    data-next={entry.next ? "" : undefined} onClick={entry.run}>
              {entry.label}
            </button>
          ))}
        </span>
      )}
    </span>
  );
}

/** What a card asks. Add favorites the likeliest match on each site (e621 and Fur Affinity); Skip leaves the picture
 * out; Other lists the near-identical variants, to add one of them instead; "…" holds the rest (undo, "did it on FA"
 * when the Fur Affinity window fails, one site's skip, "not my picture"). On a match already in your favorites that may
 * be another version, Add says "my picture" and Skip "not my picture". */
function Choices({ message, matches, faPending, onChoose, onWrong, inViewer = false }: {
  message: number;
  matches: Match[];
  faPending: boolean;
  onChoose: OnChoose;
  onWrong?: OnWrong;
  /** In the large view, a favorite or skip also opens the next card there. */
  inViewer?: boolean;
}) {
  const asks = (m: Match) => Boolean(onWrong) && unconfirmed(m);
  const offers = (m: Match, action: Choice) => choicesOf(m).includes(action);
  const blocked = (m: Match) => faPending && onFa(m);
  const targets = matches.filter((m, index) => (asks(m) || offers(m, "favorite"))
    && matches.findIndex((other) => (asks(other) || offers(other, "favorite")) && onFa(other) === onFa(m)) === index);
  const skippable = matches.filter((m) => asks(m) || offers(m, "skip"));
  const variants = matches.filter((m) => offers(m, "favorite") && !asks(m) && !targets.includes(m));
  const site = (m: Match) => (onFa(m) ? "FA" : "e621");

  const add = () => targets.filter((m) => !blocked(m)).forEach((m) => {
    if (asks(m)) onWrong!(message, m.post, m.site, false);
    else onChoose(message, m.post, m.site, "favorite");
  });
  const skipOne = (m: Match) => (asks(m) ? onWrong!(message, m.post, m.site, true) : onChoose(message, m.post, m.site, "skip"));

  const others: Entry[] = variants.map((m) => ({
    key: `${m.site ?? "e621"}-${m.post}-variant`, next: inViewer, disabled: blocked(m),
    label: `Add ${site(m)} #${m.post}${m.score == null ? "" : ` · ${Math.round(m.score * 100)}% similar`}`,
    title: `Another post that looks like it: adds it to your ${site(m)} favorites instead`,
    run: () => onChoose(message, m.post, m.site, "favorite"),
  }));
  const more: Entry[] = matches.flatMap((m) => {
    const entries: Entry[] = choicesOf(m).filter((action) => action === "undo" || action === "done").map((action) => {
      const { label, title } = choiceText(action, m, matches.filter((other) => onFa(other) === onFa(m)).length > 1);
      return { key: `${m.post}-${action}`, label, title, next: inViewer && action !== "undo",
               run: () => onChoose(message, m.post, m.site, action) };
    });
    if (skippable.length > 1 && skippable.includes(m) && !asks(m)) {
      entries.push({ key: `${m.post}-skip`, label: `Skip ${site(m)} #${m.post}`, next: inViewer,
                     title: `Leaves only this ${site(m)} match out`, run: () => skipOne(m) });
    }
    if (onWrong && inViewer && m.state !== "gone" && !asks(m)) {
      entries.push({
        key: `${m.post}-wrong`, next: true, label: m.wrong ? `My picture after all #${m.post}` : `Not my picture #${m.post}`,
        title: m.wrong ? "It is your picture after all: the match counts again"
          : "The post isn't your picture: it stops waiting, the message stays in Telegram, and you can still favorite the post if you like it",
        run: () => onWrong(message, m.post, m.site, Boolean(!m.wrong)),
      });
    }
    return entries;
  });
  const names = targets.map((m) => `${asks(m) ? "keeps" : "favorites"} ${site(m)} #${m.post}`).join(", ");

  return (
    <span className="choices">
      {targets.length > 0 && (
        <button className="pen pen-favorite" disabled={targets.every(blocked)} data-next={inViewer ? "" : undefined}
                title={`The likeliest match on each site: ${names}`} onClick={add}>
          Add
        </button>
      )}
      {skippable.length > 0 && (
        <button className="pen pen-skip" data-next={inViewer ? "" : undefined}
                title="Leaves this picture out: nothing is favorited and the message is handled like a favorited one"
                onClick={() => skippable.forEach(skipOne)}>
          Skip
        </button>
      )}
      {others.length > 0 && <Menu name="Other" entries={others} />}
      {more.length > 0 && <Menu name="…" label="More options" entries={more} />}
    </span>
  );
}

/** Keep, or Put back on a kept card: small, under the card, since it is used now and then. */
function KeepButton({ row, onKeep }: { row: Row; onKeep: (message: number, kept: boolean) => void }) {
  return row.kept ? (
    <button className="pen pen-keep" title="Puts the card back where it was" onClick={() => onKeep(row.message, false)}>
      Put back
    </button>
  ) : (
    <button className="pen pen-keep" title="Never deletes this message from Telegram, and stops asking about it"
            onClick={() => onKeep(row.message, true)}>
      Keep
    </button>
  );
}

/** A video or GIF: only one frame of it is kept when its message is deleted. */
const isMoving = (row: Row) => row.source === "video" || row.source === "gif";

/** The duplicate a card may still delete from Telegram, if any. Only a frame of a video is kept, so a video that
 * merely looks like another isn't offered for deleting. */
function deletable(row: Row) {
  return row.deleted || row.kept || (isMoving(row) && !row.duplicate?.same) ? undefined : row.duplicate;
}

function Foot({ row, found: { main, tweet, matches }, leftOut, picking, onToggle, onDelete, onKeep, onWrong, onLike }: {
  row: Row;
  found: Found;
  leftOut: boolean;
  picking: boolean;
  onToggle?: (message: number) => void;
  onDelete?: (message: number, original: number, same: boolean) => void;
  onKeep?: (message: number, kept: boolean) => void;
  onWrong?: OnWrong;
  onLike?: (message: number, url: string, liked: boolean) => void;
}) {
  const duplicate = deletable(row);
  return (
    <footer className="foot">
      {main ? (
        <SiteLink href={pageOf(main)} site={siteName(main)} />
      ) : tweet ? (
        <SiteLink href={tweet.url} site={place(tweet)} />
      ) : (
        <span />
      )}
      {duplicate && onDelete && (
        <button className="pen pen-delete" title="Deletes this message from Telegram; the card keeps a copy of the picture"
                onClick={() => onDelete(row.message, duplicate.of, duplicate.same)}>
          Delete from Telegram
        </button>
      )}
      {onWrong && !picking && !row.deleted && !row.kept && matches.filter((m) => m.state !== "gone" && !unconfirmed(m)).map((m) => (
        <WrongButton key={`${m.site ?? "e621"}-${m.post}-wrong`} message={row.message} m={m}
                     several={matches.length > 1} inViewer={false} small onWrong={onWrong} />
      ))}
      {onLike && tweet && !picking && <LikeButton message={row.message} tweet={tweet} onLike={onLike} />}
      {onKeep && !picking && !row.deleted && !row.liked_on && <KeepButton row={row} onKeep={onKeep} />}
      {onToggle && (
        <button className="pen" onClick={() => onToggle(row.message)}>
          {picking ? (leftOut ? "Pick" : "Unpick") : leftOut ? "Put back" : "Leave out"}
        </button>
      )}
    </footer>
  );
}

/** The viewer of a card, with the card's choices. A saved video plays, unless it was deleted from Telegram. A
 * favorite or skip there opens the next card, so the cards can be gone through without leaving the large view. */
function CardViewer({ row, matches, faPending, onChoose, onWrong, onClose }: {
  row: Row;
  matches: Match[];
  faPending: boolean;
  onChoose: OnChoose;
  onWrong?: OnWrong;
  onClose: () => void;
}) {
  const moving = isMoving(row);
  return (
    <Viewer
      mine={row.images[0]}
      match={matches[0]}
      matches={matches}
      video={moving && !row.deleted ? row.message : undefined}
      gone={moving && row.deleted}
      message={row.message}
      actions={row.kept ? undefined : <Choices message={row.message} matches={matches} faPending={faPending}
                                              onChoose={onChoose} onWrong={onWrong} inViewer />}
      onClose={onClose}
    />
  );
}

interface Props {
  row: Row;
  baseline: number;
  onChoose: OnChoose;
  faPending?: boolean;
  /** Given in the tabs that download as a zip: clicking the sheet's paper, or its footer button, leaves it out of the download. */
  onToggle?: (message: number) => void;
  leftOut?: boolean;
  /** "favorite": the click picks the card's Fur Affinity post to favorite instead, and an unpicked card is left out. */
  pickFor?: "download" | "favorite";
  /** Other messages that found the same post, and whether their picture is this one's; this card stands for them,
   * and a choice applies to all. */
  alsoIn?: Copy[];
  /** Shows the card of another message, such as the one a duplicate copies. */
  onFind?: (message: number) => void;
  /** Deletes a duplicate from Telegram, after asking. */
  onDelete?: (message: number, original: number, same: boolean) => void;
  /** Says a look-alike is another picture: the two cards are no longer linked. */
  onDifferent?: (message: number) => void;
  /** Says a look-alike is the same picture: it goes from Telegram with the older card. */
  onSame?: (message: number) => void;
  /** Keeps the card's message in Telegram (true), or puts the card back (false). */
  onKeep?: (message: number, kept: boolean) => void;
  /** Says a match isn't the message's picture (true), or is after all (false). */
  onWrong?: OnWrong;
  /** Likes (true) or unlikes (false) a Bluesky post the card found. */
  onLike?: (message: number, url: string, liked: boolean) => void;
}

/** A fixed tilt and drop per message, so a sheet hangs the same way after filtering or reloading. */
function hang(message: number): CSSProperties {
  return { "--tilt": `${(((message * 37) % 7) - 3) * 0.45}deg`, "--drop": `${(((message * 53) % 5) - 2) * 3}px` } as CSSProperties;
}

/** The sheet's paper: its outcome, whether it is left out of the download, and in a zip tab, a click on it (not on
 * its buttons and links) that leaves it out or puts it back. */
function paper(row: Row, leftOut: boolean, picking: boolean, onToggle?: (message: number) => void) {
  const toggle = onToggle && ((event: { target: EventTarget }) => {
    if (!(event.target as Element).closest("button, a, dialog")) onToggle(row.message);
  });
  return {
    className: `sheet sheet-${row.outcome}${onToggle ? " sheet-pickable" : ""}${leftOut ? " sheet-left-out" : ""}`,
    "aria-label": `Message ${row.message}: ${outcomeLabel[row.outcome]}${
      picking ? (leftOut ? ", not picked" : ", picked to favorite on FA") : leftOut ? ", left out of the download" : ""}`,
    style: hang(row.message),
    onClick: toggle,
  };
}

function ExtraImages({ count }: { count: number }) {
  if (count <= 1) return null;
  return <p className="extra">+{count - 1} more image{count > 2 ? "s" : ""}</p>;
}

function Sheet({ row, baseline, onChoose, faPending = false, onToggle, leftOut = false,
                pickFor = "download", alsoIn = [], onFind, onDelete, onKeep, onDifferent, onSame, onWrong, onLike }: Props) {
  const picking = pickFor === "favorite";
  const [viewing, setViewing] = useState(false);
  const [comparing, setComparing] = useState(false);
  const found = foundOf(row);
  const duplicate = deletable(row);
  const sticker = row.outcome;

  return (
    <article {...paper(row, leftOut, picking, onToggle)}>
      <Sticker key={sticker} stamp={`${row.message}-${sticker}`} kind={sticker} fresh={row.seq > baseline} />
      <Pair row={row} found={found} onOpen={() => setViewing(true)} />
      {!row.kept && <Choices message={row.message} matches={found.matches} faPending={faPending} onChoose={onChoose}
                             onWrong={row.deleted || picking ? undefined : onWrong} />}
      {viewing && <CardViewer row={row} matches={found.matches} faPending={faPending} onChoose={onChoose}
                              onWrong={row.deleted ? undefined : onWrong} onClose={() => setViewing(false)} />}
      <ExtraImages count={row.images.length} />
      {comparing && row.duplicate && (
        <Compare
          mine={row.images[0]}
          message={row.message}
          original={row.duplicate.of}
          same={row.duplicate.same}
          checked={row.duplicate.checked}
          moving={isMoving(row)}
          onDelete={duplicate && onDelete && (() => onDelete(row.message, duplicate.of, duplicate.same))}
          onDifferent={!row.duplicate.same && !row.deleted && onDifferent ? () => onDifferent(row.message) : undefined}
          onSame={!row.duplicate.same && !row.deleted && !isMoving(row) && onSame ? () => onSame(row.message) : undefined}
          onClose={() => setComparing(false)}
        />
      )}
      <Lines row={row} found={found} alsoIn={alsoIn} leftOut={leftOut} picking={picking} onFind={onFind}
             onCompare={row.images.length ? () => setComparing(true) : undefined} />
      <Foot row={row} found={found} leftOut={leftOut} picking={picking} onToggle={onToggle} onDelete={onDelete}
            onKeep={onKeep} onWrong={onWrong} onLike={onLike} />
    </article>
  );
}

const sameCopies = (a: Copy[] = [], b: Copy[] = []) =>
  a.length === b.length && a.every((copy, i) => copy.message === b[i].message && copy.note === b[i].note);

/** Whether a card would look the same with `next`: the wall asks the program every second and a half, and only the
 * cards that changed are drawn again. `alsoIn` is made anew each time, so it is compared by what it holds. */
export function sameProps(previous: Props, next: Props) {
  const keys = new Set([...Object.keys(previous), ...Object.keys(next)] as (keyof Props)[]);
  return [...keys].every((key) =>
    key === "alsoIn" ? sameCopies(previous.alsoIn, next.alsoIn) : Object.is(previous[key], next[key]));
}

export default memo(Sheet, sameProps);
