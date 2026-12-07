import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import blueskyIcon from "./icons/bluesky.svg";
import e621Icon from "./icons/e621.svg";
import faIcon from "./icons/furaffinity.svg";
import xIcon from "./icons/x.svg";
import { downloadedElsewhere, e621First, percent, showInTelegram, zipped, type Choice, type Match, type Outcome, type Row, type Tweet } from "./api";

export const outcomeLabel: Record<Outcome, string> = {
  favorited: "Favorited",
  would_favorite: "To review",
  already: "Already in favorites",
  no_match: "No match",
  downloaded: "Downloaded",
  failed: "Failed",
  skipped: "Skipped",
  undone: "Undone",
  twitter: "Twitter & Bluesky only",
  gone: "Not on Fur Affinity any more",
};

const sourceLabel: Record<string, string> = {
  photo: "Photo",
  "image file": "Image file",
  tweet: "Tweet",
  "e621 link": "e621 link",
  "link preview": "Link preview",
  "furaffinity link": "Fur Affinity link",
  video: "Video",
  gif: "GIF",
};

const onFa = (m: Match) => m.site === "furaffinity";
const siteName = (m: Match) => (onFa(m) ? "Fur Affinity" : "e621");
/** Fluffle's thumbnails come through this program, so the browser's blockers can't stop them. */
const proxied = (url: string) => {
  const parsed = URL.parse(url);
  return parsed?.hostname === "content.fluffle.xyz" ? `/fluffle${parsed.pathname}` : url;
};
/** A picture and where it comes from: `from` names the site, `note` how the picture got here, when it matters. */
interface Pic {
  src: string;
  from: string;
  post?: string;
  note?: string;
}
/** The pictures of a match, best first: the next one is tried when one fails to load. A Fur Affinity copy falls
 * back to the e621 post of the same picture. The full Fur Affinity image needs its page, which Cloudflare often
 * blocks for this program, so the search's own preview comes first. */
function picturesOf(m: Match, matches: Match[], large = false): Pic[] {
  const e621 = (post: string, note?: string): Pic =>
    ({ src: `/e621/${post}${large ? "?size=large" : ""}`, from: "e621", post, note });
  if (!onFa(m)) return [e621(m.post)];
  const twin = matches.find((other) => !onFa(other));
  return [
    ...(m.thumb ? [{ src: proxied(m.thumb), from: "Fur Affinity", post: m.post, note: "Fluffle preview" }] : []),
    { src: `/fa/${m.post}`, from: "Fur Affinity", post: m.post },
    ...(twin ? [e621(twin.post, "same picture")] : []),
  ];
}
const fromLine = (pic: Pic, withPost = false) =>
  `${pic.from}${withPost && pic.post ? ` #${pic.post}` : ""}${pic.note ? ` · ${pic.note}` : ""}`;
function tweetPicture(tweet: Tweet): Pic {
  const fluffle = URL.parse(tweet.thumb ?? "")?.hostname.endsWith("fluffle.xyz");
  return { src: tweet.thumb ?? "", from: place(tweet), note: fluffle ? "Fluffle preview" : undefined };
}
const pageOf = (m: Match) =>
  onFa(m) ? `https://www.furaffinity.net/view/${m.post}/` : `https://e621.net/posts/${m.post}`;

function how(match: Match): string {
  if (match.via === "link") return `Direct ${siteName(match)} link`;
  const probable = match.trusted ? "" : "Probable, check it · ";
  if (match.via === "fluffle") return `${probable}Fluffle, ${percent(match.score ?? 0)}% similar`;
  return `${probable}SauceNAO, ${percent((match.score ?? 0) / 100)}% similar`;
}

function tweetHow(tweet: Tweet): string {
  const probable = tweet.trusted ? "" : "Probable, check it · ";
  return `${probable}${tweet.via === "fluffle" ? "Fluffle" : "SauceNAO"}, ${percent(tweet.score)}% similar`;
}

function onBluesky(tweet: Tweet): boolean {
  return new URL(tweet.url).hostname.endsWith("bsky.app");
}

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

function place(tweet: Tweet): string {
  return onBluesky(tweet) ? "Bluesky" : "Twitter";
}

/** The account name in a tweet or Bluesky post link, or null for links without one. */
function author(tweet: Tweet): string | null {
  const name = new URL(tweet.url).pathname.split("/")[onBluesky(tweet) ? 2 : 1];
  return name && name !== "i" && !name.startsWith("did:") ? name : null;
}

