import { createContext, useContext, useEffect, useRef, useState } from "react";

interface Player {
  start: () => void;
  /** Pauses or resumes the picture where it is; absent for one that can't, such as a GIF. */
  hold?: (paused: boolean) => void;
  ready: boolean;
  done: boolean;
}

/** Plays the moving pictures of a viewer in step: each plays one round, and when the longest is done they all start
 * over together. A lone one loops on its own. One that becomes ready later, such as the e621 side of your video,
 * starts everyone over with it instead of making the others wait. */
export class Together {
  private players = new Map<string, Player>();

  /** Pausing or resuming one picture does the same to the others that are still playing their round. */
  hold(key: string, paused: boolean) {
    for (const [other, player] of this.players) {
      if (other !== key && !player.done) player.hold?.(paused);
    }
  }

  join(key: string, start: () => void, hold?: (paused: boolean) => void) {
    this.players.set(key, { start, hold, ready: false, done: false });
  }

  /** A player that can't play, or turned out to be a still picture, stops holding the others back. */
  /** The others start over if they were only waiting for this one; one still loading is left to start when ready. */
  leave(key: string) {
    this.players.delete(key);
    if ([...this.players.values()].some((player) => player.done)) this.startIf((player) => player.done || !player.ready);
  }

  /** Only a player's first "ready" counts: a video says it again after every restart. */
  ready(key: string) {
    const player = this.players.get(key);
    if (!player || player.ready) return;
    player.ready = true;
    if (!this.startIf((other) => other.ready)) player.start();
  }

  finished(key: string) {
    const player = this.players.get(key);
    if (player) player.done = true;
    // One still loading has no round to wait for.
    this.startIf((other) => other.done || !other.ready);
  }

  /** Starts every player over when `all` holds for each; false when it doesn't. */
  private startIf(all: (player: Player) => boolean): boolean {
    const players = [...this.players.values()];
    if (players.length === 0 || !players.every(all)) return false;
    for (const player of players) {
      player.done = false;
      player.start();
    }
    return true;
  }
}

export const TogetherContext = createContext<Together | null>(null);

/** Joins the viewer's group under `key` while mounted; `start` must restart the picture from its first frame. */
function useTogether(together: Together | null, key: string, start: () => void, hold?: (paused: boolean) => void) {
  const latest = useRef(start);
  const canHold = hold !== undefined;
  const latestHold = useRef(hold);
  useEffect(() => {
    latest.current = start;
    latestHold.current = hold;
  });
  useEffect(() => {
    together?.join(key, () => latest.current(), canHold ? (paused) => latestHold.current?.(paused) : undefined);
    return () => together?.leave(key);
  }, [together, key, canHold]);
}

/** A video that plays in step with the viewer's other moving picture instead of looping on its own. */
export function SyncedVideo({ id, src, poster, label, controls = false, onProblem, onPlaying }: {
  id: string;
  src: string;
  poster?: string;
  label: string;
  controls?: boolean;
  onProblem?: () => void;
  onPlaying?: () => void;
}) {
  const video = useRef<HTMLVideoElement>(null);
  const [started, setStarted] = useState(false);
  const together = useContext(TogetherContext);
  useTogether(together, id, () => {
    const element = video.current;
    if (!element) return;
    element.currentTime = 0;
    element.play().catch((problem: unknown) => console.warn("[developer] a video would not play:", problem));
  }, (paused) => {
    const element = video.current;
    if (!element || element.paused === paused) return;
    if (paused) element.pause();
    else element.play().catch((problem: unknown) => console.warn("[developer] a video would not resume:", problem));
  });
  return (
    <video
      ref={video}
      src={src}
      // The poster only covers the wait for the first frame: shown again on each restart, it blinks.
      poster={started ? undefined : poster}
      controls={controls}
      data-controls={controls ? "" : undefined}
      muted={!controls}
      playsInline
      preload="auto"
      aria-label={label}
      onCanPlay={() => together?.ready(id)}
      onPlaying={() => {
        setStarted(true);
        onPlaying?.();
      }}
      onEnded={() => together?.finished(id)}
      // The end of a round pauses a video too; only a pause or play of yours reaches the other side.
      onPause={(event) => !event.currentTarget.ended && together?.hold(id, true)}
      onPlay={() => together?.hold(id, false)}
      onError={() => {
        together?.leave(id);
        onProblem?.();
      }}
    />
  );
}

