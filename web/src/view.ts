import { downloadedElsewhere, faWaiting, hasNumber, kindOf, rowsFor, sortRows, zipped, type Kind, type Outcome, type Row, type Sort } from "./api";

export const number = new Intl.NumberFormat();

export type Filter =
  | "all" | "would_favorite" | "manual" | "not_mine" | "failed" | "favorites" | "skipped" | "kept" | "downloaded"
  | "undone";

/** A card in Manual review because you said its match isn't your picture: it has its own tab. */
export const notMine = (row: Row) => row.matches.some((match) => match.wrong);

// Each tab past All shows one or more outcomes, and `only` the cards of those it keeps. The tabs that ask something
// of you come first. Manual review holds what the program could not favorite on e621.
export const tabs: Record<Exclude<Filter, "all">, { label: string; outcomes: Outcome[]; only?: (row: Row) => boolean }> = {
  would_favorite: { label: "To review", outcomes: ["would_favorite"] },
  manual: { label: "Manual review", outcomes: ["no_match", "twitter"], only: (row) => !notMine(row) },
  not_mine: { label: "Not my picture", outcomes: ["no_match", "twitter"], only: notMine },
  failed: { label: "Failed", outcomes: ["failed"] },
  favorites: { label: "Favorited", outcomes: ["favorited", "already"] },
  skipped: { label: "Skipped", outcomes: ["skipped"] },
  kept: { label: "Kept", outcomes: ["kept"] },
  downloaded: { label: "Downloaded", outcomes: ["downloaded"] },
  undone: { label: "Undone", outcomes: ["undone"] },
};
export const filters = ["all", ...Object.keys(tabs)] as Filter[];

export type ZipTab = keyof typeof zipped;
/** The outcomes of a tab that download as a zip; none in All. */
export const zipTabsOf = (filter: Filter) =>
  filter === "all" ? [] : tabs[filter].outcomes.filter((o): o is ZipTab => o in zipped);

/** The cards the page must ask for before it can show this view whole: "all", some outcomes, or null for none.
 * Only the newest cards come with the page, so a tab always asks for its own. All only needs every card once a
 * type or an order picks among them; until then it shows the newest. */
export function missingFor(filter: Filter, sort: Sort, kind: Kind): "all" | Outcome[] | null {
  if (filter === "all") return sort !== "usual" || kind !== "all" ? "all" : null;
  return tabs[filter].outcomes;
}

export const SORT_KEY = "sort";
export const sorts: [Sort, string][] = [
  ["usual", "Usual order"],
  ["chosen", "Latest choice first"],
  ["newest", "Newest message first"],
  ["oldest", "Oldest message first"],
  ["score", "Highest e621 score"],
  ["similar", "Most similar match"],
  ["copies", "Most copies in Telegram"],
];

export const KIND_KEY = "kind";
export const kinds: [Kind, string][] = [
  ["all", "All types"],
  ["image", "Images"],
  ["gif", "GIFs"],
  ["video", "Videos"],
  ["other", "Other (links, tweets)"],
];

/** The option saved under `key`, or the first of `options` when none is saved or storage is off. */
export function saved<T extends string>(key: string, options: [T, string][]): T {
  try {
    const value = localStorage.getItem(key);
    return options.find(([option]) => option === value)?.[0] ?? options[0][0];
  } catch {
    return options[0][0];
  }
}

/** Saves `value` for the next visit; `what` names it in the warning when storage refuses. */
export function remember(key: string, value: string, what: string) {
  try {
    localStorage.setItem(key, value);
  } catch (problem) {
    console.warn(`Could not remember ${what} after a reload.`, problem);
  }
}

export const LEFT_OUT_KEY = "twitter-left-out";

export function savedLeftOut(): Set<number> {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(LEFT_OUT_KEY) ?? "[]");
    return new Set(Array.isArray(value) ? value.filter((id): id is number => Number.isInteger(id)) : []);
  } catch (problem) {
    console.warn("Could not read the left-out sheets; starting with all of them picked.", problem);
    return new Set();
  }
}

export interface View {
  filter: Filter;
  sort: Sort;
  kind: Kind;
  /** The number searched for; it overrides the tab and the type. */
  searched: string | null;
  /** Picking Fur Affinity cards in To review: only cards with a Fur Affinity match waiting show. */
  faPick?: boolean;
}

/** The cards the wall shows for `view`, in order. A search finds its message whatever the type. */
export function visibleRows(rows: Row[], { filter, sort, kind, searched, faPick }: View,
                            copiesOf: Map<number, number[]>): Row[] {
  if (searched) return sortRows(rows.filter((row) => hasNumber(row, searched)), sort, copiesOf);
  const ofKind = kind === "all" ? rows : rows.filter((row) => kindOf(row) === kind);
  const only = filter === "all" ? undefined : tabs[filter].only;
  const shown = rowsFor(only ? ofKind.filter(only) : ofKind, filter === "all" ? "all" : tabs[filter].outcomes);
  return sortRows(faPick ? shown.filter((row) => faWaiting(row).length > 0) : shown, sort, copiesOf);
}

/** What the zip bar counts in the shown cards. A duplicate of the same file isn't downloaded again, so it can't be
 * picked, and a left-out card also leaves out the other messages it stands for. */
export function zipPicks(visible: Row[], leftOut: Set<number>, copiesOf: Map<number, number[]>) {
  const pickRows = visible.filter((row) => !downloadedElsewhere(row));
  const leftOutRows = pickRows.filter((row) => leftOut.has(row.message));
  return {
    pickRows,
    leftOutRows,
    lookAlikes: pickRows.filter((row) => row.duplicate && !leftOut.has(row.message)),
    skipped: leftOutRows.flatMap((row) => [row.message, ...(copiesOf.get(row.message) ?? [])]),
    picked: pickRows.length - leftOutRows.length,
  };
}
