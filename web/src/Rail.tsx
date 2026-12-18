import { type ReactNode, useState } from "react";
import type { ChatId, ChatInfo, Hub } from "./api";

interface Props {
  hub: Hub;
  open: boolean;
  onOpen: (open: boolean) => void;
  error: string | null;
  onActivate: (id: ChatId) => void;
  onChooseChats: () => void;
  onSignOut: () => void;
  /** Opens the Bluesky connection dialog. */
  onBluesky: () => void;
  /** Opens the X window to sign in. */
  onX: () => void;
  /** Opens the Fur Affinity window to sign in. */
  onFa: () => void;
  /** The account whose sign-in window is open, if any. */
  connecting?: "x" | "fa" | null;
  /** Turns on or off the reading of your Bluesky and X likes by Start check. */
  onImportLikes: (on: boolean) => void;
}

interface Account {
  key: string;
  name: string;
  tile: ReactNode;
  text: string;
  signedIn: boolean;
  onClick: () => void;
  disabled?: boolean;
}

/** The chat's Telegram profile picture; its first letter when it has none, a bookmark for Saved Messages. */
function ChatIcon({ chat }: { chat: ChatInfo }) {
  const [missing, setMissing] = useState(false);
  if (chat.kind === "saved") {
    return (
      <svg className="chat-icon" viewBox="0 0 16 16" aria-hidden="true">
        <path d="M4 2.5h8v11l-4-3-4 3z" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinejoin="round" />
      </svg>
    );
  }
  if (missing) return <span className="chat-icon" aria-hidden="true">{[...chat.name][0]?.toUpperCase()}</span>;
  return <img className="chat-icon" alt="" src={`/api/hub/chat/${chat.id}/photo`} onError={() => setMissing(true)} />;
}

/** The old Twitter bird, which the X account is shown as. */
const BIRD = (
  <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true">
    <path d="M23.953 4.57a10 10 0 01-2.825.775 4.958 4.958 0 002.163-2.723c-.951.555-2.005.959-3.127 1.184a4.92 4.92 0 00-8.384 4.482C7.69 8.095 4.067 6.13 1.64 3.162a4.822 4.822 0 00-.666 2.475c0 1.71.87 3.213 2.188 4.096a4.904 4.904 0 01-2.228-.616v.06a4.923 4.923 0 003.946 4.827 4.996 4.996 0 01-2.212.085 4.936 4.936 0 004.604 3.417 9.867 9.867 0 01-6.102 2.105c-.39 0-.779-.023-1.17-.067a13.995 13.995 0 007.557 2.209c9.053 0 13.998-7.496 13.998-13.985 0-.21 0-.42-.015-.63A9.935 9.935 0 0024 4.59z" />
  </svg>
);

const ACCOUNT_TILES = [
  { key: "bluesky", name: "Bluesky", tile: "B" },
  { key: "fa", name: "Fur Affinity", tile: "FA" },
  { key: "x", name: "Twitter", tile: BIRD },
] as const;

/** What stays when the side column is closed: one icon per chat and per account, each opening what its full button does. */
function Icons({ hub, onActivate, onChooseChats, onBluesky, onX, onFa, connecting }: Omit<Props, "open" | "onOpen" | "error" | "onSignOut" | "onImportLikes">) {
  const open = { bluesky: onBluesky, fa: onFa, x: onX };
  return (
    <div className="rail-icons">
      {hub.chats.map((chat) => (
        <button key={String(chat.id)} title={chat.name} aria-label={chat.name} aria-current={chat.id === hub.active}
                onClick={() => chat.id !== hub.active && onActivate(chat.id)}>
          <ChatIcon chat={chat} />
        </button>
      ))}
      <button title="Choose chats" aria-label="Choose chats" onClick={onChooseChats}>+</button>
      <hr />
      {ACCOUNT_TILES.map(({ key, name, tile }) => (
        <button key={key} title={name} aria-label={name} onClick={open[key]} disabled={connecting === key}>
          <span className={`tile tile-${key}`} aria-hidden="true">{tile}</span>
          {Boolean(hub[key]) && <i className="dot" aria-hidden="true" />}
        </button>
      ))}
    </div>
  );
}

