import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import AutoRuleDialog from "./AutoRule";
import { choose, copies, deleteDuplicate, downloadedElsewhere, fetchState, findRows, hasNumber, kindOf, mergeRows, searchNumber, openOnFa, predict, rowsFor, sortRows, start, stop, zipOf, zipSelection, zipped, type Choice, type Kind, type Match, type Outcome, type Sort, type State, type Row } from "./api";
import Sheet, { outcomeLabel } from "./Sheet";

const POLL_MS = 1500;
const PAGE = 200;

type Filter = "all" | "would_favorite" | "favorites" | "manual" | "skipped" | "downloaded" | "failed" | "undone";
// Each tab past All shows one or more outcomes. Manual review holds what the program could not favorite on e621.
const tabs: Record<Exclude<Filter, "all">, { label: string; outcomes: Outcome[] }> = {
  would_favorite: { label: "To review", outcomes: ["would_favorite"] },
  favorites: { label: "Favorited", outcomes: ["favorited", "already"] },
  manual: { label: "Manual review", outcomes: ["no_match", "twitter"] },
  skipped: { label: "Skipped", outcomes: ["skipped"] },
  downloaded: { label: "Downloaded", outcomes: ["downloaded"] },
  failed: { label: "Failed", outcomes: ["failed"] },
  undone: { label: "Undone", outcomes: ["undone"] },
};
const filters = ["all", ...Object.keys(tabs)] as Filter[];
const outcomesOf = (filter: Filter) => (filter === "all" ? "all" : tabs[filter].outcomes);
const counterOrder: Outcome[] = ["would_favorite", "favorited", "already", "twitter", "no_match", "downloaded", "failed"];
const LEFT_OUT_KEY = "twitter-left-out";

function savedLeftOut(): Set<number> {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(LEFT_OUT_KEY) ?? "[]");
    return new Set(Array.isArray(saved) ? saved.filter((id): id is number => Number.isInteger(id)) : []);
  } catch (problem) {
    console.warn("Could not read the left-out sheets; starting with all of them picked.", problem);
    return new Set();
  }
}

const SORT_KEY = "sort";
const sorts: [Sort, string][] = [
  ["usual", "Usual order"],
  ["newest", "Newest message first"],
  ["oldest", "Oldest message first"],
  ["score", "Highest e621 score"],
  ["similar", "Most similar match"],
  ["copies", "Most copies in Telegram"],
];

function savedSort(): Sort {
  try {
    const saved = localStorage.getItem(SORT_KEY);
    return sorts.find(([value]) => value === saved)?.[0] ?? "usual";
  } catch {
    return "usual";
  }
}

const KIND_KEY = "kind";
const kinds: [Kind, string][] = [
  ["all", "All types"],
  ["image", "Images"],
  ["gif", "GIFs"],
  ["video", "Videos"],
  ["other", "Other (links, tweets)"],
];

function savedKind(): Kind {
  try {
    const saved = localStorage.getItem(KIND_KEY);
    return kinds.find(([value]) => value === saved)?.[0] ?? "all";
  } catch {
    return "all";
  }
}

const number = new Intl.NumberFormat();

