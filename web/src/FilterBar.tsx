import type { Counts, Kind, Sort, State } from "./api";
import { kinds, number, sorts, tabs, type Filter } from "./view";

interface Props {
  counts: Counts | undefined;
  services: Pick<State, "sauce" | "fluffle"> | undefined;
  filter: Filter;
  searched: string | null;
  sort: Sort;
  kind: Kind;
  query: string;
  onFilter: (filter: Filter) => void;
  onSort: (sort: Sort) => void;
  onKind: (kind: Kind) => void;
  onQuery: (query: string) => void;
  onSearch: (query: string) => void;
}

/** How many cards a tab holds: its outcomes added up, or every card in All. */
const countOf = (counts: Counts | undefined, f: Filter) =>
  counts ? (f === "all" ? Object.values(counts) : tabs[f].outcomes.map((o) => counts[o])).reduce((a, b) => a + b, 0) : null;

/** The All card stands on the left, as tall as both rows. The first row: the main tabs, and under Manual review its Downloaded part, which shows only once that is open. The
 * second row: what was left out or went wrong. */
const rows: Filter[][] = [["would_favorite", "favorites", "manual", "downloaded", "kept"], ["skipped", "undone", "failed"]];
const manualGroup: Filter[] = ["manual", "downloaded"];

/** The tabs with cards in them, plus the open one. Each one shows how many cards it holds. */
function Tabs({ counts, filter, searched, onFilter }: Pick<Props, "counts" | "filter" | "searched" | "onFilter">) {
  const shows = (f: Filter) => {
    if (f === "all" || f === filter) return true;
    if (f === "downloaded" && !manualGroup.includes(filter)) return false;
    return tabs[f].outcomes.some((o) => (counts?.[o] ?? 0) > 0);
  };
  const tab = (f: Filter) => (
    <button
      key={f}
      className={`${f === "all" ? "tab-all " : ""}${filter === f && !searched ? "on" : ""}`.trim()}
      aria-pressed={filter === f && !searched}
      onClick={() => onFilter(f)}
    >
      {f !== "all" && <i className={`dot dot-${tabs[f].outcomes[0]}`} aria-hidden="true" />}
      {f === "all" ? "All" : tabs[f].label}
      <strong>{counts ? number.format(countOf(counts, f) ?? 0) : "–"}</strong>
    </button>
  );
  return (
    <div className="chips-tabs">
      {tab("all")}
      <div className="tab-rows">
        {rows.map((row) => (
          <div className="tab-row" key={row[0]}>{row.filter(shows).map(tab)}</div>
        ))}
      </div>
    </div>
  );
}

const fluffleText = {
  online: "Online", limited: "At its limit, waiting", offline: "Offline", unknown: "Not used yet",
} as const;

/** Whether the two search services answer: SauceNAO's searches left today, and Fluffle's state at its last search. */
function Services({ services }: { services: Props["services"] }) {
  const fluffle = services?.fluffle ?? "unknown";
  return (
    <section className="services" aria-label="Search services">
      <div>
        <span>SauceNAO</span>
        {services?.sauce.off ? <strong className="off">{services.sauce.off}</strong>
          : <strong>{services?.sauce.remaining ?? "–"} <small>of 100 left</small></strong>}
      </div>
      <div>
        <span>Fluffle</span>
        <strong className={`fluffle-${fluffle}`}><i className="dot" aria-hidden="true" /> {fluffleText[fluffle]}</strong>
      </div>
    </section>
  );
}

function Choose<T extends string>({ label, value, options, onChange }: {
  label: string;
  value: T;
  options: [T, string][];
  onChange: (value: T) => void;
}) {
  return (
    <label className="sort">
      {label}
      <select value={value} onChange={(event) => onChange(event.target.value as T)}>
        {options.map(([option, text]) => (
          <option key={option} value={option}>
            {text}
          </option>
        ))}
      </select>
    </label>
  );
}

/** The row above the cards: which tab, in what order, of which type, or a search by number. */
export default function FilterBar({ counts, services, filter, searched, sort, kind, query, onFilter, onSort, onKind, onQuery,
                                    onSearch }: Props) {
  return (
    <nav className="chips" aria-label="Show">
      <div className="chips-top">
        <Tabs counts={counts} filter={filter} searched={searched} onFilter={onFilter} />
        <Services services={services} />
      </div>
      <div className="chips-tools">
        <Choose label="Sort" value={sort} options={sorts} onChange={onSort} />
        <div className="chips-right">
          <Choose label="Type" value={kind} options={kinds} onChange={onKind} />
          <form
            className="find"
            role="search"
            onSubmit={(event) => {
              event.preventDefault();
              onSearch(query);
            }}
          >
            <input
              type="search"
              name="find"
              aria-label="Find a message or post number"
              placeholder="# message or post"
              inputMode="numeric"
              value={query}
              onChange={(event) => onQuery(event.target.value)}
            />
            <button type="submit">Find</button>
          </form>
        </div>
      </div>
    </nav>
  );
}