function Accounts({ hub, onBluesky, onX, onFa, connecting, onImportLikes }:
  Pick<Props, "hub" | "onBluesky" | "onX" | "onFa" | "connecting" | "onImportLikes">) {
  const accounts: Account[] = [
    { key: "bluesky", name: "Bluesky", tile: "B", signedIn: Boolean(hub.bluesky), onClick: onBluesky,
      text: hub.bluesky ? `@${hub.bluesky}` : "Connect" },
    { key: "fa", name: "Fur Affinity", tile: "FA", signedIn: Boolean(hub.fa), onClick: onFa, disabled: connecting === "fa",
      text: connecting === "fa" ? "Sign in in the window…" : hub.fa ? "Signed in" : "Sign in" },
    { key: "x", name: "Twitter", tile: BIRD, signedIn: Boolean(hub.x), onClick: onX, disabled: connecting === "x",
      text: connecting === "x" ? "Sign in in the window…" : hub.x ? "Signed in" : "Sign in" },
  ];
  return (
    <section>
      <h2>Accounts</h2>
      <ul className="accounts">
        {accounts.map((account) => (
          <li key={account.key}>
            <button onClick={account.onClick} disabled={account.disabled}>
              <span className={`tile tile-${account.key}`} aria-hidden="true">{account.tile}</span>
              <span className="account-text">
                {account.name}<small>{account.text}</small>
              </span>
              {account.signedIn && <span className="pill" aria-hidden="true">On</span>}
            </button>
          </li>
        ))}
      </ul>
      <label className="check" title="Off: Start check only empties Telegram. On: it also reads the posts you liked on Bluesky and Twitter, and each becomes a card">
        <input type="checkbox" checked={Boolean(hub.import_likes)} onChange={(event) => onImportLikes(event.target.checked)} />
        <span>
          Start check reads my likes
          <small>Bluesky and Twitter. Off: only Telegram is checked</small>
        </span>
      </label>
    </section>
  );
}

function Chats({ hub, error, onActivate, onChooseChats, onSignOut, onBluesky, onX, onFa, connecting, onImportLikes }: Omit<Props, "open" | "onOpen">) {
  return (
    <>
      <section>
        <h2>Telegram chats:</h2>
        <ul className="chat-list">
          {hub.chats.map((chat) => (
            <li key={String(chat.id)}>
              <button
                aria-current={chat.id === hub.active}
                onClick={() => chat.id !== hub.active && onActivate(chat.id)}
              >
                <ChatIcon chat={chat} />
                <span className="account-text">{chat.name}</span>
              </button>
            </li>
          ))}
        </ul>
        <button className="add" onClick={onChooseChats}>Choose chats</button>
      </section>
      <Accounts hub={hub} onBluesky={onBluesky} onX={onX} onFa={onFa} connecting={connecting} onImportLikes={onImportLikes} />
      <div className="rail-foot">
        {error && <span role="alert" className="rail-error">{error}</span>}
        <button onClick={onSignOut}>Sign out{hub.account ? ` (${hub.account})` : ""}</button>
      </div>
    </>
  );
}

/** The side column: the chats to switch between, the Bluesky and X accounts, and signing out. Closed, it keeps only its toggle. */
export default function Rail({ hub, open, onOpen, error, onActivate, onChooseChats, onSignOut, onBluesky, onX,
                               onFa, connecting, onImportLikes }: Props) {
  return (
    <aside className="rail" aria-label="Chats">
      <div className="rail-head">
        {open && <h1>Yiff 'Em All</h1>}
        <button
          className="rail-toggle"
          onClick={() => onOpen(!open)}
          aria-expanded={open}
          aria-label={open ? "Hide the chats" : "Show the chats"}
          title={open ? "Hide the chats" : "Show the chats"}
        >
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <path d={open ? "M10 3 5 8l5 5" : "M6 3l5 5-5 5"} fill="none" stroke="currentColor" strokeWidth="1.6" />
          </svg>
        </button>
      </div>
      {!open && <Icons hub={hub} onActivate={onActivate} onChooseChats={onChooseChats} onBluesky={onBluesky}
                       onX={onX} onFa={onFa} connecting={connecting} />}
      {open && <Chats hub={hub} error={error} onActivate={onActivate} onChooseChats={onChooseChats}
                      onSignOut={onSignOut} onBluesky={onBluesky} onX={onX} onFa={onFa}
                      connecting={connecting} onImportLikes={onImportLikes} />}
    </aside>
  );
}
