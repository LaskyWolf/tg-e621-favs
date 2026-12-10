import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode, type RefObject } from "react";
import { fetchText, messageOf, showInTelegram, type Match, type MessageText } from "./api";
import { Fallback, fromLine, picturesOf } from "./Pictures";
import { siteName } from "./sites";

/** The full-size version of an image the sheet shows small. */
function large(src: string): string {
  if (src.startsWith("/thumb/")) return src.replace("/thumb/", "/full/");
  return src.replace("?name=small", "?name=large");
}

/** The pictures a card's viewer shows first: the large copy of yours and of what it found. */
export function largePictures(mine: string | undefined, match: Match | undefined, matches: Match[]): string[] {
  return [...(mine ? [large(mine)] : []), ...(match ? [picturesOf(match, matches, true)[0].src] : [])];
}

/** Starts fetching the next card's large pictures, so its viewer opens without waiting for them. */
function fetchNext(dialog: HTMLDialogElement | null) {
  for (const src of JSON.parse(neighbour(dialog, 1)?.dataset.large ?? "[]") as string[]) new Image().src = src;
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

/** The zoom of a viewer picture, or "" when it isn't zoomed. */
const zoomOf = (image: HTMLImageElement) => image.style.getPropertyValue("--zoom");

/** A double-click zooms in on a picture, or back out. */
function toggleZoom(event: MouseEvent) {
  if (!(event.target instanceof HTMLImageElement)) return;
  zoomAt(event, zoomOf(event.target) ? 1 : 3);
}

/** A zoomed picture follows the pointer. */
function followPointer(event: MouseEvent) {
  if (event.target instanceof HTMLImageElement && zoomOf(event.target)) zoomAt(event, Number(zoomOf(event.target)));
}

/** The open button of the card before (-1) or after (1) the one this viewer belongs to, if there is one. */
function neighbour(dialog: HTMLDialogElement | null, step: 1 | -1): HTMLButtonElement | undefined {
  // The cards' own open buttons, in the order they hang on the wall.
  const buttons = [...document.querySelectorAll<HTMLButtonElement>("article.sheet > button.pics:not(:disabled)")];
  const here = buttons.indexOf(dialog?.closest("article")?.querySelector("button.pics") as HTMLButtonElement);
  return here < 0 ? undefined : buttons[here + step];
}

/** Closes this viewer and opens the one of the card before or after; false when there is no such card. */
function stepTo(dialog: HTMLDialogElement | null, step: 1 | -1): boolean {
  const next = neighbour(dialog, step);
  if (!next) return false;
  dialog?.close();
  next.click();
  return true;
}

/** The left and right arrows close this viewer and open the one of the card before or after. */
function stepToNeighbour(event: KeyboardEvent, dialog: HTMLDialogElement | null) {
  if ((event.key !== "ArrowRight" && event.key !== "ArrowLeft") || event.target instanceof HTMLVideoElement) return;
  if (stepTo(dialog, event.key === "ArrowRight" ? 1 : -1)) event.preventDefault();
}

/** The ‹ and › buttons at the sides, each shown only while there is a card that way. */
function StepButtons({ dialog }: { dialog: RefObject<HTMLDialogElement | null> }) {
  const before = useRef<HTMLButtonElement>(null);
  const after = useRef<HTMLButtonElement>(null);
  // The cards are only on the page once the dialog hangs in its card, so they are looked up after the render.
  useEffect(() => {
    if (before.current) before.current.hidden = !neighbour(dialog.current, -1);
    if (after.current) after.current.hidden = !neighbour(dialog.current, 1);
  }, [dialog]);
  return (
    <>
      <button ref={before} className="viewer-step viewer-step-before" aria-label="Previous card" hidden
              onClick={() => stepTo(dialog.current, -1)}>
        ‹
      </button>
      <button ref={after} className="viewer-step viewer-step-after" aria-label="Next card" hidden
              onClick={() => stepTo(dialog.current, 1)}>
        ›
      </button>
    </>
  );
}

/** Opens the dialog, and lets a pinch or Ctrl + wheel zoom its pictures. */
function useModalZoom(dialog: RefObject<HTMLDialogElement | null>) {
  useEffect(() => {
    const box = dialog.current;
    box?.showModal();
    // A touchpad pinch reaches the page as a wheel turn with Ctrl held, like Ctrl + mouse wheel. React's wheel
    // listener can't stop the window from zooming the whole page, so this one is added by hand.
    const wheel = (event: WheelEvent) => {
      if (!event.ctrlKey || !(event.target instanceof HTMLImageElement)) return;
      event.preventDefault();
      zoomAt(event, Number(zoomOf(event.target) || 1) * Math.exp(-event.deltaY / 200));
    };
    box?.addEventListener("wheel", wheel, { passive: false });
    return () => box?.removeEventListener("wheel", wheel);
  }, [dialog]);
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

function ShowInTelegram({ message }: { message: number }) {
  const [shown, setShown] = useState<string | null>(null);
  const show = () => {
    setShown("Sending…");
    showInTelegram(message).then(
      () => setShown("Open the chat in Telegram and tap the quote in the newest message."),
      (problem: unknown) => setShown(messageOf(problem)),
    );
  };
  return (
    <p className="viewer-telegram">
      <button onClick={show}>Show in Telegram</button>
      {shown && <span role="status">{shown}</span>}
    </p>
  );
}

/** The message's own text and links under the pictures, such as the artist's name or the source; nothing when it
 * has neither. */
function TextOfMessage({ message }: { message: number }) {
  const [found, setFound] = useState<MessageText | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    fetchText(message).then(
      (text) => {
        if (current) setFound(text);
      },
      (error: unknown) => {
        if (current) setProblem(messageOf(error));
      },
    );
    return () => {
      current = false;
    };
  }, [message]);
  if (problem) return <p className="viewer-text muted">{problem}</p>;
  if (!found || (!found.text && found.links.length === 0)) return null;
  return (
    <section className="viewer-text" aria-label="The message's text">
      {found.text && <p>{found.text}</p>}
      {found.links.length > 0 && (
        <ul>
          {found.links.map((link) => (
            <li key={link}>
              <a href={link} target="_blank" rel="noreferrer">
                {link}
              </a>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** The person's own picture: their video playing, the still left of a deleted one, or their image. */
function Yours({ mine, video, gone }: { mine: string; video?: number; gone: boolean }) {
  if (video !== undefined) return <VideoPlayer message={video} poster={large(mine)} />;
  return (
    <figure>
      <span className="pic-frame">
        <img src={large(mine)} alt={gone ? "A still of your video, larger" : "Your image, larger"} />
      </span>
      <figcaption>
        {gone ? "Video deleted from Telegram: only this still was kept" : "Your image · from Telegram"}
      </figcaption>
    </figure>
  );
}

function Found({ match, matches }: { match: Match; matches: Match[] }) {
  return (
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
  );
}

/** A duplicate beside the older message's picture, larger, with what to do about it. */
export function Compare({ mine, message, original, same, checked = false, moving = false, onDelete, onDifferent, onSame, onClose }: {
  /** The duplicate's own picture, as its card shows it. */
  mine: string;
  message: number;
  /** The older message that holds the same picture, or one like it. */
  original: number;
  same: boolean;
  /** A look-alike you already called the same picture. */
  checked?: boolean;
  /** A video or GIF: the two pictures are one frame each, too little to call them the same. */
  moving?: boolean;
  /** Given while the duplicate can be deleted from Telegram. */
  onDelete?: () => void;
  /** Given for a look-alike still in Telegram: says it is another picture, so the cards are no longer linked. */
  onDifferent?: () => void;
  /** Given for a look-alike still in Telegram: says it is the same picture, so it goes with the older card. */
  onSame?: () => void;
  onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useModalZoom(dialog);
  const close = () => dialog.current?.close();
  return (
    // As in the viewer: a click on the backdrop closes it, as Escape and the buttons do, and zoom is an extra.
    // oxlint-disable-next-line jsx-a11y/no-noninteractive-element-interactions, jsx-a11y/click-events-have-key-events
    <dialog
      ref={dialog}
      className="viewer viewer-compare"
      aria-label={`Message ${message} beside message ${original}`}
      onClose={onClose}
      onClick={(event) => event.target === dialog.current && close()}
      onDoubleClick={toggleZoom}
      onMouseMove={followPointer}
    >
      <button className="viewer-close" onClick={close} aria-label="Close">
        ✕
      </button>
      <p className={`compare-verdict compare-${same ? "same" : "alike"}`}>
        {checked ? (
          <>
            <strong>The same picture, as you said.</strong> This copy goes from Telegram with message #{original}, once
            you favorite or skip that one.
          </>
        ) : same ? (
          <>
            <strong>Same file.</strong> Message #{original} already holds this very picture, so this copy can go.
          </>
        ) : moving ? (
          <>
            <strong>They only look alike.</strong> These are single frames of two videos, so neither can go because of
            them. If they differ, press They are different: both stay, unrelated from then on.
          </>
        ) : (
          <>
            <strong>They only look alike.</strong> Check the faces, colours, text and size. If anything differs, press
            They are different: both stay, unrelated from then on. If they are the same, press They are the same:
            nothing happens now, and this copy goes with message #{original} once you favorite or skip that one.
          </>
        )}
      </p>
      <div className="viewer-pics">
        <figure>
          <span className="pic-frame">
            <img src={large(mine)} alt={`The picture of message ${message}, larger`} />
          </span>
          <figcaption>This card · message #{message}</figcaption>
        </figure>
        <figure>
          <span className="pic-frame">
            <img src={`/full/${original}`} alt={`The picture of message ${original}, larger`} />
          </span>
          <figcaption>The older message #{original}</figcaption>
        </figure>
      </div>
      <p className="compare-actions">
        {onDelete && (
          <button
            className="compare-delete"
            onClick={() => {
              close();
              onDelete();
            }}
          >
            Delete #{message} from Telegram
          </button>
        )}
        {onDifferent && (
          <button
            title="Both stay, and the two cards are no longer linked"
            onClick={() => {
              close();
              onDifferent();
            }}
          >
            They are different
          </button>
        )}
        {onSame && (
          <button
            title="Nothing happens now: this copy goes from Telegram with the older card once you favorite or skip it"
            onClick={() => {
              close();
              onSame();
            }}
          >
            They are the same
          </button>
        )}
        {same && onDelete && <button onClick={close}>Not now</button>}
      </p>
    </dialog>
  );
}

interface Props {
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
  /** The card's choice buttons, shown under the pictures. One marked `data-next` also opens the card after, if
   * there is one, once its own click is done. */
  actions?: ReactNode;
  onClose: () => void;
}

/** Both pictures of a card, larger, in a modal dialog. */
export default function Viewer({ mine, match, matches = [], video, gone = false, message, actions, onClose }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  useModalZoom(dialog);
  useEffect(() => fetchNext(dialog.current), []);
  return (
    // A click on the backdrop closes the dialog, as Escape and the Close button do; the arrow keys and zoom are
    // extras on top of the buttons.
    // oxlint-disable-next-line jsx-a11y/no-noninteractive-element-interactions
    <dialog
      ref={dialog}
      className="viewer"
      aria-label="Both pictures, larger"
      onClose={onClose}
      onClick={(event) => {
        if (event.target === dialog.current) dialog.current.close();
        else if ((event.target as Element).closest(".viewer-actions [data-next]")) stepTo(dialog.current, 1);
      }}
      onDoubleClick={toggleZoom}
      onMouseMove={followPointer}
      onKeyDown={(event) => stepToNeighbour(event, dialog.current)}
    >
      <button className="viewer-close" onClick={() => dialog.current?.close()} aria-label="Close">
        ✕
      </button>
      <ShowInTelegram message={message} />
      <div className={`viewer-pics${mine && match ? "" : " viewer-one"}`}>
        {mine && <Yours mine={mine} video={video} gone={gone} />}
        {match && <Found match={match} matches={matches} />}
      </div>
      {actions && <div className="viewer-actions">{actions}</div>}
      <TextOfMessage message={message} />
      <StepButtons dialog={dialog} />
    </dialog>
  );
}
