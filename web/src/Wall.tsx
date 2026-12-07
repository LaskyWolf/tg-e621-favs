import type { ReactNode } from "react";
import type { Row } from "./api";
import { PAGE, type usePaging } from "./usePaging";
import { number, tabs, type Filter } from "./view";

function EmptyWall({ rows, filter, searched }: { rows: Row[]; filter: Filter; searched: string | null }) {
  if (rows.length === 0) {
    return (
      <div className="empty-wall">
        <h2>No sheets on the wall yet</h2>
        <p>
          Press <strong>Start check</strong> to look up the pictures of this chat on e621. Nothing is favorited
          until you say so: each match waits here with a dashed red ring and <strong>Favorite</strong> and{" "}
          <strong>Skip</strong> buttons.
        </p>
      </div>
    );
  }
  return (
    <div className="empty-wall">
      <p>
        {searched
          ? `No card has the number #${searched}.`
          : `Nothing marked “${filter === "all" ? "" : tabs[filter].label}” among the ${number.format(rows.length)} shown.`}
      </p>
    </div>
  );
}

/** The cards while the board loads, when there are none to show, or `children` when there are. */
export function Wall({ loading, rows, visible, filter, searched, children }: {
  loading: boolean;
  rows: Row[];
  visible: Row[];
  filter: Filter;
  searched: string | null;
  children: ReactNode;
}) {
  if (loading) {
    return (
      <div className="grid" aria-busy="true">
        {Array.from({ length: 8 }, (_, i) => (
          <div className="sheet sheet-skeleton" key={i} />
        ))}
      </div>
    );
  }
  if (visible.length === 0) return <EmptyWall rows={rows} filter={filter} searched={searched} />;
  return <>{children}</>;
}

/** In To review, when a card has a Fur Affinity match: opens the next submissions in the person's browser. */
export function FaBatch({ filter, visible, onOpen }: { filter: Filter; visible: Row[]; onOpen: () => void }) {
  if (filter !== "would_favorite" || !visible.some((row) => row.matches.some((m) => m.site === "furaffinity"))) {
    return null;
  }
  return (
    <div className="batch">
      <p>To favorite by hand, open the submissions in your usual browser.</p>
      <button className="primary" onClick={onOpen}>
        Open the next 10 on Fur Affinity
      </button>
    </div>
  );
}

/** Says the page holds only the newest cards, when the chat has more. */
export function HistoryNote({ shown, history }: { shown: number; history: number | undefined }) {
  if (history === undefined || history <= shown) return null;
  return (
    <p className="history-note">
      Showing the newest {number.format(shown)} of {number.format(history)} checked messages. All of
      them are in results.jsonl.
    </p>
  );
}

/** The grid of `children`, one page of the cards, with buttons for the pages above and below it. */
export function PagedGrid({ paging, children }: { paging: ReturnType<typeof usePaging>; children: ReactNode }) {
  const { older, later } = paging;
  return (
    <>
      {older > 0 && (
        <button className="more more-older" onClick={paging.showOlder}>
          Show {Math.min(PAGE, older)} older of {number.format(older)}
        </button>
      )}
      <div className="grid">{children}</div>
      {later > 0 && (
        <button className="more" onClick={paging.showMore}>
          Show {Math.min(PAGE, later)} more of {number.format(later)}
        </button>
      )}
    </>
  );
}
