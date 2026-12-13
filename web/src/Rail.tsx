import type { ChatId, Hub } from "./api";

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

function Accounts({ hub, onBluesky, onX, onFa, connecting }: Pick<Props, "hub" | "onBluesky" | "onX" | "onFa" | "connecting">) {
  return (
    <section>
      <h2>Accounts</h2>
      <ul>
        <li>
          <button onClick={onBluesky}>
            Bluesky<small>{hub.bluesky ? `@${hub.bluesky}` : "Connect"}</small>
          </button>
        </li>
        <li>
          <button onClick={onFa} disabled={connecting === "fa"}>
            Fur Affinity<small>{connecting === "fa" ? "Sign in in the window…" : hub.fa ? "Signed in" : "Sign in"}</small>
          </button>
        </li>
        <li>
          <button onClick={onX} disabled={connecting === "x"}>
            X<small>{connecting === "x" ? "Sign in in the window…" : hub.x ? "Signed in" : "Sign in"}</small>
          </button>
        </li>
      </ul>
    </section>
  );
}

function Chats({ hub, error, onActivate, onChooseChats, onSignOut, onBluesky, onX, onFa, connecting }: Omit<Props, "open" | "onOpen">) {
  return (
    <>
      <section>
        <h2>Chats</h2>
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
      {open && <Chats hub={hub} error={error} onActivate={onActivate} onChooseChats={onChooseChats}
                      onSignOut={onSignOut} onBluesky={onBluesky} onX={onX} onFa={onFa}
                      connecting={connecting} />}
    </aside>
  );
}
