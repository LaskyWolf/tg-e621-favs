import { memo, useState, type CSSProperties, type ReactNode } from "react";
import blueskyIcon from "./icons/bluesky.svg";
import e621Icon from "./icons/e621.svg";
import faIcon from "./icons/furaffinity.svg";
import xIcon from "./icons/x.svg";
import type { Copy, Match, Row } from "./api";
import LikeButton from "./LikeButton";
import { Picture, picturesOf, Slot, tweetPicture } from "./Pictures";
import Lines, { outcomeLabel } from "./SheetLines";
import Choices, { type OnChoose, type OnWrong } from "./SheetChoices";
import { foundOf, pageOf, place, siteName, type Found } from "./sites";
import Viewer, { Compare, Copies, largePictures, Versions } from "./Viewer";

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

/** Where the card found the picture, as a link to that site. */
function FoundLink({ main, tweet }: Found) {
  if (main) return <SiteLink href={pageOf(main)} site={siteName(main)} />;
  if (tweet) return <SiteLink href={tweet.url} site={place(tweet)} />;
  return <span />;
}

function DeleteButton({ row, onDelete }: { row: Row; onDelete?: (message: number, original: number, same: boolean) => void }) {
  const duplicate = deletable(row);
  if (!duplicate || !onDelete) return null;
  return (
    <button className="pen pen-delete" title="Deletes this message from Telegram; the card keeps a copy of the picture"
            onClick={() => onDelete(row.message, duplicate.of, duplicate.same)}>
      Delete from Telegram
    </button>
  );
}

/** Like and Keep, shown while the card isn't being picked. */
function CardActions({ row, tweet, onKeep, onLike }: {
  row: Row;
  tweet: Found["tweet"];
  onKeep?: (message: number, kept: boolean) => void;
  onLike?: (message: number, url: string, liked: boolean) => void;
}) {
  return (
    <>
      {onLike && tweet && <LikeButton message={row.message} tweet={tweet} onLike={onLike} />}
      {onKeep && !row.deleted && !row.liked_on && <KeepButton row={row} onKeep={onKeep} />}
    </>
  );
}

/** The label and the explanation of the footer's toggle: [picked or in the zip, left out]. */
const toggleLabels = {
  pick: [["Unpick", "Takes this card out of the ones Favorite on FA opens"],
         ["Pick", "Adds this card to the ones Favorite on FA opens in your browser"]],
  download: [["Leave out", "Leaves this picture out of the zip download. Nothing else changes"],
             ["Put back", "Puts this picture back in the zip download"]],
};

function Foot({ row, found, leftOut, picking, onToggle, onDelete, onKeep, onLike, children }: {
  row: Row;
  found: Found;
  leftOut: boolean;
  picking: boolean;
  onToggle?: (message: number) => void;
  onDelete?: (message: number, original: number, same: boolean) => void;
  onKeep?: (message: number, kept: boolean) => void;
  onLike?: (message: number, url: string, liked: boolean) => void;
  children?: ReactNode;
}) {
  return (
    <footer className="foot">
      <FoundLink {...found} />
      <DeleteButton row={row} onDelete={onDelete} />
      {children}
      {!picking && <CardActions row={row} tweet={found.tweet} onKeep={onKeep} onLike={onLike} />}
      {onToggle && (
        <button className="pen" title={toggleLabels[picking ? "pick" : "download"][Number(leftOut)][1]}
                onClick={() => onToggle(row.message)}>
          {toggleLabels[picking ? "pick" : "download"][Number(leftOut)][0]}
        </button>
      )}
    </footer>
  );
}

/** The viewer of a card, with the card's choices. A saved video plays, unless it was deleted from Telegram. A
 * favorite or skip there opens the next card, so the cards can be gone through without leaving the large view.
 * Wrong match stays on the card and, once the program has it, shows the other e621 versions to pick from. */
