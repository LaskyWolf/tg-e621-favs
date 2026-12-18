import { useCallback, useEffect, useMemo, useState } from "react";
import { copyOf, downloadedElsewhere, favoriteOnFa, likeTweet, skipOnFa, stopOnFa, undoDelete, type Row, type State } from "./api";
import ConnectBluesky from "./ConnectBluesky";
import FaBar from "./FaBar";
import FilterBar from "./FilterBar";
import Sheet from "./Sheet";
import Toolbar from "./Toolbar";
import Totals from "./Totals";
import { useActions } from "./useActions";
import { useBoard } from "./useBoard";
import { useFaPicks, useLeftOut, useView } from "./useView";
import { zipTabsOf } from "./view";
import { HistoryNote, PagedGrid, Wall } from "./Wall";
import ZipBar from "./ZipBar";

function Banners({ offline, error, onDismiss, faPending }: {
  offline: boolean;
  error: string | null;
  onDismiss: () => void;
  faPending: boolean;
}) {
  // Dismissed until the program answers again: a later loss shows it anew.
  const [lostDismissed, setLostDismissed] = useState(false);
  if (!offline && lostDismissed) setLostDismissed(false);
  return (
    <>
      {offline && !lostDismissed && (
        <p className="banner toast toast-top" role="alert">
          The page lost the program. Close the app and open it again, then reload this page.
          <button onClick={() => setLostDismissed(true)}>Dismiss</button>
        </p>
      )}
      {error && (
        <p className="banner toast" role="alert">
          {error}
          <button onClick={onDismiss}>Dismiss</button>
        </p>
      )}
      {faPending && (
        <p className="banner toast browser-status" role="status">
          Waiting for Fur Affinity. Complete any check or sign in in the browser window.
        </p>
      )}
    </>
  );
}

/** The messages about to leave Telegram, with an Undo, counting down the seconds the program reported. */
export function DeletingToast({ deleting, onUndo }: { deleting: State["deleting"]; onUndo: () => void }) {
  const [left, setLeft] = useState(0);
  const waiting = (deleting?.length ?? 0) > 0;
  // each answer of the program says again how long is left; the page counts down from there
  useEffect(() => {
    if (!deleting || deleting.length === 0) return;
    const deadline = Date.now() + Math.max(...deleting.map((item) => item.left_ms));
    const tick = () => setLeft(Math.max(0, Math.ceil((deadline - Date.now()) / 1000)));
    tick();
    const timer = window.setInterval(tick, 250);
    return () => window.clearInterval(timer);
  }, [deleting]);
  if (!deleting || !waiting) return null;
  const numbers = deleting.map((item) => `#${item.message}`).join(", ");
  return (
    <p className="banner toast toast-undo" role="status">
      <span>
        Deleting {numbers} from Telegram {left > 0 ? <>in <strong>{left} s</strong></> : "now"}
      </span>
      <button onClick={onUndo}>Undo</button>
    </p>
  );
}

type Actions = ReturnType<typeof useActions>;
type View = ReturnType<typeof useView>;

/** How a card is picked: to favorite on Fur Affinity while picking those, otherwise to leave out of the zip download
 * in a tab that has one. */
interface Picks {
  faPick: boolean;
  faPicked: Set<number>;
  onFaToggle: (message: number) => void;
  zip: boolean;
  leftOut: Set<number>;
  keepLeftOut: (next: Set<number>) => void;
  onToggle: (message: number) => void;
}

function pickProps(row: Row, picks: Picks) {
  if (picks.faPick) return { onToggle: picks.onFaToggle, leftOut: !picks.faPicked.has(row.message), pickFor: "favorite" as const };
  return {
    onToggle: picks.zip && !downloadedElsewhere(row) ? picks.onToggle : undefined,
    leftOut: picks.zip && picks.leftOut.has(row.message),
    pickFor: "download" as const,
  };
}

/** The cards of the page shown. */
function Cards({ view, actions, picks, byMessage, onLike }: {
  view: View;
  actions: Actions;
  picks: Picks;
  byMessage: Map<number, Row>;
  onLike: (message: number, url: string, liked: boolean) => void;
}) {
  return (
    <PagedGrid paging={view.paging}>
      {view.paging.page.map((row) => (
        <Sheet
          key={row.message}
          row={row}
          onChoose={actions.onChoose}
          faPending={actions.faPending}
          {...pickProps(row, picks)}
          alsoIn={(view.copiesOf.get(row.message) ?? []).map((other) => copyOf(row, byMessage.get(other), other))}
          onFind={view.onFind}
          onDelete={actions.onDeleteDuplicate}
          onDifferent={actions.onDifferent}
          onSame={actions.onSame}
          onKeep={actions.onKeep}
          onWrong={actions.onWrong}
          onTakeOut={actions.onTakeOut}
          onPickVersion={actions.onPickVersion}
          onDeleteUnmatched={actions.onDeleteUnmatched}
          onLike={onLike}
        />
      ))}
    </PagedGrid>
  );
}

