/** "gone": Fur Affinity no longer has the submission, so there is nothing to favorite. */
export type MatchState = "favorited" | "would_favorite" | "already" | "skipped" | "undone" | "gone";
/** "kept": a card you keep in Telegram; it shows in its own tab whatever its matches say. */
export type Outcome = MatchState | "no_match" | "failed" | "twitter" | "downloaded" | "kept";

export interface Match {
  post: string;
  /** "chosen": you picked this version with Find the right version. */
  via: "fluffle" | "saucenao" | "link" | "chosen";
  /** Fluffle: 0 to 1, higher is closer to a copy. SauceNAO: similarity in percent. Links: null. */
  score: number | null;
  /** False for a probable match that a person should check before favoriting. */
  trusted: boolean;
  /** Where the post is; e621 when missing. */
  site?: "furaffinity";
  /** Fur Affinity thumbnail found by Fluffle. */
  thumb?: string | null;
  state?: MatchState;
  /** Favorited by the automatic rule, not by a click. */
  auto?: boolean;
  /** You said the post isn't your picture: it never waits for a choice nor counts as saved, so the message stays
   * in Telegram. It can still be favorited because you like it. */
  wrong?: boolean;
  /** You said the post is your picture, so once in your favorites it counts as saved even when `probable`. */
  mine?: boolean;
  /** Below the automatic rule's similarity: in your favorites it may still be another version of the picture, so it
   * counts as saved only once you say it is yours. */
  probable?: boolean;
  /** The e621 post's score, when the automatic rule asked for it. */
  post_score?: number;
  /** The Fur Affinity submission's views and favorites, when the automatic rule read them. */
  views?: number;
  faves?: number;
  /** The post was already in your favorites when checked, but the match may be another picture (a probable match,
   * or a video's frame), so it waits for you instead of counting as saved. */
  in_favorites?: boolean;
  /** e621 has other versions of the drawing about as like the picture: you tell which it is. */
  close_versions?: boolean;
  /** For a video or GIF: how the e621 post compares with it. */
  fit?: Fit;
}

/** How an e621 post compares with a video or GIF without opening either; a missing field is unknown. */
export interface Fit {
  /** As long, within a second. */
  length?: boolean;
  /** The same width to height. */
  shape?: boolean;
  /** The post is a video or GIF, not a still picture. */
  moving: boolean;
  /** How long the post lasts. */
  seconds?: number;
}

/** Where an image found nowhere but X is on X. */
export interface Tweet {
  url: string;
  via: "fluffle" | "saucenao";
  /** 0 to 1, higher is closer to a copy. */
  score: number;
  trusted: boolean;
  thumb: string | null;
  /** How many people liked the post (null when unknown), and whether you did. */
  like?: { count: number | null; liked: boolean };
}

export interface Row {
  seq: number;
  /** The site this card's post was liked on, for cards imported from Bluesky or X likes; missing for Telegram. */
  liked_on?: LikesSite;
  /** Grows with each choice made: higher on the card chosen last. Missing on a card never chosen. */
  chosen?: number;
  message: number;
  date: string | null;
  apply: boolean;
  outcome: Outcome;
  /** Kept in Telegram: never deleted there, and its matches wait until it is put back. */
  kept?: boolean;
  source: string | null;
  images: string[];
  matches: Match[];
  closest: Match | null;
  missed: number;
  notes: string[];
  /** Only on rows whose image only X has; best first. */
  tweets?: Tweet[];
  error?: string;
  /** The message was deleted from Telegram after favoriting; only a still picture of it was kept. */
  deleted?: boolean;
  /** The oldest earlier message with the same picture. `same`: the same Telegram file; otherwise it only looks
   * the same, and can be another version of it. */
  /** `checked`: a look-alike you called the same picture; it goes from Telegram with the older card. */
  duplicate?: { of: number; same: boolean; checked?: boolean };
  /** A video or GIF, whatever led to its post. Older cards only say so by their source. */
  moving?: boolean;
  /** How many seconds a video or GIF lasts, when Telegram said. */
  seconds?: number;
}

/** Whether a card is a video or GIF: only a frame of it is searched and kept. */
export const isMoving = (row: Row) => Boolean(row.moving) || row.source === "video" || row.source === "gif";

export type Counts = Record<Outcome, number>;

