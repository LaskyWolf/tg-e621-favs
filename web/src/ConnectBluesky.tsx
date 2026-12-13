import { useEffect, useRef, useState, type FormEvent } from "react";
import { connectBluesky, messageOf, type Hub } from "./api";

/** Asks for a Bluesky handle and an app password, checks them with Bluesky and keeps them on this computer. */
export default function ConnectBluesky({ connected = false, onDone, onClose }: {
  /** An account is connected: the dialog offers to disconnect it. */
  connected?: boolean;
  onDone: (hub: Hub) => void;
  onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => dialog.current?.showModal(), []);

  async function save(handle: string, password: string) {
    setBusy(true);
    setProblem(null);
    try {
      onDone(await connectBluesky(handle, password));
    } catch (error) {
      setProblem(messageOf(error));
    } finally {
      setBusy(false);
    }
  }

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    void save(String(form.get("handle") ?? ""), String(form.get("password") ?? ""));
  }

  return (
    <dialog ref={dialog} className="connect" onClose={onClose} aria-labelledby="connect-bluesky">
      <form onSubmit={submit}>
        <h2 id="connect-bluesky">Connect Bluesky</h2>
        <p className="hint">
          Likes need an app password, not your main one: in Bluesky open Settings, Privacy and security, App
          passwords. It stays in a file on this computer.
        </p>
        <label>
          <span>Handle</span>
          <input name="handle" autoComplete="username" placeholder="you.bsky.social" required />
        </label>
        <label>
          <span>App password</span>
          <input name="password" type="password" autoComplete="off" required />
        </label>
        {problem && <p role="alert" className="problem">{problem}</p>}
        <div className="buttons">
          {connected && <button type="button" disabled={busy} onClick={() => void save("", "")}>Disconnect</button>}
          <button type="button" onClick={onClose}>Cancel</button>
          <button type="submit" disabled={busy}>{busy ? "Checking…" : "Connect"}</button>
        </div>
      </form>
    </dialog>
  );
}
