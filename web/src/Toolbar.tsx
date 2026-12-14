import { useEffect, useState } from "react";
import AutoRuleDialog from "./AutoRule";
import { start, stop, type State } from "./api";
import { number } from "./view";

type Act = (action: () => Promise<State>) => void;

interface Props {
  state: State | null;
  offline: boolean;
  workers: number;
  onWorkers: (workers: number) => void;
  act: Act;
}

type ButtonProps = Omit<Props, "onWorkers">;

function jobText(state: State): string | null {
  if (!state.running) return null;
  if (state.job === "recheck") return `Checking again · ${state.workers} at once`;
  if (state.job === "clear") return "Deleting from Telegram";
  return `Checking · ${state.workers} at once`;
}

/** What the program is doing, as the status line says it. */
export function statusText(state: State | null, offline: boolean): string {
  if (offline) return "Can't reach the program";
  if (!state) return "Connecting…";
  const auto = state.auto_running && (state.nuking ? "Nuking review" : "Auto-favoriting");
  return [jobText(state), auto].filter(Boolean).join(" · ") || "Stopped";
}

/** True while Ctrl and Shift are both held. */
function useCtrlShift(): boolean {
  const [held, setHeld] = useState(false);
  useEffect(() => {
    const track = (event: KeyboardEvent) => setHeld(event.ctrlKey && event.shiftKey);
    const release = () => setHeld(false);
    window.addEventListener("keydown", track);
    window.addEventListener("keyup", track);
    window.addEventListener("blur", release);
    return () => {
      window.removeEventListener("keydown", track);
      window.removeEventListener("keyup", track);
      window.removeEventListener("blur", release);
    };
  }, []);
  return held;
}

/** Auto-favorites, which asks for its rule first, or Stop while it runs. Holding Ctrl+Shift turns it into Nuke
 * all review. */
function AutoButton({ state, offline, workers, act, onAsk }: ButtonProps & { onAsk: () => void }) {
  const nukeKeys = useCtrlShift();
  const waiting = state?.counts.would_favorite ?? 0;
  if (state?.auto_running) {
    return (
      <button onClick={() => act(() => stop(true))} disabled={offline}>
        {state.nuking ? "Stop nuking" : "Stop auto-favoriting"}
      </button>
    );
  }
  if (nukeKeys) {
    const nuke = () => {
      if (
        window.confirm(
          `Favorite all ${number.format(waiting)} matches waiting in review, whatever their score or ` +
            "closeness? Each card keeps its Undo button, but this can't be taken back in one go.",
        )
      )
        act(() => start(workers, "nuke"));
    };
    return (
      <button className="nuke" onClick={nuke} disabled={!state || offline || waiting === 0}>
        Nuke all review
      </button>
    );
  }
  return (
    <button onClick={onAsk} disabled={!state || offline || waiting === 0} title="Hold Ctrl+Shift for Nuke all review">
      Auto-favorites
    </button>
  );
}

function StartStop({ state, offline, workers, act }: ButtonProps) {
  if (state?.running) {
    return (
      <button className="primary" onClick={() => act(() => stop())}>
        Stop
      </button>
    );
  }
  return (
    <button className="primary" onClick={() => act(() => start(workers, "everything"))} disabled={!state || offline}
            title="Checks the Telegram chat, then your Twitter and Bluesky likes, all at once">
      Start check
    </button>
  );
}

/** One source on its own: the Telegram chat, then your Twitter and Bluesky likes; their cards join this board under that Type. */
function Sources({ state, offline, workers, act }: ButtonProps) {
  const idle = Boolean(state) && !state?.running && !offline;
  return (
    <>
      <button onClick={() => act(() => start(workers))} disabled={!idle}>
        Telegram
      </button>
      {(["x", "bluesky"] as const).map((site) => (
        <button key={site} onClick={() => act(() => start(workers, site))} disabled={!idle}>
          {site === "x" ? "Twitter" : "Bluesky"}
        </button>
      ))}
    </>
  );
}

/** Searches the earlier misses again. */
function CheckAgain({ state, offline, workers, act }: ButtonProps) {
  const misses = (state?.counts.no_match ?? 0) + (state?.counts.failed ?? 0);
  return (
    <button onClick={() => act(() => start(workers, "misses"))} disabled={!state || state.running || offline || misses === 0}>
      Check again{misses > 0 ? ` (${number.format(misses)})` : ""}
    </button>
  );
}

function ClearButton({ state, offline, workers, act }: ButtonProps & { state: State }) {
  const clear = () => {
    if (
      window.confirm(
        `Delete from Telegram the ${number.format(state.to_clear)} checked messages whose pictures are all ` +
          "in your favorites or skipped? Their cards keep a copy of the picture, but the messages don't " +
          "come back.",
      )
    )
      act(() => start(workers, "clear"));
  };
  return (
    <button onClick={clear} disabled={state.running || offline}>
      Delete finished messages from Telegram ({number.format(state.to_clear)})
    </button>
  );
}

/** One lamp per job: a check, the automatic favorites, and a check of the misses. */
function Lamps({ state }: { state: State | null }) {
  const job = state?.running ? state.job ?? "check" : null;
  const autoRunning = state?.auto_running ?? false;
  const nuking = autoRunning && (state?.nuking ?? false);
  return (
    <>
      <span className={`lamp lamp-check${job && job !== "recheck" ? " lamp-on" : ""}`} aria-hidden="true" />
      <span className={`lamp lamp-auto${autoRunning ? " lamp-on" : ""}${nuking ? " lamp-nuke" : ""}`}
            aria-hidden="true" />
      <span className={`lamp lamp-again${job === "recheck" ? " lamp-on" : ""}`} aria-hidden="true" />
    </>
  );
}

/** The bar on top: starting and stopping the jobs, how many checks run at once, and what is running. */
export default function Toolbar({ state, offline, workers, onWorkers, act }: Props) {
  const [askingRule, setAskingRule] = useState(false);
  const running = state?.running ?? false;
  const status = statusText(state, offline);
  return (
    <>
      <header className="bar">
        <div className="controls">
          <StartStop state={state} offline={offline} workers={workers} act={act} />
          <label className="workers">
            <span className="visually-hidden">Checks at one time</span>
            <select value={workers} onChange={(e) => onWorkers(Number(e.target.value))} disabled={running}
                    title="Checks at one time">
              {[2, 4, 8].map((n) => (
                <option key={n} value={n}>
                  {n} at once
                </option>
              ))}
            </select>
          </label>
          <Sources state={state} offline={offline} workers={workers} act={act} />
          <CheckAgain state={state} offline={offline} workers={workers} act={act} />
          {state && state.to_clear > 0 && <ClearButton state={state} offline={offline} workers={workers} act={act} />}
          <AutoButton state={state} offline={offline} workers={workers} act={act} onAsk={() => setAskingRule(true)} />
        </div>
        <p className="status" aria-live="polite" title={status}>
          <Lamps state={state} />
          <span className="status-text">{status}</span>
        </p>
      </header>
      {askingRule && state && (
        <AutoRuleDialog
          rule={state.auto_rule}
          waiting={state.counts.would_favorite}
          onStart={(rule) => act(() => start(workers, "auto", rule))}
          onClose={() => setAskingRule(false)}
        />
      )}
    </>
  );
}
