import { useCallback, useState } from "react";
import type { Row } from "./api";

export const PAGE = 100;

interface Pinned {
  /** The page shown, counted from 0. */
  page: number;
  /** How many of the cards came before PAGE-card pages began: the first page holds just these, so the page a tab
   * opens on is full. */
  lead: number;
}

/** Which of `visible` the wall shows: one page of at most PAGE cards. New cards join at the bottom, so a tab opens
 * on its last page, and its first page holds what is left over; `newestFirst` opens on the first page instead.
 * Once the first cards arrive the pages stay put, so the cards a check adds later fill new pages at the end without
 * moving the page being looked at. They stay put only once `ready`: until a tab's own cards came, it holds just the
 * newest that came with the page, and counting pages from those opened the tab on its oldest cards. `reset` goes back
 * to the opening page. */
export function usePaging(visible: Row[], newestFirst: boolean, ready = true) {
  const [pinned, setPinned] = useState<Pinned | null>(null);
  // A tab with less than a page counts its pages from the first card, so the page it opens on fills as cards come.
  const lead = pinned?.lead ?? (newestFirst || visible.length < PAGE ? 0 : visible.length % PAGE);
  const start = (page: number) => (page === 0 || lead === 0 ? page * PAGE : lead + (page - 1) * PAGE);
  const pages = Math.max(1, (lead > 0 ? 1 : 0) + Math.ceil(Math.max(0, visible.length - lead) / PAGE));
  const opening = newestFirst ? 0 : pages - 1;
  if (pinned === null && ready && visible.length > 0) setPinned({ page: opening, lead });
  // A page that no longer exists, as when the cards of a tab go away, shows the last one there is.
  const current = Math.min(pinned?.page ?? opening, pages - 1);
  const reset = useCallback(() => setPinned(null), []);
  return {
    /** The page shown, counted from 0, and how many there are. */
    current,
    pages,
    page: visible.slice(start(current), start(current + 1)),
    goTo: (page: number) => setPinned({ page: Math.max(0, Math.min(page, pages - 1)), lead }),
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
