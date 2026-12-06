import { useCallback, useEffect, useState } from "react";
import App from "./App";
import Welcome from "./Welcome";
import { activateChat, fetchHub, logOut, type ChatId, type Hub } from "./api";

/** The welcome screen until the setup is done, then the board of the active chat. */
export default function Root() {
  const [hub, setHub] = useState<Hub | null>(null);
  const [offline, setOffline] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    fetchHub().then(
      (found) => {
        setHub(found);
        setOffline(false);
      },
      () => setOffline(true),
    );
  }, []);
  useEffect(load, [load]);

  if (!hub) {
    return <p className="banner" role={offline ? "alert" : "status"}>{offline ? "Can't reach the program. Close it and open it again." : "Connecting…"}</p>;
  }
  const apply = (next: Hub) => {
    setHub(next);
    setChoosing(false);
  };
  if (hub.step !== "ready" || hub.problem || choosing) {
    return <Welcome hub={hub} onHub={apply} onClose={hub.step === "ready" ? () => setChoosing(false) : undefined} />;
  }

  async function change(task: () => Promise<Hub>) {
    setError(null);
    try {
      apply(await task());
    } catch (problem) {
      setError(problem instanceof Error ? problem.message : String(problem));
    }
  }
  const signOut = () => {
    if (window.confirm("Sign out of Telegram? Your checked cards stay on this computer.")) void change(logOut);
  };

  return (
    <>
      <nav className="chatbar" aria-label="Chats">
        <label>
          <span>Chat</span>
          <select
            value={String(hub.active)}
            onChange={(event) => {
              const chosen = hub.chats.find((chat) => String(chat.id) === event.target.value);
              if (chosen) void change(() => activateChat(chosen.id as ChatId));
            }}
          >
            {hub.chats.map((chat) => (
              <option key={String(chat.id)} value={String(chat.id)}>{chat.name}</option>
            ))}
          </select>
        </label>
        <button onClick={() => setChoosing(true)}>Choose chats</button>
        <button className="link" onClick={signOut}>Sign out{hub.account ? ` (${hub.account})` : ""}</button>
        {error && <span role="alert" className="chatbar-error">{error}</span>}
      </nav>
      <App key={String(hub.active)} />
    </>
  );
}
