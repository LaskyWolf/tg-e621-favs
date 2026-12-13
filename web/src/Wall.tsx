import { useRef, type ReactNode } from "react";
import type { Row } from "./api";
import { pageNumbers, type usePaging } from "./usePaging";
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

/** Says the page is fetching the older cards the view needs, or that it holds only the newest cards, when the chat
 * has more and the view could show them. */
export function HistoryNote({ shown, history, loading = false, complete = false }: {
  shown: number;
  history: number | undefined;
  loading?: boolean;
  complete?: boolean;
}) {
  if (loading) return <p className="history-note" role="status">Loading the older cards…</p>;
  if (complete || history === undefined || history <= shown) return null;
  return (
    <p className="history-note">
      Showing the newest {number.format(shown)} of {number.format(history)} checked messages. All of
      them are in results.jsonl.
    </p>
  );
}

/** One dot per page near the current one, the current one stretched, with arrows before and after. */
function Pager({ paging, onPage }: { paging: ReturnType<typeof usePaging>; onPage: (page: number) => void }) {
  const { current, pages } = paging;
  return (
    <nav className="pager" aria-label="Pages">
      <button onClick={() => onPage(current - 1)} disabled={current === 0} aria-label="Previous page">‹</button>
      {pageNumbers(current, pages).map((page, i) =>
        page === null ? (
          <span key={`gap-${i}`} className="pager-gap" aria-hidden="true">…</span>
        ) : (
          <button key={page} className={`dot${page === current ? " on" : ""}`} onClick={() => onPage(page)}
                  aria-current={page === current ? "page" : undefined} aria-label={`Page ${page + 1}`}
                  title={`Page ${page + 1}`} />
        ))}
      <button onClick={() => onPage(current + 1)} disabled={current === pages - 1} aria-label="Next page">›</button>
    </nav>
  );
}

/** The grid of `children`, one page of the cards, with the page buttons above and below it. A page chosen from
 * below starts at its top. */
export function PagedGrid({ paging, children }: { paging: ReturnType<typeof usePaging>; children: ReactNode }) {
  const top = useRef<HTMLDivElement>(null);
  if (paging.pages <= 1) return <div className="grid">{children}</div>;
  const onPage = (page: number) => {
    paging.goTo(page);
    if ((top.current?.getBoundingClientRect().top ?? 0) < 0) top.current?.scrollIntoView?.({ block: "start" });
  };
  return (
    <>
      <div ref={top}><Pager paging={paging} onPage={onPage} /></div>
      <div className="grid">{children}</div>
      <Pager paging={paging} onPage={onPage} />
    </>
  );
}
