"""Likes on the Bluesky posts and tweets a card found, the same check the e621 favorites get."""
import bluesky
import storage
import x_window
from links import tweet_id
from outcomes import AUTO_MIN_LIKES, AUTO_MIN_MATCH
from socials import tweet_like_count


class TweetLikes:
    """Each (message, post link) has {"count": likes, "liked": whether you liked it}, kept in results.jsonl."""

    def forget_likes(self):
        self.likes = {}

    def tweet_of(self, message, url):
        return next((tweet for tweet in self.rows.get(message, {}).get("tweets", ()) if tweet["url"] == url), None)

    def set_like(self, message, url, like):
        self.likes[message, url] = like
        if (tweet := self.tweet_of(message, url)):
            tweet["like"] = like
            self.put(self.rows[message])

    def apply_likes(self, row):
        """A new check of the message finds its tweets again; they get back what you know of their likes."""
        for tweet in row.get("tweets", ()):
            if like := self.likes.get((row["message"], tweet["url"])):
                tweet["like"] = like

    def record_like(self, message, url, like):
        storage.append_rows([{"message": message, "tweet": url, "like": like}])
        self.set_like(message, url, like)

    async def like_tweet(self, message, url, liked):
        """Likes (or unlikes) the Bluesky post on a card; returns its new like state."""
        if tweet := tweet_id(url):
            return await self.like_on_x(message, url, tweet, liked)
        post = bluesky.post_link(url)
        if not self.bluesky or not post:
            raise bluesky.Unavailable("Connect Bluesky first, with your handle and an app password.")
        await (self.bluesky.like if liked else self.bluesky.unlike)(post)
        like = await self.bluesky.state(post)
        if like:
            self.record_like(message, url, like)
        return like

    async def like_on_x(self, message, url, tweet, liked):
        """Likes a tweet in the X window, which opens for it; returns the new like state."""
        result = await x_window.like_in_window(tweet, "like" if liked else "unlike")
        if result == "gone":
            raise bluesky.Unavailable("X no longer has this post.")
        like = {"count": await tweet_like_count(self.http, tweet), "liked": result != "unliked"}
        self.record_like(message, url, like)
        return like

    def waiting_likes(self):
        """(message, tweet) of the Bluesky posts the automatic rule would like: a trusted, close match that other
        people liked enough."""
        return [(message, tweet) for message, row in self.rows.items() if not row.get("kept")
                for tweet in row.get("tweets", ()) if bluesky.post_link(tweet["url"])
                and tweet["trusted"] and tweet["score"] >= AUTO_MIN_MATCH and not (tweet.get("like") or {}).get("liked")]

    async def auto_like(self):
        """Reads the like count of each waiting Bluesky post and likes the ones the rule allows; returns how many."""
        if not self.bluesky:
            return 0
        added = 0
        for message, tweet in self.waiting_likes():
            post = bluesky.post_link(tweet["url"])
            like = await self.bluesky.state(post)
            if not like:
                continue
            if not like["liked"] and like["count"] >= AUTO_MIN_LIKES:
                await self.bluesky.like(post)
                like, added = {**like, "liked": True}, added + 1
            self.record_like(message, tweet["url"], like)
        return added
