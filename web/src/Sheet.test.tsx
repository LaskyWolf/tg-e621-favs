import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { ComponentProps } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Choice, Match, Row } from "./api";
import Sheet, { sameProps } from "./Sheet";
import { row } from "./testing";

type OnChoose = (message: number, post: string, site: Match["site"], action: Choice) => void;

const e621 = (post: string, extra: Partial<Match> = {}): Match =>
  ({ post, via: "fluffle", score: 0.95, trusted: true, state: "would_favorite", ...extra });
const fa = (post: string, extra: Partial<Match> = {}): Match => e621(post, { site: "furaffinity", ...extra });

function show(card: Row, props: Partial<ComponentProps<typeof Sheet>> = {}) {
  const onChoose = vi.fn<OnChoose>();
  render(<Sheet row={card} onChoose={onChoose} {...props} />);
  return { onChoose, sheet: screen.getByRole("article") };
}
const button = (name: string | RegExp) => screen.getByRole("button", { name }) as HTMLButtonElement;
const openMenus = () => {
  for (const menu of screen.queryAllByRole("button", { expanded: false })) {
    if (menu.getAttribute("aria-haspopup")) fireEvent.click(menu);
  }
};
/** The card's choice buttons, with its menus opened. */
const choices = () => {
  openMenus();
  return [...document.querySelectorAll(".choices button")].map((b) => b.textContent);
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("Sheet", () => {
  it("names the message and its outcome", () => {
    const { sheet } = show(row(12, "would_favorite", { matches: [e621("7")] }));
    expect(sheet.getAttribute("aria-label")).toBe("Message 12: To review");
    expect(within(sheet).getByText("To review")).toBeTruthy();
    expect(within(sheet).getByText(/e621 #7/)).toBeTruthy();
    expect(within(sheet).getByText("Fluffle, 95% similar")).toBeTruthy();
    expect(within(sheet).getByRole("link", { name: "Open on e621" }).getAttribute("href")).toBe("https://e621.net/posts/7");
  });

  it("offers Add and Skip on a waiting match, and sends the choice", () => {
    const { onChoose } = show(row(12, "would_favorite", { matches: [e621("7")] }));
    expect(choices()).toEqual(["Add", "Skip"]);
    fireEvent.click(button("Skip"));
    expect(onChoose).toHaveBeenCalledWith(12, "7", undefined, "skip");
  });

  it("asks you to check a match whose post is already in your favorites but may be another picture", () => {
    show(row(12, "would_favorite", { matches: [e621("7", { trusted: false, in_favorites: true })] }));
    expect(screen.getByText("Already in your favorites: check it's your picture")).toBeTruthy();
    expect(choices()).toEqual(["Add", "Skip"]);
    cleanup();
    show(row(12, "already", { matches: [e621("7", { state: "already", in_favorites: true })] }));
    expect(screen.queryByText("Already in your favorites: check it's your picture")).toBeNull();  // you checked
  });

  it("offers Undo on a favorite, and Favorite again after a skip or an undo", () => {
    show(row(1, "favorited", { matches: [e621("7", { state: "favorited" })] }));
    expect(choices()).toEqual(["…", "Undo e621 favorite"]);
    cleanup();
    show(row(1, "skipped", { matches: [e621("7", { state: "skipped" })] }));
    expect(choices()).toEqual(["Add"]);
    cleanup();
    show(row(1, "already", { matches: [e621("7", { state: "already" })] }));
    expect(choices()).toEqual([]);
  });

  it("lets you say a match isn't your picture, and take it back, under the pictures", () => {
    const onWrong = vi.fn<(message: number, post: string, site: Match["site"], wrong: boolean) => void>();
    show(row(12, "would_favorite", { matches: [e621("7")] }), { onWrong });
    expect(choices()).toEqual(["Add", "Skip", "Wrong match"]);
    fireEvent.click(button("Wrong match"));
    expect(onWrong).toHaveBeenCalledWith(12, "7", undefined, true);
    cleanup();
    show(row(12, "no_match", { matches: [e621("7", { wrong: true })] }), { onWrong });
    expect(screen.getByText("Not your picture: the message stays in Telegram")).toBeTruthy();
    expect(choices()).toEqual(["Right match after all"]);  // not your picture: nothing to add or skip
    fireEvent.click(button("Right match after all"));
    expect(onWrong).toHaveBeenLastCalledWith(12, "7", undefined, false);
    cleanup();
    show(row(12, "favorited", { matches: [e621("7", { state: "favorited" })], deleted: true }), { onWrong });
    expect(screen.queryByRole("button", { name: /Wrong match/ })).toBeNull();  // its message is gone already
  });

  it("on a wrong match, shows the other e621 versions beside your picture and picks one", async () => {
    const onPickVersion = vi.fn<(message: number, post: string) => void>();
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ posts: ["7", "8", "9"] }), { status: 200 })));
    show(row(12, "would_favorite", { images: ["/thumb/12"], matches: [e621("7", { wrong: true })] }), { onPickVersion });
    fireEvent.click(button("Find the right version"));
    const dialog = screen.getByRole("dialog", { name: "Other versions of e621 #7" });
    await screen.findByText(/Pick the version that is your picture/);
    expect(within(dialog).getAllByRole("img").map((img) => img.getAttribute("src")))
      .toEqual(["/full/12", "/e621/7?size=large", "/e621/8?size=large", "/e621/9?size=large"]);
    // the match called wrong is there too, in case Wrong match was a mistake
    expect(within(dialog).getByText("e621 #7 · the match found")).toBeTruthy();
    fireEvent.click(within(dialog).getAllByRole("button", { name: "This one" })[2]);
    expect(onPickVersion).toHaveBeenCalledWith(12, "9");
    cleanup();
    const onKeep = vi.fn<(message: number, kept: boolean) => void>();
    const onDeleteUnmatched = vi.fn<(message: number) => void>();
    show(row(12, "would_favorite", { images: ["/thumb/12"], matches: [e621("7", { wrong: true })] }), { onPickVersion, onKeep, onDeleteUnmatched });
    fireEvent.click(button("Find the right version"));
    await screen.findByText(/Pick the version that is your picture/);
    fireEvent.click(button("Keep in Telegram"));
    expect(onKeep).toHaveBeenCalledWith(12, true);
    fireEvent.click(button("Find the right version"));
    await screen.findByText(/Pick the version that is your picture/);
    fireEvent.click(button("Delete from Telegram"));
    expect(onDeleteUnmatched).toHaveBeenCalledWith(12);
    cleanup();
    show(row(12, "would_favorite", { matches: [e621("7")] }), { onPickVersion });
    expect(screen.queryByRole("button", { name: "Find the right version" })).toBeNull();  // not called wrong
  });

  it("keeps one Wrong match button and puts the other matches' in the … menu", () => {
    const onWrong = vi.fn<(message: number, post: string, site: Match["site"], wrong: boolean) => void>();
    show(row(12, "would_favorite", { matches: [e621("7"), e621("8"), e621("9")] }), { onWrong });
    expect(screen.getAllByRole("button", { name: /^Wrong match/ }).map((b) => b.textContent)).toEqual(["Wrong match #7"]);
    fireEvent.click(button("More options"));
    fireEvent.click(button("Wrong match #9"));
    expect(onWrong).toHaveBeenCalledWith(12, "9", undefined, true);
  });

  it("asks whether a probable match in your favorites is your picture, on the card itself", () => {
    const onWrong = vi.fn<(message: number, post: string, site: Match["site"], wrong: boolean) => void>();
    show(row(12, "would_favorite", { matches: [e621("7", { state: "favorited", probable: true })] }), { onWrong });
    expect(screen.getByText("In your favorites, but is it your picture? The message stays in Telegram until you say")).toBeTruthy();
    expect(choices()).toEqual(["Same picture", "Not the same picture", "…", "Undo e621 favorite"]);
    fireEvent.click(button("Same picture"));
    expect(onWrong).toHaveBeenCalledWith(12, "7", undefined, false);
    fireEvent.click(button("Not the same picture"));
    expect(onWrong).toHaveBeenLastCalledWith(12, "7", undefined, true);
    cleanup();
    show(row(12, "favorited", { matches: [e621("7", { state: "favorited", probable: true, mine: true })] }), { onWrong });
    expect(screen.queryByRole("button", { name: "Same picture" })).toBeNull();  // you said it is
  });

  it("names the post number when two matches share a site", () => {
    show(row(1, "would_favorite", { matches: [e621("7"), e621("8")] }));
    expect(choices()).toEqual(["Add", "Skip", "Other", "Add e621 #8 · 95% similar", "…", "Skip e621 #7", "Skip e621 #8"]);
  });

  it("lets a Fur Affinity favorite done by hand be recorded, and blocks FA while the FA window works", () => {
    const card = row(3, "would_favorite", { matches: [fa("70"), e621("8")] });
    show(card, { faPending: true });
    expect(choices()).toEqual(["Add", "Skip", "…", "Skip e621 #8", "Did it on FA", "Skip FA #70"]);
    expect(button("Add").disabled).toBe(false);
  });

  it("adds the likeliest match on every site at once, and only e621 while the FA window works", () => {
    const card = row(3, "would_favorite", { matches: [fa("70"), e621("8")] });
    const { onChoose } = show(card);
    fireEvent.click(button("Add"));
    expect(onChoose.mock.calls.map(([, post, site, action]) => [post, site, action]))
      .toEqual([["8", undefined, "favorite"], ["70", "furaffinity", "favorite"]]);
    cleanup();
    const waiting = show(card, { faPending: true });
    fireEvent.click(button("Add"));
    expect(waiting.onChoose.mock.calls.map(([, post]) => post)).toEqual(["8"]);
  });

  it("skips every match of the picture with Skip", () => {
    const { onChoose } = show(row(3, "would_favorite", { matches: [fa("70"), e621("8")] }));
    fireEvent.click(button("Skip"));
    expect(onChoose.mock.calls.map(([, post, , action]) => [post, action])).toEqual([["8", "skip"], ["70", "skip"]]);
  });

  it("records Did it on FA with the site", () => {
    const { onChoose } = show(row(3, "would_favorite", { matches: [fa("70")] }));
    openMenus();
    fireEvent.click(button("Did it on FA"));
    expect(onChoose).toHaveBeenCalledWith(3, "70", "furaffinity", "done");
    expect(screen.getByRole("link", { name: "Open on Fur Affinity" }).getAttribute("href"))
      .toBe("https://www.furaffinity.net/view/70/");
  });

  it("shows the tweet of a picture only Twitter has", () => {
    const tweet = { url: "https://x.com/fox/status/1", via: "fluffle" as const, score: 0.9, trusted: true, thumb: null };
    show(row(4, "twitter", { tweets: [tweet] }));
    expect(screen.getByText("On Twitter")).toBeTruthy();
    expect(screen.getByText(/@fox/)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Open on Twitter" }).getAttribute("href")).toBe(tweet.url);
    cleanup();
    show(row(4, "twitter", { tweets: [{ ...tweet, thumb: "https://content.fluffle.xyz/t.jpg" }] }));
    expect(screen.getByRole("img", { name: "The copy on Twitter" }).getAttribute("src")).toBe("https://content.fluffle.xyz/t.jpg");
  });

  it("says when a message has no picture or only a link", () => {
    show(row(5, "no_match", { source: "e621 link" }));
    expect(screen.getByText("Link only")).toBeTruthy();
    expect(screen.getAllByText("No match")).toHaveLength(2);
    expect(button("Show the pictures of message 5 larger").disabled).toBe(true);
    cleanup();
    show(row(5, "no_match", { source: null }));
    expect(screen.getByText("No image")).toBeTruthy();
    expect(screen.getByText("Unknown source")).toBeTruthy();
  });

  it("counts the extra images of an album", () => {
    show(row(6, "no_match", { images: ["/thumb/6", "/thumb/6b"] }));
    expect(screen.getByText("+1 more image")).toBeTruthy();
    cleanup();
    show(row(6, "no_match", { images: ["/thumb/6", "/thumb/6b", "/thumb/6c"] }));
    expect(screen.getByText("+2 more images")).toBeTruthy();
  });

  it("in a zip tab, leaves the sheet out with a click on its paper or its button, but not on a link", () => {
    const onToggle = vi.fn<(message: number) => void>();
    const { sheet } = show(row(7, "no_match", { images: ["/thumb/7"] }), { onToggle });
    fireEvent.click(sheet);
    fireEvent.click(button("Leave out"));
    expect(onToggle.mock.calls).toEqual([[7], [7]]);
    expect(button("Leave out").title).toBe("Leaves this picture out of the zip download. Nothing else changes");
    cleanup();
    const left = show(row(7, "twitter", { tweets: [{ url: "https://x.com/fox/status/1", via: "fluffle", score: 0.9, trusted: true, thumb: null }] }),
                      { onToggle, leftOut: true });
    expect(left.sheet.getAttribute("aria-label")).toBe("Message 7: Twitter & Bluesky only, left out of the download");
    expect(screen.getByText("Left out of the download")).toBeTruthy();
    onToggle.mockClear();
    fireEvent.click(screen.getByRole("link", { name: "Open on Twitter" }));
    expect(onToggle).not.toHaveBeenCalled();
    fireEvent.click(button("Put back"));
    expect(onToggle).toHaveBeenCalledWith(7);
  });

  it("deletes a duplicate from Telegram and finds the message it copies", () => {
    const onDelete = vi.fn<(message: number, original: number, same: boolean) => void>();
    const onFind = vi.fn<(message: number) => void>();
    show(row(9, "no_match", { duplicate: { of: 2, same: false } }), { onDelete, onFind });
    expect(screen.getByText(/Looks like/).textContent).toBe("Looks like #2: it may be another version");
    fireEvent.click(button("Delete from Telegram"));
    expect(onDelete).toHaveBeenCalledWith(9, 2, false);
    fireEvent.click(button("#2"));
    expect(onFind).toHaveBeenCalledWith(2);
  });

  it("offers to delete a video only when it is the same file, since only a frame of it is kept", () => {
    const onDelete = vi.fn<(message: number, original: number, same: boolean) => void>();
    show(row(9, "no_match", { source: "video", duplicate: { of: 2, same: false } }), { onDelete });
    expect(screen.queryByRole("button", { name: "Delete from Telegram" })).toBeNull();
    cleanup();
    show(row(9, "no_match", { source: "gif", duplicate: { of: 2, same: true } }), { onDelete });
    fireEvent.click(button("Delete from Telegram"));
    expect(onDelete).toHaveBeenCalledWith(9, 2, true);
  });

  it("keeps a card in Telegram, hides its choices, and puts it back", () => {
    const onKeep = vi.fn<(message: number, kept: boolean) => void>();
    const onToggle = vi.fn<(message: number) => void>();
    show(row(4, "no_match"), { onKeep, onToggle });  // in Manual review, a tab that downloads as a zip
    fireEvent.click(button("Keep"));
    expect(onKeep).toHaveBeenCalledWith(4, true);
    expect(onToggle).not.toHaveBeenCalled();
    cleanup();
    show(row(5, "kept", { kept: true, matches: [e621("7")], duplicate: { of: 2, same: true } }), { onKeep, onDelete: vi.fn<(message: number, original: number, same: boolean) => void>() });
    expect(choices()).toEqual([]);
    expect(screen.getByText("Kept in Telegram")).toBeTruthy();
    fireEvent.click(button(/pictures of message 5 larger/));
    expect(choices()).toEqual([]);  // nor in the large view
    expect(screen.queryByRole("button", { name: "Delete from Telegram" })).toBeNull();
    fireEvent.click(button("Put back"));
    expect(onKeep).toHaveBeenCalledWith(5, false);
    cleanup();
    show(row(6, "favorited", { deleted: true }), { onKeep });
    expect(screen.queryByRole("button", { name: "Keep" })).toBeNull();  // already gone from Telegram
  });

  it("shows every copy side by side and takes out one that isn't the same picture", () => {
    const onTakeOut = vi.fn<(message: number, post: string, site: Match["site"]) => void>();
    show(row(1, "would_favorite", { images: ["/thumb/1"], matches: [e621("7")] }),
         { onTakeOut, alsoIn: [{ message: 2, note: "same file" }, { message: 3, note: null, deleted: true }] });
    fireEvent.click(button("Copies (3)"));
    const dialog = screen.getByRole("dialog", { name: "The 3 copies of message 1" });
    expect(within(dialog).getAllByRole("img").map((img) => img.getAttribute("src"))).toEqual(["/full/1", "/full/2", "/full/3"]);
    expect(within(dialog).getAllByRole("button", { name: "Not the same picture" })).toHaveLength(2);  // #3 is gone already
    fireEvent.click(within(dialog).getAllByRole("button", { name: "Not the same picture" })[1]);
    expect(onTakeOut).toHaveBeenCalledWith(2, "7", undefined);
    cleanup();
    show(row(1, "would_favorite", { matches: [e621("7")] }), { onTakeOut });
    expect(screen.queryByRole("button", { name: /^Copies/ })).toBeNull();  // a card without copies
  });

  it("says once, under the heading, that a message was deleted from Telegram", () => {
    show(row(6, "favorited", { deleted: true, notes: ["Deleted from Telegram after favoriting or skipping", "another note"] }));
    expect(screen.getAllByText(/Deleted from Telegram/).map((line) => line.textContent)).toEqual(["Deleted from Telegram"]);
    expect(screen.getByText("Another note")).toBeTruthy();
    cleanup();
    show(row(6, "favorited"));
    expect(screen.queryByText(/Deleted from Telegram/)).toBeNull();
  });

  it("says a duplicate of the same file is not downloaded again, and offers no delete or Compare once it is deleted", () => {
    show(row(9, "no_match", { images: ["/thumb/9"], duplicate: { of: 2, same: true }, deleted: true }), { onDelete: vi.fn<(message: number, original: number, same: boolean) => void>() });
    expect(screen.getByText(/Same file as/).textContent).toBe("Same file as #2. Not downloaded again");
    expect(screen.queryByRole("button", { name: "Delete from Telegram" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Compare" })).toBeNull();
    expect(screen.queryByRole("button", { name: "The picture of message 2" })).toBeNull();
  });

  it("compares a duplicate with the older message side by side, and deletes it from there", () => {
    const onDelete = vi.fn<(message: number, original: number, same: boolean) => void>();
    const onDifferent = vi.fn<(message: number) => void>();
    const onSame = vi.fn<(message: number) => void>();
    show(row(9, "no_match", { images: ["/thumb/9"], duplicate: { of: 2, same: false } }), { onDelete, onDifferent, onSame });
    fireEvent.click(button("Compare"));
    const dialog = screen.getByRole("dialog", { name: "Message 9 beside message 2" });
    expect(within(dialog).getByText("They only look alike.")).toBeTruthy();
    expect(within(dialog).getByAltText("The picture of message 9, larger").getAttribute("src")).toBe("/full/9");
    expect(within(dialog).getByAltText("The picture of message 2, larger").getAttribute("src")).toBe("/full/2");
    fireEvent.click(within(dialog).getByRole("button", { name: "They are different" }));
    expect(onDifferent).toHaveBeenCalledWith(9);
    fireEvent.click(button("Compare"));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "They are the same" }));
    expect(onSame).toHaveBeenCalledWith(9);
    expect(onDelete).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(button("The picture of message 2"));  // the small picture opens it too
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete #9 from Telegram" }));
    expect(onDelete).toHaveBeenCalledWith(9, 2, false);
  });

  it("says how a video's e621 post compares with it, with a mark besides the colour", () => {
    show(row(9, "would_favorite", { moving: true, seconds: 8, matches: [e621("7", { fit: { moving: true, length: false, shape: true, seconds: 12 } })] }));
    expect(screen.getByText(/Lasts/).parentElement?.textContent).toBe("✗ Lasts 0:12, yours 0:08 · ✓ same shape");
    cleanup();
    show(row(9, "would_favorite", { source: "video", matches: [e621("7", { fit: { moving: false } })] }));
    expect(screen.getByText("✗ e621's post is a still picture, not a video")).toBeTruthy();
  });

  it("plays both look-alike videos, so you can call them the same after watching", () => {
    const onSame = vi.fn<(message: number) => void>();
    show(row(9, "no_match", { moving: true, source: "e621 link", images: ["/thumb/9"], duplicate: { of: 2, same: false } }),
         { onDifferent: vi.fn<(message: number) => void>(), onSame });
    fireEvent.click(button("Compare"));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByLabelText("The video of message 9").getAttribute("src")).toBe("/video/9");
    expect(within(dialog).getByLabelText("The video of message 2").getAttribute("src")).toBe("/video/2");
    fireEvent.click(within(dialog).getByRole("button", { name: "They are the same" }));
    expect(onSame).toHaveBeenCalledWith(9);
  });

  it("says a look-alike you called the same goes with the older card", () => {
    show(row(9, "no_match", { images: ["/thumb/9"], duplicate: { of: 2, same: true, checked: true } }),
         { onDelete: vi.fn<(message: number, original: number, same: boolean) => void>() });
    expect(screen.getByText(/Same picture as/).textContent).toBe("Same picture as #2 (you checked): it goes with that card. Not downloaded again Compare");
    fireEvent.click(button("Compare"));
    expect(within(screen.getByRole("dialog")).getByText("The same picture, as you said.")).toBeTruthy();
  });

  it("lists the other messages, other matches, the closest miss, a failure and the notes", () => {
    show(row(10, "would_favorite", {
      date: "2024-03-05T10:00:00", source: "furaffinity link", notes: ["read from the caption", "read from the caption"],
      matches: [e621("7", { auto: true, post_score: 40 }), fa("70", { state: "gone" }), fa("71", { state: "skipped" })],
    }), { alsoIn: [{ message: 11, note: "same file" }, { message: 12, note: null }] });
    expect(screen.getByText("Fur Affinity link")).toBeTruthy();
    expect(screen.getByText(new Date("2024-03-05T10:00:00").toLocaleDateString(undefined,
      { day: "numeric", month: "short", year: "numeric" }), { exact: false })).toBeTruthy();
    expect(screen.getByText("Also saved in messages #11 (same file), #12")).toBeTruthy();
    expect(screen.getByText("Favorited automatically · score 40")).toBeTruthy();
    expect(screen.getByText("Fur Affinity #70 was deleted from the site")).toBeTruthy();
    expect(screen.getByText("Also Fur Affinity #71: skipped")).toBeTruthy();
    expect(screen.getAllByText("Read from the caption")).toHaveLength(1);
    cleanup();
    show(row(11, "failed", { error: "Fluffle timed out", source: "sticker",
                             closest: { post: "5", via: "fluffle", score: 0.5, trusted: false } }), { alsoIn: [{ message: 3, note: "looks alike" }] });
    expect(screen.getByText("sticker")).toBeTruthy();
    expect(screen.getByText("Also saved in message #3 (looks alike)")).toBeTruthy();
    expect(screen.getByText("Closest e621 #5, too far to trust (Fluffle, 50% similar)")).toBeTruthy();
    expect(screen.getByText("Fluffle timed out. Will retry next run.")).toBeTruthy();
  });

  it("says what the automatic rule saw on Fur Affinity", () => {
    show(row(1, "favorited", { matches: [fa("70", { state: "favorited", auto: true, views: 300, faves: 30 })] }));
    expect(screen.getByText("Favorited automatically · 30 favorites in 300 views")).toBeTruthy();
  });

  it("opens both pictures larger and closes them", () => {
    show(row(12, "would_favorite", { images: ["/thumb/12"], matches: [e621("7")] }));
    fireEvent.click(button("Show the pictures of message 12 larger"));
    const viewer = screen.getByRole("dialog", { name: "Both pictures, larger" });
    expect(within(viewer).getByRole("img", { name: "Your image, larger" }).getAttribute("src")).toBe("/full/12");
    expect(within(viewer).getByRole("img", { name: "e621 post 7, larger" }).getAttribute("src")).toBe("/e621/7?size=large");
    fireEvent.click(within(viewer).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("stays on the card after Wrong match in the viewer, and shows the versions once the card has it", async () => {
    vi.stubGlobal("fetch", vi.fn(async (url: string) => String(url).includes("/api/versions")
      ? new Response(JSON.stringify({ posts: ["7", "8"] }), { status: 200 })
      : new Response("not here", { status: 404 })));
    const onWrong = vi.fn<(message: number, post: string, site: Match["site"], wrong: boolean) => void>();
    const onPickVersion = vi.fn<(message: number, post: string) => void>();
    const card = row(12, "would_favorite", { images: ["/thumb/12"], matches: [e621("7")] });
    const onChoose = vi.fn<OnChoose>();
    const { rerender } = render(<Sheet row={card} onChoose={onChoose} onWrong={onWrong} onPickVersion={onPickVersion} />);
    fireEvent.click(button("Show the pictures of message 12 larger"));
    const viewer = screen.getByRole("dialog", { name: "Both pictures, larger" });
    const wrong = within(viewer).getByRole("button", { name: "Wrong match" });
    expect(wrong.hasAttribute("data-next")).toBe(false);
    fireEvent.click(wrong);
    expect(onWrong).toHaveBeenCalledWith(12, "7", undefined, true);
    // the program's answer: the match is wrong now
    rerender(<Sheet row={{ ...card, matches: [e621("7", { wrong: true })] }} onChoose={onChoose} onWrong={onWrong} onPickVersion={onPickVersion} />);
    expect(await screen.findByRole("dialog", { name: "Other versions of e621 #7" })).toBeTruthy();
    expect(screen.getAllByRole("dialog")).toHaveLength(2);  // the viewer is still open under it
  });

  it("plays a saved video in the viewer, or says a deleted one only kept a still", () => {
    show(row(13, "no_match", { source: "video", images: ["/thumb/13"] }));
    fireEvent.click(button("Show the pictures of message 13 larger"));
    expect(screen.getByLabelText("Your video").getAttribute("src")).toBe("/video/13");
    cleanup();
    show(row(13, "no_match", { source: "gif", images: ["/thumb/13"], deleted: true }));
    fireEvent.click(button("Show the pictures of message 13 larger"));
    expect(screen.getByRole("img", { name: "A still of your video, larger" })).toBeTruthy();
    expect(screen.getByText("Video deleted from Telegram: only this still was kept")).toBeTruthy();
  });
});

describe("sameProps", () => {
  const onChoose = vi.fn<OnChoose>();
  const card = row(1);

  it("draws a card again only when what it shows changed", () => {
    const before = { row: card, onChoose, alsoIn: [{ message: 2, note: "same file" as const }] };
    expect(sameProps(before, { ...before, alsoIn: [{ message: 2, note: "same file" }] })).toBe(true);
    expect(sameProps(before, { ...before, alsoIn: [{ message: 2, note: "looks alike" }] })).toBe(false);
    expect(sameProps(before, { ...before, alsoIn: [] })).toBe(false);
    expect(sameProps(before, { ...before, row: { ...card } })).toBe(false);
    expect(sameProps(before, { ...before, leftOut: true })).toBe(false);
  });
});

describe("likes on Bluesky posts", () => {
  const tweet = (url: string, like?: { count: number; liked: boolean }) =>
    row(60, "twitter", { tweets: [{ url, via: "fluffle", score: 0.9, trusted: true, thumb: null, like }] });
  const bsky = "https://bsky.app/profile/artist.bsky.social/post/abc";

  it("shows the count and asks to like the post of the card", () => {
    const onLike = vi.fn<(message: number, url: string, liked: boolean) => void>();
    show(tweet(bsky, { count: 1200, liked: false }), { onLike });
    fireEvent.click(button(`Like · ${(1200).toLocaleString()}`));
    expect(onLike).toHaveBeenCalledWith(60, bsky, true);
  });

  it("offers to take the like back once liked", () => {
    const onLike = vi.fn<(message: number, url: string, liked: boolean) => void>();
    show(tweet(bsky, { count: 3, liked: true }), { onLike });
    fireEvent.click(button(/^Liked · 3$/));
    expect(onLike).toHaveBeenCalledWith(60, bsky, false);
  });

  it("offers the like of a tweet too, without a count before it is known", () => {
    const onLike = vi.fn<(message: number, url: string, liked: boolean) => void>();
    show(tweet("https://x.com/artist/status/1"), { onLike });
    fireEvent.click(button(/^Like$/));
    expect(onLike).toHaveBeenCalledWith(60, "https://x.com/artist/status/1", true);
  });
});

describe("a card imported from likes", () => {
  it("has no Keep button and is named for the site it was liked on", () => {
    const liked = { ...row(-5, "no_match"), liked_on: "bluesky" as const };
    show(liked, { onKeep: vi.fn<(message: number, kept: boolean) => void>() });
    expect(screen.queryByRole("button", { name: /Never deletes this message/ })).toBeNull();
    expect(screen.getByText("Bluesky like")).toBeTruthy();
  });
});