function dateOf(row: Row): string {
  if (!row.date) return "";
  return new Date(row.date).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

const RETRY_AFTER = 3000; // a picture that fails is asked once more after this many milliseconds

/** Why the server couldn't give the picture at `src`, from its answer's text. */
async function whyMissing(src: string): Promise<string | null> {
  try {
    const response = await fetch(src, { redirect: "manual" }); // a redirect means it was there after all
    return response.status >= 400 ? (await response.text()).trim().slice(0, 120) || null : null;
  } catch {
    return null;
  }
}

/** An image that tries each of `pics` in turn until one loads, each one twice, as a busy server or a slow
 * Telegram can fail a picture once; `wrap` places it next to the one it shows. With none left it says why. */
export function Fallback({ pics, alt, className, wrap }: {
  pics: Pic[];
  alt: string;
  className?: string;
  wrap: (image: ReactNode, shown: Pic | undefined) => ReactNode;
}) {
  const [tried, setTried] = useState(0); // twice the pictures given up on, plus one during a picture's retry
  const [why, setWhy] = useState<string | null>(null);
  const pic = pics[Math.floor(tried / 2)];
  const retrying = tried % 2 === 1;
  const waiting = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(waiting.current), []);
  useEffect(() => {
    const last = pics[pics.length - 1];
    if (!pic && last && !why) void whyMissing(last.src).then(setWhy);
  }, [pic, pics, why]);
  const failed = () => {
    if (retrying) setTried((count) => count + 1);
    else waiting.current = window.setTimeout(() => setTried((count) => count + 1), RETRY_AFTER);
  };
  const src = pic && (retrying ? `${pic.src}${pic.src.includes("?") ? "&" : "?"}retry=1` : pic.src);
  const [loaded, setLoaded] = useState<string | undefined>(undefined); // the src that finished loading
  // Until its picture arrives the image stays hidden behind a spinner, so the browser's broken-image icon and
  // alt text never show while a picture loads or waits for its retry.
  const image = pic ? (
    <span className={`pic-frame${loaded === src ? "" : " pic-loading"}`}>
      <img key={src} className={className} src={src} alt={alt} loading="lazy" onError={failed}
           onLoad={() => setLoaded(src)} />
    </span>
  ) : (
    <span className={`${className ?? ""} pic-missing`} title={why ?? undefined}>{why ?? "Image unavailable"}</span>
  );
  return wrap(image, pic);
}

/** A slot of the card's picture pair, with where its picture comes from written under it. */
function Slot({ children, from }: { children: ReactNode; from?: string }) {
  return (
    <span className="pic-slot">
      {children}
      <span className="pic-from" title={from}>{from ?? " "}</span>
    </span>
  );
}

