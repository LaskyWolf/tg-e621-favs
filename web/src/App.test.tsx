import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import type { Match, Row, State } from "./api";
import { json, row, serve, sent, state } from "./testing";

const match = (post: string, extra: Partial<Match> = {}): Match =>
  ({ post, via: "fluffle", score: 0.95, trusted: true, state: "would_favorite", ...extra });

/** Serves `board` as the program's state, its cards to a tab that asks for them, and `routes` for the rest. */
function program(board: State, routes: Parameters<typeof serve>[0] = {}) {
  const tabRows = (_: unknown, url: string) => {
    const wanted = new URL(url, "http://page").searchParams.get("outcomes")?.split(",") ?? [];
    return json({ rows: board.rows.filter((card) => wanted.includes("all") || wanted.includes(card.outcome)) });
  };
  return serve({ ...routes, "/api/state": () => json(board), "/api/rows": routes["/api/rows"] ?? tabRows });
}
const sheets = () => screen.queryAllByRole("article").map((sheet) => sheet.getAttribute("aria-label"));
const tab = (name: string) => screen.getByRole("button", { name: new RegExp(`^${name}`) });
const choose = (message: number, name: string) =>
  fireEvent.click(within(screen.getByRole("article", { name: new RegExp(`^Message ${message}:`) })).getByRole("button", { name }));

beforeEach(() => localStorage.clear());
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const pick = (label: string, option: string) => {
  fireEvent.click(screen.getByRole("button", { name: new RegExp(`^${label}:`) }));
  fireEvent.click(screen.getByRole("option", { name: option }));
};

