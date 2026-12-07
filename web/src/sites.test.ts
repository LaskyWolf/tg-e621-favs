import { describe, expect, it } from "vitest";
import type { Match, Row, Tweet } from "./api";
import { author, foundOf, how, place, tweetHow } from "./sites";

const tweet = (url: string, extra: Partial<Tweet> = {}): Tweet =>
  ({ url, via: "fluffle", score: 0.95, trusted: true, thumb: null, ...extra });

describe("how", () => {
  it("names the search and its closeness, and flags a probable match", () => {
    expect(how({ post: "1", via: "link", score: null, trusted: true, site: "furaffinity" })).toBe("Direct Fur Affinity link");
    expect(how({ post: "1", via: "fluffle", score: 0.29, trusted: true })).toBe("Fluffle, 29% similar");
    expect(how({ post: "1", via: "saucenao", score: 91.5, trusted: false })).toBe("Probable, check it · SauceNAO, 91.5% similar");
  });
});

describe("tweets", () => {
  it("tells Bluesky from Twitter and reads the account", () => {
    expect(place(tweet("https://bsky.app/profile/fox.bsky.social/post/1"))).toBe("Bluesky");
    expect(author(tweet("https://bsky.app/profile/fox.bsky.social/post/1"))).toBe("fox.bsky.social");
    expect(place(tweet("https://x.com/fox/status/1"))).toBe("Twitter");
    expect(author(tweet("https://x.com/fox/status/1"))).toBe("fox");
  });

  it("has no account for links without one", () => {
    expect(author(tweet("https://x.com/i/status/1"))).toBeNull();
    expect(author(tweet("https://bsky.app/profile/did:plc:abc/post/1"))).toBeNull();
  });

  it("says how a tweet was found", () => {
    expect(tweetHow(tweet("https://x.com/fox/status/1", { trusted: false, via: "saucenao" })))
      .toBe("Probable, check it · SauceNAO, 95% similar");
  });
});

describe("foundOf", () => {
  const fa: Match = { post: "7", via: "fluffle", score: 0.9, trusted: true, site: "furaffinity" };
  const e621: Match = { post: "8", via: "fluffle", score: 0.9, trusted: true };
  const row: Row = {
    seq: 1, message: 1, date: null, apply: true, outcome: "would_favorite", source: "photo", images: [],
    matches: [fa, e621], closest: null, missed: 0, notes: [], tweets: [tweet("https://x.com/fox/status/1")],
  };

  it("puts the e621 match first and ignores tweets when there is a match", () => {
    const found = foundOf(row);
    expect(found.main).toBe(e621);
    expect(found.tweet).toBeUndefined();
  });

  it("falls back to the first tweet", () => {
    expect(foundOf({ ...row, matches: [] }).tweet?.url).toBe("https://x.com/fox/status/1");
  });
});
