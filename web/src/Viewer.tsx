import { useCallback, useContext, useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode, type RefObject } from "react";
import { fetchMoving, fetchVersions, type Match, type Moving } from "./api";
import { SyncedGif, SyncedVideo, Together, TogetherContext } from "./Moving";
import { Fallback, fromLine, picturesOf } from "./Pictures";
import { onFa, siteName } from "./sites";
import { ShowInTelegram, TextOfMessage } from "./ViewerText";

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
  const target = event.target as HTMLElement;
  // The frame around the picture is never scaled. With the origin at the pointer's share of it, the spot under
  // the pointer stays put while the rest grows around it.
  const box = (target.parentElement ?? target).getBoundingClientRect();
  const zoom = Math.min(8, Math.max(1, scale));
  const x = ((event.clientX - box.left) / box.width) * 100;
  const y = ((event.clientY - box.top) / box.height) * 100;
  for (const image of target.closest(".viewer-pics")?.querySelectorAll<HTMLElement>("img, video") ?? []) {
    if (zoom === 1) image.style.removeProperty("--zoom");
    else image.style.setProperty("--zoom", String(zoom));
    image.style.transformOrigin = `${x}% ${y}%`;
    // A video's controls would grow with it and cover the picture; they come back when the zoom is reset.
    if (image instanceof HTMLVideoElement && image.dataset.controls !== undefined) image.controls = zoom === 1;
  }
}

/** The zoom of a viewer picture, or "" when it isn't zoomed. */
const zoomOf = (image: HTMLElement) => image.style.getPropertyValue("--zoom");
const zoomable = (target: EventTarget | null): target is HTMLElement =>
  target instanceof HTMLImageElement || target instanceof HTMLVideoElement;

/** A double-click zooms in on a picture, or back out. */
function toggleZoom(event: MouseEvent) {
  if (!zoomable(event.target)) return;
  event.preventDefault(); // a video would go full screen
  zoomAt(event, zoomOf(event.target) ? 1 : 3);
}