function CardViewer({ row, matches, faPending, onChoose, onWrong, onPickVersion, onKeep, onDeleteUnmatched, onClose }: {
  row: Row;
  matches: Match[];
  faPending: boolean;
  onChoose: OnChoose;
  onWrong?: OnWrong;
  onPickVersion?: Props["onPickVersion"];
  onKeep?: Props["onKeep"];
  onDeleteUnmatched?: Props["onDeleteUnmatched"];
  onClose: () => void;
}) {
  const moving = isMoving(row);
  const main = matches[0];
  const versionsOf = main?.wrong && !main.site && !row.deleted && onPickVersion ? main.post : null;
  // the post you just called wrong here, until the card says so
  const [asked, setAsked] = useState<string | null>(null);
  const [opened, setOpened] = useState(false);
  const showing = opened || (asked !== null && asked === versionsOf);
  const setShowing = (open: boolean) => {
    setOpened(open);
    setAsked(null);
  };
  const wrong: OnWrong | undefined = onWrong && ((message, post, site, isWrong) => {
    onWrong(message, post, site, isWrong);
    if (isWrong && !site && onPickVersion) setAsked(post);
  });
  const actions = (
    <>
      <Choices message={row.message} matches={matches} faPending={faPending} onChoose={onChoose} onWrong={wrong} inViewer />
      {versionsOf && (
        <button className="pen pen-favorite" title={`Shows the other versions of e621 #${versionsOf}, to pick the one that is your picture`}
                onClick={() => setShowing(true)}>
          Find the right version
        </button>
      )}
    </>
  );
  return (
    <>
      <Viewer
        mine={row.images[0]}
        match={main}
        matches={matches}
        video={moving && !row.deleted ? row.message : undefined}
        gone={moving && row.deleted}
        message={row.message}
        actions={row.kept ? undefined : actions}
        onClose={onClose}
      />
      {showing && versionsOf && onPickVersion && (
        <Versions mine={row.images[0]} message={row.message} post={versionsOf} onClose={() => setShowing(false)}
                  onPick={(post) => onPickVersion(row.message, post)}
                  onKeep={onKeep && (() => onKeep(row.message, true))}
                  onDelete={onDeleteUnmatched && (() => onDeleteUnmatched(row.message))} />
      )}
    </>
  );
}

interface Props {
  row: Row;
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
  /** Takes one copy out of the card: it isn't the same picture, so it stays in Telegram with a card of its own. */
  onTakeOut?: (message: number, post: string, site: Match["site"]) => void;
  /** Makes another e621 version of the post the card's match, and favorites it. */
  onPickVersion?: (message: number, post: string) => void;
  /** Deletes the card's messages from Telegram with nothing favorited, when no version is your picture. */
  onDeleteUnmatched?: (message: number) => void;
}

