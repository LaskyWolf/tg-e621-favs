import { afterEach, describe, expect, it, vi } from "vitest";
import { copies, copyOf, downloadedElsewhere, faWaiting, fetchDesktopColors, fetchHub, fetchState, hasNumber, kindOf, mergeRows, percent, predict, rowsFor, searchNumber, sortRows, zipOf, type Row, type Sort } from "./api";

const row = (message: number, seq: number, outcome: Row["outcome"] = "no_match"): Row => ({
  seq, message, date: null, apply: true, outcome, source: "photo", images: [], matches: [],
  closest: null, missed: 1, notes: [],
});

describe("mergeRows", () => {
  it("adds new rows at the bottom and updates a changed row where it already is", () => {
    const current = [row(1, 1), row(2, 2)];
    const merged = mergeRows(current, [row(4, 5), row(3, 3), row(1, 4, "undone")]);
    expect(merged.map((r) => [r.message, r.seq])).toEqual([[1, 4], [2, 2], [3, 3], [4, 5]]);
    expect(merged[0].outcome).toBe("undone");
  });

  it("ignores an older copy of a row that arrived late", () => {
    const current = [row(1, 6, "favorited")];
    expect(mergeRows(current, [row(1, 4, "would_favorite")])[0].outcome).toBe("favorited");
  });

  it("keeps the same array when nothing changed", () => {
    const current = [row(1, 1)];
    expect(mergeRows(current, [])).toBe(current);
  });
});


describe("predict", () => {
  const match = (post: string, state: "would_favorite" | "favorited") =>
    ({ post, via: "fluffle", score: 0.95, trusted: true, state }) as const;

  it("shows a choice before the server confirms it", () => {
    const waiting = { ...row(1, 1, "would_favorite"), matches: [match("7", "would_favorite")] };
    expect(predict(waiting, "7", undefined, "favorite").outcome).toBe("favorited");
    expect(predict(waiting, "7", undefined, "skip").outcome).toBe("skipped");
    expect(waiting.outcome).toBe("would_favorite");
  });

  it("stops waiting on a Fur Affinity copy once the picture is in e621 favorites", () => {
    const card = { ...row(1, 1, "would_favorite"), matches: [
      { ...match("7", "would_favorite"), state: "already" as const }, match("6", "would_favorite"),
      { ...match("8", "would_favorite"), site: "furaffinity" as const }] };
    expect(predict(card, "6", undefined, "skip").outcome).toBe("already");
  });

  it("leaves out a match that isn't your picture, also once you favorite it", () => {
    const card = { ...row(1, 1, "no_match"), matches: [{ ...match("7", "would_favorite"), wrong: true }] };
    expect(predict(card, "7", undefined, "favorite").outcome).toBe("no_match");
  });

  it("keeps a probable match in review once favorited, until you say it is your picture", () => {
    const card = { ...row(1, 1, "would_favorite"), matches: [{ ...match("7", "would_favorite"), probable: true }] };
    expect(predict(card, "7", undefined, "favorite").outcome).toBe("would_favorite");
    expect(predict({ ...card, matches: [{ ...card.matches[0], mine: true }] }, "7", undefined, "favorite").outcome)
      .toBe("favorited");
    const saved = { ...card, matches: [...card.matches, match("8", "favorited")] };  // another match saved it
    expect(predict(saved, "7", undefined, "favorite").outcome).toBe("favorited");
  });

  it("keeps a row in review while another of its matches still waits", () => {
    const two = { ...row(1, 1, "would_favorite"), matches: [match("7", "would_favorite"), match("8", "would_favorite")] };
    expect(predict(two, "7", undefined, "skip").outcome).toBe("would_favorite");
  });

  it("changes only the match on the chosen site when e621 and Fur Affinity share a number", () => {
    const both = { ...row(1, 1, "would_favorite"), matches: [
      match("7", "would_favorite"), { ...match("7", "would_favorite"), site: "furaffinity" as const }] };
    const skipped = predict(both, "7", "furaffinity", "skip");
    expect(skipped.matches.map((m) => m.state)).toEqual(["would_favorite", "skipped"]);
    expect(skipped.outcome).toBe("would_favorite");
  });
});

describe("rowsFor", () => {
  it("shows the latest favorite first, whatever its place on the wall", () => {
    const wall = [row(5, 5, "would_favorite"), row(4, 9, "favorited"), row(3, 3, "favorited"), row(2, 12, "favorited")];
    expect(rowsFor(wall, ["favorited", "already"]).map((r) => r.message)).toEqual([2, 4, 3]);
  });

  it("shows a group's outcomes together", () => {
    const wall = [row(1, 1, "no_match"), row(2, 2, "twitter"), row(3, 3, "favorited")];
    expect(rowsFor(wall, ["no_match", "twitter"]).map((r) => r.message)).toEqual([1, 2]);
  });

  it("keeps the wall order in the other tabs", () => {
    const wall = [row(2, 1, "would_favorite"), row(1, 8, "would_favorite")];
    expect(rowsFor(wall, ["would_favorite"]).map((r) => r.message)).toEqual([2, 1]);
  });
});

