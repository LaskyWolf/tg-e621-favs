import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Kind, Sort } from "./api";
import FilterBar from "./FilterBar";
import { state } from "./testing";
import type { Filter } from "./view";

function show(over: Partial<Parameters<typeof FilterBar>[0]> = {}) {
  const props = {
    counts: state({}, { would_favorite: 2, no_match: 1 }).counts, services: state({}).sauce && { sauce: { remaining: 80, off: null }, fluffle: null }, filter: "all" as Filter, searched: null,
    sort: "newest" as const, kind: "all" as const, query: "",
    onFilter: vi.fn<(filter: Filter) => void>(), onSort: vi.fn<(sort: Sort) => void>(),
    onKind: vi.fn<(kind: Kind) => void>(), onQuery: vi.fn<(query: string) => void>(),
    onSearch: vi.fn<(query: string) => void>(), ...over,
  };
  render(<FilterBar {...props} />);
  return props;
}
const tabNames = () =>
  screen.getAllByRole("button").filter((b) => b.hasAttribute("aria-pressed")).map((b) => b.querySelector("strong") ? b.textContent!.replace(/\d+$|–$/, "") : b.textContent);

afterEach(cleanup);

const pick = (label: string, option: string) => {
  fireEvent.click(screen.getByRole("button", { name: new RegExp(`^${label}:`) }));
  fireEvent.click(screen.getByRole("option", { name: option }));
};

describe("FilterBar", () => {
  it("shows All and the tabs that have cards", () => {
    show();
    expect(tabNames()).toEqual(["All", "To review", "Manual review"]);
  });

  it("shows SauceNAO's searches left and whether Fluffle answers", () => {
    show({ services: { sauce: { remaining: 12, off: null }, fluffle: "limited" } });
    const card = screen.getByRole("region", { name: "Search services" });
    expect(card.textContent).toContain("12 of 100 left");
    expect(card.textContent).toContain("At its limit, waiting");
    cleanup();
    show({ services: { sauce: { remaining: null, off: "daily limit reached, back tomorrow" }, fluffle: "offline" } });
    expect(screen.getByRole("region", { name: "Search services" }).textContent)
      .toContain("daily limit reached, back tomorrow");
  });

  it("shows how many cards each tab holds, the outcomes of a tab added up", () => {
    show({ counts: state({}, { would_favorite: 2, favorited: 5, already: 3, no_match: 1, twitter: 4 }).counts });
    const count = (name: RegExp) => screen.getByRole("button", { name }).querySelector("strong")!.textContent;
    expect([count(/^All/), count(/^To review/), count(/^Favorited/), count(/^Manual review/)]).toEqual(["15", "2", "8", "5"]);
  });

  it("shows Downloaded only once Manual review is open", () => {
    const counts = state({}, { would_favorite: 1, no_match: 1, downloaded: 4 }).counts;
    show({ counts });
    expect(tabNames()).not.toContain("Downloaded");
    cleanup();
    show({ counts, filter: "manual" });
    expect(tabNames()).toEqual(["All", "To review", "Manual review", "Downloaded"]);
  });

  it("keeps the open tab even when it has no cards left", () => {
    show({ filter: "skipped" });
    expect(tabNames()).toEqual(["All", "To review", "Manual review", "Skipped"]);
    expect(screen.getByRole("button", { name: /^Skipped/ }).getAttribute("aria-pressed")).toBe("true");
  });

  it("shows only All before the counts arrive", () => {
    show({ counts: undefined });
    expect(tabNames()).toEqual(["All"]);
  });

  it("marks no tab while a search is shown", () => {
    show({ searched: "12" });
    expect(screen.getByRole("button", { name: /^All/ }).getAttribute("aria-pressed")).toBe("false");
  });

  it("passes on a tab, an order, a type and a search", () => {
    const props = show({ query: "#12" });
    fireEvent.click(screen.getByRole("button", { name: /^To review/ }));
    expect(props.onFilter).toHaveBeenCalledWith("would_favorite");
    pick("Sort", "Newest message first");
    expect(props.onSort).toHaveBeenCalledWith("newest");
    pick("Type", "Videos");
    expect(props.onKind).toHaveBeenCalledWith("video");
    fireEvent.change(screen.getByLabelText("Find a message or post number"), { target: { value: "#123" } });
    expect(props.onQuery).toHaveBeenCalledWith("#123");
    fireEvent.click(screen.getByRole("button", { name: "Find" }));
    expect(props.onSearch).toHaveBeenCalledWith("#12");
  });
});
