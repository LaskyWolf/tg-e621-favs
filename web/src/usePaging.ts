import { useCallback, useState } from "react";
import type { Row } from "./api";

export const PAGE = 200;

/** Which of `visible` the wall shows, a page at a time. New cards join at the bottom, so a tab opens on its last
 * page and grows downward while a check runs; `newestFirst` opens on the first page instead. `reset` goes back to
 * the opening page. */
export function usePaging(visible: Row[], newestFirst: boolean) {
  const [shown, setShown] = useState(PAGE);
  const [firstShown, setFirstShown] = useState<number | null>(null);
  const lastPage = Math.max(0, visible.length - PAGE);
  // The opening page is pinned when the first cards arrive, so the ones that follow add below instead of
  // pushing the shown cards up.
  if (!newestFirst && firstShown === null && visible.length > 0) setFirstShown(lastPage);
  const older = newestFirst ? 0 : (firstShown ?? lastPage);
  const reset = useCallback(() => {
    setShown(PAGE);
    setFirstShown(null);
  }, []);
  return {
    /** The cards above the page, behind "Show older". */
    older,
    page: newestFirst ? visible.slice(0, shown) : visible.slice(older),
    /** The cards below the page, behind "Show more". */
    later: newestFirst ? Math.max(0, visible.length - shown) : 0,
    showOlder: () => setFirstShown(Math.max(0, older - PAGE)),
    showMore: () => setShown((n) => n + PAGE),
    reset,
  };
}