export interface State {
  /** A check of messages or misses is going. */
  running: boolean;
  /** Auto-favoriting the waiting matches is going; it runs beside a check. */
  auto_running: boolean;
  workers: number;
  total: number | null;
  done: number | null;
  position: number;
  sauce: { remaining: number | null; off: string | null };
  /** Fluffle's answer to the last search: reachable, at its request limit, or down; null before any search. */
  fluffle: "online" | "limited" | "offline" | null;
  counts: Counts;
  notices: string[];
  seq: number;
  rows: Row[];
  history: number;
  /** Fur Affinity posts you picked that the browser hasn't favorited yet. */
  fa_left?: number;
  /** Checked messages whose pictures are all in your favorites, still in Telegram; 0 unless config.json deletes. */
  to_clear: number;
  /** The chat being checked, by name. */
  chat: string;
  /** Page runs favorite a match on their own at this Fluffle closeness (0 to 1) and e621 score. */
  auto_rule: AutoRule;
  /** What the running check does: "check" new messages and videos, "recheck" the misses, or "clear" Telegram. */
  job: "check" | "recheck" | "clear" | null;
  /** The auto-favoriting going on favorites every waiting match, whatever the rule. */
  nuking: boolean;
  /** A Bluesky account is connected, so its posts can be liked. */
  bluesky?: boolean;
  /** Messages that leave Telegram unless you press Undo, and the milliseconds left. */
  deleting?: { message: number; left_ms: number }[];
}

const token = document.querySelector<HTMLMetaElement>('meta[name="token"]')?.content ?? "";

async function post<T>(path: string, body: unknown): Promise<T> {
  const response = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Token": token },
    body: JSON.stringify(body),
  });
  if (!response.ok) throw new Error((await response.text()) || `The program answered ${response.status}`);
  return response.json() as Promise<T>;
}

const send = (path: string, body: unknown) => post<State>(path, body);

/** The text to show for a failed request or any other thrown value. */
export const messageOf = (problem: unknown) => (problem instanceof Error ? problem.message : String(problem));

export async function fetchState(after: number): Promise<State> {
  const response = await fetch(`/api/state?after=${after}`);
  if (!response.ok) throw new Error(`The program answered ${response.status}`);
  return response.json() as Promise<State>;
}

