import { useCallback, useEffect, useState } from "react";
import App from "./App";
import { activateChat, connectFa, connectX, fetchHub, logOut, messageOf, type Hub } from "./api";
import ConnectBluesky from "./ConnectBluesky";
import Rail from "./Rail";
import Welcome from "./Welcome";

function Waiting({ offline }: { offline: boolean }) {
  return <p className="banner" role={offline ? "alert" : "status"}>{offline ? "Can't reach the program. Close it and open it again." : "Connecting…"}</p>;
}

/** The welcome screen until the setup is done, then the board of the active chat. */
export default function Root() {
  const [hub, setHub] = useState<Hub | null>(null);
  const [offline, setOffline] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [blueskyOpen, setBlueskyOpen] = useState(false);
  const [connecting, setConnecting] = useState<"x" | "fa" | null>(null);
  const [railOpen, setRailOpen] = useState(() => localStorage.getItem("rail") !== "closed");
  useEffect(() => localStorage.setItem("rail", railOpen ? "open" : "closed"), [railOpen]);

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
    return <Waiting offline={offline} />;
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
        onChooseChats={() => setChoosing(true)}
        onSignOut={signOut}
        onBluesky={() => setBlueskyOpen(true)}
        onX={() => void signIn("x")}
        onFa={() => void signIn("fa")}
        connecting={connecting}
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
