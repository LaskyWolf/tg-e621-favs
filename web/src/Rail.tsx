import { useState } from "react";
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
}

interface Account {
  key: string;
  name: string;
  tile: string;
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

const ACCOUNT_TILES = [
  { key: "bluesky", name: "Bluesky", tile: "B" },
  { key: "fa", name: "Fur Affinity", tile: "FA" },
  { key: "x", name: "X", tile: "X" },
] as const;

/** What stays when the side column is closed: one icon per chat and per account, each opening what its full button does. */
function Icons({ hub, onActivate, onChooseChats, onBluesky, onX, onFa, connecting }: Omit<Props, "open" | "onOpen" | "error" | "onSignOut">) {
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

function Accounts({ hub, onBluesky, onX, onFa, connecting }: Pick<Props, "hub" | "onBluesky" | "onX" | "onFa" | "connecting">) {
  const accounts: Account[] = [
    { key: "bluesky", name: "Bluesky", tile: "B", signedIn: Boolean(hub.bluesky), onClick: onBluesky,
      text: hub.bluesky ? `@${hub.bluesky}` : "Connect" },
    { key: "fa", name: "Fur Affinity", tile: "FA", signedIn: Boolean(hub.fa), onClick: onFa, disabled: connecting === "fa",
      text: connecting === "fa" ? "Sign in in the window…" : hub.fa ? "Signed in" : "Sign in" },
    { key: "x", name: "X", tile: "X", signedIn: Boolean(hub.x), onClick: onX, disabled: connecting === "x",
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
    </section>
  );
}

function Chats({ hub, error, onActivate, onChooseChats, onSignOut, onBluesky, onX, onFa, connecting }: Omit<Props, "open" | "onOpen">) {
  return (
    <>
      <section>
        <h2>Telegram chats:</h2>
        <ul>
          {hub.chats.map((chat) => (
            <li key={String(chat.id)}>
              <button
                aria-current={chat.id === hub.active}
                onClick={() => chat.id !== hub.active && onActivate(chat.id)}
              >
                {chat.name}
              </button>
            </li>
          ))}
        </ul>
        <button className="add" onClick={onChooseChats}>Choose chats</button>
      </section>
      <Accounts hub={hub} onBluesky={onBluesky} onX={onX} onFa={onFa} connecting={connecting} />
      <div className="rail-foot">
        {error && <span role="alert" className="rail-error">{error}</span>}
        <button onClick={onSignOut}>Sign out{hub.account ? ` (${hub.account})` : ""}</button>
      </div>
    </>
  );
}

/** The side column: the chats to switch between, the Bluesky and X accounts, and signing out. Closed, it keeps only its toggle. */
export default function Rail({ hub, open, onOpen, error, onActivate, onChooseChats, onSignOut, onBluesky, onX,
                               onFa, connecting }: Props) {
  return (
    <aside className="rail" aria-label="Chats">
      <div className="rail-head">
        {open && <h1>Merge all like</h1>}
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
                      connecting={connecting} />}
    </aside>
  );
}