/** How long a GIF frame with no delay, or one under 20 ms, shows: web views slow those down to 100 ms. */
const SLOW_FRAME_MS = 100;

/** A copy of `gif` that plays one round and stops on its last frame, and how long that round lasts in ms. The
 * NETSCAPE block that makes a GIF loop is renamed, so web views no longer read it. */
export function playOnce(gif: Uint8Array<ArrayBuffer>): { bytes: Uint8Array<ArrayBuffer>; ms: number } {
  const bytes = gif.slice();
  const skipBlocks = (at: number) => {
    while (at < bytes.length && bytes[at] !== 0) at += bytes[at] + 1;
    return at + 1;
  };
  const table = (flags: number) => ((flags & 0x80) !== 0 ? 3 * 2 ** ((flags & 0x07) + 1) : 0);
  let at = 13 + table(bytes[10]);
  let ms = 0;
  while (at < bytes.length && bytes[at] !== 0x3b) {
    if (bytes[at] === 0x21) {
      const label = bytes[at + 1];
      if (label === 0xf9) {
        const delay = (bytes[at + 4] | (bytes[at + 5] << 8)) * 10;
        ms += delay < 20 ? SLOW_FRAME_MS : delay;
      }
      const name = String.fromCharCode(...bytes.subarray(at + 3, at + 11));
      if (label === 0xff && (name === "NETSCAPE" || name === "ANIMEXTS")) bytes[at + 3] = 0x58; // "X"
      at = skipBlocks(at + 2);
    } else if (bytes[at] === 0x2c) {
      at = skipBlocks(at + 10 + table(bytes[at + 9]) + 1);
    } else {
      break; // damaged: play what was read
    }
  }
  return { bytes, ms };
}

/** An e621 GIF that plays in step with your video: one round, then it waits on its last frame. */
export function SyncedGif({ id, post, seconds, alt, onProblem }: {
  id: string;
  post: string;
  seconds: number | null;
  alt: string;
  onProblem: () => void;
}) {
  const [gif, setGif] = useState<{ blob: Blob; ms: number } | null>(null);
  const [src, setSrc] = useState<string | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const together = useContext(TogetherContext);
  useTogether(together, id, () => {
    if (!gif) return;
    // A new address makes the web view decode the GIF again, from its first frame.
    setSrc(URL.createObjectURL(gif.blob));
    clearTimeout(timer.current);
    timer.current = setTimeout(() => together?.finished(id), gif.ms);
  });
  useEffect(() => {
    let current = true;
    fetch(`/e621/${post}/gif`)
      .then((response) => {
        if (!response.ok) throw new Error(`The program answered ${response.status}`);
        return response.arrayBuffer();
      })
      .then((buffer) => {
        if (!current) return;
        const { bytes, ms } = playOnce(new Uint8Array(buffer));
        const round = ms || (seconds ?? 0) * 1000;
        // With no length to wait for it would start over without pause: its still picture stands in.
        if (round <= 0) throw new Error("the GIF has no frames to play");
        setGif({ blob: new Blob([bytes], { type: "image/gif" }), ms: round });
      })
      .catch((problem: unknown) => {
        console.warn(`[developer] e621 GIF ${post} could not be read:`, problem);
        if (current) onProblem();
      });
    return () => {
      current = false;
      clearTimeout(timer.current);
    };
  }, [post, seconds, onProblem]);
  useEffect(() => {
    if (gif) together?.ready(id);
  }, [gif, together, id]);
  useEffect(() => () => {
    if (src) URL.revokeObjectURL(src);
  }, [src]);
  return src ? <img src={src} alt={alt} /> : <span className="viewer-wait" role="status">Loading the GIF…</span>;
}
