import type { Counts, Kind, Sort } from "./api";
import { filters, kinds, number, sorts, tabs, type Filter } from "./view";

interface Props {
  counts: Counts | undefined;
  cards?: Record<string, number>;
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

/** The tabs with cards in them, plus the open one, each with how many cards it shows once the program says. */
function Tabs({ counts, cards, filter, searched, onFilter }: Pick<Props, "counts" | "cards" | "filter" | "searched" | "onFilter">) {
  // Before the program says, Not my picture can't tell its cards from Manual review's.
  const has = (f: Exclude<Filter, "all">) =>
    cards ? (cards[f] ?? 0) > 0
      : f !== "not_mine" && tabs[f].outcomes.some((o) => (counts?.[o] ?? 0) > 0);
  const shown = filters.filter((f) => f === "all" || f === filter || has(f));
  return (
    <div className="chips-tabs">
      {shown.map((f) => (
        <button
          key={f}
          className={filter === f && !searched ? "on" : ""}
          aria-pressed={filter === f && !searched}
          onClick={() => onFilter(f)}
        >
          {f === "all" ? "All" : tabs[f].label}
          {cards && <span className="tab-count"> {number.format(cards[f] ?? 0)}</span>}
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
export default function FilterBar({ counts, cards, filter, searched, sort, kind, query, onFilter, onSort, onKind, onQuery,
                                    onSearch }: Props) {
  return (
    <nav className="chips" aria-label="Show">
      <Tabs counts={counts} cards={cards} filter={filter} searched={searched} onFilter={onFilter} />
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
