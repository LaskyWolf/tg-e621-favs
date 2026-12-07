import { useCallback, useMemo, useState, type Dispatch, type SetStateAction } from "react";
import { copies, findRows, mergeRows, messageOf, searchNumber, type Kind, type Row, type Sort } from "./api";
import { usePaging } from "./usePaging";
import { KIND_KEY, kinds, LEFT_OUT_KEY, remember, saved, savedLeftOut, SORT_KEY, sorts, visibleRows,
         type Filter } from "./view";

/** The cards picked to favorite on Fur Affinity; forgotten on reload, since the board changes meanwhile. */
export function useFaPicks() {
  const [faPicked, setFaPicked] = useState<Set<number>>(() => new Set());
  const onFaToggle = useCallback((message: number) => {
    setFaPicked((current) => {
      const next = new Set(current);
      if (!next.delete(message)) next.add(message);
      return next;
    });
  }, []);
  return { faPicked, setFaPicked, onFaToggle };
}

/** The cards left out of the zip download, kept for the next visit. */
export function useLeftOut() {
  const [leftOut, setLeftOut] = useState(savedLeftOut);
  const keepLeftOut = useCallback((next: Set<number>) => {
    setLeftOut(next);
    remember(LEFT_OUT_KEY, JSON.stringify([...next]), "the left-out sheets");
  }, []);
  const onToggle = useCallback(
    (message: number) => {
      const next = new Set(leftOut);
      if (!next.delete(message)) next.add(message);
      keepLeftOut(next);
    },
    [leftOut, keepLeftOut],
  );
  return { leftOut, keepLeftOut, onToggle };
}

/** Which cards the wall shows: the tab, order and type chosen, or a search by number, a page at a time. A search
 * also asks the program for cards too old to have come with the page, and adds them to `rows`. */
export function useView(rows: Row[], setRows: Dispatch<SetStateAction<Row[]>>, setError: (error: string | null) => void) {
  const [filter, setFilter] = useState<Filter>("all");
  const [picking, setPicking] = useState(false);
  const [sort, setSort] = useState<Sort>(() => saved(SORT_KEY, sorts));
  const [kind, setKind] = useState<Kind>(() => saved(KIND_KEY, kinds));
  const [query, setQuery] = useState("");
  const [searched, setSearched] = useState<string | null>(null);

  const copiesOf = useMemo(() => copies(rows), [rows]);
  const faPick = picking && filter === "would_favorite" && !searched;
  const visible = useMemo(
    () => visibleRows(rows, { filter, sort, kind, searched, faPick }, copiesOf),
    [rows, filter, searched, sort, kind, copiesOf, faPick],
  );
  // Favorited has its latest at the top, so it opens on its first page, and so does a chosen order.
  const paging = usePaging(visible, filter === "favorites" || sort !== "usual");
  const { reset } = paging;

  const search = useCallback(async (text: string) => {
    setError(null);
    const wanted = searchNumber(text);
    if (!text.trim()) return setSearched(null);
    if (!wanted) return setError("Search for a number, like #123456.");
    try {
      const found = await findRows(wanted);
      setRows((current) => mergeRows(current, found));
      setSearched(wanted);
      reset();
    } catch (problem) {
      setError(messageOf(problem));
    }
  }, [setError, setRows, reset]);

  const handlers = {
    onFilter: (next: Filter) => {
      setSearched(null);
      setQuery("");
      setFilter(next);
      setPicking(false);
      reset();
    },
    /** Starts or ends picking Fur Affinity cards; the shorter list opens on its own page. */
    onFaPick: (on: boolean) => {
      setPicking(on);
      reset();
    },
    onSort: (next: Sort) => {
      setSort(next);
      reset();
      remember(SORT_KEY, next, "the order");
    },
    onKind: (next: Kind) => {
      setKind(next);
      reset();
      remember(KIND_KEY, next, "the type");
    },
    onQuery: (next: string) => {
      setQuery(next);
      if (!next) setSearched(null);
    },
    onSearch: (text: string) => void search(text),
    /** Searches for a message's number, as if it was typed in the find box. */
    onFind: (message: number) => {
      setQuery(`#${message}`);
      void search(`#${message}`);
    },
  };

  return { filter, sort, kind, query, searched, faPick, copiesOf, visible, paging, ...handlers };
}
