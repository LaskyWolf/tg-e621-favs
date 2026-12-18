import { useCallback, useEffect, useState } from "react";
import App from "./App";
import { activateChat, connectFa, connectX, fetchHub, logOut, messageOf, setImportLikes, type Hub } from "./api";
import ConnectBluesky from "./ConnectBluesky";
import Rail from "./Rail";
import Welcome from "./Welcome";

function Waiting({ offline }: { offline: boolean }) {
  return <p className="banner" role={offline ? "alert" : "status"}>{offline ? "Can't reach the program. Close it and open it again." : "Connecting…"}</p>;
}

/** The hub as the program reports it, asked once when the page opens, and whether the program could be reached. */
function useHub() {
  const [hub, setHub] = useState<Hub | null>(null);
  const [offline, setOffline] = useState(false);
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
  return { hub, setHub, offline };
}

/** What the rail shows: whether it is open (kept across visits), the last error, the Bluesky dialog and the site
 * being signed in to. It outlives a visit to the welcome screen. */
function useShellState() {
  const [error, setError] = useState<string | null>(null);
  const [blueskyOpen, setBlueskyOpen] = useState(false);
  const [connecting, setConnecting] = useState<"x" | "fa" | null>(null);
  const [railOpen, setRailOpen] = useState(() => localStorage.getItem("rail") !== "closed");
  useEffect(() => localStorage.setItem("rail", railOpen ? "open" : "closed"), [railOpen]);
  return { error, setError, blueskyOpen, setBlueskyOpen, connecting, setConnecting, railOpen, setRailOpen };
}

/** The rail and the board of the active chat, once the setup is done. */
function Shell({ hub, shell, apply, onChooseChats }: {
  hub: Hub;
  shell: ReturnType<typeof useShellState>;
  apply: (next: Hub) => void;
  onChooseChats: () => void;
}) {
  const { error, setError, blueskyOpen, setBlueskyOpen, connecting, setConnecting, railOpen, setRailOpen } = shell;

  async function change(task: () => Promise<Hub>) {
    setError(null);
    try {
      apply(await task());
    } catch (problem) {
      setError(messageOf(problem));
    }
  }
  const signIn = async (site: "x" | "fa") => {
    setConnecting(site);
    await change(site === "x" ? connectX : connectFa);
    setConnecting(null);
  };
  const signOut = () => {
    if (window.confirm("Sign out of Telegram? Your checked cards stay on this computer.")) void change(logOut);
  };

  return (
    <div className={railOpen ? "shell" : "shell rail-closed"}>
      <Rail
        hub={hub}
        open={railOpen}
        onOpen={setRailOpen}
        error={error}
        onActivate={(id) => void change(() => activateChat(id))}
        onChooseChats={onChooseChats}
        onSignOut={signOut}
        onBluesky={() => setBlueskyOpen(true)}
        onX={() => void signIn("x")}
        onFa={() => void signIn("fa")}
        connecting={connecting}
        onImportLikes={(on) => void change(() => setImportLikes(on))}
      />
      {blueskyOpen && (
        <ConnectBluesky connected={Boolean(hub.bluesky)} onClose={() => setBlueskyOpen(false)}
                        onDone={(next) => {
                          apply(next);
                          setBlueskyOpen(false);
                        }} />
      )}
      <div className="work">
        <App key={String(hub.active)} />
      </div>
    </div>
  );
}

/** The welcome screen until the setup is done, then the board of the active chat. */
export default function Root() {
  const { hub, setHub, offline } = useHub();
  const shell = useShellState();
  const [choosing, setChoosing] = useState(false);

  if (!hub) {
    return <Waiting offline={offline} />;
  }
  const apply = (next: Hub) => {
    setHub(next);
    setChoosing(false);
  };
  if (hub.step !== "ready" || hub.problem || choosing) {
    return <Welcome hub={hub} onHub={apply} onClose={hub.step === "ready" ? () => setChoosing(false) : undefined} />;
  }
  return <Shell hub={hub} shell={shell} apply={apply} onChooseChats={() => setChoosing(true)} />;
}
