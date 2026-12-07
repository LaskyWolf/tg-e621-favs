import { useEffect, useMemo, useState, type FormEvent, type ReactNode } from "react";
import {
  chooseChats,
  fetchChats,
  retryHub,
  saveKeys,
  sendCode,
  sendPassword,
  sendPhone,
  startOver,
  type ChatId,
  type ChatInfo,
  type Hub,
} from "./api";

const STEPS = ["Accounts", "Telegram", "Chats"];
const stepNumber = { keys: 0, phone: 1, code: 1, password: 1, chats: 2, ready: 2 } as const;
const kindLabel: Record<ChatInfo["kind"], string> = {
  saved: "Your own chat",
  channel: "Channel",
  group: "Group",
  user: "Person",
};

interface Props {
  hub: Hub;
  onHub: (hub: Hub) => void;
  /** Present when the screen was opened from the board: leaves without changing anything. */
  onClose?: () => void;
}

const field = (form: HTMLFormElement, name: string) => String(new FormData(form).get(name) ?? "");

export default function Welcome({ hub, onHub, onClose }: Props) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function run(task: () => Promise<Hub>) {
    setBusy(true);
    setError(null);
    try {
      onHub(await task());
    } catch (problem) {
      setError(problem instanceof Error ? problem.message : String(problem));
    } finally {
      setBusy(false);
    }
  }
  const submit = (task: (form: HTMLFormElement) => Promise<Hub>) => (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = event.currentTarget;
    void run(() => task(form));
  };

  let body: ReactNode;
  if (hub.problem) {
    body = (
      <>
        <h1>Telegram is not reachable</h1>
        <p className="lead">{hub.problem}</p>
        <button className="primary" onClick={() => void run(retryHub)} disabled={busy}>
          Try again
        </button>
      </>
    );
  } else if (hub.step === "keys") {
    body = (
      <form onSubmit={submit((form) => saveKeys({
        api_id: field(form, "api_id"), api_hash: field(form, "api_hash"),
        e621_user: field(form, "e621_user"), e621_key: field(form, "e621_key"),
        saucenao_key: field(form, "saucenao_key"),
      }))}>
        <h1>Connect your accounts</h1>
        <p className="lead">
          The program needs two sets of keys. They stay in a file on this computer.
        </p>
        <fieldset>
          <legend>Telegram</legend>
          <p className="hint">
            Telegram gives every program its own keys. Sign in at{" "}
            <a href="https://my.telegram.org" target="_blank" rel="noreferrer">my.telegram.org</a>, open
            API development tools, create an app (any name), and copy the two values.
          </p>
          <label>
            <span>api_id</span>
            <input name="api_id" inputMode="numeric" autoComplete="off" required />
          </label>
          <label>
            <span>api_hash</span>
            <input name="api_hash" autoComplete="off" required />
          </label>
        </fieldset>
        <fieldset>
          <legend>e621</legend>
          <p className="hint">
            On e621 open <a href="https://e621.net/users/home" target="_blank" rel="noreferrer">your account</a>, then
            Manage API Access, and create a key.
          </p>
          <label>
            <span>Username</span>
            <input name="e621_user" defaultValue={hub.e621_user ?? ""} autoComplete="username" required />
          </label>
          <label>
            <span>API key</span>
            <input name="e621_key" type="password" autoComplete="off" required />
          </label>
        </fieldset>
        <fieldset>
          <legend>SauceNAO (optional)</legend>
          <p className="hint">
            SauceNAO searches the pictures Fluffle could not match, and can find some that were resized or retouched.
            The key is on <a href="https://saucenao.com/user.php?page=search-api" target="_blank" rel="noreferrer">your SauceNAO
            account</a>. Leave it empty to search with Fluffle only.
          </p>
          <label>
            <span>SauceNAO API key</span>
            <input name="saucenao_key" type="password" autoComplete="off" />
          </label>
        </fieldset>
        <button className="primary" disabled={busy}>Continue</button>
      </form>
    );
  } else if (hub.step === "phone") {
    body = (
      <form onSubmit={submit((form) => sendPhone(field(form, "phone")))}>
        <h1>Sign in to Telegram</h1>
        <p className="lead">Telegram sends a code to the Telegram app on your phone. The login stays on this computer.</p>
        <label>
          <span>Phone number, with the country code</span>
          <input name="phone" type="tel" placeholder="+39 333 000 0000" autoComplete="tel" required />
        </label>
        <button className="primary" disabled={busy}>Send the code</button>
      </form>
    );
  } else if (hub.step === "code") {
    body = (
      <form onSubmit={submit((form) => sendCode(field(form, "code")))}>
        <h1>Enter the login code</h1>
        <p className="lead">Look for a message from Telegram in the Telegram app.</p>
        <label>
          <span>Login code</span>
          <input name="code" inputMode="numeric" autoComplete="one-time-code" required autoFocus />
        </label>
        <div className="actions">
          <button className="primary" disabled={busy}>Sign in</button>
          <button type="button" onClick={() => void run(startOver)} disabled={busy}>Use another number</button>
        </div>
      </form>
    );
  } else if (hub.step === "password") {
    body = (
      <form onSubmit={submit((form) => sendPassword(field(form, "password")))}>
        <h1>Two-step password</h1>
        <p className="lead">This account has a password for signing in. It is the one you set in Telegram, not the code.</p>
        <label>
          <span>Password</span>
          <input name="password" type="password" autoComplete="current-password" required autoFocus />
        </label>
        <button className="primary" disabled={busy}>Sign in</button>
      </form>
    );
  } else {
    body = <ChatPicker hub={hub} onHub={onHub} onClose={onClose} />;
  }

  return (
    <main className="welcome">
      <ol className="steps" aria-label="Setup steps">
        {STEPS.map((name, index) => (
          <li key={name} aria-current={index === stepNumber[hub.step] ? "step" : undefined}
              className={index < stepNumber[hub.step] ? "done" : undefined}>
            <b aria-hidden="true">{index < stepNumber[hub.step] ? "✓" : index + 1}</b>
            {name}
          </li>
        ))}
      </ol>
      <section className="welcome-card">
        {body}
        {error && <p className="banner" role="alert">{error}</p>}
      </section>
    </main>
  );
}

