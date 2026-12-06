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
    <div className="shell">
      <aside className="rail" aria-label="Chats">
        <h1>Telegram Like bot</h1>
        <section>
          <h2>Chats</h2>
          <ul>
            {hub.chats.map((chat) => (
              <li key={String(chat.id)}>
                <button
                  aria-current={chat.id === hub.active}
                  onClick={() => chat.id !== hub.active && void change(() => activateChat(chat.id as ChatId))}
                >
                  {chat.name}
                </button>
              </li>
            ))}
          </ul>
          <button className="add" onClick={() => setChoosing(true)}>Choose chats</button>
        </section>
        <div className="rail-foot">
          {error && <span role="alert" className="rail-error">{error}</span>}
          <button onClick={signOut}>Sign out{hub.account ? ` (${hub.account})` : ""}</button>
        </div>
      </aside>
      <div className="work">
        <App key={String(hub.active)} />
      </div>
    </div>
  );
}
