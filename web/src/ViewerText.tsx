import { useEffect, useState } from "react";
import { fetchText, messageOf, showInTelegram, type MessageText } from "./api";

export function ShowInTelegram({ message }: { message: number }) {
  const [shown, setShown] = useState<string | null>(null);
  const show = () => {
    setShown("Sending…");
    showInTelegram(message).then(
      () => setShown("Open the chat in Telegram and tap the quote in the newest message."),
      (problem: unknown) => setShown(messageOf(problem)),
    );
  };
  return (
    <p className="viewer-telegram">
      <button onClick={show}>Show in Telegram</button>
      {shown && <span role="status">{shown}</span>}
    </p>
  );
}

/** Fetches the message's text and links, or what went wrong. */
function useMessageText(message: number) {
  const [found, setFound] = useState<MessageText | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    fetchText(message).then(
      (text) => {
        if (current) setFound(text);
      },
      (error: unknown) => {
        if (current) setProblem(messageOf(error));
      },
    );
    return () => {
      current = false;
    };
  }, [message]);
  return { found, problem };
}

function Links({ links }: { links: string[] }) {
  if (links.length === 0) return null;
  return (
    <ul>
      {links.map((link) => (
        <li key={link}>
          <a href={link} target="_blank" rel="noreferrer">
            {link}
          </a>
        </li>
      ))}
    </ul>
  );
}

/** The message's own text and links under the pictures, such as the artist's name or the source; nothing when it
 * has neither. */
export function TextOfMessage({ message }: { message: number }) {
  const { found, problem } = useMessageText(message);
  if (problem) return <p className="viewer-text muted">{problem}</p>;
  if (!found || (!found.text && found.links.length === 0)) return null;
  return (
    <section className="viewer-text" aria-label="The message's text">
      {found.text && <p>{found.text}</p>}
      <Links links={found.links} />
    </section>
  );
}