function ChatPicker({ hub, onHub, onClose }: Props) {
  const [chats, setChats] = useState<ChatInfo[] | null>(null);
  const [picked, setPicked] = useState<Set<ChatId>>(() => new Set(hub.chats.length ? hub.chats.map((c) => c.id) : ["me"]));
  const [deleteAfter, setDeleteAfter] = useState(hub.delete_after);
  const [deleteSkipped, setDeleteSkipped] = useState(hub.delete_skipped);
  const [search, setSearch] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let current = true;
    fetchChats().then(
      (found) => current && setChats(found),
      (problem: unknown) => current && setError(problem instanceof Error ? problem.message : String(problem)),
    );
    return () => {
      current = false;
    };
  }, []);

  const shown = useMemo(
    () => (chats ?? []).filter((chat) => chat.name.toLowerCase().includes(search.trim().toLowerCase())),
    [chats, search],
  );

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
      setError(problem instanceof Error ? problem.message : String(problem));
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
      <label>
        <span>Search your chats</span>
        <input type="search" value={search} onChange={(event) => setSearch(event.target.value)} />
      </label>
      {chats === null && !error && <p className="hint" role="status">Loading your chats…</p>}
      <ul className="chat-list">
        {shown.map((chat) => (
          <li key={String(chat.id)}>
            <label className={picked.has(chat.id) ? "picked" : undefined}>
              <input type="checkbox" checked={picked.has(chat.id)} onChange={() => toggle(chat.id)} />
              <span className="chat-name">{chat.name}</span>
              <span className="chat-kind">{kindLabel[chat.kind]}</span>
            </label>
          </li>
        ))}
      </ul>
      <label className="check">
        <input type="checkbox" checked={deleteAfter} onChange={(event) => setDeleteAfter(event.target.checked)} />
        <span>
          Delete a message from Telegram after I favorite its picture
          <small>Off by default. Telegram does not bring a deleted message back; the card keeps a copy of the picture.</small>
        </span>
      </label>
      <label className="check">
        <input type="checkbox" checked={deleteAfter && deleteSkipped} disabled={!deleteAfter}
               onChange={(event) => setDeleteSkipped(event.target.checked)} />
        <span>
          Also delete it when I skip the picture
          <small>Leave this off to keep skipped pictures in Telegram.</small>
        </span>
      </label>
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
