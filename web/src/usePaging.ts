import { useCallback, useState } from "react";
import type { Row } from "./api";

export const PAGE = 100;

/** Which of `visible` the wall shows: one page of at most PAGE cards, opening on the first. The page chosen stays
 * once `ready`, the tab's own cards having come; `reset` goes back to the first page. */
export function usePaging(visible: Row[], ready = true) {
  const [page, setPage] = useState<number | null>(null);
  const pages = Math.max(1, Math.ceil(visible.length / PAGE));
  if (page === null && ready && visible.length > 0) setPage(0);
  // A page that no longer exists, as when the cards of a tab go away, shows the last one there is.
  const current = Math.min(page ?? 0, pages - 1);
  const reset = useCallback(() => setPage(null), []);
  return {
    /** The page shown, counted from 0, and how many there are. */
    current,
    pages,
    page: visible.slice(current * PAGE, (current + 1) * PAGE),
    goTo: (to: number) => setPage(Math.max(0, Math.min(to, pages - 1))),
    reset,
  };
}

/** The page numbers a pager offers around `current`, counted from 0: the first, the last, and the two on each side
 * of the current one; null where numbers are left out. */
export function pageNumbers(current: number, pages: number): (number | null)[] {
  const near = (page: number) => page === 0 || page === pages - 1 || Math.abs(page - current) <= 2;
  const numbers: (number | null)[] = [];
  for (let page = 0; page < pages; page++) {
    if (near(page)) numbers.push(page);
    else if (numbers.at(-1) !== null) numbers.push(null);
  }
  return numbers;
}
