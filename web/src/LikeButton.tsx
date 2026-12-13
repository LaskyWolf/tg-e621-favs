import type { Tweet } from "./api";

/** The like state of a Bluesky post or tweet a card found: how many people liked it, and a button to like it too. */
export default function LikeButton({ message, tweet, onLike }: {
  message: number;
  tweet: Tweet;
  onLike: (message: number, url: string, liked: boolean) => void;
}) {
  const { like } = tweet;
  const liked = like?.liked ?? false;
  return (
    <button className="pen" aria-pressed={liked} onClick={() => onLike(message, tweet.url, !liked)}
            title={liked ? "Takes your like off this post" : "Likes this post with your account"}>
      {liked ? "Liked" : "Like"}{like?.count == null ? "" : ` · ${like.count.toLocaleString()}`}
    </button>
  );
}
