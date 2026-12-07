import type { Row } from "./api";
import { outcomeLabel } from "./SheetLines";
import { number, zipPicks, type ZipTab } from "./view";

interface Props {
  zipTabs: ZipTab[];
  visible: Row[];
  leftOut: Set<number>;
  copiesOf: Map<number, number[]>;
  onLeftOut: (next: Set<number>) => void;
  onDownload: (tab: ZipTab, leftOut: number[]) => void;
}

/** Picks the shown cards for the zip download, and downloads one zip per outcome of the tab. Nothing in a tab
 * without zips. */
export default function ZipBar({ zipTabs, visible, leftOut, copiesOf, onLeftOut, onDownload }: Props) {
  if (zipTabs.length === 0) return null;
  const { pickRows, leftOutRows, lookAlikes, skipped, picked } = zipPicks(visible, leftOut, copiesOf);
  return (
    <div className="batch">
      <p>
        <strong>
          {number.format(picked)} of {number.format(pickRows.length)}
        </strong>{" "}
        picked. Click a sheet to leave it out.
      </p>
      <button onClick={() => onLeftOut(new Set())} disabled={leftOutRows.length === 0}>
        Select all
      </button>
      {lookAlikes.length > 0 && (
        <button
          title="Leaves out the sheets whose picture looks like an older message's. Put back the ones that are another version."
          onClick={() => onLeftOut(new Set([...leftOut, ...lookAlikes.map((row) => row.message)]))}
        >
          Leave out look-alikes ({number.format(lookAlikes.length)})
        </button>
      )}
      <button
        onClick={() => onLeftOut(new Set([...leftOut, ...pickRows.map((row) => row.message)]))}
        disabled={picked === 0}
      >
        Deselect all
      </button>
      {zipTabs.filter((tab) => pickRows.some((row) => row.outcome === tab)).map((tab) => {
        const count = pickRows.filter((row) => row.outcome === tab && !leftOut.has(row.message)).length;
        const what = zipTabs.length > 1 ? `${outcomeLabel[tab]}: ` : "";
        return (
          <button key={tab} className="primary download" disabled={count === 0}
                  onClick={() => onDownload(tab, skipped)}>
            {what}Download {count > 0 ? `${number.format(count)} ` : ""}as zip
          </button>
        );
      })}
    </div>
  );
}
