import { faWaiting, type Row } from "./api";
import { number, type Filter } from "./view";

interface Props {
  filter: Filter;
  searched: string | null;
  visible: Row[];
  /** The cards on the shown page, which "Pick all" and "Skip the ones not picked" act on. */
  page: Row[];
  faPick: boolean;
  faPicked: Set<number>;
  faLeft: number;
  onPicked: (next: Set<number>) => void;
  onFaPick: (on: boolean) => void;
  onOpen: () => void;
  onFavorite: (posts: string[]) => void;
  onSkip: (posts: string[]) => void;
  onStop: () => void;
}

const postsOf = (rows: Row[]) => [...new Set(rows.flatMap(faWaiting))];

function Progress({ faLeft, onStop }: { faLeft: number; onStop: () => void }) {
  return (
    <div className="batch">
      <p>
        Favoriting on Fur Affinity in your browser: <strong>{number.format(faLeft)} left</strong>. Each tab presses
        +Fav and closes itself.
      </p>
      <button onClick={onStop}>Stop</button>
    </div>
  );
}

function Picking({ visible, page, faPicked, onPicked, onFaPick, onFavorite, onSkip }: Props) {
  const chosen = visible.filter((row) => faPicked.has(row.message));
  const others = page.filter((row) => !faPicked.has(row.message));
  const posts = postsOf(chosen);
  return (
    <div className="batch">
      <p>
        <strong>{number.format(chosen.length)} picked</strong>. Click the sheets you want in your Fur Affinity
        favorites.
      </p>
      <button onClick={() => onPicked(new Set([...faPicked, ...page.map((row) => row.message)]))}
              disabled={others.length === 0}>
        Pick all on this page
      </button>
      <button onClick={() => onPicked(new Set())} disabled={chosen.length === 0}>
        Unpick all
      </button>
      <button
        className="primary"
        disabled={chosen.length === 0}
        onClick={() => {
          const what = `${number.format(posts.length)} Fur Affinity ${posts.length === 1 ? "post" : "posts"}`;
          if (window.confirm(`Favorite ${what}? Your browser opens them 10 at a time; its Telegram Like bot script ` +
                             "presses +Fav in each and closes the tab.")) {
            onFavorite(posts);
            onPicked(new Set());
          }
        }}
      >
        Favorite {number.format(chosen.length)} on FA
      </button>
      <button
        disabled={others.length === 0}
        onClick={() => {
          if (window.confirm(`Skip the ${number.format(others.length)} cards on this page you didn't pick? They are ` +
                             "never favorited, and when you chose so in Choose chats their messages are deleted " +
                             "from Telegram."))
            onSkip(postsOf(others));
        }}
      >
        Skip the {number.format(others.length)} not picked
      </button>
      <button onClick={() => onFaPick(false)}>Done picking</button>
    </div>
  );
}

/** In To review, when a card has a Fur Affinity match: opens the next submissions in the person's browser, or picks
 * many cards to favorite at once, and shows how many the browser still has to favorite. */
export default function FaBar(props: Props) {
  const { filter, searched, visible, faPick, faLeft, onFaPick, onOpen, onStop } = props;
  const progress = faLeft > 0 && <Progress faLeft={faLeft} onStop={onStop} />;
  if (faPick) return <>{progress}<Picking {...props} /></>;
  if (filter !== "would_favorite" || searched || !visible.some((row) => faWaiting(row).length > 0)) return progress || null;
  return (
    <>
      {progress}
      <div className="batch">
        <p>Fur Affinity cards: open them in your usual browser, or pick many here to favorite at once.</p>
        <button onClick={onOpen}>Open the next 10 on Fur Affinity</button>
        <button className="primary" onClick={() => onFaPick(true)}>
          Pick Fur Affinity cards
        </button>
      </div>
    </>
  );
}