function Picture({ pics, alt }: { pics: Pic[]; alt: string }) {
  return (
    <Fallback className="pic" pics={pics} alt={alt}
              wrap={(image, shown) => <Slot from={shown && fromLine(shown)}>{image}</Slot>} />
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

/** The full-size version of an image the sheet shows small. */
function large(src: string): string {
  if (src.startsWith("/thumb/")) return src.replace("/thumb/", "/full/");
  return src.replace("?name=small", "?name=large");
}

interface ViewerProps {
  mine?: string;
  match?: Match;
  /** Every match of the card, so a Fur Affinity picture can fall back to its e621 twin. */
  matches?: Match[];
  /** The message number when yours is a video, which then plays instead of its preview picture. */
  video?: number;
  /** A video deleted from Telegram: only its still picture is left, so there is nothing to play. */
  gone?: boolean;
  /** The saved message this card is about. */
  message: number;
  onClose: () => void;
}

/** How long a video may show nothing before the player says Telegram isn't answering. */
const VIDEO_WAIT_MS = 30_000;

/** Plays a saved video from Telegram, and says so when it can't instead of loading forever. */
function VideoPlayer({ message, poster }: { message: number; poster: string }) {
  const [problem, setProblem] = useState<string | null>(null);
  const [started, setStarted] = useState(false);
  useEffect(() => {
    if (started) return;
    const timer = setTimeout(
      () => setProblem("Telegram hasn't sent the video yet. A running check can slow it down; close this and try again later."),
      VIDEO_WAIT_MS,
    );
    return () => clearTimeout(timer);
  }, [started]);
  return (
    <figure>
      <video
        src={`/video/${message}`}
        poster={poster}
        controls
        autoPlay
        loop
        aria-label="Your video"
        onLoadedData={() => {
          setStarted(true);
          setProblem(null);
        }}
        onError={() =>
          setProblem("The video can't be played: Telegram no longer has the message, or didn't answer.")}
      />
      <figcaption>{problem ? <span role="alert">{problem}</span> : "Your video · from Telegram"}</figcaption>
    </figure>
  );
}

function Viewer({ mine, match, matches = [], video, gone = false, message, onClose }: ViewerProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [shown, setShown] = useState<string | null>(null);
  const show = () => {
    setShown("Sending…");
    showInTelegram(message).then(
      () => setShown("Open the chat in Telegram and tap the quote in the newest message."),
      (problem: unknown) => setShown(problem instanceof Error ? problem.message : String(problem)),
    );
  };
  useEffect(() => {
    const box = dialog.current;
    box?.showModal();
    // A touchpad pinch reaches the page as a wheel turn with Ctrl held, like Ctrl + mouse wheel. React's wheel
    // listener can't stop the window from zooming the whole page, so this one is added by hand.
    const wheel = (event: WheelEvent) => {
      if (!event.ctrlKey || !(event.target instanceof HTMLImageElement)) return;
      event.preventDefault();
      zoomAt(event, Number(event.target.style.getPropertyValue("--zoom") || 1) * Math.exp(-event.deltaY / 200));
    };
    box?.addEventListener("wheel", wheel, { passive: false });
    return () => box?.removeEventListener("wheel", wheel);
  }, []);
  return (
    <dialog
      ref={dialog}
      className="viewer"
      aria-label="Both pictures, larger"
      onClose={onClose}
      onClick={(event) => event.target === dialog.current && dialog.current.close()}
      onDoubleClick={(event) => {
        if (!(event.target instanceof HTMLImageElement)) return;
        const zoomed = event.target.style.getPropertyValue("--zoom");
        zoomAt(event, zoomed ? 1 : 3);
      }}
      onMouseMove={(event) => event.target instanceof HTMLImageElement && event.target.style.getPropertyValue("--zoom") &&
        zoomAt(event, Number(event.target.style.getPropertyValue("--zoom")))}
      onKeyDown={(event) => {
        if ((event.key !== "ArrowRight" && event.key !== "ArrowLeft") || event.target instanceof HTMLVideoElement) return;
        // The cards' own open buttons, in the order they hang on the wall.
        const buttons = [...document.querySelectorAll<HTMLButtonElement>("article.sheet > button.pics:not(:disabled)")];
        const here = buttons.indexOf(dialog.current?.closest("article")?.querySelector("button.pics") as HTMLButtonElement);
        const next = buttons[here + (event.key === "ArrowRight" ? 1 : -1)];
        if (here < 0 || !next) return;
        event.preventDefault();
        dialog.current?.close();
        next.click();
      }}
    >
      <button className="viewer-close" onClick={() => dialog.current?.close()} aria-label="Close">
        ✕
      </button>
      <p className="viewer-telegram">
        <button onClick={show}>Show in Telegram</button>
        {shown && <span role="status">{shown}</span>}
      </p>
      <div className={`viewer-pics${mine && match ? "" : " viewer-one"}`}>
        {mine && video !== undefined ? (
          <VideoPlayer message={video} poster={large(mine)} />
        ) : mine && (
          <figure>
            <span className="pic-frame">
              <img src={large(mine)} alt={gone ? "A still of your video, larger" : "Your image, larger"} />
            </span>
            <figcaption>
              {gone ? "Video deleted from Telegram: only this still was kept" : "Your image · from Telegram"}
            </figcaption>
          </figure>
        )}
        {match && (
          <Fallback
            pics={picturesOf(match, matches, true)}
            alt={`${siteName(match)} post ${match.post}, larger`}
            wrap={(image, shown) => (
              <figure>
                {image}
                <figcaption>
                  {shown ? `From ${fromLine(shown, true)}` : `${siteName(match)} #${match.post}`}
                  {shown?.note === "Fluffle preview" && ", open the post for the full size"}
                </figcaption>
              </figure>
            )}
          />
        )}
      </div>
    </dialog>
  );
}

/** The line on a duplicate's card: the older message's picture and number, to compare the two. `zip`: the card
 * is in a tab that downloads as a zip. */
function DuplicateLine({ row, original, same, zip, onFind }: {
  row: Row;
  original: number;
  same: boolean;
  zip: boolean;
  onFind?: (message: number) => void;
}) {
  const number = onFind ? (
    <button className="link" onClick={() => onFind(original)}>#{original}</button>
  ) : (
    `#${original}`
  );
  return (
    <p className="duplicate">
      <img src={`/thumb/${original}`} alt={`The picture of message ${original}`} loading="lazy" />
      <span>
        {same ? <>Same file as {number}</> : <>Looks like {number}: compare them, it may be another version</>}
        {zip && downloadedElsewhere(row) && ". Not downloaded again"}
      </span>
    </p>
  );
}

interface Props {
  row: Row;
  baseline: number;
  onChoose: (message: number, post: string, site: Match["site"], action: Choice) => void;
  faPending?: boolean;
  /** Given in the tabs that download as a zip: clicking the sheet's paper, or its footer button, leaves it out of the download. */
  onToggle?: (message: number) => void;
  leftOut?: boolean;
  /** Other messages that found the same post; this card stands for them, and a choice applies to all. */
  alsoIn?: number[];
  /** Shows the card of another message, such as the one a duplicate copies. */
  onFind?: (message: number) => void;
  /** Deletes a duplicate from Telegram, after asking. */
  onDelete?: (message: number, original: number, same: boolean) => void;
}

const choicesFor: Partial<Record<Outcome, Choice[]>> = {
  would_favorite: ["favorite", "skip"],
  skipped: ["favorite"],
  undone: ["favorite"],
  favorited: ["undo"],
};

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

export default function Sheet({ row, baseline, onChoose, faPending = false, onToggle, leftOut = false, alsoIn = [],
                                onFind, onDelete }: Props) {
  const [viewing, setViewing] = useState(false);
  const matches = e621First(row.matches);
  const main = matches[0];
  const mine = row.images[0];
  const tweet = main ? undefined : row.tweets?.[0];
  const sticker = row.outcome;

  return (
    <article
      className={`sheet sheet-${sticker}${onToggle ? " sheet-pickable" : ""}${leftOut ? " sheet-left-out" : ""}`}
      aria-label={`Message ${row.message}: ${outcomeLabel[sticker]}${leftOut ? ", left out of the download" : ""}`}
      style={hang(row.message)}
      onClick={
        onToggle &&
        ((event) => {
          if (!(event.target as Element).closest("button, a, dialog")) onToggle(row.message);
        })
      }
    >
      <Sticker key={sticker} stamp={`${row.message}-${sticker}`} kind={sticker} fresh={row.seq > baseline} />
      <button
        className="pics"
        onClick={() => setViewing(true)}
        disabled={!mine && !main}
        aria-label={`Show the pictures of message ${row.message} larger`}
      >
        {mine ? (
          <Picture pics={[{ src: mine, from: "Telegram" }]} alt={`Your image from message ${row.message}`} />
        ) : (
          <Slot><span className="pic pic-empty">{row.source?.endsWith(" link") ? "Link only" : "No image"}</span></Slot>
        )}
        <svg className="arrow" viewBox="0 0 16 16" aria-hidden="true">
          <path d="M2 8h11M9 4l4 4-4 4" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
        {main ? (
          <Picture pics={picturesOf(main, matches)} alt={`${siteName(main)} post ${main.post}`} />
        ) : tweet?.thumb ? (
          <Picture pics={[tweetPicture(tweet)]} alt={`The copy on ${place(tweet)}`} />
        ) : tweet ? (
          <Slot><span className="pic pic-empty">On {place(tweet)}</span></Slot>
        ) : (
          <Slot><span className="pic pic-empty">No match</span></Slot>
        )}
      </button>
      <span className="choices">
        {matches.flatMap((m) =>
          [...(choicesFor[m.state ?? "would_favorite"] ?? []),
           // A Fur Affinity favorite made on the site by hand is recorded with one click, without opening anything.
           ...(onFa(m) && (m.state ?? "would_favorite") === "would_favorite" ? ["done" as const] : [])].map((action) => {
            const sameSite = matches.filter((other) => onFa(other) === onFa(m)).length > 1;
            const { label, title } = choiceText(action, m, sameSite);
            return (
              <button
                key={`${m.post}-${action}`}
                className={`pen pen-${action}`}
                disabled={faPending && onFa(m)}
                title={title}
                onClick={() => onChoose(row.message, m.post, m.site, action)}
              >
                {label}
              </button>
            );
          }),
        )}
      </span>
      {viewing && (
        <Viewer
          mine={mine}
          match={main}
          matches={matches}
          video={(row.source === "video" || row.source === "gif") && !row.deleted ? row.message : undefined}
          gone={(row.source === "video" || row.source === "gif") && row.deleted}
          message={row.message}
          onClose={() => setViewing(false)}
        />
      )}
      {row.images.length > 1 && <p className="extra">+{row.images.length - 1} more image{row.images.length > 2 ? "s" : ""}</p>}
      <div className="lines">
        <p>
          <strong>#{row.message}</strong> <span className="muted">· {dateOf(row)}</span>
        </p>
        <p>{row.source ? sourceLabel[row.source] ?? row.source : "Unknown source"}</p>
        <p>
          <strong>{outcomeLabel[sticker]}</strong>
          {main && (
            <>
              {" "}
              · {siteName(main)} #{main.post}
            </>
          )}
          {tweet && author(tweet) && <> · @{author(tweet)}</>}
        </p>
        {main && <p className="muted">{how(main)}</p>}
        {main?.auto && (
          <p className="muted">
            Favorited automatically
            {main.post_score !== undefined && ` · score ${main.post_score}`}
            {main.views !== undefined && main.faves !== undefined && ` · ${main.faves} favorites in ${main.views} views`}
          </p>
        )}
        {tweet && <p className="muted">{tweetHow(tweet)}</p>}
        {alsoIn.length > 0 && (
          <p className="muted">
            Also saved in {alsoIn.length === 1 ? "message" : "messages"} {alsoIn.map((m) => `#${m}`).join(", ")}
          </p>
        )}
        {row.duplicate && <DuplicateLine row={row} original={row.duplicate.of} same={row.duplicate.same}
                                         zip={row.outcome in zipped} onFind={onFind} />}
        {leftOut && <p>Left out of the download</p>}
        {matches.slice(1).map((m) => (
          <p key={m.post} className="muted">
            {m.state === "gone"
              ? `${siteName(m)} #${m.post} was deleted from the site`
              : `Also ${siteName(m)} #${m.post}: ${outcomeLabel[m.state ?? "would_favorite"].toLowerCase()}`}
          </p>
        ))}
        {!main && row.closest && (
          <p className="muted">
            Closest e621 #{row.closest.post}, too far to trust ({how({ ...row.closest, trusted: true })})
          </p>
        )}
        {row.outcome === "failed" && <p className="muted">{row.error}. Will retry next run.</p>}
        {row.notes.map((note) => (
          <p key={note} className="muted">
            {note[0].toUpperCase() + note.slice(1)}
          </p>
        ))}
      </div>
      <footer className="foot">
        {main ? (
          <SiteLink href={pageOf(main)} site={siteName(main)} />
        ) : tweet ? (
          <SiteLink href={tweet.url} site={place(tweet)} />
        ) : (
          <span />
        )}
        {row.duplicate && !row.deleted && onDelete && (
          <button className="pen pen-delete" title="Deletes this message from Telegram; the card keeps a copy of the picture"
                  onClick={() => onDelete(row.message, row.duplicate!.of, row.duplicate!.same)}>
            Delete from Telegram
          </button>
        )}
        {onToggle && (
          <button className="pen" onClick={() => onToggle(row.message)}>
            {leftOut ? "Put back" : "Leave out"}
          </button>
        )}
      </footer>
    </article>
  );
}

/** A fixed tilt and drop per message, so a sheet hangs the same way after filtering or reloading. */
function hang(message: number): CSSProperties {
  return { "--tilt": `${(((message * 37) % 7) - 3) * 0.45}deg`, "--drop": `${(((message * 53) % 5) - 2) * 3}px` } as CSSProperties;
}

/** Magnifies every picture in the viewer by `scale` (1 to 8; 1 resets) around the point under the pointer, so
 * both pictures show the same spot side by side. */
function zoomAt(event: { target: EventTarget | null; clientX: number; clientY: number }, scale: number) {
  const target = event.target as HTMLImageElement;
  // The frame around the picture is never scaled. With the origin at the pointer's share of it, the spot under
  // the pointer stays put while the rest grows around it.
  const box = (target.parentElement ?? target).getBoundingClientRect();
  const zoom = Math.min(8, Math.max(1, scale));
  const x = ((event.clientX - box.left) / box.width) * 100;
  const y = ((event.clientY - box.top) / box.height) * 100;
  for (const image of target.closest(".viewer-pics")?.querySelectorAll<HTMLImageElement>("img") ?? []) {
    if (zoom === 1) image.style.removeProperty("--zoom");
    else image.style.setProperty("--zoom", String(zoom));
    image.style.transformOrigin = `${x}% ${y}%`;
  }
}
