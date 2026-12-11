import { useCallback, useEffect, useRef, useState } from "react";
import { fetchState, mergeRows, type Row, type State } from "./api";

/** How often the board is asked again: often while the program works, as cards then change all the time, and less
 * often while it waits for you. A hidden page doesn't ask, and asks at once when it shows again. */
export const POLL_MS = 1500;
export const IDLE_POLL_MS = 5000;

/** Whether the program is working on something the board shows as it goes. */
const busy = (state: State) =>
  state.running || state.auto_running || state.nuking || Boolean(state.job) || (state.fa_left ?? 0) > 0;

/** The board as the program reports it, asked again every POLL_MS, or IDLE_POLL_MS while it waits. `take` adds a state an action answered with.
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
  // Asks at once instead of waiting out a calm pause: when work starts, or the page shows again.
  const askNow = useRef<() => void>(() => {});
  const working = useRef(true);

  const take = useCallback((next: State) => {
    setRows((current) => mergeRows(current, next.rows));
    setState(next);
    const was = working.current;
    working.current = busy(next);
    if (working.current && !was) askNow.current();
    if (!synced.current) {
      synced.current = true;
      setBaseline(next.seq);
      setWorkers(next.workers);
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    let asking = false;
    let timer: number | undefined;
    async function poll() {
      window.clearTimeout(timer);
      timer = undefined;
      if (asking || cancelled || document.hidden) return; // the answer on its way, or the page shown again, asks next
      asking = true;
      try {
        const next = await fetchState(seq.current);
        if (cancelled) return;
        seq.current = Math.max(seq.current, next.seq);
        take(next);
        setOffline(false);
      } catch {
        if (!cancelled) setOffline(true);
      } finally {
        asking = false;
      }
      if (!cancelled && !document.hidden) timer = window.setTimeout(poll, working.current ? POLL_MS : IDLE_POLL_MS);
    }
    askNow.current = () => void poll();
    const onShow = () => {
      if (!document.hidden) void poll();
    };
    document.addEventListener("visibilitychange", onShow);
    void poll();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", onShow);
      askNow.current = () => {};
    };
  }, [take]);

  return { state, rows, setRows, offline, workers, setWorkers, baseline, take };
}