/** A zoomed picture follows the pointer. */
function followPointer(event: MouseEvent) {
  if (zoomable(event.target) && zoomOf(event.target)) zoomAt(event, Number(zoomOf(event.target)));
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
      if (!event.ctrlKey || !zoomable(event.target)) return;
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
      <span className="pic-frame">
        <SyncedVideo
          id="yours"
          src={`/video/${message}`}
          poster={poster}
          label="Your video"
          controls
          onPlaying={() => {
            setStarted(true);
            setProblem(null);
          }}
          onProblem={() =>
            setProblem("The video can't be played: Telegram no longer has the message, or didn't answer.")}
        />
      </span>
      <figcaption>{problem ? <span role="alert">{problem}</span> : "Your video · from Telegram"}</figcaption>
    </figure>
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

/** The e621 post's own video or GIF, null when it has none or it can't be played, undefined while e621 is asked;
 * and a function that falls back to its still picture. */
function useMovingOf(post: Match["post"]) {
  const together = useContext(TogetherContext);
  const [moving, setMoving] = useState<Moving | undefined>(undefined);
  const still = useCallback(() => setMoving(null), []);
  useEffect(() => {
    let current = true;
    fetchMoving(post).then(
      (found) => {
        if (current) setMoving(found);
      },
      (problem: unknown) => {
        console.warn(`[developer] e621 post ${post} gave no moving file:`, problem);
        if (current) setMoving(null);
      },
    );
    return () => {
      current = false;
    };
  }, [post]);
  useEffect(() => {
    if (moving === null) together?.leave("found");
  }, [moving, together]);
  return [moving, still] as const;
}

/** The e621 post's own video or GIF beside your video, played in step with it; its still picture when the post
 * doesn't move or can't be played. */
function FoundMoving({ match, matches }: { match: Match; matches: Match[] }) {
  const [file, still] = useMovingOf(match.post);
  if (file === undefined) return <figure><span className="viewer-wait" role="status">Asking e621…</span></figure>;
  if (!file) return <Found match={match} matches={matches} />;
  const label = `e621 post ${match.post}, playing`;
  return (
    <figure>
      <span className="pic-frame">
        {"video" in file ? (
          <SyncedVideo id="found" src={file.video.url} label={label} onProblem={still} />
        ) : (
          <SyncedGif id="found" post={match.post} seconds={file.gif.seconds} alt={label} onProblem={still} />
        )}
      </span>
      <figcaption>From e621 #{match.post}</figcaption>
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

/** What Compare says about the two pictures. */
function Verdict({ kind, original }: { kind: "checked" | "same" | "moving" | "alike"; original: number }) {
  const verdicts = {
    checked: (
      <>
        <strong>The same picture, as you said.</strong> This copy goes from Telegram with message #{original}, once
        you favorite or skip that one.
      </>
    ),
    same: (
      <>
        <strong>Same file.</strong> Message #{original} already holds this very picture, so this copy can go.
      </>
    ),
    moving: (
      <>
        <strong>They only look alike.</strong> Play both: their start can match while the rest differs. If anything
        differs, press They are different: both stay, unrelated from then on. If they are the same video, press They
        are the same: nothing happens now, and this copy goes with message #{original} once you favorite or skip
        that one.
      </>
    ),
    alike: (
      <>
        <strong>They only look alike.</strong> Check the faces, colours, text and size. If anything differs, press
        They are different: both stay, unrelated from then on. If they are the same, press They are the same:
        nothing happens now, and this copy goes with message #{original} once you favorite or skip that one.
      </>
    ),
  };
  return verdicts[kind];
}

/** A Compare button, shown when its action is given, that closes the dialog before running it. */
function CloseThen({ close, run, className, title, children }: {
  close: () => void;
  run?: () => void;
  className?: string;
  title?: string;
  children: ReactNode;
}) {
  if (!run) return null;
  return (
    <button
      className={className}
      title={title}
      onClick={() => {
        close();
        run();
      }}
    >
      {children}
    </button>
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
  /** A video or GIF: both play, side by side and in step. */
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
  const [together] = useState(() => new Together());
  useModalZoom(dialog);
  const close = () => dialog.current?.close();
  const side = (number: number, still: string, text: string) =>
    moving ? (
      <SyncedVideo id={String(number)} src={`/video/${number}`} poster={still} label={`The video of message ${number}`} controls />
    ) : (
      <img src={still} alt={text} />
    );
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
        <Verdict original={original} kind={checked ? "checked" : same ? "same" : moving ? "moving" : "alike"} />
      </p>
      <TogetherContext.Provider value={together}>
        <div className="viewer-pics">
          <figure>
            <span className="pic-frame">{side(message, large(mine), `The picture of message ${message}, larger`)}</span>
            <figcaption>This card · message #{message}</figcaption>
          </figure>
          <figure>
            <span className="pic-frame">{side(original, `/full/${original}`, `The picture of message ${original}, larger`)}</span>
            <figcaption>The older message #{original}</figcaption>
          </figure>
        </div>
      </TogetherContext.Provider>
      <p className="compare-actions">
        <CloseThen className="compare-delete" close={close} run={onDelete}>Delete #{message} from Telegram</CloseThen>
        <CloseThen title="Both stay, and the two cards are no longer linked" close={close} run={onDifferent}>
          They are different
        </CloseThen>
        <CloseThen title="Nothing happens now: this copy goes from Telegram with the older card once you favorite or skip it"
                   close={close} run={onSame}>
          They are the same
        </CloseThen>
        {same && onDelete && <button onClick={close}>Not now</button>}
      </p>
    </dialog>
  );
}

/** Every message of a card side by side, the card's own first, each with a button that takes it out of the card when
 * it isn't the same picture. A copy already deleted from Telegram has none. */
export function Copies({ mine, copies, onTakeOut, onClose }: {
  /** The card's own picture, as its sheet shows it. */
  mine?: string;
  copies: { message: number; note: "same file" | "looks alike" | null; deleted?: boolean }[];
  onTakeOut: (message: number) => void;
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
      className="viewer viewer-compare viewer-copies"
      aria-label={`The ${copies.length} copies of message ${copies[0].message}`}
      onClose={onClose}
      onClick={(event) => event.target === dialog.current && close()}
      onDoubleClick={toggleZoom}
      onMouseMove={followPointer}
    >
      <button className="viewer-close" onClick={close} aria-label="Close">
        ✕
      </button>
      <p className="compare-verdict">
        <strong>The program found the same picture in these messages.</strong> Add favorites it and deletes them all
        from Telegram. If one isn't the same picture, take it out: it stays in Telegram, with a card of its own.
      </p>
      <div className="viewer-pics" style={{ gridTemplateColumns: `repeat(${copies.length}, minmax(0, 1fr))` }}>
        {copies.map(({ message, note, deleted }, i) => (
          <figure key={message}>
            <span className="pic-frame">
              <img src={i === 0 && mine ? large(mine) : `/full/${message}`} alt={`The picture of message ${message}, larger`} />
            </span>
            <figcaption>
              #{message}{i === 0 ? " · this card" : note ? ` · ${note}` : ""}{deleted ? " · deleted from Telegram" : ""}
            </figcaption>
            {!deleted && (
              <CloseThen title="This copy isn't favorited with the others and stays in Telegram, with a card of its own"
                         close={close} run={() => onTakeOut(message)}>
                Not the same picture
              </CloseThen>
            )}
          </figure>
        ))}
      </div>
    </dialog>
  );
}

/** Your picture beside the e621 versions of the post its card found, that post too in case Wrong match was a
 * mistake, to pick the one that is your picture. */
export function Versions({ mine, message, post, onPick, onKeep, onDelete, onClose }: {
  mine?: string;
  message: number;
  /** The post you said isn't your picture. */
  post: string;
  onPick: (post: string) => void;
  /** None of them: keeps the message in Telegram for good. */
  onKeep?: () => void;
  /** None of them: deletes the message from Telegram with nothing favorited, after asking. */
  onDelete?: () => void;
  onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [found, setFound] = useState<string[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  useModalZoom(dialog);
  useEffect(() => {
    fetchVersions(message).then(setFound, (error: unknown) => setProblem(error instanceof Error ? error.message : String(error)));
  }, [message]);
  const close = () => dialog.current?.close();
  const posts = found ?? [];
  return (
    // As in the viewer: a click on the backdrop closes it, as Escape and the buttons do, and zoom is an extra.
    // oxlint-disable-next-line jsx-a11y/no-noninteractive-element-interactions, jsx-a11y/click-events-have-key-events
    <dialog
      ref={dialog}
      className="viewer viewer-compare viewer-copies"
      aria-label={`Other versions of e621 #${post}`}
      onClose={onClose}
      onClick={(event) => event.target === dialog.current && close()}
      onDoubleClick={toggleZoom}
      onMouseMove={followPointer}
    >
      <button className="viewer-close" onClick={close} aria-label="Close">
        ✕
      </button>
      <p className="compare-verdict" role="status">
        {problem ?? (found === null
          ? "Asking e621 for the other versions…"
          : posts.every((other) => other === post)
            ? `e621 links no other version to #${post}. Pick it if Wrong match was a mistake; else the message stays in Telegram: Keep it, or leave it for later.`
            : "Pick the version that is your picture: it goes in your favorites and the message leaves Telegram.")}
      </p>
      {found !== null && (onKeep || onDelete) && (
        <p className="compare-actions">
          <span>None of these:</span>
          <CloseThen title="The message stays in Telegram for good, and the card goes to Kept" close={close} run={onKeep}>
            Keep in Telegram
          </CloseThen>
          <CloseThen className="compare-delete" title="Deletes the message from Telegram with nothing favorited, after asking"
                     close={close} run={onDelete}>
            Delete from Telegram
          </CloseThen>
        </p>
      )}
      <div className="viewer-pics" style={{ gridTemplateColumns: `repeat(${posts.length + 1}, minmax(0, 1fr))` }}>
        <figure>
          <span className="pic-frame">
            {mine && <img src={large(mine)} alt={`The picture of message ${message}, larger`} />}
          </span>
          <figcaption>Your picture · message #{message}</figcaption>
        </figure>
        {posts.map((other) => (
          <figure key={other}>
            <span className="pic-frame">
              <img src={`/e621/${other}?size=large`} alt={`e621 #${other}, larger`} />
            </span>
            <figcaption>e621 #{other}{other === post && " · the match found"}</figcaption>
            <CloseThen title={`Adds e621 #${other} to your favorites and deletes the message from Telegram`}
                       close={close} run={() => onPick(other)}>
              This one
            </CloseThen>
          </figure>
        ))}
      </div>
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

/** A click on the backdrop closes the dialog; a choice marked `data-next` also opens the next card. */
function clickIn(event: MouseEvent, dialog: HTMLDialogElement | null) {
  if (event.target === dialog) dialog.close();
  else if ((event.target as Element).closest(".viewer-actions [data-next]")) stepTo(dialog, 1);
}

/** Your picture beside what the card found, or the one of them there is. */
function Pictures({ mine, match, matches, video, gone }: Pick<Props, "mine" | "match" | "video"> & {
  matches: Match[];
  gone: boolean;
}) {
  // Your video, and the e621 post's own video or GIF when it has one, start over together.
  const playsBeside = video !== undefined && match !== undefined && !onFa(match);
  const Shown = playsBeside ? FoundMoving : Found;
  return (
    <div className={`viewer-pics${mine && match ? "" : " viewer-one"}`}>
      {mine && <Yours mine={mine} video={video} gone={gone} />}
      {match && <Shown match={match} matches={matches} />}
    </div>
  );
}

/** Both pictures of a card, larger, in a modal dialog. */
export default function Viewer({ mine, match, matches = [], video, gone = false, message, actions, onClose }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  useModalZoom(dialog);
  useEffect(() => fetchNext(dialog.current), []);
  const [together] = useState(() => new Together());
  return (
    // A click on the backdrop closes the dialog, as Escape and the Close button do; the arrow keys and zoom are
    // extras on top of the buttons.
    // oxlint-disable-next-line jsx-a11y/no-noninteractive-element-interactions
    <dialog
      ref={dialog}
      className="viewer"
      aria-label="Both pictures, larger"
      onClose={onClose}
      onClick={(event) => clickIn(event, dialog.current)}
      onDoubleClick={toggleZoom}
      onMouseMove={followPointer}
      onKeyDown={(event) => stepToNeighbour(event, dialog.current)}
    >
      <button className="viewer-close" onClick={() => dialog.current?.close()} aria-label="Close">
        ✕
      </button>
      <ShowInTelegram message={message} />
      <TogetherContext.Provider value={together}>
        <Pictures mine={mine} match={match} matches={matches} video={video} gone={gone} />
      </TogetherContext.Provider>
      {actions && <div className="viewer-actions">{actions}</div>}
      <TextOfMessage message={message} />
      <StepButtons dialog={dialog} />
    </dialog>
  );
}
