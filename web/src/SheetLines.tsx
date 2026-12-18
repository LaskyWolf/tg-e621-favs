import { downloadedElsewhere, isMoving, unconfirmed, zipped, type Copy, type Fit, type Match, type Outcome, type Row } from "./api";
import { author, how, siteName, tweetHow, type Found } from "./sites";

export const outcomeLabel: Record<Outcome, string> = {
  favorited: "Favorited",
  would_favorite: "To review",
  already: "Already in favorites",
  no_match: "No match",
  downloaded: "Downloaded",
  failed: "Failed",
  skipped: "Skipped",
  undone: "Undone",
  kept: "Kept in Telegram",
  twitter: "Twitter & Bluesky only",
  gone: "Not on Fur Affinity any more",
};

const sourceLabel: Record<string, string> = {
  photo: "Photo",
  "image file": "Image file",
  tweet: "Tweet",
  bluesky: "Bluesky post",
  "e621 link": "e621 link",
  "link preview": "Link preview",
  "furaffinity link": "Fur Affinity link",
  video: "Video",
  gif: "GIF",
};

function dateOf(row: Row): string {
  if (!row.date) return "";
  return new Date(row.date).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

/** The line on a duplicate's card: the older message's picture and number. The picture, or Compare, shows the two
 * side by side. `zip`: the card is in a tab that downloads as a zip. */
function DuplicateLine({ row, original, same, zip, onFind, onCompare }: {
  row: Row;
  original: number;
  same: boolean;
  zip: boolean;
  onFind?: (message: number) => void;
  onCompare?: () => void;
}) {
  const number = onFind ? (
    <button className="link" onClick={() => onFind(original)}>#{original}</button>
  ) : (
    `#${original}`
  );
  const picture = <img src={`/thumb/${original}`} alt={`The picture of message ${original}`} loading="lazy" />;
  return (
    <p className="duplicate">
      {onCompare ? (
        <button className="duplicate-pic" title="Shows the two pictures side by side" onClick={onCompare}>
          {picture}
        </button>
      ) : (
        picture
      )}
      <span>
        {row.duplicate?.checked ? (
          <>Same picture as {number} (you checked): it goes with that card</>
        ) : same ? (
          <>Same file as {number}</>
        ) : (
          <>Looks like {number}: it may be another version</>
        )}
        {zip && downloadedElsewhere(row) && ". Not downloaded again"}
        {onCompare && (
          <>
            {" "}
            <button className="link" onClick={onCompare}>Compare</button>
          </>
        )}
      </span>
    </p>
  );
}

/** What the automatic rule saw when it favorited the match. */
function AutoLine({ match }: { match: Match }) {
  return (
    <p className="muted">
      Favorited automatically
      {match.post_score !== undefined && ` · score ${match.post_score}`}
      {match.views !== undefined && match.faves !== undefined && ` · ${match.faves} favorites in ${match.views} views`}
    </p>
  );
}

/** The card's number, or the like it came from, its date and source. */
function Heading({ row }: { row: Row }) {
  return (
    <>
      <p>
        {row.liked_on ? <strong>{row.liked_on === "x" ? "Twitter like" : "Bluesky like"}</strong> : <strong>#{row.message}</strong>} <span className="muted">· {dateOf(row)}</span>
      </p>
      <p>{row.source ? sourceLabel[row.source] ?? row.source : "Unknown source"}</p>
    </>
  );
}

function OutcomeLine({ row, found: { main, tweet } }: { row: Row; found: Found }) {
  const account = tweet && author(tweet);
  return (
    <p>
      <strong>{outcomeLabel[row.outcome]}</strong>
      {main && (
        <>
          {" "}
          · {siteName(main)} #{main.post}
        </>
      )}
      {account && <> · @{account}</>}
    </p>
  );
}

/** How the likeliest match was found, and whether it is your picture. */
function MainNotes({ main }: { main: Match }) {
  return (
    <>
      <p className="muted">{how(main)}</p>
      {main.wrong && <p>Not your picture: the message stays in Telegram</p>}
      {unconfirmed(main) && <p>In your favorites, but is it your picture? The message stays in Telegram until you say</p>}
      {main.auto && <AutoLine match={main} />}
    </>
  );
}

/** "0:08" for 8 seconds. */
export const clock = (seconds: number) => {
  const whole = Math.round(seconds);
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, "0")}`;
};

/** For a video or GIF: what tells whether the e621 post is this video, before either is opened. Each part carries a
 * ✓ or ✗ besides its words, so the colour-blind and a printout read it too. */
function FitLine({ fit, seconds }: { fit: Fit; seconds?: number }) {
  if (!fit.moving) return <p className="fit fit-off">✗ e621's post is a still picture, not a video</p>;
  const parts: [boolean, string][] = [];
  if (fit.length === true) parts.push([true, `Same length${fit.seconds ? ` (${clock(fit.seconds)})` : ""}`]);
  if (fit.length === false) parts.push([false, `Lasts ${fit.seconds ? clock(fit.seconds) : "otherwise"}${seconds ? `, yours ${clock(seconds)}` : ""}`]);
  if (fit.shape === true) parts.push([true, "same shape"]);
  if (fit.shape === false) parts.push([false, "another shape, as a crop"]);
  if (parts.length === 0) return null;
  const holds = fit.length === true && fit.shape === true;
  return (
    <p className={holds ? "fit fit-on" : parts.some(([good]) => !good) ? "fit fit-off" : "fit"}>
      {parts.map(([good, text], at) => (
        <span key={text}>{at > 0 && " · "}{good ? "✓" : "✗"} {text}</span>
      ))}
    </p>
  );
}

function InFavoritesNote({ main }: { main?: Match }) {
  if (!main?.in_favorites || (main.state ?? "would_favorite") !== "would_favorite") return null;
  return <p>Already in your favorites: check it's your picture</p>;
}

/** The card's number, date and source, its outcome and how its match was found. */
function Summary({ row, found }: { row: Row; found: Found }) {
  const { main, tweet } = found;
  return (
    <>
      <Heading row={row} />
      {row.deleted && <p><strong>Deleted from Telegram</strong></p>}
      <OutcomeLine row={row} found={found} />
      {main && <MainNotes main={main} />}
      {main?.fit && isMoving(row) && <FitLine fit={main.fit} seconds={row.seconds} />}
      {tweet && <p className="muted">{tweetHow(tweet)}</p>}
      <InFavoritesNote main={main} />
    </>
  );
}

/** The card's other matches, and the one too far to trust when it has none. */
function OtherMatches({ row, matches }: { row: Row; matches: Match[] }) {
  return (
    <>
      {matches.slice(1).map((m) => (
        <p key={m.post} className="muted">
          {m.state === "gone"
            ? `${siteName(m)} #${m.post} was deleted from the site`
            : `Also ${siteName(m)} #${m.post}: ${outcomeLabel[m.state ?? "would_favorite"].toLowerCase()}${
                m.wrong ? ", not your picture" : unconfirmed(m) ? ", is it your picture?" : ""}`}
        </p>
      ))}
      {matches.length === 0 && row.closest && (
        <p className="muted">
          Closest e621 #{row.closest.post}, too far to trust ({how({ ...row.closest, trusted: true })})
        </p>
      )}
    </>
  );
}

