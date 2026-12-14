import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import blueskyIcon from "./icons/bluesky.svg";
import e621Icon from "./icons/e621.svg";
import faIcon from "./icons/furaffinity.svg";
import telegramIcon from "./icons/telegram.svg";
import xIcon from "./icons/x.svg";
import PhoneInput from "./PhoneInput";
import ChatPicker, { type Props } from "./ChatPicker";
import ConnectBluesky from "./ConnectBluesky";
import { connectFa, connectX, messageOf, retryHub, saveKeys, sendCode, sendCodeAnotherWay, sendPassword, signInWithQr, fetchHub, sendPhone, startOver, type Hub } from "./api";

const STEPS = ["Keys", "Accounts", "Chats"];
const stepNumber = { keys: 0, phone: 1, code: 1, qr: 1, password: 1, chats: 2, ready: 2 } as const;
/** How often the QR step asks whether the phone scanned the code; Telegram replaces the code every 30 seconds. */
const QR_CHECK_MS = 2000;
const ACCOUNTS_STEP = 1;
const field = (form: HTMLFormElement, name: string) => String(new FormData(form).get(name) ?? "");

/** The con badge above the form: who is checking in, which sites are connected, and the setup steps. */
function Badge({ hub, likes }: { hub: Hub; likes: boolean }) {
  const here = likes ? ACCOUNTS_STEP : stepNumber[hub.step];
  const sites = [
    ["Telegram", telegramIcon, hub.step === "chats" || hub.step === "ready"],
    ["e621", e621Icon, Boolean(hub.e621_user)],
    ["Bluesky", blueskyIcon, Boolean(hub.bluesky)],
    ["Twitter", xIcon, hub.x],
    ["Fur Affinity", faIcon, hub.fa],
  ] as const;
  return (
    <div className="badge-holder">
      <div className="lanyard" aria-hidden="true" />
      <div className="badge">
        <header><b>Yiff 'Em All</b><small>Attendee</small></header>
        <div className="badge-who">
          <b className={hub.account ? undefined : "empty"}>{hub.account ?? "Your name here"}</b>
          <small>{hub.e621_user ? `e621: ${hub.e621_user}` : "Fill in the desk below to check in"}</small>
        </div>
        <ul className="badge-sites" aria-label="Connected sites">
          {sites.map(([name, icon, on]) => (
            <li key={name} className={on ? "on" : undefined} title={`${name}: ${on ? "connected" : "not connected"}`}>
              <span className="site-icon" style={{ maskImage: `url("${icon}")` }} aria-hidden="true" />
              <span className="visually-hidden">{name}: {on ? "connected" : "not connected"}</span>
            </li>
          ))}
        </ul>
        <ol className="steps" aria-label="Setup steps">
          {STEPS.map((name, index) => (
            <li key={name} aria-current={index === here ? "step" : undefined}
                className={index < here ? "done" : undefined}>
              <b aria-hidden="true">{index < here
                ? <svg viewBox="0 0 24 24" width="12" height="12"><path d="M5 12l5 5 9-10" /></svg>
                : index + 1}</b>
              {name}
            </li>
          ))}
        </ol>
      </div>
    </div>
  );
}

type Submit = (task: (form: HTMLFormElement) => Promise<Hub>) => (event: FormEvent<HTMLFormElement>) => void;

/** The step after signing in to Telegram: the optional sites whose likes and favorites the program can use. */
function LikesForm({ hub, busy, onHub, onRun, onContinue }: {
  hub: Hub; busy: boolean; onHub: (hub: Hub) => void;
  onRun: (task: () => Promise<Hub>) => Promise<void>; onContinue: () => void;
}) {
  const [bluesky, setBluesky] = useState(false);
  return (
    <>
      <h1>Your accounts</h1>
      <p className="lead">
        Telegram is connected. Add the sites whose likes you want checked against e621 like your Telegram messages,
        or skip them. You can add them later from the left column.
      </p>
      <ul className="sources">
        <li>
          <span><b>Telegram</b><small>{hub.account ? `Signed in as ${hub.account}` : "Signed in"}</small></span>
        </li>
        <li>
          <span><b>Bluesky</b><small>{hub.bluesky ? `@${hub.bluesky}` : "Reads the posts you liked, with an app password"}</small></span>
          <button type="button" onClick={() => setBluesky(true)} disabled={busy}>{hub.bluesky ? "Change" : "Connect"}</button>
        </li>
        <li>
          <span><b>Twitter</b><small>{hub.x ? "Signed in" : "Reads your Likes page in a window of this program"}</small></span>
          <button type="button" onClick={() => void onRun(connectX)} disabled={busy}>{hub.x ? "Sign in again" : "Sign in"}</button>
        </li>
        <li>
          <span><b>Fur Affinity</b><small>{hub.fa ? "Signed in" : "Lets the program favorite posts there"}</small></span>
          <button type="button" onClick={() => void onRun(connectFa)} disabled={busy}>{hub.fa ? "Sign in again" : "Sign in"}</button>
        </li>
      </ul>
      <button className="primary" onClick={onContinue} disabled={busy}>
        {hub.bluesky || hub.x || hub.fa ? "Continue" : "Skip for now"}
      </button>
      {bluesky && <ConnectBluesky connected={Boolean(hub.bluesky)} onDone={(next) => { onHub(next); setBluesky(false); }}
                                  onClose={() => setBluesky(false)} />}
    </>
  );
}