describe("duplicates", () => {
  const found = (message: number, post: string, site?: "furaffinity"): Row => ({
    ...row(message, message, "would_favorite"),
    matches: [{ post, via: "fluffle", score: 0.97, trusted: true, state: "would_favorite", ...(site ? { site } : {}) }],
  });
  const wall = [found(1, "7"), found(2, "8"), found(3, "7"), found(4, "7", "furaffinity")];

  it("shows messages that found the same post as one card, the first one", () => {
    expect(rowsFor(wall, ["would_favorite"]).map((r) => r.message)).toEqual([1, 2, 4]);
  });

  it("tells each card which other messages it stands for", () => {
    const others = copies(wall);
    expect([others.get(1), others.get(3), others.get(2), others.get(4)]).toEqual([[3], [1], [], []]);
  });

  it("gives a copy you took out of the card a card of its own", () => {
    const out = { ...found(3, "7"), matches: [{ ...found(3, "7").matches[0], wrong: true }] };
    const others = copies([found(1, "7"), out, found(5, "7")]);
    expect([others.get(1), others.get(3)]).toEqual([[5], []]);
    expect(rowsFor([found(1, "7"), out, found(5, "7")], "all").map((r) => r.message)).toEqual([1, 3]);
  });

  it("gives a picture with other versions about as like it a card of its own", () => {
    const unsure = { ...found(3, "7"), matches: [{ ...found(3, "7").matches[0], close_versions: true }] };
    const others = copies([found(1, "7"), unsure, found(5, "7")]);
    expect([others.get(1), others.get(3)]).toEqual([[5], []]);
    expect(rowsFor([found(1, "7"), unsure, found(5, "7")], "all").map((r) => r.message)).toEqual([1, 3]);
  });

  it("says whether another message on the card holds the same file, a look-alike, or another picture", () => {
    const first = row(1, 1);
    const forwarded = { ...row(2, 2), duplicate: { of: 1, same: true } };
    const screenshot = { ...row(3, 3), duplicate: { of: 1, same: false } };
    const forwardedAgain = { ...row(4, 4), duplicate: { of: 1, same: true } };
    expect(copyOf(first, forwarded, 2)).toEqual({ message: 2, note: "same file" });
    expect(copyOf(forwarded, first, 1)).toEqual({ message: 1, note: "same file" });
    expect(copyOf(first, screenshot, 3).note).toBe("looks alike");
    expect(copyOf(forwarded, forwardedAgain, 4).note).toBe("same file"); // both copies of the same file
    expect(copyOf(forwarded, screenshot, 3).note).toBe("looks alike");
    expect(copyOf(first, row(5, 5), 5).note).toBeNull(); // another picture that found the same post
    expect(copyOf(first, undefined, 6).note).toBeNull(); // not loaded on the page
    expect(copyOf(first, { ...forwarded, deleted: true }, 2)).toEqual({ message: 2, note: "same file", deleted: true });
  });
});

describe("sortRows", () => {
  const card = (message: number, date: string | null, match?: Partial<Row["matches"][number]>): Row => ({
    ...row(message, message, "would_favorite"), date,
    matches: match ? [{ post: String(message), via: "fluffle", score: 0.9, trusted: true, ...match }] : [],
  });
  const wall = [
    card(1, "2024-01-01T00:00:00", { post_score: 50, score: 0.95 }),
    card(2, "2025-06-01T00:00:00", { via: "saucenao", score: 97 }),
    card(3, null),
    card(4, "2023-03-01T00:00:00", { post_score: 300, via: "link", score: null }),
  ];
  const order = (sort: Sort, copiesOf = new Map<number, number[]>()) =>
    sortRows(wall, sort, copiesOf).map((r) => r.message);

  it("orders by when the message was saved, with its number when the date is missing", () => {
    expect(order("newest")).toEqual([2, 1, 4, 3]);
    expect(order("oldest")).toEqual([3, 4, 1, 2]);
  });

  it("puts the card chosen last first and cards never chosen last", () => {
    const chosen = (r: Row, n?: number): Row => (n === undefined ? r : { ...r, chosen: n });
    const cards = [chosen(wall[0], 3), chosen(wall[1]), chosen(wall[2], 9), chosen(wall[3], 5)];
    expect(sortRows(cards, "chosen", new Map()).map((r) => r.message)).toEqual([3, 4, 1, 2]);
  });

  it("puts the best e621 score first and cards without one last", () => {
    expect(order("score")).toEqual([4, 1, 2, 3]);
  });

  it("compares Fluffle and SauceNAO closeness on one scale, a link being the post itself", () => {
    expect(order("similar")).toEqual([4, 2, 1, 3]);
  });

  it("puts the pictures saved most often first", () => {
    expect(order("copies", new Map([[3, [7, 8]], [2, [9]]]))).toEqual([3, 2, 1, 4]);
  });
});

