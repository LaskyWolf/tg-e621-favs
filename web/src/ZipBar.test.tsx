import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Row } from "./api";
import { row } from "./testing";
import { zipTabsOf, type ZipTab } from "./view";
import ZipBar from "./ZipBar";

function show(visible: Row[], leftOut = new Set<number>(), zipTabs: ZipTab[] = zipTabsOf("manual")) {
  const onLeftOut = vi.fn<(next: Set<number>) => void>();
  const onDownload = vi.fn<(tab: ZipTab, leftOut: number[]) => void>();
  render(<ZipBar zipTabs={zipTabs} visible={visible} leftOut={leftOut} copiesOf={new Map([[2, [9]]])}
                 onLeftOut={onLeftOut} onDownload={onDownload} />);
  return { onLeftOut, onDownload };
}
const button = (name: string | RegExp) => screen.getByRole("button", { name }) as HTMLButtonElement;
const downloads = () => screen.queryAllByRole("button", { name: /as zip/ }).map((b) => b.textContent);

afterEach(cleanup);

describe("ZipBar", () => {
  it("shows nothing in a tab without zips", () => {
    const { container } = render(<ZipBar zipTabs={[]} visible={[row(1)]} leftOut={new Set()} copiesOf={new Map()}
                                         onLeftOut={vi.fn<(next: Set<number>) => void>()}
                                         onDownload={vi.fn<(tab: ZipTab, leftOut: number[]) => void>()} />);
    expect(container.innerHTML).toBe("");
  });

  it("in Manual review, offers one download per outcome that has cards", () => {
    show([row(1, "no_match"), row(2, "twitter"), row(3, "twitter")]);
    expect(downloads()).toEqual(["No match: Download 1 as zip", "Twitter & Bluesky only: Download 2 as zip"]);
    cleanup();
    show([row(1, "no_match")]);
    expect(downloads()).toEqual(["No match: Download 1 as zip"]);
  });

  it("names no outcome when the tab has a single zip", () => {
    show([row(1, "twitter")], new Set(), ["twitter"]);
    expect(downloads()).toEqual(["Download 1 as zip"]);
  });

  it("counts the picked cards and downloads without the left-out ones and their copies", () => {
    const { onDownload } = show([row(1, "no_match"), row(2, "no_match")], new Set([2]));
    expect(screen.getByText("1 of 2")).toBeTruthy();
    fireEvent.click(button("No match: Download 1 as zip"));
    expect(onDownload).toHaveBeenCalledWith("no_match", [2, 9]);
  });

  it("can't download an outcome whose cards are all left out", () => {
    show([row(1, "no_match"), row(2, "twitter")], new Set([1]));
    expect(button("No match: Download as zip").disabled).toBe(true);
  });

  it("selects all, deselects all, and leaves out the look-alikes", () => {
    const lookAlike = row(3, "no_match", { duplicate: { of: 1, same: false } });
    const same = row(4, "no_match", { duplicate: { of: 1, same: true } });
    const { onLeftOut } = show([row(1, "no_match"), row(2, "no_match"), lookAlike, same], new Set([2]));
    fireEvent.click(button("Select all"));
    expect(onLeftOut).toHaveBeenLastCalledWith(new Set());
    fireEvent.click(button("Leave out look-alikes (1)"));
    expect(onLeftOut).toHaveBeenLastCalledWith(new Set([2, 3]));
    fireEvent.click(button("Deselect all"));
    expect(onLeftOut).toHaveBeenLastCalledWith(new Set([2, 1, 3]));
  });

  it("disables Select all with nothing left out and Deselect all with nothing picked", () => {
    show([row(1, "no_match")]);
    expect(button("Select all").disabled).toBe(true);
    expect(screen.queryByRole("button", { name: /look-alikes/ })).toBeNull();
    cleanup();
    show([row(1, "no_match")], new Set([1]));
    expect(button("Deselect all").disabled).toBe(true);
  });
});
