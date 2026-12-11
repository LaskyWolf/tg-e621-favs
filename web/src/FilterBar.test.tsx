import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Kind, Sort } from "./api";
import FilterBar from "./FilterBar";
import { state } from "./testing";
import { number, type Filter } from "./view";

function show(over: Partial<Parameters<typeof FilterBar>[0]> = {}) {
  const props = {
    counts: state({}, { would_favorite: 2, no_match: 1 }).counts, filter: "all" as Filter, searched: null,
    sort: "usual" as const, kind: "all" as const, query: "",
    onFilter: vi.fn<(filter: Filter) => void>(), onSort: vi.fn<(sort: Sort) => void>(),
    onKind: vi.fn<(kind: Kind) => void>(), onQuery: vi.fn<(query: string) => void>(),
    onSearch: vi.fn<(query: string) => void>(), ...over,
  };
  render(<FilterBar {...props} />);
  return props;
}
const tabNames = () =>
  screen.getAllByRole("button").filter((b) => b.hasAttribute("aria-pressed")).map((b) => b.textContent);

afterEach(cleanup);

describe("FilterBar", () => {
  it("shows All and the tabs that have cards", () => {
    show();
    expect(tabNames()).toEqual(["All", "To review", "Manual review"]);
  });

  it("keeps the open tab even when it has no cards left", () => {
    show({ filter: "skipped" });
    expect(tabNames()).toEqual(["All", "To review", "Manual review", "Skipped"]);
    expect(screen.getByRole("button", { name: "Skipped" }).getAttribute("aria-pressed")).toBe("true");
  });

  it("shows only All before the counts arrive", () => {
    show({ counts: undefined });
    expect(tabNames()).toEqual(["All"]);
  });

  it("puts the tabs that ask something of you first, each with how many cards it shows", () => {
    show({ cards: { all: 1240, favorites: 1000, would_favorite: 3, manual: 200, not_mine: 2, failed: 35 } });
    expect(tabNames()).toEqual([`All ${number.format(1240)}`, "To review 3", "Manual review 200", "Not my picture 2",
                                "Failed 35", `Favorited ${number.format(1000)}`]);
  });

  it("marks no tab while a search is shown", () => {
    show({ searched: "12" });
    expect(screen.getByRole("button", { name: "All" }).getAttribute("aria-pressed")).toBe("false");
  });

  it("passes on a tab, an order, a type and a search", () => {
    const props = show({ query: "#12" });
    fireEvent.click(screen.getByRole("button", { name: "To review" }));
    expect(props.onFilter).toHaveBeenCalledWith("would_favorite");
    fireEvent.change(screen.getByLabelText("Sort"), { target: { value: "newest" } });
    expect(props.onSort).toHaveBeenCalledWith("newest");
    fireEvent.change(screen.getByLabelText("Type"), { target: { value: "video" } });
    expect(props.onKind).toHaveBeenCalledWith("video");
    fireEvent.change(screen.getByLabelText("Find a message or post number"), { target: { value: "#123" } });
    expect(props.onQuery).toHaveBeenCalledWith("#123");
    fireEvent.click(screen.getByRole("button", { name: "Find" }));
    expect(props.onSearch).toHaveBeenCalledWith("#12");
  });
});