/** The first step: the Telegram, e621 and SauceNAO keys. */
function KeysForm({ hub, busy, onSubmit: submit }: { hub: Hub; busy: boolean; onSubmit: Submit }) {
  return (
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
}

export default function Welcome({ hub, onHub, onClose }: Props) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // Reopened from "Choose chats", it goes straight to the chats; the first time, the likes step comes first.
  const [likesSeen, setLikesSeen] = useState(Boolean(onClose));
  const likes = hub.step === "chats" && !hub.problem && !likesSeen;

  async function run(task: () => Promise<Hub>) {
    setBusy(true);
    setError(null);
    try {
      onHub(await task());
    } catch (problem) {
      setError(messageOf(problem));
    } finally {
      setBusy(false);
    }
  }
  const submit: Submit = (task) => (event) => {
    event.preventDefault();
    const form = event.currentTarget;
    void run(() => task(form));
  };

  // The scan happens on the phone, so the page asks until the step moves on.
  const scanning = hub.step === "qr";
  useEffect(() => {
    if (!scanning) return;
    const timer = setInterval(() => {
      fetchHub().then(onHub, (problem: unknown) => setError(messageOf(problem)));
    }, QR_CHECK_MS);
    return () => clearInterval(timer);
  }, [scanning, onHub]);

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
    body = <KeysForm hub={hub} busy={busy} onSubmit={submit} />;
  } else if (hub.step === "phone") {
    body = (
      <form onSubmit={submit((form) => sendPhone(field(form, "phone")))}>
        <h1>Sign in to Telegram</h1>
        <p className="lead">Telegram sends a code to the Telegram app on your phone. The login stays on this computer.</p>
        <PhoneInput name="phone" label="Phone number" />
        <div className="actions">
          <button type="button" onClick={() => void run(signInWithQr)} disabled={busy}>Use a QR code instead</button>
          <button className="primary" disabled={busy}>Send the code</button>
        </div>
      </form>
    );
  } else if (hub.step === "code") {
    body = (
      <form onSubmit={submit((form) => sendCode(field(form, "code")))}>
        <h1>Enter the login code</h1>
        <p className="lead">{hub.code_sent_by ?? "Look for a message from Telegram in the Telegram app."}</p>
        <label>
          <span>Login code</span>
          <input name="code" inputMode="numeric" autoComplete="one-time-code" required autoFocus />
        </label>
        <div className="actions">
          <button className="primary" disabled={busy}>Sign in</button>
          {hub.code_other_way && (
            <button type="button" onClick={() => void run(sendCodeAnotherWay)} disabled={busy}>Send it another way</button>
          )}
          <button type="button" onClick={() => void run(signInWithQr)} disabled={busy}>Use a QR code</button>
          <button type="button" onClick={() => void run(startOver)} disabled={busy}>Use another number</button>
        </div>
      </form>
    );
  } else if (hub.step === "qr") {
    body = (
      <>
        <h1>Scan with the Telegram app</h1>
        <p className="lead">
          On your phone open Telegram, then Settings, Devices, Link Desktop Device, and point the camera at this code.
        </p>
        {hub.qr
          ? <img className="qr" src={`data:image/svg+xml;utf8,${encodeURIComponent(hub.qr)}`} alt="QR code to sign in to Telegram" />
          : <p className="hint" role="status">Asking Telegram for a code…</p>}
        <div className="actions">
          <button type="button" onClick={() => void run(startOver)} disabled={busy}>Use the phone number</button>
        </div>
      </>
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
  } else if (likes) {
    body = <LikesForm hub={hub} busy={busy} onHub={onHub} onRun={run} onContinue={() => setLikesSeen(true)} />;
  } else {
    body = <ChatPicker hub={hub} onHub={onHub} onClose={onClose} />;
  }

  return (
    <main className="welcome">
      <Badge hub={hub} likes={likes} />
      <section className="welcome-card">
        {body}
        {error && <p className="banner" role="alert">{error}</p>}
      </section>
    </main>
  );
}