export default function App() {
  const [state, setState] = useState<State | null>(null);
  const [rows, setRows] = useState<Row[]>([]);
  const [offline, setOffline] = useState(false);
  const [workers, setWorkers] = useState(4);
  const [askingRule, setAskingRule] = useState(false);
  // Holding Ctrl+Shift turns Auto-favorites into Nuke all review.
  const [nukeKeys, setNukeKeys] = useState(false);
  useEffect(() => {
    const track = (event: KeyboardEvent) => setNukeKeys(event.ctrlKey && event.shiftKey);
    const release = () => setNukeKeys(false);
    window.addEventListener("keydown", track);
    window.addEventListener("keyup", track);
    window.addEventListener("blur", release);
    return () => {
      window.removeEventListener("keydown", track);
      window.removeEventListener("keyup", track);
      window.removeEventListener("blur", release);
    };
  }, []);
  const [filter, setFilter] = useState<Filter>("all");
  const [shown, setShown] = useState(PAGE);
  const [firstShown, setFirstShown] = useState<number | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [faPending, setFaPending] = useState(false);
  const [sort, setSort] = useState<Sort>(savedSort);
  const [kind, setKind] = useState<Kind>(savedKind);
  const [query, setQuery] = useState("");
  const [searched, setSearched] = useState<string | null>(null);
  const [leftOut, setLeftOut] = useState(savedLeftOut);
  const seq = useRef(0);
  const rowsRef = useRef<Row[]>([]);
  rowsRef.current = rows;
  const synced = useRef(false);
  const [baseline, setBaseline] = useState<number | null>(null);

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
    poll();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [take]);

  async function act(action: () => Promise<State>) {
    setActionError(null);
    try {
      take(await action());
    } catch (problem) {
      setActionError(problem instanceof Error ? problem.message : String(problem));
    }
  }

  // The choice shows at once, so in "To review" the next sheet slides under the pointer;
  // e621 is asked in the background and a refusal puts the sheet back.
  const onChoose = useCallback(
    (message: number, post: string, site: Match["site"], action: Choice) => {
      const before = rowsRef.current.find((row) => row.message === message);
      if (!before) return;
      setActionError(null);
      const onFa = site === "furaffinity";
      if (onFa && (action === "favorite" || action === "undo")) {
        if (faPending) return;
        setFaPending(true);
        choose(message, post, site, action)
          .then(take, (problem: unknown) => setActionError(problem instanceof Error ? problem.message : String(problem)))
          .finally(() => setFaPending(false));
        return;
      }
      setRows((current) => current.map((row) => (row.message === message ? predict(row, post, site, action) : row)));
      choose(message, post, site, action).then(take, (problem: unknown) => {
        setRows((current) => current.map((row) => (row.message === message ? before : row)));
        const reason = problem instanceof Error ? problem.message : String(problem);
        setActionError(`Message #${message} was put back: ${reason}`);
      });
    },
    [faPending, take],
  );

  const onDownload = useCallback(async (tab: keyof typeof zipped, leftOut: number[]) => {
    setActionError(null);
    try {
      window.location.assign(zipOf(tab, await zipSelection(leftOut)));
    } catch (problem) {
      setActionError(problem instanceof Error ? problem.message : String(problem));
    }
  }, []);

  const onDeleteDuplicate = (message: number, original: number, same: boolean) => {
    const older = same
      ? `Message #${original} has the same file.`
      : `Message #${original} only looks like it: compare them first, it may be another version.`;
    if (
      window.confirm(
        `Delete message #${message} from Telegram? ${older} The card keeps a copy, but the message doesn't ` +
          "come back.",
      )
    )
      void act(() => deleteDuplicate(message));
  };

  const onOpenOnFa = useCallback(async () => {
    setActionError(null);
    try {
      take(await openOnFa(10));
    } catch (problem) {
      setActionError(problem instanceof Error ? problem.message : String(problem));
    }
  }, [take]);

  const onSearch = useCallback(async (text: string) => {
    setActionError(null);
    const wanted = searchNumber(text);
    if (!text.trim()) return setSearched(null);
    if (!wanted) return setActionError("Search for a number, like #123456.");
    try {
      const found = await findRows(wanted);
      setRows((current) => mergeRows(current, found));
      setSearched(wanted);
      setShown(PAGE);
      setFirstShown(null);
    } catch (problem) {
      setActionError(problem instanceof Error ? problem.message : String(problem));
    }
  }, []);

  const copiesOf = useMemo(() => copies(rows), [rows]);
  const visible = useMemo(
    // A search finds its message whatever the type.
    () => sortRows(searched ? rows.filter((row) => hasNumber(row, searched))
      : rowsFor(kind === "all" ? rows : rows.filter((row) => kindOf(row) === kind), outcomesOf(filter)), sort, copiesOf),
    [rows, filter, searched, sort, kind, copiesOf],
  );

  const keepLeftOut = useCallback((next: Set<number>) => {
    setLeftOut(next);
    try {
      localStorage.setItem(LEFT_OUT_KEY, JSON.stringify([...next]));
    } catch (problem) {
      console.warn("Could not remember the left-out sheets after a reload.", problem);
    }
  }, []);

  const onToggle = useCallback(
    (message: number) => {
      const next = new Set(leftOut);
      if (!next.delete(message)) next.add(message);
      keepLeftOut(next);
    },
    [leftOut, keepLeftOut],
  );

  // New cards join at the bottom, so a tab opens on its last page and grows downward while a check runs.
  // Favorited has its latest at the top instead, so it opens on its first page, and so does a chosen order.
  const newestFirst = filter === "favorites" || sort !== "usual";
  const lastPage = Math.max(0, visible.length - PAGE);
  useEffect(() => {
    if (!newestFirst && firstShown === null && visible.length > 0) setFirstShown(lastPage);
  }, [newestFirst, firstShown, visible.length, lastPage]);
  const older = newestFirst ? 0 : (firstShown ?? lastPage);
  const page = newestFirst ? visible.slice(0, shown) : visible.slice(older);

  const zipTabs = filter === "all" ? [] : tabs[filter].outcomes.filter((o): o is keyof typeof zipped => o in zipped);
  // A duplicate of the same file isn't downloaded again, so it can't be picked.
  const pickRows = zipTabs.length ? visible.filter((row) => !downloadedElsewhere(row)) : [];
  const lookAlikes = pickRows.filter((row) => row.duplicate && !leftOut.has(row.message));
  const leftOutRows = pickRows.filter((row) => leftOut.has(row.message));
  // A left-out card also leaves out the other messages it stands for.
  const skipped = leftOutRows.flatMap((row) => [row.message, ...(copiesOf.get(row.message) ?? [])]);
  const picked = pickRows.length - leftOutRows.length;

  const running = state?.running ?? false;
  const autoRunning = state?.auto_running ?? false;
  const total = state?.total ?? null;
  const done = state?.done ?? null;
  const percent = total && done !== null ? Math.min(100, (done / total) * 100) : 0;
  const latest = state?.notices.at(-1);
  const job = running ? state?.job ?? "check" : null;
  const nuking = autoRunning && (state?.nuking ?? false);
  const statusText = offline
    ? "Can't reach the program"
    : !state
      ? "Connecting…"
      : [
          job === "recheck" ? `Checking again · ${state.workers} at once`
            : job === "clear" ? "Deleting from Telegram"
            : job && `Checking · ${state.workers} at once`,
          autoRunning && (nuking ? "Nuking review" : "Auto-favoriting"),
        ]
          .filter(Boolean)
          .join(" · ") || "Stopped";
  const waiting = state?.counts.would_favorite ?? 0;

  return (
    <div className="wall">
      <header className="bar">
        <div className="controls">
          {running ? (
            <button className="primary" onClick={() => act(() => stop())}>
              Stop
            </button>
          ) : (
            <button className="primary" onClick={() => act(() => start(workers))} disabled={!state || offline}>
              Start check
            </button>
          )}
          <label className="workers">
            <span className="visually-hidden">Checks at one time</span>
            <select value={workers} onChange={(e) => setWorkers(Number(e.target.value))} disabled={running}
                    title="Checks at one time">
              {[2, 4, 8].map((n) => (
                <option key={n} value={n}>
                  {n} at once
                </option>
              ))}
            </select>
          </label>
          <button
            onClick={() => act(() => start(workers, "misses"))}
            disabled={running || !state || offline || state.counts.no_match === 0}
          >
            Check again{state && state.counts.no_match > 0 ? ` (${number.format(state.counts.no_match)})` : ""}
          </button>
          {state && state.to_clear > 0 && (
            <button
              onClick={() => {
                if (
                  window.confirm(
                    `Delete from Telegram the ${number.format(state.to_clear)} checked messages whose pictures are all ` +
                      "in your favorites or skipped? Their cards keep a copy of the picture, but the messages don't " +
                      "come back.",
                  )
                )
                  act(() => start(workers, "clear"));
              }}
              disabled={running || offline}
            >
              Delete finished messages from Telegram ({number.format(state.to_clear)})
            </button>
          )}
          {autoRunning ? (
            <button onClick={() => act(() => stop(true))} disabled={offline}>
              {nuking ? "Stop nuking" : "Stop auto-favoriting"}
            </button>
          ) : nukeKeys ? (
            <button
              className="nuke"
              onClick={() => {
                if (
                  window.confirm(
                    `Favorite all ${number.format(waiting)} matches waiting in review, whatever their score or ` +
                      "closeness? Each card keeps its Undo button, but this can't be taken back in one go.",
                  )
                )
                  act(() => start(workers, "nuke"));
              }}
              disabled={!state || offline || waiting === 0}
            >
              Nuke all review
            </button>
          ) : (
            <button
              onClick={() => setAskingRule(true)}
              disabled={!state || offline || waiting === 0}
              title="Hold Ctrl+Shift for Nuke all review"
            >
              Auto-favorites
            </button>
          )}
        </div>
        <p className="status" aria-live="polite" title={statusText}>
          <span className={`lamp lamp-check${job && job !== "recheck" ? " lamp-on" : ""}`} aria-hidden="true" />
          <span className={`lamp lamp-auto${autoRunning ? " lamp-on" : ""}${nuking ? " lamp-nuke" : ""}`}
                aria-hidden="true" />
          <span className={`lamp lamp-again${job === "recheck" ? " lamp-on" : ""}`} aria-hidden="true" />
          <span className="status-text">{statusText}</span>
        </p>
      </header>

      {askingRule && state && (
        <AutoRuleDialog
          rule={state.auto_rule}
          waiting={waiting}
          onStart={(rule) => act(() => start(workers, "auto", rule))}
          onClose={() => setAskingRule(false)}
        />
      )}
      {offline && (
        <p className="banner" role="alert">
          The page lost the program. Close the app and open it again, then reload this page.
        </p>
      )}
      {actionError && (
        <p className="banner toast" role="alert">
          {actionError}
          <button onClick={() => setActionError(null)}>Dismiss</button>
        </p>
      )}
      {faPending && (
        <p className="banner toast browser-status" role="status">
          Waiting for Fur Affinity. Complete any check or sign in in the browser window.
        </p>
      )}

      <div className="board-head">
        <section className="counters" aria-label="Totals">
          <div className="counter">
            <span>{state?.chat || "Chat"}</span>
            <strong>{total === null ? "–" : number.format(total)}</strong>
          </div>
          {counterOrder.map((key) => (
            <div className="counter" key={key}>
              <span>
                <i className={`dot dot-${key}`} aria-hidden="true" />
                {outcomeLabel[key]}
              </span>
              <strong>{state ? number.format(state.counts[key]) : "–"}</strong>
            </div>
          ))}
          <div className="counter counter-sauce">
            <span>SauceNAO today</span>
            {state?.sauce.off ? (
              <strong className="small">{state.sauce.off}</strong>
            ) : (
              <strong>
                {state?.sauce.remaining ?? "–"} <small>of 100 left</small>
              </strong>
            )}
          </div>
        </section>

        <div
          className="progress"
          role="progressbar"
          aria-label="Messages checked"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(percent)}
        >
          {[false, true].map((filled) => (
            // The filled copy sits on top, cut at the percentage, so the text changes color where the fill passes.
            <div
              key={String(filled)}
              className={filled ? "progress-row progress-fill" : "progress-row"}
              aria-hidden={filled || undefined}
              style={filled ? { clipPath: `inset(0 ${100 - percent}% 0 0)` } : undefined}
            >
              <span>
                {done === null || total === null ? "–" : `${number.format(done)} / ${number.format(total)} messages checked`}
              </span>
              <span>{percent.toFixed(0)}%</span>
            </div>
          ))}
        </div>
        {latest && <p className="notice">{latest}</p>}

        <nav className="chips" aria-label="Show">
          <div className="chips-tabs">
            {filters
              .filter((f) => f === "all" || f === filter || tabs[f].outcomes.some((o) => (state?.counts[o] ?? 0) > 0))
              .map((f) => (
                <button
                  key={f}
                  className={filter === f && !searched ? "on" : ""}
                  aria-pressed={filter === f && !searched}
                  onClick={() => {
                    setSearched(null);
                    setQuery("");
                    setFilter(f);
                    setShown(PAGE);
                    setFirstShown(null);
                  }}
                >
                  {f === "all" ? "All" : tabs[f].label}
                </button>
              ))}
          </div>
          <div className="chips-tools">
            <label className="sort">
              Sort
              <select
                value={sort}
                onChange={(event) => {
                  const next = event.target.value as Sort;
                  setSort(next);
                  setShown(PAGE);
                  setFirstShown(null);
                  try {
                    localStorage.setItem(SORT_KEY, next);
                  } catch (problem) {
                    console.warn("Could not remember the order after a reload.", problem);
                  }
                }}
              >
                {sorts.map(([value, label]) => (
                  <option key={value} value={value}>
                    {label}
                  </option>
                ))}
              </select>
            </label>
            <div className="chips-right">
              <label className="sort">
                Type
                <select
                  value={kind}
                  onChange={(event) => {
                    const next = event.target.value as Kind;
                    setKind(next);
                    setShown(PAGE);
                    setFirstShown(null);
                    try {
                      localStorage.setItem(KIND_KEY, next);
                    } catch (problem) {
                      console.warn("Could not remember the type after a reload.", problem);
                    }
                  }}
                >
                  {kinds.map(([value, label]) => (
                    <option key={value} value={value}>
                      {label}
                    </option>
                  ))}
                </select>
              </label>
              <form
                className="find"
                role="search"
                onSubmit={(event) => {
                  event.preventDefault();
                  void onSearch(query);
                }}
              >
                <input
                  type="search"
                  name="find"
                  aria-label="Find a message or post number"
                  placeholder="# message or post"
                  inputMode="numeric"
                  value={query}
                  onChange={(event) => {
                    setQuery(event.target.value);
                    if (!event.target.value) setSearched(null);
                  }}
                />
                <button type="submit">Find</button>
              </form>
            </div>
          </div>
        </nav>
      </div>

      <main>
        {!state && !offline ? (
          <div className="grid" aria-busy="true">
            {Array.from({ length: 8 }, (_, i) => (
              <div className="sheet sheet-skeleton" key={i} />
            ))}
          </div>
        ) : visible.length === 0 ? (
          <div className="empty-wall">
            {rows.length === 0 ? (
              <>
                <h2>No sheets on the wall yet</h2>
                <p>
                  Press <strong>Start check</strong> to look up the pictures of this chat on e621. Nothing is favorited
                  until you say so: each match waits here with a dashed red ring and <strong>Favorite</strong> and{" "}
                  <strong>Skip</strong> buttons.
                </p>
              </>
            ) : (
              <p>
                {searched
                  ? `No card has the number #${searched}.`
                  : `Nothing marked “${filter === "all" ? "" : tabs[filter].label}” among the ${number.format(rows.length)} shown.`}
              </p>
            )}
          </div>
        ) : (
          <>
            {filter === "would_favorite" && visible.some((row) => row.matches.some((m) => m.site === "furaffinity")) && (
              <div className="batch">
                <p>To favorite by hand, open the submissions in your usual browser.</p>
                <button className="primary" onClick={() => void onOpenOnFa()}>
                  Open the next 10 on Fur Affinity
                </button>
              </div>
            )}
            {zipTabs.length > 0 && (
              <div className="batch">
                <p>
                  <strong>
                    {number.format(picked)} of {number.format(pickRows.length)}
                  </strong>{" "}
                  picked. Click a sheet to leave it out.
                </p>
                <button onClick={() => keepLeftOut(new Set())} disabled={leftOutRows.length === 0}>
                  Select all
                </button>
                {lookAlikes.length > 0 && (
                  <button
                    title="Leaves out the sheets whose picture looks like an older message's. Put back the ones that are another version."
                    onClick={() => keepLeftOut(new Set([...leftOut, ...lookAlikes.map((row) => row.message)]))}
                  >
                    Leave out look-alikes ({number.format(lookAlikes.length)})
                  </button>
                )}
                <button
                  onClick={() => keepLeftOut(new Set([...leftOut, ...pickRows.map((row) => row.message)]))}
                  disabled={picked === 0}
                >
                  Deselect all
                </button>
                {zipTabs.filter((tab) => pickRows.some((row) => row.outcome === tab)).map((tab) => {
                  const count = pickRows.filter((row) => row.outcome === tab && !leftOut.has(row.message)).length;
                  const what = zipTabs.length > 1 ? `${outcomeLabel[tab]}: ` : "";
                  return (
                    <button key={tab} className="primary download" disabled={count === 0}
                            onClick={() => void onDownload(tab, skipped)}>
                      {what}Download {count > 0 ? `${number.format(count)} ` : ""}as zip
                    </button>
                  );
                })}
              </div>
            )}
            {older > 0 && (
              <button className="more more-older" onClick={() => setFirstShown(Math.max(0, older - PAGE))}>
                Show {Math.min(PAGE, older)} older of {number.format(older)}
              </button>
            )}
            <div className="grid">
              {page.map((row) => (
                <Sheet
                  key={row.message}
                  row={row}
                  baseline={baseline ?? Infinity}
                  onChoose={onChoose}
                  faPending={faPending}
                  onToggle={zipTabs.length > 0 && !downloadedElsewhere(row) ? onToggle : undefined}
                  leftOut={zipTabs.length > 0 && leftOut.has(row.message)}
                  alsoIn={copiesOf.get(row.message) ?? []}
                  onFind={(message) => {
                    setQuery(`#${message}`);
                    void onSearch(`#${message}`);
                  }}
                  onDelete={onDeleteDuplicate}
                />
              ))}
            </div>
            {newestFirst && visible.length > shown && (
              <button className="more" onClick={() => setShown((n) => n + PAGE)}>
                Show {Math.min(PAGE, visible.length - shown)} more of {number.format(visible.length - shown)}
              </button>
            )}
          </>
        )}
        {state && state.history > rows.length && (
          <p className="history-note">
            Showing the newest {number.format(rows.length)} of {number.format(state.history)} checked messages. All of
            them are in results.jsonl.
          </p>
        )}
      </main>
    </div>
  );
}
