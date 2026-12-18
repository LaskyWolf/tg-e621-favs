import { useCallback, useLayoutEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { choose, deleteDuplicate, deleteUnmatched, keepCard, markDifferent, markSame, markWrong, messageOf, openOnFa, pickVersion, predict, zipOf, zipSelection, type Choice, type Match, type Row, type State } from "./api";
import type { ZipTab } from "./view";

/** A favorite, skip or undo on a card. `faPending` is true while the Fur Affinity window works on a favorite; no
 * other one starts meanwhile. */
function useChoose(rows: Row[], setRows: Dispatch<SetStateAction<Row[]>>, take: (next: State) => void,
                   setError: (error: string | null) => void) {
  const [faPending, setFaPending] = useState(false);
  const rowsRef = useRef(rows);
  useLayoutEffect(() => {
    rowsRef.current = rows;
  }, [rows]);

  // The choice shows at once, so in "To review" the next sheet slides under the pointer;
  // e621 is asked in the background and a refusal puts the sheet back.
  const onChoose = useCallback(
    (message: number, post: string, site: Match["site"], action: Choice) => {
      const before = rowsRef.current.find((row) => row.message === message);
      if (!before) return;
      setError(null);
      if (site === "furaffinity" && (action === "favorite" || action === "undo")) {
        if (faPending) return;
        setFaPending(true);
        choose(message, post, site, action)
          .then(take, (problem: unknown) => setError(messageOf(problem)))
          .finally(() => setFaPending(false));
        return;
      }
      setRows((current) => current.map((row) => (row.message === message ? predict(row, post, site, action) : row)));
      choose(message, post, site, action).then(take, (problem: unknown) => {
        setRows((current) => current.map((row) => (row.message === message ? before : row)));
        setError(`Message #${message} was put back: ${messageOf(problem)}`);
      });
    },
    [faPending, take, setRows, setError],
  );

  return { onChoose, faPending };
}

/** The page's requests that change the board. Each one clears the last error, and a refusal becomes `error`.
 * `faPending` comes from the card choices. */
export function useActions(rows: Row[], setRows: Dispatch<SetStateAction<Row[]>>, take: (next: State) => void) {
  const [error, setError] = useState<string | null>(null);
  const { onChoose, faPending } = useChoose(rows, setRows, take, setError);

  const act = useCallback(
    async (action: () => Promise<State>) => {
      setError(null);
      try {
        take(await action());
      } catch (problem) {
        setError(messageOf(problem));
      }
    },
    [take],
  );

  const onDownload = useCallback(async (tab: ZipTab, leftOut: number[]) => {
    setError(null);
    try {
      window.location.assign(zipOf(tab, await zipSelection(leftOut)));
    } catch (problem) {
      setError(messageOf(problem));
    }
  }, []);

  const onOpenOnFa = useCallback(() => act(() => openOnFa(10)), [act]);

  const onDeleteDuplicate = useCallback(
    (message: number, original: number, same: boolean) => {
      const older = same
        ? `Message #${original} has the same file.`
        : `Message #${original} only looks like it: compare them first, it may be another version.`;
      if (
        window.confirm(
          `Delete message #${message} from Telegram? ${older} The card keeps a copy, but the message doesn't ` +
            "come back.",
        )
      )
        void act(() => deleteDuplicate(message));
    },
    [act],
  );

  const onDifferent = useCallback((message: number) => void act(() => markDifferent(message)), [act]);
  const onSame = useCallback((message: number) => void act(() => markSame(message)), [act]);
  const onKeep = useCallback((message: number, kept: boolean) => void act(() => keepCard(message, kept)), [act]);
  const onWrong = useCallback(
    (message: number, post: string, site: Match["site"], wrong: boolean) =>
      void act(() => markWrong(message, post, site, wrong)),
    [act],
  );

  /** Takes one copy out of its card: it isn't the same picture, so it stays in Telegram with a card of its own. */
  const onTakeOut = useCallback(
    (message: number, post: string, site: Match["site"]) => void act(() => markWrong(message, post, site, true, true)),
    [act],
  );

  const onDeleteUnmatched = useCallback((message: number) => {
    if (window.confirm(`Delete message #${message} from Telegram without favoriting anything? The card keeps a copy of ` +
                       "the picture, but the message doesn't come back.")) void act(() => deleteUnmatched(message));
  }, [act]);
  const onPickVersion = useCallback((message: number, post: string) => void act(() => pickVersion(message, post)), [act]);

  return { error, setError, faPending, act, onChoose, onDownload, onOpenOnFa, onDeleteDuplicate, onDifferent, onSame,
           onKeep, onWrong, onTakeOut, onPickVersion, onDeleteUnmatched };
}