/** The number someone typed, without a leading # or spaces; null when it isn't a number. */
export function searchNumber(text: string): string | null {
  const wanted = text.trim().replace(/^#/, "");
  return /^\d+$/.test(wanted) ? wanted : null;
}

/** Whether a card is about this message number, or has a match with this post number. */
export const hasNumber = (row: Row, wanted: string) =>
  String(row.message) === wanted || row.matches.some((m) => m.post === wanted);

/** A saved message's own text and the links Telegram marked in it. */
export interface MessageText {
  text: string;
  links: string[];
}

/** The text of a saved message, as Telegram has it; empty once the message was deleted there. */
export async function fetchText(message: number): Promise<MessageText> {
  const response = await fetch(`/text/${message}`);
  if (!response.ok) throw new Error((await response.text()) || `The program answered ${response.status}`);
  return response.json() as Promise<MessageText>;
}

/** What an e621 post plays: its video, its GIF with how long one round lasts, or null for a still picture. */
export type Moving = { video: { url: string } } | { gif: { url: string; seconds: number | null } } | null;

export async function fetchMoving(post: string): Promise<Moving> {
  const response = await fetch(`/e621/${post}/moving`);
  if (!response.ok) throw new Error((await response.text()) || `The program answered ${response.status}`);
  return response.json() as Promise<Moving>;
}

/** Every card with the number, also ones too old to have come with the page. */
export async function findRows(wanted: string): Promise<Row[]> {
  const response = await fetch(`/api/find?q=${encodeURIComponent(wanted)}`);
  if (!response.ok) throw new Error((await response.text()) || `The program answered ${response.status}`);
  return ((await response.json()) as { rows: Row[] }).rows;
}

/** Every card with one of `outcomes`, or every card for "all", however old: the page only comes with the newest. */
export async function fetchTabRows(outcomes: "all" | readonly Outcome[]): Promise<Row[]> {
  const wanted = outcomes === "all" ? "all" : outcomes.join(",");
  const response = await fetch(`/api/rows?outcomes=${encodeURIComponent(wanted)}`);
  if (!response.ok) throw new Error((await response.text()) || `The program answered ${response.status}`);
  return ((await response.json()) as { rows: Row[] }).rows;
}

/** `done`: a Fur Affinity post you favorited yourself on the site. */
export type Choice = "favorite" | "skip" | "undo" | "done";

/** `misses`: search the earlier misses again instead of continuing with new messages. `clear`: delete from
 * Telegram the checked messages whose pictures are all in your favorites. */
/** The thresholds of the automatic favorites: closeness and Fur Affinity ratio as fractions of 1. */
export interface AutoRule {
  match: number;
  score: number;
  fa_ratio: number;
  fa_views: number;
}

/** Where liked posts are imported from; each import's cards carry it as `liked_on`. */
export type LikesSite = "bluesky" | "x";

export const start = (
  workers: number,
  job: "everything" | "messages" | "misses" | "auto" | "nuke" | "videos" | "clear" | LikesSite = "messages",
  rule?: AutoRule,
) =>
  send("/api/start", {
    workers, everything: job === "everything", misses: job === "misses", auto: job === "auto", nuke: job === "nuke", videos: job === "videos",
    clear: job === "clear", ...(job === "bluesky" || job === "x" ? { likes: job } : {}), ...(rule ? { rule } : {}),
  });
export const stop = (auto = false) => send("/api/stop", { auto });
export const openOnFa = (count: number) => send("/api/open-fa", { count });
/** Opens the picked Fur Affinity posts in the browser, a few at a time, where the userscript favorites them. */
export const favoriteOnFa = (posts: string[]) => send("/api/fa-favorite", { posts });
export const skipOnFa = (posts: string[]) => send("/api/fa-skip", { posts });
export const stopOnFa = () => send("/api/fa-stop", {});

/** The Fur Affinity posts of a card still waiting for a choice; none once the picture is in your e621 favorites. */
export function faWaiting(row: Row): string[] {
  const inE621 = row.matches.some((m) => !m.site && (m.state === "favorited" || m.state === "already"));
  return inE621 ? [] : row.matches.filter((m) => m.site === "furaffinity" && m.state === "would_favorite").map((m) => m.post);
}
/** Deletes from Telegram a message whose picture an older message holds; its card keeps a copy. */
export const deleteDuplicate = (message: number) => send("/api/delete-duplicate", { message });
/** Says a look-alike is another picture than the older message, so the two cards are no longer linked. */
export const markDifferent = (message: number) => send("/api/different", { message });
/** Says a look-alike is the same picture: it goes from Telegram with the older card once that one is done. */
export const markSame = (message: number) => send("/api/same", { message });
/** Keeps a card's message in Telegram, or puts the card back where it was. */
export const keepCard = (message: number, kept: boolean) => send("/api/keep", { message, kept });
export const markWrong = (message: number, post: string, site: Match["site"], wrong: boolean, only = false) =>
  send("/api/wrong", { message, post, site: site ?? null, wrong, ...(only ? { only } : {}) });
/** The other e621 versions of the post a card found, for a card whose match you called wrong. */
export async function fetchVersions(message: number): Promise<string[]> {
  const response = await fetch(`/api/versions?message=${message}`);
  if (!response.ok) throw new Error((await response.text()) || `The program answered ${response.status}`);
  return ((await response.json()) as { posts: string[] }).posts;
}
/** Makes the picked version the card's match and favorites it; its message then leaves Telegram. */
export const pickVersion = (message: number, post: string) => send("/api/version", { message, post });
/** Deletes the messages of a card whose e621 match you called wrong, favoriting nothing. */
export const deleteUnmatched = (message: number) => send("/api/delete-unmatched", { message });
/** Takes back the deletes from Telegram still waiting: their messages stay, kept in Telegram. */
export const undoDelete = () => send("/api/undo-delete", {});
export const likeTweet = (message: number, url: string, liked: boolean) => send("/api/like", { message, url, liked });
export const showInTelegram = (message: number) => send("/api/show-in-telegram", { message });
/** `site` tells an e621 post (undefined) from a Fur Affinity one with the same number. */
export const choose = (message: number, post: string, site: Match["site"], action: Choice) =>
  send("/api/choose", { message, post, site: site ?? null, action });

/** New rows go at the bottom, oldest first. A changed row keeps its place, so nothing on screen jumps. */
export function mergeRows(current: Row[], changed: Row[]): Row[] {
  if (changed.length === 0) return current;
  const updates = new Map(changed.map((row) => [row.message, row]));
  const kept = current.map((row) => {
    const update = updates.get(row.message);
    updates.delete(row.message);
    // An answer that left before a newer one arrived carries an older copy of the row.
    return update && update.seq >= row.seq ? update : row;
  });
  const fresh = [...updates.values()].sort((a, b) => a.seq - b.seq);
  return [...kept, ...fresh];
}


/** A 0-to-1 closeness as a percentage with one decimal, rounded down: a card never shows a number a rule
 * didn't see. The tiny addition keeps 0.29 at 29, which floating point stores as 28.999…. */
export const percent = (fraction: number) => Math.floor(fraction * 1000 + 1e-6) / 10;

/** The tabs whose pictures download as one zip. */
export const zipped = { twitter: "/twitter.zip", no_match: "/no-match.zip" } as const;

/** A duplicate the zips leave out, as the program does: the same file is in an older message, or it was deleted. */
export const downloadedElsewhere = (row: Row) => Boolean(row.duplicate && (row.duplicate.same || row.deleted));

/** Which messages stay out of a download goes to the program first: thousands of numbers don't fit in an address. */
export async function zipSelection(leftOut: number[]): Promise<string> {
  const response = await fetch("/api/zip-selection", {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Token": token },
    body: JSON.stringify({ skip: leftOut }),
  });
  if (!response.ok) throw new Error((await response.text()) || `The program answered ${response.status}`);
  return ((await response.json()) as { selection: string }).selection;
}

export const zipOf = (tab: keyof typeof zipped, selection: string) => `${zipped[tab]}?selection=${selection}`;

/** The matches with e621 first, the order a card shows them in. Older results can have Fur Affinity first. */
export const e621First = (matches: Match[]): Match[] =>
  [...matches].sort((a, b) => Number(a.site === "furaffinity") - Number(b.site === "furaffinity"));

/** What a row found. Rows that found the same post, or the same tweet, show as one card. */
function findOf(row: Row): string {
  const main = e621First(row.matches)[0];
  // A copy you said isn't the same picture is a card of its own, as the program's copies() has it.
  // A picture with other versions of its drawing about as like it is never a copy of another card's picture.
  if (main?.close_versions) return `message:${row.message}`;
  if (main) return `${main.site ?? "e621"}:${main.post}${main.wrong ? ":wrong" : ""}`;
  return row.tweets?.[0]?.url ?? `message:${row.message}`;
}

/** Each message → the other messages that found the same thing, oldest first. */
export function copies(rows: Row[]): Map<number, number[]> {
  const byFind = new Map<string, number[]>();
  for (const row of rows) byFind.set(findOf(row), [...(byFind.get(findOf(row)) ?? []), row.message]);
  const others = new Map<number, number[]>();
  for (const messages of byFind.values())
    for (const message of messages) others.set(message, messages.filter((other) => other !== message).sort((a, b) => a - b));
  return others;
}

/** Another message on the same card, and how its picture relates to the card's: the same Telegram file, a
 * look-alike, or null when nothing ties them (another picture that found the same post, such as a set's next page). */
export interface Copy {
  message: number;
  note: "same file" | "looks alike" | null;
  /** Its message was deleted from Telegram already. */
  deleted?: boolean;
}

type Duplicate = Row["duplicate"];

/** Whether two copies of one older message are the same file: only when both are. */
const bothSame = (mine: Duplicate, theirs: Duplicate): boolean | null =>
  mine && theirs && mine.of === theirs.of ? mine.same && theirs.same : null;

/** Whether `other`'s picture is the same file as `row`'s (true), a look-alike (false), or not tied to it (null). */
function sameFile(row: Row, other: Row | undefined, message: number): boolean | null {
  const mine = row.duplicate, theirs = other?.duplicate;
  if (theirs?.of === row.message) return theirs.same;
  if (mine?.of === message) return mine.same;
  return bothSame(mine, theirs);
}

/** How `other`'s picture relates to `row`'s, from the duplicate links the program made. Two copies of one older
 * message are the same file only when both are. */
export function copyOf(row: Row, other: Row | undefined, message: number): Copy {
  const same = sameFile(row, other, message);
  return { message, note: same === null ? null : same ? "same file" : "looks alike", ...(other?.deleted ? { deleted: true } : {}) };
}

/** The cards one tab shows, one per find: every row, or the rows with one of `outcomes`. A tab with Favorited
 * puts the latest favorite first: a row's seq goes up each time it changes. */
export function rowsFor(rows: Row[], outcomes: "all" | readonly Outcome[]): Row[] {
  const picked = outcomes === "all" ? rows : rows.filter((row) => outcomes.includes(row.outcome));
  if (outcomes !== "all" && outcomes.includes("favorited")) picked.sort((a, b) => b.seq - a.seq);
  const shown = new Set<string>();
  return picked.filter((row) => !shown.has(findOf(row)) && Boolean(shown.add(findOf(row))));
}

/** What a message holds: "other" is a link, a tweet or a failed check. */
export type Kind = "all" | "image" | "gif" | "video" | "other" | LikesSite;

export function kindOf(row: Row): Exclude<Kind, "all" | LikesSite> {
  if (row.source === "photo" || row.source === "image file") return "image";
  if (row.source === "gif" || row.source === "video") return row.source;
  return "other";
}

/** Each order puts the best first; cards without the number go last. */
export type Sort = "newest" | "chosen" | "oldest" | "score" | "similar" | "copies";

/** How close a match is, 0 to 1: SauceNAO gives percent, and a link names the post itself. */
const closeness = (match: Match) =>
  match.via === "link" ? 1 : match.via === "saucenao" ? (match.score ?? 0) / 100 : (match.score ?? 0);

const best = (values: number[]) => (values.length ? Math.max(...values) : null);

/** When a message was saved, in ms; its number when the date is missing, as message numbers grow with time too. */
function when(row: Row): number {
  const time = row.date ? Date.parse(row.date) : NaN;
  return Number.isNaN(time) ? row.message : time;
}

const sortKeys: Record<Sort, (row: Row, copiesOf: Map<number, number[]>) => number | null> = {
  newest: (row) => when(row),
  oldest: (row) => -when(row),
  chosen: (row) => row.chosen ?? null,
  score: (row) => best(row.matches.flatMap((m) => (m.post_score === undefined ? [] : [m.post_score]))),
  similar: (row) => best(row.matches.map(closeness)),
  copies: (row, copiesOf) => 1 + (copiesOf.get(row.message)?.length ?? 0),
};

/** The cards in `sort` order, ties keeping their order. `copiesOf` maps a message to its other messages. */
export function sortRows(rows: Row[], sort: Sort, copiesOf: Map<number, number[]>): Row[] {
  const keyed = rows.map((row) => ({ row, key: sortKeys[sort](row, copiesOf) }));
  keyed.sort((a, b) => (a.key === null ? (b.key === null ? 0 : 1) : b.key === null ? -1 : b.key - a.key));
  return keyed.map(({ row }) => row);
}

const outcomeOrder: MatchState[] = ["favorited", "would_favorite", "already", "skipped", "undone"];
const stateAfter: Record<Choice, MatchState> = { favorite: "favorited", skip: "skipped", undo: "undone", done: "already" };

/** In your favorites, but maybe another version of the picture: the message stays in Telegram and the card waits in
 * To review until you say it is your picture. Mirrors outcomes.unconfirmed. */
export const unconfirmed = (m: Match): boolean =>
  (m.state === "favorited" || m.state === "already") && !!m.probable && !m.mine && !m.wrong;

/** Whether a match puts the picture in your favorites; mirrors outcomes.saved. */
const saved = (m: Match): boolean => (m.state === "favorited" || m.state === "already") && !m.wrong && !unconfirmed(m);

/** Whether a match counts towards the card's outcome. A Fur Affinity match still to favorite doesn't, once the
 * picture is in your e621 favorites. */
const counts = (m: Match, inFavorites: boolean): boolean =>
  !m.wrong && !(m.site === "furaffinity" && m.state === "would_favorite" && inFavorites);

/** A card's outcome from its matches; mirrors outcomes.outcome_of. */
function outcomeOf(matches: Match[]): Outcome {
  const inFavorites = matches.some((m) => !m.site && saved(m));
  const asking = !matches.some(saved);
  const counted = matches.filter((m) => counts(m, inFavorites))
    .map((m) => (asking && unconfirmed(m) ? "would_favorite" : m.state));
  return outcomeOrder.find((state) => counted.includes(state)) ?? "no_match";
}

/** The row as the server will return it after a successful choice; mirrors outcomes.outcome_of. */
export function predict(row: Row, post: string, site: Match["site"], action: Choice): Row {
  const matches = row.matches.map((m) =>
    m.post === post && (m.site ?? null) === (site ?? null) ? { ...m, state: stateAfter[action] } : m);
  return { ...row, matches, outcome: outcomeOf(matches) };
}

/** Where the welcome screen is: what it still needs from the person before the board can open. */
export type Step = "keys" | "phone" | "code" | "qr" | "password" | "chats" | "ready";
export type ChatId = number | "me";
export interface ChatInfo {
  id: ChatId;
  name: string;
  kind: "saved" | "channel" | "group" | "user";
}
export interface Hub {
  step: Step;
  /** Why Telegram could not be reached, when it could not. */
  problem: string | null;
  account: string | null;
  /** The chats to check, in the order of the list. */
  chats: ChatInfo[];
  active: ChatId | null;
  delete_after: boolean;
  delete_skipped: boolean;
  e621_user: string | null;
  /** The connected Bluesky handle, if any. */
  bluesky?: string | null;
  /** The X window holds a login. */
  x?: boolean;
  /** Start check also reads your Bluesky and X likes; off until you turn it on. */
  import_likes?: boolean;
  /** Fur Affinity favorites by the program are on: it found a login. */
  fa?: boolean;
  /** At the code step: where Telegram sent the code, in a sentence. */
  code_sent_by?: string | null;
  /** At the code step: Telegram can send the code another way. */
  code_other_way?: boolean;
  /** At the QR step: the code to scan with the Telegram app, as an SVG picture. */
  qr?: string | null;
}

export async function fetchHub(): Promise<Hub> {
  const response = await fetch("/api/hub");
  if (!response.ok) throw new Error(`The program answered ${response.status}`);
  return response.json() as Promise<Hub>;
}

export async function fetchChats(): Promise<ChatInfo[]> {
  const response = await fetch("/api/hub/chats");
  if (!response.ok) throw new Error((await response.text()) || `The program answered ${response.status}`);
  return response.json() as Promise<ChatInfo[]>;
}

const hubSend = (path: string, body: unknown = {}) => post<Hub>(`/api/hub/${path}`, body);
export const saveKeys = (keys: {
  api_id: string; api_hash: string; e621_user: string; e621_key: string; saucenao_key: string;
}) =>
  hubSend("keys", keys);
export const connectBluesky = (handle: string, password: string) => hubSend("bluesky", { handle, password });
/** Opens the X window to sign in; the answer comes once it closes. */
export const connectFa = () => hubSend("fa");
export const connectX = () => hubSend("x");
export const setImportLikes = (on: boolean) => hubSend("likes", { on });
export const sendPhone = (phone: string) => hubSend("phone", { phone });
export const sendCode = (code: string) => hubSend("code", { code });
export const sendPassword = (password: string) => hubSend("password", { password });
export const startOver = () => hubSend("restart");
export const sendCodeAnotherWay = () => hubSend("code-again");
export const signInWithQr = () => hubSend("qr");
export const retryHub = () => hubSend("retry");
/** CSS variables for the rail and toolbar from the desktop's color scheme (KDE); empty elsewhere. */
export async function fetchDesktopColors(): Promise<Record<string, string>> {
  const response = await fetch("/api/hub/colors");
  if (!response.ok) throw new Error(`colors: ${response.status}`);
  const colors: unknown = await response.json();
  if (typeof colors !== "object" || colors === null) return {};
  return Object.fromEntries(
    Object.entries(colors).filter(
      (entry): entry is [string, string] => entry[0].startsWith("--chrome-") && typeof entry[1] === "string",
    ),
  );
}

export const chooseChats = (ids: ChatId[], deleteAfter: boolean, deleteSkipped: boolean) =>
  hubSend("choose", { ids, delete_after: deleteAfter, delete_skipped: deleteSkipped });
export const activateChat = (id: ChatId) => hubSend("activate", { id });
export const logOut = () => hubSend("logout");
