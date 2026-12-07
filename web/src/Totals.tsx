import type { Outcome, State } from "./api";
import { outcomeLabel } from "./SheetLines";
import { number } from "./view";

const counterOrder: Outcome[] = ["would_favorite", "favorited", "already", "twitter", "no_match", "downloaded", "failed"];

function Counters({ state }: { state: State | null }) {
  return (
    <section className="counters" aria-label="Totals">
      <div className="counter">
        <span>{state?.chat || "Chat"}</span>
        <strong>{state?.total == null ? "–" : number.format(state.total)}</strong>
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
  );
}

function Progress({ total, done }: { total: number | null; done: number | null }) {
  const percent = total && done !== null ? Math.min(100, (done / total) * 100) : 0;
  return (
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
  );
}

/** The chat's counts by outcome and how far the check got. */
export default function Totals({ state }: { state: State | null }) {
  return (
    <>
      <Counters state={state} />
      <Progress total={state?.total ?? null} done={state?.done ?? null} />
    </>
  );
}
