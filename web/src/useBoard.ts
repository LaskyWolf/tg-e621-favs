import { useCallback, useEffect, useRef, useState } from "react";
import { fetchState, mergeRows, type Row, type State } from "./api";

const POLL_MS = 1500;

/** The board as the program reports it, asked again every POLL_MS. `take` adds a state an action answered with.
 * `baseline` is the seq of the first state, so cards changed after the page opened can tell; `workers` starts at
 * the program's own setting. */
export function useBoard() {
  const [state, setState] = useState<State | null>(null);
  const [rows, setRows] = useState<Row[]>([]);
  const [offline, setOffline] = useState(false);
  const [workers, setWorkers] = useState(4);
  const [baseline, setBaseline] = useState<number | null>(null);
  const seq = useRef(0);
  const synced = useRef(false);

  // Only polling moves `seq`: an action's answer carries just the row it changed, so jumping to its
  // number would skip the rows that changed meanwhile (new checks, copies, deletions).
  const take = useCallback((next: State) => {
    setRows((current) => mergeRows(current, next.rows));
    setState(next);
    if (!synced.current) {
      synced.current = true;
      setBaseline(next.seq);
      setWorkers(next.workers);
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    let timer: number | undefined;
    async function poll() {
      try {
        const next = await fetchState(seq.current);
        if (cancelled) return;
        seq.current = Math.max(seq.current, next.seq);
        take(next);
        setOffline(false);
      } catch {
        if (!cancelled) setOffline(true);
      }
      if (!cancelled) timer = window.setTimeout(poll, POLL_MS);
    }
    void poll();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [take]);

  return { state, rows, setRows, offline, workers, setWorkers, baseline, take };
}
