import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { Row } from "./api";
import { row } from "./testing";
import { pageNumbers, usePaging } from "./usePaging";

const cards = (count: number): Row[] => Array.from({ length: count }, (_, i) => row(i + 1));
const first = (page: Row[]) => page[0]?.message;

describe("pageNumbers", () => {
  it("offers the first, the last and the two pages on each side of the current one", () => {
    expect(pageNumbers(0, 1)).toEqual([0]);
    expect(pageNumbers(2, 5)).toEqual([0, 1, 2, 3, 4]);
    expect(pageNumbers(10, 30)).toEqual([0, null, 8, 9, 10, 11, 12, null, 29]);
    expect(pageNumbers(29, 30)).toEqual([0, null, 27, 28, 29]);
  });
});

describe("usePaging", () => {
  it("keeps its pages while a check adds cards, and fills a short tab's only page first", () => {
    const { result, rerender } = renderHook(({ visible }) => usePaging(visible, false), {
      initialProps: { visible: cards(1) },
    });
    rerender({ visible: cards(150) });
    expect(result.current.pages).toBe(2);
    expect(result.current.page).toHaveLength(100);
    expect(first(result.current.page)).toBe(1);
  });

  it("opens a long tab on a full last page and stays there as new cards open new pages", () => {
    const { result, rerender } = renderHook(({ visible }) => usePaging(visible, false), {
      initialProps: { visible: cards(250) },
    });
    expect(result.current.current).toBe(2);
    expect(first(result.current.page)).toBe(151);
    rerender({ visible: cards(260) });
    expect(result.current.pages).toBe(4);
    expect(result.current.current).toBe(2);
    expect(result.current.page).toHaveLength(100);
    act(() => result.current.goTo(3));
    expect(result.current.page.map((r) => r.message)).toEqual(cards(260).slice(250).map((r) => r.message));
  });

  it("shows the last page there is when the shown one goes away", () => {
    const { result, rerender } = renderHook(({ visible }) => usePaging(visible, true), {
      initialProps: { visible: cards(300) },
    });
    act(() => result.current.goTo(2));
    rerender({ visible: cards(120) });
    expect(result.current.current).toBe(1);
    expect(first(result.current.page)).toBe(101);
  });

  it("waits for a tab's own cards before it picks the page to open on", () => {
    const { result, rerender } = renderHook(({ visible, ready }) => usePaging(visible, false, ready), {
      initialProps: { visible: cards(30), ready: false },
    });
    rerender({ visible: cards(250), ready: true });
    expect(result.current.current).toBe(2);
    expect(first(result.current.page)).toBe(151);
  });
});
