import type { State } from "./api";
import { number } from "./view";

function Sauce({ state }: { state: State | null }) {
  return (
    <section className="sauce" aria-label="Totals">
      SauceNAO today:{" "}
      {state?.sauce.off ? <strong>{state.sauce.off}</strong>
        : <strong>{state?.sauce.remaining ?? "–"} <small>of 100 left</small></strong>}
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

/** How far the check got, and what is left of the SauceNAO searches. */
export default function Totals({ state }: { state: State | null }) {
  return (
    <>
      <Sauce state={state} />
      <Progress total={state?.total ?? null} done={state?.done ?? null} />
    </>
  );
}
