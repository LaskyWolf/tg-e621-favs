import { describe, expect, it } from "vitest";
import type { Row, State } from "./api";
import { statusText } from "./Toolbar";
import { visibleRows, zipPicks, zipTabsOf } from "./view";

const row = (message: number, outcome: Row["outcome"], extra: Partial<Row> = {}): Row => ({
  seq: message, message, date: null, apply: true, outcome, source: "photo", images: [], matches: [],
  closest: null, missed: 1, notes: [], ...extra,
});

describe("visibleRows", () => {
  const rows = [
    row(1, "no_match", { source: "video" }),
    row(2, "twitter"),
    row(3, "favorited", { matches: [{ post: "77", via: "link", score: null, trusted: true }] }),
  ];
  const view = { filter: "all", sort: "usual", kind: "all", searched: null } as const;

  it("shows the outcomes of the tab, of the chosen type", () => {
    expect(visibleRows(rows, { ...view, filter: "manual" }, new Map()).map((r) => r.message)).toEqual([1, 2]);
    expect(visibleRows(rows, { ...view, filter: "manual", kind: "image" }, new Map()).map((r) => r.message)).toEqual([2]);
  });

  it("finds a searched number in any tab and type", () => {
    const found = visibleRows(rows, { ...view, filter: "skipped", kind: "video", searched: "77" }, new Map());
    expect(found.map((r) => r.message)).toEqual([3]);
  });
});

describe("zipTabsOf", () => {
  it("names the outcomes of a tab that download as a zip", () => {
    expect(zipTabsOf("manual")).toEqual(["no_match", "twitter"]);
    expect(zipTabsOf("all")).toEqual([]);
    expect(zipTabsOf("favorites")).toEqual([]);
  });
});

describe("zipPicks", () => {
  it("counts the picked cards and leaves out the copies of a left-out card", () => {
    const rows = [
      row(1, "no_match"),
      row(2, "no_match", { duplicate: { of: 1, same: false } }),
      row(3, "no_match", { duplicate: { of: 1, same: true } }),
      row(4, "no_match"),
    ];
    const picks = zipPicks(rows, new Set([4]), new Map([[4, [9]]]));
    expect(picks.pickRows.map((r) => r.message)).toEqual([1, 2, 4]);
    expect(picks.lookAlikes.map((r) => r.message)).toEqual([2]);
    expect(picks.skipped).toEqual([4, 9]);
    expect(picks.picked).toBe(2);
  });
});

describe("statusText", () => {
  const state = (extra: Partial<State>) =>
    ({ running: false, auto_running: false, nuking: false, job: null, workers: 4, ...extra }) as State;

  it("says what runs, joined", () => {
    expect(statusText(state({ running: true, job: "recheck", auto_running: true }), false))
      .toBe("Checking again · 4 at once · Auto-favoriting");
    expect(statusText(state({ running: true, job: null }), false)).toBe("Checking · 4 at once");
    expect(statusText(state({ running: true, job: "clear" }), false)).toBe("Deleting from Telegram");
    expect(statusText(state({ auto_running: true, nuking: true }), false)).toBe("Nuking review");
  });

  it("says when nothing runs or the program is away", () => {
    expect(statusText(state({}), false)).toBe("Stopped");
    expect(statusText(null, false)).toBe("Connecting…");
    expect(statusText(state({ running: true }), true)).toBe("Can't reach the program");
  });
});