/** The other messages this card stands for. */
function AlsoIn({ alsoIn }: { alsoIn: Copy[] }) {
  if (alsoIn.length === 0) return null;
  return (
    <p className="muted">
      Also saved in {alsoIn.length === 1 ? "message" : "messages"}{" "}
      {alsoIn.map(({ message, note }) => (note ? `#${message} (${note})` : `#${message}`)).join(", ")}
    </p>
  );
}

/** Whether the card is left out of the download, or picked to favorite on Fur Affinity. */
function PickLine({ leftOut, picking }: { leftOut: boolean; picking: boolean }) {
  if (leftOut === picking) return null;
  return <p>{leftOut ? "Left out of the download" : "Picked to favorite on FA"}</p>;
}

/** The text of a card under its pictures. */
export default function Lines({ row, found, alsoIn, leftOut, picking = false, onFind, onCompare }: {
  row: Row;
  found: Found;
  alsoIn: Copy[];
  leftOut: boolean;
  /** Picking Fur Affinity cards: an unpicked card isn't "left out of the download". */
  picking?: boolean;
  onFind?: (message: number) => void;
  /** Shows a duplicate beside the older message's picture. */
  onCompare?: () => void;
}) {
  return (
    <div className="lines">
      <Summary row={row} found={found} />
      <AlsoIn alsoIn={alsoIn} />
      {row.duplicate && <DuplicateLine row={row} original={row.duplicate.of} same={row.duplicate.same}
                                       zip={row.outcome in zipped} onFind={onFind} onCompare={onCompare} />}
      <PickLine leftOut={leftOut} picking={picking} />
      <OtherMatches row={row} matches={found.matches} />
      {row.outcome === "failed" && <p className="muted">{row.error}. Will retry next run.</p>}
      {/* Older checks wrote a note again for each picture of a message that said the same. The one about the deleted
          message is the line under the heading. */}
      {[...new Set(row.notes)].filter((note) => !note.startsWith("Deleted from Telegram")).map((note) => (
        <p key={note} className="muted">
          {note[0].toUpperCase() + note.slice(1)}
        </p>
      ))}
    </div>
  );
}
