import { useEffect, useRef, useState, type ReactNode } from "react";
import type { Match, Tweet } from "./api";
import { onFa, place } from "./sites";

/** Fluffle's thumbnails come through this program, so the browser's blockers can't stop them. */
const proxied = (url: string) => {
  const parsed = URL.parse(url);
  return parsed?.hostname === "content.fluffle.xyz" ? `/fluffle${parsed.pathname}` : url;
};
/** A picture and where it comes from: `from` names the site, `note` how the picture got here, when it matters. */
export interface Pic {
  src: string;
  from: string;
  post?: string;
  note?: string;
}
/** The pictures of a match, best first: the next one is tried when one fails to load. A Fur Affinity copy falls
 * back to the e621 post of the same picture. The full Fur Affinity image needs its page, which Cloudflare often
 * blocks for this program, so the search's own preview comes first. */
export function picturesOf(m: Match, matches: Match[], large = false): Pic[] {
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
export const fromLine = (pic: Pic, withPost = false) =>
  `${pic.from}${withPost && pic.post ? ` #${pic.post}` : ""}${pic.note ? ` · ${pic.note}` : ""}`;
export function tweetPicture(tweet: Tweet): Pic {
  const fluffle = URL.parse(tweet.thumb ?? "")?.hostname.endsWith("fluffle.xyz");
  return { src: tweet.thumb ?? "", from: place(tweet), note: fluffle ? "Fluffle preview" : undefined };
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

/** Which of `pics` to show: each is tried twice, as a busy server or a slow Telegram can fail a picture once, the
 * second time after RETRY_AFTER. `failed` moves on; with none left, `why` tells why the last one is missing. */
function useAttempts(pics: Pic[]) {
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
  return { pic, src, why, failed };
}

/** An image that tries each of `pics` in turn until one loads; `wrap` places it next to the one it shows. With
 * none left it says why. */
export function Fallback({ pics, alt, className, wrap }: {
  pics: Pic[];
  alt: string;
  className?: string;
  wrap: (image: ReactNode, shown: Pic | undefined) => ReactNode;
}) {
  const { pic, src, why, failed } = useAttempts(pics);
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
export function Slot({ children, from }: { children: ReactNode; from?: string }) {
  return (
    <span className="pic-slot">
      {children}
      <span className="pic-from" title={from}>{from ?? " "}</span>
    </span>
  );
}

export function Picture({ pics, alt }: { pics: Pic[]; alt: string }) {
  return (
    <Fallback className="pic" pics={pics} alt={alt}
              wrap={(image, shown) => <Slot from={shown && fromLine(shown)}>{image}</Slot>} />
  );
}