describe("searchNumber", () => {
  it("takes a number with or without #, and nothing else", () => {
    expect(searchNumber(" #123456 ")).toBe("123456");
    expect(searchNumber("42")).toBe("42");
    expect(searchNumber("cat")).toBeNull();
    expect(searchNumber("#")).toBeNull();
  });
});

describe("faWaiting", () => {
  it("names the Fur Affinity posts waiting, none once the picture is in your e621 favorites", () => {
    const fa = { post: "9", via: "fluffle", score: 0.9, trusted: true, site: "furaffinity", state: "would_favorite" } as const;
    const e621 = { post: "7", via: "fluffle", score: 0.9, trusted: true, state: "would_favorite" } as const;
    expect(faWaiting({ ...row(1, 1, "would_favorite"), matches: [e621, fa] })).toEqual(["9"]);
    expect(faWaiting({ ...row(1, 1, "already"), matches: [{ ...e621, state: "already" }, fa] })).toEqual([]);
    expect(faWaiting({ ...row(1, 1, "skipped"), matches: [{ ...fa, state: "skipped" }] })).toEqual([]);
  });
});

describe("hasNumber", () => {
  it("finds a card by its message number or a match's post number", () => {
    const card = { ...row(12, 1), matches: [{ post: "7", via: "fluffle", score: 0.9, trusted: true }] } as Row;
    expect(hasNumber(card, "12")).toBe(true);
    expect(hasNumber(card, "7")).toBe(true);
    expect(hasNumber(card, "1")).toBe(false);
  });
});

describe("downloadedElsewhere", () => {
  it("leaves out of a zip the same file saved before, and a deleted look-alike, but not a live look-alike", () => {
    expect(downloadedElsewhere(row(1, 1))).toBe(false);
    expect(downloadedElsewhere({ ...row(2, 2), duplicate: { of: 1, same: true } })).toBe(true);
    expect(downloadedElsewhere({ ...row(3, 3), duplicate: { of: 1, same: false } })).toBe(false);
    expect(downloadedElsewhere({ ...row(4, 4), duplicate: { of: 1, same: false }, deleted: true })).toBe(true);
  });
});

describe("zipOf", () => {
  it("names the saved selection, however many messages are left out", () => {
    expect(zipOf("no_match", "abc")).toBe("/no-match.zip?selection=abc");
  });
});

describe("percent", () => {
  it("keeps one decimal and rounds down, so 92.49% never reads as the 92.5% a rule asks for", () => {
    expect(percent(0.9462429)).toBe(94.6);
    expect(percent(0.92499)).toBe(92.4);
    expect(percent(0.925)).toBe(92.5);
    expect(percent(0.29)).toBe(29);
  });
});

describe("kindOf", () => {
  it("groups each card by what its message holds", () => {
    const sources = ["photo", "image file", "gif", "video", "tweet", "e621 link", "link preview", null];
    expect(sources.map((source) => kindOf({ ...row(1, 1), source })))
      .toEqual(["image", "image", "gif", "video", "other", "other", "other", "other"]);
  });
});

describe("fetchDesktopColors", () => {
  afterEach(() => vi.unstubAllGlobals());
  const answer = (body: unknown, status = 200) =>
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify(body), { status })));

  it("keeps only the rail and toolbar colors given as text", async () => {
    answer({ "--chrome-bg": "#123456", "--chrome-fg": 7, "--accent": "red" });
    expect(await fetchDesktopColors()).toEqual({ "--chrome-bg": "#123456" });
  });

  it("has no colors when the answer is not an object, and fails when the program refuses", async () => {
    answer(null);
    expect(await fetchDesktopColors()).toEqual({});
    answer({}, 500);
    await expect(fetchDesktopColors()).rejects.toThrow("colors: 500");
  });
});

describe("failed reads", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("name the status the program answered with", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response("", { status: 503 })));
    await expect(fetchState(0)).rejects.toThrow("The program answered 503");
    await expect(fetchHub()).rejects.toThrow("The program answered 503");
  });
});
