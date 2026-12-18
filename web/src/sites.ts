import { e621First, percent, type Match, type Row, type Tweet } from "./api";

export const onFa = (m: Match) => m.site === "furaffinity";
export const siteName = (m: Match) => (onFa(m) ? "Fur Affinity" : "e621");
export const pageOf = (m: Match) =>
  onFa(m) ? `https://www.furaffinity.net/view/${m.post}/` : `https://e621.net/posts/${m.post}`;

/** How the match was found, and how close it is. */
export function how(match: Match): string {
  if (match.via === "link") return `Direct ${siteName(match)} link`;
  if (match.via === "chosen") return "You picked this version";
  const probable = match.trusted ? "" : "Probable, check it · ";
  if (match.via === "fluffle") return `${probable}Fluffle, ${percent(match.score ?? 0)}% similar`;
  return `${probable}SauceNAO, ${percent((match.score ?? 0) / 100)}% similar`;
}

export function tweetHow(tweet: Tweet): string {
  const probable = tweet.trusted ? "" : "Probable, check it · ";
  return `${probable}${tweet.via === "fluffle" ? "Fluffle" : "SauceNAO"}, ${percent(tweet.score)}% similar`;
}

function onBluesky(tweet: Tweet): boolean {
  return new URL(tweet.url).hostname.endsWith("bsky.app");
}

export function place(tweet: Tweet): string {
  return onBluesky(tweet) ? "Bluesky" : "Twitter";
}

/** The account name in a tweet or Bluesky post link, or null for links without one. */
export function author(tweet: Tweet): string | null {
  const name = new URL(tweet.url).pathname.split("/")[onBluesky(tweet) ? 2 : 1];
  return name && name !== "i" && !name.startsWith("did:") ? name : null;
}

/** What a card found: its best match first, or the tweet of an image only X or Bluesky has. */
export interface Found {
  matches: Match[];
  main: Match | undefined;
  tweet: Tweet | undefined;
}

export function foundOf(row: Row): Found {
  const matches = e621First(row.matches);
  return { matches, main: matches[0], tweet: matches[0] ? undefined : row.tweets?.[0] };
}
