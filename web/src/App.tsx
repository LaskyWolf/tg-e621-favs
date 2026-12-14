import { useCallback, useMemo, useState } from "react";
import { copyOf, downloadedElsewhere, favoriteOnFa, likeTweet, skipOnFa, stopOnFa } from "./api";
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

/** The board of one chat: the toolbar, the totals, and the cards of the chosen tab. */
export default function App() {
  const { state, rows, setRows, offline, workers, setWorkers, take } = useBoard();
  const actions = useActions(rows, setRows, take);
  const view = useView(rows, setRows, actions.setError);
  const { leftOut, keepLeftOut, onToggle } = useLeftOut();
  const { faPicked, setFaPicked, onFaToggle } = useFaPicks();
  const { visible, copiesOf, paging } = view;
  const [connecting, setConnecting] = useState(false);
  const connected = state?.bluesky ?? false;
  const { act } = actions;
  const onLike = useCallback((message: number, url: string, liked: boolean) => {
    if (connected) void act(() => likeTweet(message, url, liked));
    else setConnecting(true);
  }, [connected, act]);
  const byMessage = useMemo(() => new Map(rows.map((row) => [row.message, row])), [rows]);
  const zip = zipTabsOf(view.filter);
  const latest = state?.notices.at(-1);

  return (
    <div className="wall">
      {connecting && <ConnectBluesky onDone={() => setConnecting(false)} onClose={() => setConnecting(false)} />}
      <Toolbar state={state} offline={offline} workers={workers} onWorkers={setWorkers} act={actions.act} />
      <Banners offline={offline} error={actions.error} onDismiss={() => actions.setError(null)}
               faPending={actions.faPending} />

      <div className="board-head">
        <Totals state={state} />
        {latest && <p className="notice">{latest}</p>}
        <FilterBar counts={state?.counts} services={state ?? undefined} {...view} />
      </div>

      <main>
        <Wall loading={(!state && !offline) || (view.loading && visible.length === 0)} rows={rows} visible={visible} filter={view.filter} searched={view.searched}>
          <FaBar filter={view.filter} searched={view.searched} visible={visible} page={paging.page}
                 faPick={view.faPick} faPicked={faPicked} faLeft={state?.fa_left ?? 0} onPicked={setFaPicked}
                 onFaPick={(on) => { setFaPicked(new Set()); view.onFaPick(on); }}
                 onOpen={() => void actions.onOpenOnFa()}
                 onFavorite={(posts) => void actions.act(() => favoriteOnFa(posts))}
                 onSkip={(posts) => void actions.act(() => skipOnFa(posts))}
                 onStop={() => void actions.act(() => stopOnFa())} />
          <ZipBar zipTabs={zip} visible={visible} leftOut={leftOut} copiesOf={copiesOf} onLeftOut={keepLeftOut}
                  onDownload={(tab, skipped) => void actions.onDownload(tab, skipped)} />
          <PagedGrid paging={paging}>
            {paging.page.map((row) => (
              <Sheet
                key={row.message}
                row={row}
                onChoose={actions.onChoose}
                faPending={actions.faPending}
                onToggle={view.faPick ? onFaToggle : zip.length > 0 && !downloadedElsewhere(row) ? onToggle : undefined}
                leftOut={view.faPick ? !faPicked.has(row.message) : zip.length > 0 && leftOut.has(row.message)}
                pickFor={view.faPick ? "favorite" : "download"}
                alsoIn={(copiesOf.get(row.message) ?? []).map((other) => copyOf(row, byMessage.get(other), other))}
                onFind={view.onFind}
                onDelete={actions.onDeleteDuplicate}
                onDifferent={actions.onDifferent}
                onSame={actions.onSame}
                onKeep={actions.onKeep}
                onWrong={actions.onWrong}
                onLike={onLike}
              />
            ))}
          </PagedGrid>
        </Wall>
        <HistoryNote shown={rows.length} history={state?.history} loading={view.loading} complete={view.complete} />
      </main>
    </div>
  );
}
