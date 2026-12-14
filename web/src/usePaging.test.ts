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
  it("opens on the first page and stays on the chosen one as cards come", () => {
    const { result, rerender } = renderHook(({ visible }) => usePaging(visible), {
      initialProps: { visible: cards(250) },
    });
    expect(result.current.current).toBe(0);
    expect(first(result.current.page)).toBe(1);
    act(() => result.current.goTo(2));
    rerender({ visible: cards(360) });
    expect(result.current.pages).toBe(4);
    expect(first(result.current.page)).toBe(201);
    act(() => result.current.reset());
    expect(result.current.current).toBe(0);
  });

  it("shows the last page there is when the shown one goes away", () => {
    const { result, rerender } = renderHook(({ visible }) => usePaging(visible), {
      initialProps: { visible: cards(300) },
    });
    act(() => result.current.goTo(2));
    rerender({ visible: cards(120) });
    expect(result.current.current).toBe(1);
    expect(first(result.current.page)).toBe(101);
  });
});
