import { useState } from "react";
import { unconfirmed, type Choice, type Match, type Outcome } from "./api";
import { onFa } from "./sites";

export type OnChoose = (message: number, post: string, site: Match["site"], action: Choice) => void;
export type OnWrong = (message: number, post: string, site: Match["site"], wrong: boolean) => void;

const choicesFor: Partial<Record<Outcome, Choice[]>> = {
  would_favorite: ["favorite", "skip"],
  skipped: ["favorite"],
  undone: ["favorite"],
  favorited: ["undo"],
};

/** The choices a match offers. A Fur Affinity favorite made on the site by hand is recorded with one click, without
 * opening anything. */
function choicesOf(m: Match): Choice[] {
  const state = m.state ?? "would_favorite";
  // A match you said isn't your picture is neither added nor skipped: Find the right version picks the post instead.
  if (m.wrong) return (choicesFor[state] ?? []).filter((action) => action === "undo");
  return [...(choicesFor[state] ?? []), ...(onFa(m) && state === "would_favorite" ? ["done" as const] : [])];
}

const siteOf = (m: Match) => (onFa(m) ? "FA" : "e621");
const keyOf = (m: Match, kind: string) => `${m.site ?? "e621"}-${m.post}-${kind}`;
const nextAttr = (next: boolean) => (next ? "" : undefined);

/** What a choice button says, naming its site, and the longer explanation shown on hover. */
function choiceText(action: Choice, m: Match, sameSite: boolean): { label: string; title: string } {
  const site = siteOf(m);
  const which = sameSite ? ` #${m.post}` : "";
  const texts: Record<Choice, { label: string; title: string }> = {
    favorite: onFa(m)
      ? { label: `Favorite on FA${which} ↗`, title: "Opens the Fur Affinity window and adds this submission to your FA favorites" }
      : { label: `Favorite on e621${which}`, title: "Adds this post to your e621 favorites" },
    skip: { label: `Skip ${site}${which}`, title: `Leaves this ${site} match out: it is never favorited, and the message is deleted from Telegram like a favorited one` },
    undo: { label: `Undo ${site} favorite${which}`, title: `Removes it from your ${site} favorites. A deleted message does not come back` },
    done: { label: `Did it on FA${which}`, title: "Records it as already in your FA favorites without opening anything, after you pressed +Fav on the site yourself" },
  };
  return texts[action];
}

/** "Wrong match" on a match, or "Right match after all" on one you said is wrong. */
function wrongText(m: Match) {
  return m.wrong
    ? { label: "Right match after all", title: "It is your picture after all: the match counts again" }
    : { label: "Wrong match",
        title: "The post isn't your picture: it stops waiting, the message stays in Telegram, and you can still favorite the post if you like it" };
}

/** One line of a menu on a card. */
interface Entry {
  key: string;
  label: string;
  title: string;
  disabled?: boolean;
  /** In the large view, choosing it also opens the next card. */
  next: boolean;
  run: () => void;
}

/** A button that opens a small list of entries above it; choosing one, Escape or clicking elsewhere closes it. */
function Menu({ name, label, entries }: { name: string; label?: string; entries: Entry[] }) {
  const [open, setOpen] = useState(false);
  return (
    <span className="other" role="presentation"
          onBlur={(event) => !event.currentTarget.contains(event.relatedTarget) && setOpen(false)}
          onKeyDown={(event) => event.key === "Escape" && setOpen(false)}>
      <button className="pen pen-other" aria-label={label} aria-expanded={open} aria-haspopup="true"
              onClick={() => setOpen(!open)}>
        {name}
      </button>
      {open && (
        <span className="other-menu" role="presentation" onClick={() => setOpen(false)}>
          {entries.map((entry) => (
            <button key={entry.key} className="pen" disabled={entry.disabled} title={entry.title}
                    data-next={nextAttr(entry.next)} onClick={entry.run}>
              {entry.label}
            </button>
          ))}
        </span>
      )}
    </span>
  );
}

/** What every choice on a card needs to know. */
interface Card {
  message: number;
  faPending: boolean;
  onChoose: OnChoose;
  onWrong?: OnWrong;
  inViewer: boolean;
}

/** A match already in your favorites that may be another version: Add and Skip ask about it instead. */
const asks = (c: Card, m: Match) => Boolean(c.onWrong) && unconfirmed(m);
const offers = (m: Match, action: Choice) => choicesOf(m).includes(action);
const blocked = (c: Card, m: Match) => c.faPending && onFa(m);
const wanted = (c: Card, m: Match) => asks(c, m) || offers(m, "favorite");
const similarity = (m: Match) => (m.score == null ? "" : ` · ${Math.round(m.score * 100)}% similar`);

function skipOne(c: Card, m: Match) {
  if (asks(c, m)) c.onWrong!(c.message, m.post, m.site, true);
  else c.onChoose(c.message, m.post, m.site, "skip");
}

/** The likeliest match on each site. */
function targetsOf(c: Card, matches: Match[]) {
  return matches.filter((m, index) =>
    wanted(c, m) && matches.findIndex((other) => wanted(c, other) && onFa(other) === onFa(m)) === index);
}

/** The near-identical variants, to add one of them instead of the likeliest. */
function variantEntries(c: Card, matches: Match[], targets: Match[]): Entry[] {
  return matches.filter((m) => offers(m, "favorite") && !asks(c, m) && !targets.includes(m)).map((m) => ({
    key: keyOf(m, "variant"), next: c.inViewer, disabled: blocked(c, m),
    label: `Add ${siteOf(m)} #${m.post}${similarity(m)}`,
    title: `Another post that looks like it: adds it to your ${siteOf(m)} favorites instead`,
    run: () => c.onChoose(c.message, m.post, m.site, "favorite"),
  }));
}

