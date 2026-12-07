import { downloadedElsewhere } from "./api";
import FilterBar from "./FilterBar";
import Sheet from "./Sheet";
import Toolbar from "./Toolbar";
import Totals from "./Totals";
import { useActions } from "./useActions";
import { useBoard } from "./useBoard";
import { useLeftOut, useView } from "./useView";
import { zipTabsOf } from "./view";
import { FaBatch, HistoryNote, PagedGrid, Wall } from "./Wall";
import ZipBar from "./ZipBar";

function Banners({ offline, error, onDismiss, faPending }: {
  offline: boolean;
  error: string | null;
  onDismiss: () => void;
  faPending: boolean;
}) {
  return (
    <>
      {offline && (
        <p className="banner" role="alert">
          The page lost the program. Close the app and open it again, then reload this page.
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
  const { state, rows, setRows, offline, workers, setWorkers, baseline, take } = useBoard();
  const actions = useActions(rows, setRows, take);
  const view = useView(rows, setRows, actions.setError);
  const { leftOut, keepLeftOut, onToggle } = useLeftOut();
  const { visible, copiesOf, paging } = view;
  const zip = zipTabsOf(view.filter);
  const latest = state?.notices.at(-1);

  return (
    <div className="wall">
      <Toolbar state={state} offline={offline} workers={workers} onWorkers={setWorkers} act={actions.act} />
      <Banners offline={offline} error={actions.error} onDismiss={() => actions.setError(null)}
               faPending={actions.faPending} />

      <div className="board-head">
        <Totals state={state} />
        {latest && <p className="notice">{latest}</p>}
        <FilterBar counts={state?.counts} {...view} />
      </div>

      <main>
        <Wall loading={!state && !offline} rows={rows} visible={visible} filter={view.filter} searched={view.searched}>
          <FaBatch filter={view.filter} visible={visible} onOpen={() => void actions.onOpenOnFa()} />
          <ZipBar zipTabs={zip} visible={visible} leftOut={leftOut} copiesOf={copiesOf} onLeftOut={keepLeftOut}
                  onDownload={(tab, skipped) => void actions.onDownload(tab, skipped)} />
          <PagedGrid paging={paging}>
            {paging.page.map((row) => (
              <Sheet
                key={row.message}
                row={row}
                baseline={baseline ?? Infinity}
                onChoose={actions.onChoose}
                faPending={actions.faPending}
                onToggle={zip.length > 0 && !downloadedElsewhere(row) ? onToggle : undefined}
                leftOut={zip.length > 0 && leftOut.has(row.message)}
                alsoIn={copiesOf.get(row.message) ?? []}
                onFind={view.onFind}
                onDelete={actions.onDeleteDuplicate}
              />
            ))}
          </PagedGrid>
        </Wall>
        <HistoryNote shown={rows.length} history={state?.history} />
      </main>
    </div>
  );
}
