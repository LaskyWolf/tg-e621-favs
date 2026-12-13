import type { Counts, Kind, Sort } from "./api";
import { filters, kinds, number, sorts, tabs, type Filter } from "./view";

interface Props {
  counts: Counts | undefined;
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

/** The tabs with cards in them, plus the open one. Each one shows how many cards it holds. */
function Tabs({ counts, filter, searched, onFilter }: Pick<Props, "counts" | "filter" | "searched" | "onFilter">) {
  const shown = filters.filter(
    (f) => f === "all" || f === filter || tabs[f].outcomes.some((o) => (counts?.[o] ?? 0) > 0),
  );
  return (
    <div className="chips-tabs">
      {shown.map((f) => (
        <button
          key={f}
          className={filter === f && !searched ? "on" : ""}
          aria-pressed={filter === f && !searched}
          onClick={() => onFilter(f)}
        >
          {f !== "all" && <i className={`dot dot-${tabs[f].outcomes[0]}`} aria-hidden="true" />}
          {f === "all" ? "All" : tabs[f].label}
          <strong>{counts ? number.format(countOf(counts, f) ?? 0) : "–"}</strong>
        </button>
      ))}
    </div>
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
export default function FilterBar({ counts, filter, searched, sort, kind, query, onFilter, onSort, onKind, onQuery,
                                    onSearch }: Props) {
  return (
    <nav className="chips" aria-label="Show">
      <Tabs counts={counts} filter={filter} searched={searched} onFilter={onFilter} />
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
