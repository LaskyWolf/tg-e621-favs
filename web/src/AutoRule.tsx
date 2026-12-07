import { useEffect, useRef, type FormEvent } from "react";
import type { AutoRule } from "./api";

interface Props {
  rule: AutoRule;
  waiting: number;
  onStart: (rule: AutoRule) => void;
  onClose: () => void;
}

const number = (form: HTMLFormElement, name: string) => Number(new FormData(form).get(name));

/** Asks for the thresholds of the automatic favorites, prefilled with the ones in use. */
export default function AutoRuleDialog({ rule, waiting, onStart, onClose }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => dialog.current?.showModal(), []);

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = event.currentTarget;
    onStart({
      match: number(form, "match") / 100,
      score: number(form, "score"),
      fa_ratio: number(form, "fa_ratio") / 100,
      fa_views: number(form, "fa_views"),
    });
    dialog.current?.close();
  }

  return (
    <dialog ref={dialog} className="auto-rule" aria-labelledby="auto-rule-title" onClose={onClose}>
      <form onSubmit={submit}>
        <h2 id="auto-rule-title">Auto-favorites</h2>
        <p>
          Favorites the matches waiting in review that pass these values. Each card keeps its Undo button.
        </p>
        <label>
          <span>Closest match, at least (%)</span>
          <input name="match" type="number" min={50} max={100} step={0.1} required
                 defaultValue={Math.round(rule.match * 1000) / 10} />
        </label>
        <fieldset>
          <legend>e621</legend>
          <label>
            <span>Post score, at least</span>
            <input name="score" type="number" min={0} max={100000} step={1} required defaultValue={rule.score} />
          </label>
        </fieldset>
        <fieldset>
          <legend>Fur Affinity</legend>
          <label>
            <span>Favorites per view, at least (%)</span>
            <input name="fa_ratio" type="number" min={0} max={100} step={0.1} required
                   defaultValue={Math.round(rule.fa_ratio * 1000) / 10} />
          </label>
          <label>
            <span>Views, at least</span>
            <input name="fa_views" type="number" min={0} max={10000000} step={1} required defaultValue={rule.fa_views} />
          </label>
        </fieldset>
        <div className="auto-rule-actions">
          <button type="button" onClick={() => dialog.current?.close()}>Cancel</button>
          <button className="primary" type="submit">
            Auto-favorite {waiting.toLocaleString()} waiting
          </button>
        </div>
      </form>
    </dialog>
  );
}
