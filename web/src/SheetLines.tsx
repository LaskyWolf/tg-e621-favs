import { downloadedElsewhere, unconfirmed, zipped, type Copy, type Match, type Outcome, type Row } from "./api";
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

/** The card's number, date and source, its outcome and how its match was found. */
function Summary({ row, found: { main, tweet } }: { row: Row; found: Found }) {
  const account = tweet && author(tweet);
  return (
    <>
      <p>
        {row.liked_on ? <strong>{row.liked_on === "x" ? "Twitter like" : "Bluesky like"}</strong> : <strong>#{row.message}</strong>} <span className="muted">· {dateOf(row)}</span>
      </p>
      <p>{row.source ? sourceLabel[row.source] ?? row.source : "Unknown source"}</p>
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
      {main && <p className="muted">{how(main)}</p>}
      {main?.wrong && <p>Not your picture: the message stays in Telegram</p>}
      {main && unconfirmed(main) && <p>In your favorites, but is it your picture? The message stays in Telegram until you say</p>}
      {main?.auto && <AutoLine match={main} />}
      {tweet && <p className="muted">{tweetHow(tweet)}</p>}
      {main?.in_favorites && (main.state ?? "would_favorite") === "would_favorite" && (
        <p>Already in your favorites: check it's your picture</p>
      )}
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
      {alsoIn.length > 0 && (
        <p className="muted">
          Also saved in {alsoIn.length === 1 ? "message" : "messages"}{" "}
          {alsoIn.map(({ message, note }) => (note ? `#${message} (${note})` : `#${message}`)).join(", ")}
        </p>
      )}
      {row.duplicate && <DuplicateLine row={row} original={row.duplicate.of} same={row.duplicate.same}
                                       zip={row.outcome in zipped} onFind={onFind} onCompare={onCompare} />}
      {leftOut && !picking && <p>Left out of the download</p>}
      {picking && !leftOut && <p>Picked to favorite on FA</p>}
      <OtherMatches row={row} matches={found.matches} />
      {row.outcome === "failed" && <p className="muted">{row.error}. Will retry next run.</p>}
      {/* Older checks wrote a note again for each picture of a message that said the same. */}
      {[...new Set(row.notes)].map((note) => (
        <p key={note} className="muted">
          {note[0].toUpperCase() + note.slice(1)}
        </p>
      ))}
    </div>
  );
}