/** The totals, the latest notice and the filters above the cards. */
function BoardHead({ state, view }: { state: State | null; view: View }) {
  const latest = state?.notices.at(-1);
  return (
    <div className="board-head">
      <Totals state={state} />
      {latest && <p className="notice">{latest}</p>}
      <FilterBar counts={state?.counts} services={state ?? undefined} {...view} />
    </div>
  );
}

/** The cards of the chosen tab, with the bars that act on them. */
function Board({ state, offline, rows, view, actions, picks, setFaPicked, byMessage, onLike }: {
  state: State | null;
  offline: boolean;
  rows: Row[];
  view: View;
  actions: Actions;
  picks: Picks;
  setFaPicked: (picked: Set<number>) => void;
  byMessage: Map<number, Row>;
  onLike: (message: number, url: string, liked: boolean) => void;
}) {
  const { visible, copiesOf, paging } = view;
  const loading = (!state && !offline) || (view.loading && visible.length === 0);
  return (
    <main>
      <Wall loading={loading} rows={rows} visible={visible} filter={view.filter} searched={view.searched}>
        <FaBar filter={view.filter} searched={view.searched} visible={visible} page={paging.page}
               faPick={view.faPick} faPicked={picks.faPicked} faLeft={state?.fa_left ?? 0} onPicked={setFaPicked}
               onFaPick={(on) => { setFaPicked(new Set()); view.onFaPick(on); }}
               onOpen={() => void actions.onOpenOnFa()}
               onFavorite={(posts) => void actions.act(() => favoriteOnFa(posts))}
               onSkip={(posts) => void actions.act(() => skipOnFa(posts))}
               onStop={() => void actions.act(() => stopOnFa())} />
        <ZipBar zipTabs={zipTabsOf(view.filter)} visible={visible} leftOut={picks.leftOut} copiesOf={copiesOf}
                onLeftOut={picks.keepLeftOut} onDownload={(tab, skipped) => void actions.onDownload(tab, skipped)} />
        <Cards view={view} actions={actions} picks={picks} byMessage={byMessage} onLike={onLike} />
      </Wall>
      <HistoryNote shown={rows.length} history={state?.history} loading={view.loading} complete={view.complete} />
    </main>
  );
}

/** The board of one chat: the toolbar, the totals, and the cards of the chosen tab. */
export default function App() {
  const { state, rows, setRows, offline, workers, setWorkers, take } = useBoard();
  const actions = useActions(rows, setRows, take);
  const view = useView(rows, setRows, actions.setError);
  const { leftOut, keepLeftOut, onToggle } = useLeftOut();
  const { faPicked, setFaPicked, onFaToggle } = useFaPicks();
  const [connecting, setConnecting] = useState(false);
  const connected = state?.bluesky ?? false;
  const { act } = actions;
  const onLike = useCallback((message: number, url: string, liked: boolean) => {
    if (connected) void act(() => likeTweet(message, url, liked));
    else setConnecting(true);
  }, [connected, act]);
  const byMessage = useMemo(() => new Map(rows.map((row) => [row.message, row])), [rows]);
  const picks = { faPick: view.faPick, faPicked, onFaToggle, zip: zipTabsOf(view.filter).length > 0, leftOut, keepLeftOut,
                  onToggle };

  return (
    <div className="wall">
      {connecting && <ConnectBluesky onDone={() => setConnecting(false)} onClose={() => setConnecting(false)} />}
      <Toolbar state={state} offline={offline} workers={workers} onWorkers={setWorkers} act={actions.act} />
      <Banners offline={offline} error={actions.error} onDismiss={() => actions.setError(null)}
               faPending={actions.faPending} />
      <DeletingToast deleting={state?.deleting} onUndo={() => void act(() => undoDelete())} />

      <BoardHead state={state} view={view} />
      <Board state={state} offline={offline} rows={rows} view={view} actions={actions} picks={picks}
             setFaPicked={setFaPicked} byMessage={byMessage} onLike={onLike} />
    </div>
  );
}