/** Undo and "did it on FA" on one match. */
function actionEntries(c: Card, matches: Match[], m: Match): Entry[] {
  const sameSite = matches.filter((other) => onFa(other) === onFa(m)).length > 1;
  return choicesOf(m).filter((action) => action === "undo" || action === "done").map((action) => ({
    key: `${m.post}-${action}`, ...choiceText(action, m, sameSite), next: c.inViewer && action !== "undo",
    run: () => c.onChoose(c.message, m.post, m.site, action),
  }));
}

/** Skipping one site's match only, when Skip would leave out several. */
function skipEntry(c: Card, m: Match, skippable: Match[]): Entry[] {
  if (skippable.length <= 1 || !skippable.includes(m) || asks(c, m)) return [];
  return [{ key: `${m.post}-skip`, label: `Skip ${siteOf(m)} #${m.post}`, next: c.inViewer,
            title: `Leaves only this ${siteOf(m)} match out`, run: () => skipOne(c, m) }];
}

function wrongEntry(c: Card, m: Match): Entry {
  // stays on the card in the viewer, to pick the right version
  return { key: keyOf(m, "wrong"), next: false, title: wrongText(m).title,
           label: `${wrongText(m).label} #${m.post}`, run: () => c.onWrong!(c.message, m.post, m.site, !m.wrong) };
}

/** "Wrong match" on the likeliest match, or "Right match after all" on one you said is wrong. A match in your
 * favorites that may be another version asks with Same picture and Not the same picture instead (see Choices). */
function WrongButton({ c, m, several }: { c: Card; m: Match; several: boolean }) {
  const { label, title } = wrongText(m);
  return (
    <button className="pen pen-wrong" title={title}
            onClick={() => c.onWrong!(c.message, m.post, m.site, !m.wrong)}>
      {label}{several ? ` #${m.post}` : ""}
    </button>
  );
}

function AddButton({ c, targets }: { c: Card; targets: Match[] }) {
  if (targets.length === 0) return null;
  const add = () => targets.filter((m) => !blocked(c, m)).forEach((m) => {
    if (asks(c, m)) c.onWrong!(c.message, m.post, m.site, false);
    else c.onChoose(c.message, m.post, m.site, "favorite");
  });
  // Only answering whether a post already in your favorites is your picture: the button says so, it adds nothing.
  const answers = targets.every((m) => asks(c, m));
  const names = targets.map((m) => `${asks(c, m) ? "confirms" : "favorites"} ${siteOf(m)} #${m.post}`).join(", ");
  const title = answers
    ? "Your picture: the match counts, and the message can be deleted from Telegram"
    : `The likeliest match on each site: ${names}`;
  return (
    <button className="pen pen-favorite" disabled={targets.every((m) => blocked(c, m))} data-next={nextAttr(c.inViewer)}
            title={title} onClick={add}>
      {answers ? "Same picture" : "Add"}
    </button>
  );
}

function SkipButton({ c, skippable }: { c: Card; skippable: Match[] }) {
  if (skippable.length === 0) return null;
  // Only answering that a post already in your favorites isn't your picture: the message stays.
  const answers = skippable.every((m) => asks(c, m));
  return (
    <button className="pen pen-skip" data-next={nextAttr(c.inViewer)}
            title={answers
              ? "Not your picture: the message stays in Telegram"
              : "Leaves this picture out: nothing is favorited and the message is handled like a favorited one"}
            onClick={() => skippable.forEach((m) => skipOne(c, m))}>
      {answers ? "Not the same picture" : "Skip"}
    </button>
  );
}

/** What a card asks. Add favorites the likeliest match on each site (e621 and Fur Affinity); Skip leaves the picture
 * out; Other lists the near-identical variants, to add one of them instead; "…" holds the rest (undo, "did it on FA"
 * when the Fur Affinity window fails, one site's skip, "wrong match"). On a match already in your favorites that may
 * be another version, Add becomes "Same picture" and Skip "Not the same picture". */
export default function Choices({ message, matches, faPending, onChoose, onWrong, inViewer = false }: {
  message: number;
  matches: Match[];
  faPending: boolean;
  onChoose: OnChoose;
  onWrong?: OnWrong;
  /** In the large view, a favorite or skip also opens the next card there. */
  inViewer?: boolean;
}) {
  const c: Card = { message, faPending, onChoose, onWrong, inViewer };
  const targets = targetsOf(c, matches);
  const skippable = matches.filter((m) => asks(c, m) || offers(m, "skip"));
  const others = variantEntries(c, matches, targets);
  const wrong = onWrong ? matches.filter((m) => m.state !== "gone" && !asks(c, m)) : [];
  // Only the likeliest match keeps its own "wrong match" button; the others wait in "…".
  const more = [...wrong.slice(1).map((m) => wrongEntry(c, m)),
                ...matches.flatMap((m) => [...actionEntries(c, matches, m), ...skipEntry(c, m, skippable)])];

  return (
    <span className="choices">
      <AddButton c={c} targets={targets} />
      <SkipButton c={c} skippable={skippable} />
      {wrong.slice(0, 1).map((m) => <WrongButton key={keyOf(m, "wrong")} c={c} m={m} several={matches.length > 1} />)}
      {others.length > 0 && <Menu name="Other" entries={others} />}
      {more.length > 0 && <Menu name="…" label="More options" entries={more} />}
    </span>
  );
}