describe("App", () => {
  it("counts down a delete from Telegram, and Undo takes it back", async () => {
    vi.useFakeTimers();
    const board = state({ rows: [row(4)], deleting: [{ message: 4, left_ms: 3000 }] });
    const fetch = program(board, { "/api/undo-delete": () => json(state({ deleting: [] })) });
    render(<App />);
    await act(() => vi.advanceTimersByTimeAsync(0));
    const toast = screen.getByRole("status", { name: "" });
    expect(toast.textContent).toContain("Deleting #4 from Telegram in 3 s");
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(toast.textContent).toContain("in 2 s");
    fireEvent.click(within(toast).getByRole("button", { name: "Undo" }));
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(sent(fetch, "/api/undo-delete")).toEqual([{}]);
    expect(screen.queryByText(/Deleting #4/)).toBeNull();
  });

  it("shows empty sheets while it loads, then says how to start", async () => {
    program(state());
    render(<App />);
    expect(document.querySelector('[aria-busy="true"]')).not.toBeNull();
    expect(await screen.findByRole("heading", { name: "No sheets on the wall yet" })).toBeTruthy();
  });

  it("says when it lost the program", async () => {
    serve({ "/api/state": new Response("", { status: 500 }), "/api/rows": json({ rows: [] }) });
    render(<App />);
    expect((await screen.findByRole("alert")).textContent).toContain("The page lost the program");
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("asks again for what changed since the last answer, and adds the new cards", async () => {
    vi.useFakeTimers();
    const board = state({ seq: 5, rows: [row(1)] }, { no_match: 1 });
    const fetch = program(board);
    render(<App />);
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(sheets()).toEqual(["Message 1: No match"]);
    board.seq = 9;
    board.rows = [row(2, "no_match", { seq: 9 })];
    await act(() => vi.advanceTimersByTimeAsync(5000)); // nothing running: it asks every 5 seconds
    expect(sheets()).toEqual(["Message 2: No match", "Message 1: No match"]);
    expect(fetch.mock.calls.map(([url]) => String(url)).filter((url) => url.startsWith("/api/state")))
      .toEqual(["/api/state?after=0", "/api/state?after=5"]);
  });

  it("asks often while a check runs, rarely while it waits, and not at all while the page is hidden", async () => {
    vi.useFakeTimers();
    let hidden = false;
    vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
    const board = state({ running: true });
    const fetch = program(board);
    const asked = () => fetch.mock.calls.filter(([url]) => String(url).startsWith("/api/state")).length;
    render(<App />);
    await act(() => vi.advanceTimersByTimeAsync(0));
    await act(() => vi.advanceTimersByTimeAsync(1500));
    expect(asked()).toBe(2);
    board.running = false;
    await act(() => vi.advanceTimersByTimeAsync(1500));
    expect(asked()).toBe(3);
    await act(() => vi.advanceTimersByTimeAsync(4000));
    expect(asked()).toBe(3);
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(asked()).toBe(4);
    hidden = true;
    await act(() => vi.advanceTimersByTimeAsync(30000));
    expect(asked()).toBe(4);
    hidden = false;
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(asked()).toBe(5);
  });

  it("shows the totals, the progress, the latest notice and the older history", async () => {
    program(state({
      total: 200, done: 50, history: 3000, notices: ["old", "Fluffle is slow"], sauce: { remaining: null, off: "No key" },
      rows: [row(1)],
    }, { no_match: 1, favorited: 1234 }));
    render(<App />);
    expect(await screen.findByText("Fluffle is slow")).toBeTruthy();
    expect(within(screen.getByRole("region", { name: "Search services" })).getByText("No key")).toBeTruthy();
    expect(screen.getByRole("button", { name: /^Favorited/ }).textContent).toContain((1234).toLocaleString());
    expect(screen.getByRole("progressbar", { name: "Messages checked" }).getAttribute("aria-valuenow")).toBe("25");
  });

  it("favorites at once and puts the card back with the reason when e621 refuses", async () => {
    const board = state({ rows: [row(1, "would_favorite", { matches: [match("7")] })] }, { would_favorite: 1 });
    const fetch = program(board, { "/api/choose": new Response("e621 is down", { status: 503 }) });
    render(<App />);
    await screen.findByRole("article");
    choose(1, "Add");
    expect(sheets()).toEqual(["Message 1: Favorited"]);
    expect(await screen.findByText(/Message #1 was put back: e621 is down/)).toBeTruthy();
    expect(sheets()).toEqual(["Message 1: To review"]);
    expect(sent(fetch, "/api/choose")).toEqual([{ message: 1, post: "7", site: null, action: "favorite" }]);
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText(/was put back/)).toBeNull();
  });

  it("keeps a confirmed choice", async () => {
    const waiting = row(1, "would_favorite", { matches: [match("7")] });
    const board = state({ rows: [waiting] }, { would_favorite: 1 });
    program(board, {
      "/api/choose": json(state({ rows: [{ ...waiting, seq: 2, outcome: "skipped", matches: [match("7", { state: "skipped" })] }] })),
    });
    render(<App />);
    await screen.findByRole("article");
    choose(1, "Skip");
    await waitFor(() => expect(sheets()).toEqual(["Message 1: Skipped"]));
  });

  it("waits for the Fur Affinity window before showing an FA favorite, one at a time", async () => {
    let answer: (response: Response) => void = () => {};
    const card = row(1, "would_favorite", { matches: [match("70", { site: "furaffinity" })] });
    program(state({ rows: [card] }, { would_favorite: 1 }), {
      "/api/choose": () => new Promise<Response>((resolve) => (answer = resolve)),
    });
    render(<App />);
    await screen.findByRole("article");
    choose(1, "Add");
    expect(screen.getByRole("status").textContent).toContain("Waiting for Fur Affinity");
    expect(sheets()).toEqual(["Message 1: To review"]);
    expect((screen.getByRole("button", { name: "Add" }) as HTMLButtonElement).disabled).toBe(true);
    answer(new Response("Fur Affinity asked for a sign-in", { status: 401 }));
    expect(await screen.findByText("Fur Affinity asked for a sign-in")).toBeTruthy();
    expect(screen.queryByText(/Waiting for Fur Affinity/)).toBeNull();
  });

  it("opens the next Fur Affinity submissions from To review", async () => {
    const fetch = program(state({ rows: [row(1, "would_favorite", { matches: [match("70", { site: "furaffinity" })] })] },
                                { would_favorite: 1 }), { "/api/open-fa": json(state()) });
    render(<App />);
    await screen.findByRole("article");
    expect(screen.queryByRole("button", { name: /Open the next 10/ })).toBeNull();
    fireEvent.click(tab("To review"));
    fireEvent.click(screen.getByRole("button", { name: "Open the next 10 on Fur Affinity" }));
    await waitFor(() => expect(sent(fetch, "/api/open-fa")).toEqual([{ count: 10 }]));
  });

  it("picks Fur Affinity cards in To review, favorites the picked ones and skips the others", async () => {
    vi.spyOn(window, "confirm").mockReturnValue(true);
    const fa = (post: string) => match(post, { site: "furaffinity" });
    const fetch = program(state({ rows: [
      row(1, "would_favorite", { matches: [fa("70")] }),
      row(2, "would_favorite", { matches: [fa("71")] }),
      row(3, "would_favorite", { matches: [match("7")] }),
    ] }, { would_favorite: 3 }), { "/api/fa-favorite": json(state()), "/api/fa-skip": json(state()) });
    render(<App />);
    await screen.findAllByRole("article");
    fireEvent.click(tab("To review"));
    fireEvent.click(screen.getByRole("button", { name: "Pick Fur Affinity cards" }));
    // Only the cards with a Fur Affinity match waiting show, none picked yet.
    expect(sheets()).toEqual(["Message 2: To review, not picked", "Message 1: To review, not picked"]);
    fireEvent.click(screen.getByRole("article", { name: /^Message 1:/ }));
    expect(sheets()[1]).toBe("Message 1: To review, picked to favorite on FA");
    fireEvent.click(screen.getByRole("button", { name: "Skip the 1 not picked" }));
    await waitFor(() => expect(sent(fetch, "/api/fa-skip")).toEqual([{ posts: ["71"] }]));
    fireEvent.click(screen.getByRole("button", { name: "Favorite 1 on FA" }));
    await waitFor(() => expect(sent(fetch, "/api/fa-favorite")).toEqual([{ posts: ["70"] }]));
    expect(screen.getByText(/0 picked/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Done picking" }));
    expect(sheets()).toHaveLength(3);
  });

  it("says how many picked Fur Affinity posts the browser still has to favorite, and stops", async () => {
    const fetch = program(state({ fa_left: 12, rows: [row(1)] }, { no_match: 1 }), { "/api/fa-stop": json(state()) });
    render(<App />);
    expect((await screen.findByText(/12 left/)).parentElement?.textContent).toContain("Favoriting on Fur Affinity");
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(sent(fetch, "/api/fa-stop")).toEqual([{}]));
  });

  it("shows a tab's cards, and says when a tab is empty", async () => {
    program(state({ rows: [row(1, "would_favorite", { matches: [match("7")] }), row(2, "no_match")] },
                  { would_favorite: 1, no_match: 1, skipped: 1 }), { "/api/rows": json({ rows: [] }) });
    render(<App />);
    await screen.findAllByRole("article");
    fireEvent.click(tab("Manual review"));
    expect(sheets()).toEqual(["Message 2: No match"]);
    fireEvent.click(tab("Skipped"));
    expect(await screen.findByText("Nothing marked “Skipped” among the 2 shown.")).toBeTruthy();
  });

  it("asks once for every card, so All and each tab show the older cards too", async () => {
    const old = (message: number, outcome: Row["outcome"], extra: Partial<Row> = {}) =>
      row(message, outcome, { seq: message, ...extra });
    const fetch = program(state({ rows: [old(10, "no_match", { source: "video" })], history: 30 },
                                 { no_match: 1, favorited: 1, already: 1, skipped: 1 }), {
      "/api/rows?outcomes=all": json({ rows: [old(3, "favorited"), old(2, "skipped", { source: "video" }), old(1, "already")] }),
    });
    render(<App />);
    expect((await screen.findByRole("status")).textContent).toBe("Loading the older cards…");
    await waitFor(() => expect(sheets()).toEqual(["Message 10: No match", "Message 3: Favorited",
                                                  "Message 2: Skipped", "Message 1: Already in favorites"]));
    expect(screen.queryByText(/Showing the newest/)).toBeNull();
    fireEvent.click(tab("Favorited"));
    expect(sheets()).toEqual(["Message 3: Favorited", "Message 1: Already in favorites"]);
    fireEvent.click(tab("All"));
    pick("Type", "Videos");
    expect(sheets()).toEqual(["Message 10: No match", "Message 2: Skipped"]);
    const asked = fetch.mock.calls.map(([url]) => String(url)).filter((url) => url.startsWith("/api/rows"));
    expect(asked).toEqual(["/api/rows?outcomes=all"]);
  });

  it("says it shows only the newest when the older cards don't come", async () => {
    program(state({ rows: [row(1)], history: 30 }, { no_match: 1 }), {
      "/api/rows": new Response("The program is busy", { status: 503 }),
    });
    render(<App />);
    expect(await screen.findByText(/Showing the newest 1 of 30/)).toBeTruthy();
  });

  it("says so when the older cards don't come", async () => {
    program(state({ rows: [row(1)] }, { no_match: 1, failed: 1 }), {
      "/api/rows": new Response("The program is busy", { status: 503 }),
    });
    render(<App />);
    await screen.findAllByRole("article");
    fireEvent.click(tab("Failed"));
    expect(await screen.findByText("The program is busy")).toBeTruthy();
    expect(screen.queryByText("Loading the older cards…")).toBeNull();
  });

  it("remembers the order and the type for the next visit", async () => {
    program(state({ rows: [row(1, "no_match", { source: "video" }), row(2)] }, { no_match: 2 }));
    render(<App />);
    await screen.findAllByRole("article");
    pick("Sort", "Oldest message first");
    pick("Type", "Videos");
    expect(sheets()).toEqual(["Message 1: No match"]);
    expect([localStorage.getItem("sort"), localStorage.getItem("kind")]).toEqual(["oldest", "video"]);
    cleanup();
    render(<App />);
    expect(screen.getByRole("button", { name: "Sort: Oldest message first" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Type: Videos" })).toBeTruthy();
  });

  it("finds a card by number, also one too old to have come with the page", async () => {
    const fetch = program(state({ rows: [row(1)] }, { no_match: 1 }), { "/api/find": json({ rows: [row(99, "favorited")] }) });
    render(<App />);
    await screen.findByRole("article");
    const box = screen.getByLabelText("Find a message or post number");
    fireEvent.change(box, { target: { value: "#99" } });
    fireEvent.click(screen.getByRole("button", { name: "Find" }));
    await waitFor(() => expect(sheets()).toEqual(["Message 99: Favorited"]));
    expect(String(fetch.mock.calls.find(([url]) => String(url).startsWith("/api/find"))?.[0])).toBe("/api/find?q=99");
    fireEvent.change(box, { target: { value: "" } });
    expect(sheets()).toEqual(["Message 99: Favorited", "Message 1: No match"]);
  });

  it("says when a search is not a number or finds nothing", async () => {
    program(state({ rows: [row(1)] }, { no_match: 1 }), { "/api/find": json({ rows: [] }) });
    render(<App />);
    await screen.findByRole("article");
    const box = screen.getByLabelText("Find a message or post number");
    fireEvent.change(box, { target: { value: "cat" } });
    fireEvent.click(screen.getByRole("button", { name: "Find" }));
    expect(await screen.findByText("Search for a number, like #123456.")).toBeTruthy();
    fireEvent.change(box, { target: { value: "5" } });
    fireEvent.click(screen.getByRole("button", { name: "Find" }));
    expect(await screen.findByText("No card has the number #5.")).toBeTruthy();
    fireEvent.change(box, { target: { value: " " } });
    fireEvent.click(screen.getByRole("button", { name: "Find" }));
    await waitFor(() => expect(sheets()).toEqual(["Message 1: No match"]));
  });

  it("says why a search failed", async () => {
    program(state({ rows: [row(1)] }, { no_match: 1 }), { "/api/find": new Response("Disk full", { status: 500 }) });
    render(<App />);
    await screen.findByRole("article");
    fireEvent.change(screen.getByLabelText("Find a message or post number"), { target: { value: "5" } });
    fireEvent.click(screen.getByRole("button", { name: "Find" }));
    expect(await screen.findByText("Disk full")).toBeTruthy();
  });

  it("finds the message a duplicate copies, and deletes the duplicate after asking", async () => {
    const fetch = program(state({ rows: [row(1), row(2, "no_match", { duplicate: { of: 1, same: true } })] }, { no_match: 2 }), {
      "/api/find": json({ rows: [] }),
      "/api/delete-duplicate": json(state()),
    });
    vi.spyOn(window, "confirm").mockReturnValueOnce(false).mockReturnValueOnce(true);
    render(<App />);
    await screen.findAllByRole("article");
    fireEvent.click(screen.getByRole("button", { name: "Delete from Telegram" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete from Telegram" }));
    await waitFor(() => expect(sent(fetch, "/api/delete-duplicate")).toEqual([{ message: 2 }]));
    expect(vi.mocked(window.confirm).mock.calls[0][0]).toContain("Message #1 has the same file.");
    fireEvent.click(screen.getByRole("button", { name: "#1" }));
    await waitFor(() => expect(sheets()).toEqual(["Message 1: No match"]));
    expect((screen.getByLabelText("Find a message or post number") as HTMLInputElement).value).toBe("#1");
  });

  it("warns before deleting a look-alike", async () => {
    program(state({ rows: [row(1), row(2, "no_match", { duplicate: { of: 1, same: false } })] }, { no_match: 2 }));
    vi.spyOn(window, "confirm").mockReturnValue(false);
    render(<App />);
    await screen.findAllByRole("article");
    fireEvent.click(screen.getByRole("button", { name: "Delete from Telegram" }));
    expect(vi.mocked(window.confirm).mock.calls[0][0]).toContain("only looks like it");
  });

  it("in Manual review, leaves sheets out of the zip, remembers them, and downloads without them", async () => {
    const fetch = program(state({ rows: [row(1), row(2), row(3, "twitter")] }, { no_match: 2, twitter: 1 }), {
      "/api/zip-selection": json({ selection: "abc" }),
    });
    render(<App />);
    await screen.findAllByRole("article");
    expect(screen.queryByRole("button", { name: "Leave out" })).toBeNull();
    fireEvent.click(tab("Manual review"));
    fireEvent.click(within(screen.getByRole("article", { name: "Message 2: No match" })).getByRole("button", { name: "Leave out" }));
    expect(localStorage.getItem("twitter-left-out")).toBe("[2]");
    expect(screen.getByRole("article", { name: "Message 2: No match, left out of the download" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "No match: Download 1 as zip" }));
    await waitFor(() => expect(sent(fetch, "/api/zip-selection")).toEqual([{ skip: [2] }]));
    fireEvent.click(within(screen.getByRole("article", { name: /^Message 2/ })).getByRole("button", { name: "Put back" }));
    expect(localStorage.getItem("twitter-left-out")).toBe("[]");
  });

  it("says why a zip could not be prepared", async () => {
    program(state({ rows: [row(1)] }, { no_match: 1 }), { "/api/zip-selection": new Response("Too many", { status: 413 }) });
    render(<App />);
    await screen.findByRole("article");
    fireEvent.click(tab("Manual review"));
    fireEvent.click(screen.getByRole("button", { name: "No match: Download 1 as zip" }));
    expect(await screen.findByText("Too many")).toBeTruthy();
  });

  it("starts a check and shows a refusal", async () => {
    const fetch = program(state(), { "/api/start": new Response("Already running", { status: 409 }) });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Start check" }));
    expect(await screen.findByText("Already running")).toBeTruthy();
    expect(sent(fetch, "/api/start")).toHaveLength(1);
  });

  it("opens a long tab on its first page, newest first, and goes back to it when the order changes", async () => {
    const rows: Row[] = Array.from({ length: 250 }, (_, i) => row(i + 1));
    program(state({ rows }, { no_match: 250 }));
    render(<App />);
    await screen.findAllByRole("article");
    const pagers = () => screen.getAllByRole("navigation", { name: "Pages" });
    expect(pagers()).toHaveLength(2);
    expect(within(pagers()[0]).getByRole("button", { current: "page" }).textContent).toBe("1");
    expect(screen.getAllByRole("article")).toHaveLength(100);
    expect(sheets()[0]).toBe("Message 250: No match");
    expect((within(pagers()[0]).getByRole("button", { name: "Previous page" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(within(pagers()[1]).getByRole("button", { name: "Page 3" }));
    expect(sheets()).toHaveLength(50);
    expect(sheets()[0]).toBe("Message 50: No match");
    pick("Sort", "Oldest message first");
    expect(sheets()[0]).toBe("Message 1: No match");
    expect(within(pagers()[0]).getByRole("button", { current: "page" }).textContent).toBe("1");
  });

  it("shows no page buttons when the cards fit on one page", async () => {
    program(state({ rows: [row(1), row(2)] }, { no_match: 2 }));
    render(<App />);
    await screen.findAllByRole("article");
    expect(screen.queryByRole("navigation", { name: "Pages" })).toBeNull();
  });
});