/** A fixed tilt and drop per message, so a sheet hangs the same way after filtering or reloading. */
function hang(message: number): CSSProperties {
  // A multiplicative hash spreads neighbouring messages apart, so the wall shows no repeating pattern.
  const spread = (Math.imul(message, 0x9e3779b1) >>> 0) / 2 ** 32;
  const tilt = (spread * 6 - 3).toFixed(2);
  return { "--tilt": `${tilt}deg`, "--drop": `${(((message * 53) % 5) - 2) * 3}px` } as CSSProperties;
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

/** The card next to the one it copies, to delete it, or say whether it is the same picture. */
function CardCompare({ row, onDelete, onDifferent, onSame, onClose }: Pick<Props, "row" | "onDelete" | "onDifferent" | "onSame"> & {
  onClose: () => void;
}) {
  const { duplicate } = row;
  if (!duplicate) return null;
  const deletes = deletable(row);
  const asks = !duplicate.same && !row.deleted;
  const ask = (on: unknown, run?: (message: number) => void) => (on && run ? () => run(row.message) : undefined);
  return (
    <Compare
      mine={row.images[0]}
      message={row.message}
      original={duplicate.of}
      same={duplicate.same}
      checked={duplicate.checked}
      moving={isMoving(row)}
      onDelete={deletes && onDelete && (() => onDelete(row.message, deletes.of, deletes.same))}
      onDifferent={ask(asks, onDifferent)}
      onSame={ask(asks && !isMoving(row), onSame)}
      onClose={onClose}
    />
  );
}

/** On a card whose e621 match you called wrong: the other versions e621 links to that post, to pick the right one. */
function VersionsButton({ row, found, onPickVersion, onKeep, onDeleteUnmatched }: {
  row: Row;
  found: Found;
  onPickVersion?: Props["onPickVersion"];
  onKeep?: Props["onKeep"];
  onDeleteUnmatched?: Props["onDeleteUnmatched"];
}) {
  const [open, setOpen] = useState(false);
  const main = found.matches[0];
  if (!main?.wrong || main.site || row.deleted || !onPickVersion) return null;
  return (
    <>
      <button className="pen pen-favorite" title={`Shows the other versions of e621 #${main.post}, to pick the one that is your picture`}
              onClick={() => setOpen(true)}>
        Find the right version
      </button>
      {open && <Versions mine={row.images[0]} message={row.message} post={main.post} onClose={() => setOpen(false)}
                         onPick={(post) => onPickVersion(row.message, post)}
                         onKeep={onKeep && (() => onKeep(row.message, true))}
                         onDelete={onDeleteUnmatched && (() => onDeleteUnmatched(row.message))} />}
    </>
  );
}

/** The Copies button: every message of the card side by side, to take out one that isn't the same picture. */
function CopiesButton({ row, found, alsoIn, onTakeOut }: {
  row: Row;
  found: Found;
  alsoIn: Copy[];
  onTakeOut?: Props["onTakeOut"];
}) {
  const [open, setOpen] = useState(false);
  const main = found.matches[0];
  if (alsoIn.length === 0 || !main || !onTakeOut || main.wrong) return null;
  const messages = [{ message: row.message, note: null, deleted: row.deleted }, ...alsoIn];
  return (
    <>
      <button className="pen" title="Shows every copy side by side, to take out one that isn't the same picture"
              onClick={() => setOpen(true)}>
        Copies ({messages.length})
      </button>
      {open && <Copies mine={row.images[0]} copies={messages} onClose={() => setOpen(false)}
                       onTakeOut={(message) => onTakeOut(message, main.post, main.site)} />}
    </>
  );
}

function Sheet({ row, onChoose, faPending = false, onToggle, leftOut = false,
                pickFor = "download", alsoIn = [], onFind, onDelete, onKeep, onDifferent, onSame, onWrong, onLike,
                onTakeOut, onPickVersion, onDeleteUnmatched }: Props) {
  const picking = pickFor === "favorite";
  const [viewing, setViewing] = useState(false);
  const [comparing, setComparing] = useState(false);
  const found = foundOf(row);
  const choosing = !(row.deleted || picking);

  return (
    <article {...paper(row, leftOut, picking, onToggle)}>
      <Pair row={row} found={found} onOpen={() => setViewing(true)} />
      {!row.kept && <Choices message={row.message} matches={found.matches} faPending={faPending} onChoose={onChoose}
                             onWrong={choosing ? onWrong : undefined} />}
      {!row.kept && !picking && <VersionsButton row={row} found={found} onPickVersion={onPickVersion}
                                                           onKeep={onKeep} onDeleteUnmatched={onDeleteUnmatched} />}
      {viewing && <CardViewer row={row} matches={found.matches} faPending={faPending} onChoose={onChoose}
                              onWrong={row.deleted ? undefined : onWrong} onPickVersion={onPickVersion} onKeep={onKeep}
                              onDeleteUnmatched={onDeleteUnmatched} onClose={() => setViewing(false)} />}
      <ExtraImages count={row.images.length} />
      {comparing && <CardCompare row={row} onDelete={onDelete} onDifferent={onDifferent} onSame={onSame}
                                 onClose={() => setComparing(false)} />}
      <Lines row={row} found={found} alsoIn={alsoIn} leftOut={leftOut} picking={picking} onFind={onFind}
             onCompare={row.images.length && !row.deleted ? () => setComparing(true) : undefined} />
      <Foot row={row} found={found} leftOut={leftOut} picking={picking} onToggle={onToggle} onDelete={onDelete}
            onKeep={onKeep} onLike={onLike}>
        {!picking && <CopiesButton row={row} found={found} alsoIn={alsoIn} onTakeOut={onTakeOut} />}
      </Foot>
    </article>
  );
}

const sameCopies = (a: Copy[] = [], b: Copy[] = []) =>
  a.length === b.length && a.every((copy, i) => copy.message === b[i].message && copy.note === b[i].note && copy.deleted === b[i].deleted);

/** Whether a card would look the same with `next`: the wall asks the program every second and a half, and only the
 * cards that changed are drawn again. `alsoIn` is made anew each time, so it is compared by what it holds. */
export function sameProps(previous: Props, next: Props) {
  const keys = new Set([...Object.keys(previous), ...Object.keys(next)] as (keyof Props)[]);
  return [...keys].every((key) =>
    key === "alsoIn" ? sameCopies(previous.alsoIn, next.alsoIn) : Object.is(previous[key], next[key]));
}

export default memo(Sheet, sameProps);
