import { useEffect, useMemo, useState } from "react";
import { chooseChats, fetchChats, messageOf, type ChatId, type ChatInfo, type Hub } from "./api";

const kindLabel: Record<ChatInfo["kind"], string> = {
  saved: "Your own chat",
  channel: "Channel",
  group: "Group",
  user: "Person",
};

export interface Props {
  hub: Hub;
  onHub: (hub: Hub) => void;
  /** Present when the screen was opened from the board: leaves without changing anything. */
  onClose?: () => void;
}

/** The person's Telegram chats, null until they arrive; a failure goes to `onError`. */
function useChats(onError: (error: string) => void): ChatInfo[] | null {
  const [chats, setChats] = useState<ChatInfo[] | null>(null);
  useEffect(() => {
    let current = true;
    fetchChats().then(
      (found) => current && setChats(found),
      (problem: unknown) => current && onError(messageOf(problem)),
    );
    return () => {
      current = false;
    };
  }, [onError]);
  return chats;
}

/** The chats to pick from, narrowed by a search box. */
function ChatList({ chats, loading, picked, onToggle }: {
  chats: ChatInfo[] | null;
  loading: boolean;
  picked: Set<ChatId>;
  onToggle: (id: ChatId) => void;
}) {
  const [search, setSearch] = useState("");
  const shown = useMemo(
    () => (chats ?? []).filter((chat) => chat.name.toLowerCase().includes(search.trim().toLowerCase())),
    [chats, search],
  );
  return (
    <>
      <label>
        <span>Search your chats</span>
        <input type="search" value={search} onChange={(event) => setSearch(event.target.value)} />
      </label>
      {loading && <p className="hint" role="status">Loading your chats…</p>}
      <ul className="chat-list">
        {shown.map((chat) => (
          <li key={String(chat.id)}>
            <label className={picked.has(chat.id) ? "picked" : undefined}>
              <input type="checkbox" checked={picked.has(chat.id)} onChange={() => onToggle(chat.id)} />
              <span className="chat-name">{chat.name}</span>
              <span className="chat-kind">{kindLabel[chat.kind]}</span>
            </label>
          </li>
        ))}
      </ul>
    </>
  );
}

/** Whether a favorited, or a skipped, picture's message is deleted from Telegram. Skipped needs the first. */
function DeleteOptions({ after, skipped, onAfter, onSkipped }: {
  after: boolean;
  skipped: boolean;
  onAfter: (on: boolean) => void;
  onSkipped: (on: boolean) => void;
}) {
  return (
    <>
      <label className="check">
        <input type="checkbox" checked={after} onChange={(event) => onAfter(event.target.checked)} />
        <span>
          Delete a message from Telegram after I favorite its picture
          <small>Off by default. Telegram does not bring a deleted message back; the card keeps a copy of the picture.</small>
        </span>
      </label>
      <label className="check">
        <input type="checkbox" checked={after && skipped} disabled={!after}
               onChange={(event) => onSkipped(event.target.checked)} />
        <span>
          Also delete it when I skip the picture
          <small>Leave this off to keep skipped pictures in Telegram.</small>
        </span>
      </label>
    </>
  );
}

/** The last setup step, also opened from the board: which chats to check, and what to delete from Telegram. */
export default function ChatPicker({ hub, onHub, onClose }: Props) {
  const [picked, setPicked] = useState<Set<ChatId>>(() => new Set(hub.chats.length ? hub.chats.map((c) => c.id) : ["me"]));
  const [deleteAfter, setDeleteAfter] = useState(hub.delete_after);
  const [deleteSkipped, setDeleteSkipped] = useState(hub.delete_skipped);
  const [error, setError] = useState<string | null>(null);
  const chats = useChats(setError);
  const [busy, setBusy] = useState(false);

  function toggle(id: ChatId) {
    setPicked((before) => {
      const next = new Set(before);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }

  async function start() {
    setBusy(true);
    setError(null);
    try {
      onHub(await chooseChats([...picked], deleteAfter, deleteAfter && deleteSkipped));
    } catch (problem) {
      setError(messageOf(problem));
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <h1>Choose the chats to check</h1>
      <p className="lead">
        {hub.account ? `Signed in as ${hub.account}. ` : ""}Pick one chat or several. Each keeps its own progress, and you can change this later.
      </p>
      <ChatList chats={chats} loading={chats === null && !error} picked={picked} onToggle={toggle} />
      <DeleteOptions after={deleteAfter} skipped={deleteSkipped} onAfter={setDeleteAfter} onSkipped={setDeleteSkipped} />
      <div className="actions">
        <button className="primary" onClick={() => void start()} disabled={busy || picked.size === 0}>
          {picked.size > 1 ? `Open ${picked.size} chats` : "Open the board"}
        </button>
        {onClose && <button onClick={onClose} disabled={busy}>Cancel</button>}
      </div>
      {error && <p className="banner" role="alert">{error}</p>}
    </>
  );
}
