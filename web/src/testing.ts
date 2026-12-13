// Shared fixtures for the tests; not part of the page.
import { vi } from "vitest";
import type { Hub, Row, State } from "./api";

export const row = (message: number, outcome: Row["outcome"] = "no_match", extra: Partial<Row> = {}): Row => ({
  seq: message, message, date: null, apply: true, outcome, source: "photo", images: [], matches: [],
  closest: null, missed: 1, notes: [], ...extra,
});

const noCounts = {
  favorited: 0, would_favorite: 0, already: 0, skipped: 0, undone: 0, kept: 0, gone: 0, no_match: 0, failed: 0,
  twitter: 0, downloaded: 0,
};

export const state = (extra: Partial<State> = {}, counts: Partial<State["counts"]> = {}): State => ({
  running: false, auto_running: false, workers: 4, total: null, done: null, position: 0,
  sauce: { remaining: 80, off: null }, fluffle: null, counts: { ...noCounts, ...counts }, notices: [], seq: 1, rows: [],
  history: 0, to_clear: 0, chat: "Art", auto_rule: { match: 0.95, score: 20, fa_ratio: 0.05, fa_views: 100 },
  job: null, nuking: false, ...extra,
});

export const hub = (extra: Partial<Hub> = {}): Hub => ({
  step: "ready", problem: null, account: "Ann", chats: [{ id: "me", name: "Saved Messages", kind: "saved" }],
  active: "me", delete_after: false, delete_skipped: false, e621_user: "ann", ...extra,
});

export const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

type Answer = Response | ((init: RequestInit | undefined, url: string) => Response | Promise<Response>);

/** Stubs `fetch`: each request gets the answer of the first route its address starts with; others fail with 404.
 * Returns the mock, to read the requests sent. */
export function serve(routes: Record<string, Answer>) {
  const fetch = vi.fn<typeof globalThis.fetch>(async (input, init) => {
    const url = String(input);
    const route = Object.keys(routes).find((path) => url.startsWith(path));
    if (!route) return new Response(`No route for ${url}`, { status: 404 });
    const answer = routes[route];
    return typeof answer === "function" ? answer(init, url) : answer.clone();
  });
  vi.stubGlobal("fetch", fetch);
  return fetch;
}

/** The JSON bodies sent to `path`. */
export const sent = (fetch: ReturnType<typeof serve>, path: string): unknown[] =>
  fetch.mock.calls.filter(([url]) => String(url).startsWith(path)).map(([, init]) => JSON.parse(String(init?.body)));

// jsdom has no modal dialogs: these open and close one as a browser does, close firing its "close" event.
HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
  this.open = true;
};
HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
  if (!this.open) return;
  this.open = false;
  this.dispatchEvent(new Event("close"));
};
