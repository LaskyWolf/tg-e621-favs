import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Choice, Match } from "./api";
import Sheet from "./Sheet";
import { json, row, serve, sent, state } from "./testing";
import Viewer from "./Viewer";

type OnChoose = (message: number, post: string, site: Match["site"], action: Choice) => void;

const match: Match = { post: "7", via: "fluffle", score: 0.95, trusted: true };
const images = () => screen.getAllByRole("img") as HTMLImageElement[];
const zooms = () => images().map((image) => image.style.getPropertyValue("--zoom"));

function show(props: Partial<Parameters<typeof Viewer>[0]> = {}) {
  const onClose = vi.fn<() => void>();
  render(<Viewer mine="/thumb/1" match={match} matches={[match]} message={1} onClose={onClose} {...props} />);
  return { onClose, dialog: screen.getByRole("dialog", { name: "Both pictures, larger" }) };
}

beforeEach(() => {
  // A 200 × 100 frame around each picture, so the zoom's origin can be read.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(
    { left: 0, top: 0, width: 200, height: 100, right: 200, bottom: 100, x: 0, y: 0, toJSON: () => ({}) },
  );
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("Viewer", () => {
  it("zooms both pictures on the spot double-clicked, follows the pointer, and zooms back out", () => {
    show();
    fireEvent.doubleClick(images()[0], { clientX: 50, clientY: 25 });
    expect(zooms()).toEqual(["3", "3"]);
    expect(images().map((image) => image.style.transformOrigin)).toEqual(["25% 25%", "25% 25%"]);
    fireEvent.mouseMove(images()[1], { clientX: 100, clientY: 50 });
    expect(images()[0].style.transformOrigin).toBe("50% 50%");
    fireEvent.doubleClick(images()[1], { clientX: 0, clientY: 0 });
    expect(zooms()).toEqual(["", ""]);
  });

  it("ignores a double-click beside the pictures and a move while not zoomed", () => {
    const { dialog } = show();
    fireEvent.doubleClick(dialog);
    fireEvent.mouseMove(images()[0], { clientX: 100, clientY: 50 });
    expect(zooms()).toEqual(["", ""]);
    expect(images()[0].style.transformOrigin).toBe("");
  });

  it("zooms with a pinch or Ctrl + wheel, and leaves a plain wheel to scroll", () => {
    show();
    expect(fireEvent.wheel(images()[0], { deltaY: -200 })).toBe(true);
    expect(zooms()).toEqual(["", ""]);
    expect(fireEvent.wheel(images()[0], { deltaY: -200, ctrlKey: true })).toBe(false);
    expect(Number(zooms()[1])).toBeCloseTo(Math.E);
    fireEvent.wheel(images()[0], { deltaY: -2000, ctrlKey: true });
    expect(zooms()).toEqual(["8", "8"]);
  });

  it("closes with its button or a click on the backdrop", () => {
    const { onClose, dialog } = show();
    fireEvent.click(images()[0]);
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(dialog);
    expect(onClose).toHaveBeenCalledTimes(1);
    cleanup();
    const again = show();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(again.onClose).toHaveBeenCalledTimes(1);
  });

  it("shows one picture alone, and says where the match's picture came from", () => {
    show({ mine: undefined, match: { ...match, site: "furaffinity", thumb: "https://content.fluffle.xyz/abc.jpg" } });
    expect(images()).toHaveLength(1);
    expect(images()[0].getAttribute("src")).toBe("/fluffle/abc.jpg");
    expect(screen.getByText("From Fur Affinity #7 · Fluffle preview, open the post for the full size")).toBeTruthy();
  });

  it("shows the large size of your picture", () => {
    show({ mine: "/picture?name=small", match: undefined });
    expect(images()[0].getAttribute("src")).toBe("/picture?name=large");
  });

  it("asks Telegram to show the message, and says when it can't", async () => {
    const fetch = serve({ "/api/show-in-telegram": json(state()) });
    show();
    fireEvent.click(screen.getByRole("button", { name: "Show in Telegram" }));
    expect(screen.getByRole("status").textContent).toBe("Sending…");
    expect((await screen.findByText(/Open the chat in Telegram/)).getAttribute("role")).toBe("status");
    expect(sent(fetch, "/api/show-in-telegram")).toEqual([{ message: 1 }]);
    serve({ "/api/show-in-telegram": new Response("Telegram is away", { status: 502 }) });
    fireEvent.click(screen.getByRole("button", { name: "Show in Telegram" }));
    expect(await screen.findByText("Telegram is away")).toBeTruthy();
  });

  it("says when a video doesn't arrive or can't play", () => {
    vi.useFakeTimers();
    show({ video: 1 });
    const video = screen.getByLabelText("Your video");
    expect(video.getAttribute("poster")).toBe("/full/1");
    act(() => vi.advanceTimersByTime(30_000));
    expect(screen.getByRole("alert").textContent).toContain("Telegram hasn't sent the video yet");
    fireEvent.playing(video);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("Your video · from Telegram")).toBeTruthy();
    fireEvent.error(video);
    expect(screen.getByRole("alert").textContent).toContain("The video can't be played");
  });

  it("plays the e621 post's video beside yours, starting both over once it is ready", async () => {
    const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
    serve({ "/e621/7/moving": json({ video: { url: "https://static1.e621.net/v.mp4" } }) });
    show({ video: 1 });
    const found = await screen.findByLabelText("e621 post 7, playing");
    expect(found.getAttribute("src")).toBe("https://static1.e621.net/v.mp4");
    fireEvent.canPlay(screen.getByLabelText("Your video"));
    expect(play).toHaveBeenCalledTimes(1); // yours doesn't wait
    fireEvent.canPlay(found);
    expect(play).toHaveBeenCalledTimes(3); // both start over together
    fireEvent.ended(found);
    expect(play).toHaveBeenCalledTimes(3); // it waits for yours
    fireEvent.ended(screen.getByLabelText("Your video"));
    expect(play).toHaveBeenCalledTimes(5);
  });

  it("keeps waiting no longer once the video has started", () => {
    vi.useFakeTimers();
    show({ video: 1 });
    fireEvent.playing(screen.getByLabelText("Your video"));
    act(() => vi.advanceTimersByTime(60_000));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("moves to the card before or after with the arrow keys", () => {
    const pic = (message: number) => row(message, "no_match", { images: [`/thumb/${message}`] });
    render(
      <>
        <Sheet row={pic(1)} onChoose={vi.fn<OnChoose>()} />
        <Sheet row={row(2)} onChoose={vi.fn<OnChoose>()} />
        <Sheet row={pic(3)} onChoose={vi.fn<OnChoose>()} />
      </>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Show the pictures of message 1 larger" }));
    const viewerImage = () => within(screen.getByRole("dialog")).getByRole("img").getAttribute("src");
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "ArrowLeft" });
    expect(viewerImage()).toBe("/full/1");
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Enter" });
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "ArrowRight" });
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    expect(viewerImage()).toBe("/full/3");
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "ArrowLeft" });
    expect(viewerImage()).toBe("/full/1");
  });

  it("shows the message's text and links under the pictures, and nothing for a message without text", async () => {
    serve({ "/text/1": json({ text: "by an artist 🦊", links: ["https://x.com/a/status/1"] }), "/text/2": json({ text: "", links: [] }) });
    show();
    const text = await screen.findByRole("region", { name: "The message's text" });
    expect(within(text).getByText("by an artist 🦊")).toBeTruthy();
    const link = within(text).getByRole("link", { name: "https://x.com/a/status/1" }) as HTMLAnchorElement;
    expect([link.href, link.target]).toEqual(["https://x.com/a/status/1", "_blank"]);
    cleanup();
    const fetch = serve({ "/text/2": json({ text: "", links: [] }) });
    show({ message: 2 });
    await act(async () => {
      await Promise.resolve();
    });
    expect(fetch).toHaveBeenCalledWith("/text/2");
    expect(screen.queryByRole("region", { name: "The message's text" })).toBeNull();
  });

  it("says when Telegram does not send the text", async () => {
    serve({ "/text/1": new Response("Telegram didn't send the message's text. Try again later.", { status: 503 }) });
    show();
    expect(await screen.findByText("Telegram didn't send the message's text. Try again later.")).toBeTruthy();
  });

  it("moves to the card before or after with the side buttons, shown only where there is a card", () => {
    const pic = (message: number) => row(message, "no_match", { images: [`/thumb/${message}`] });
    render(
      <>
        <Sheet row={pic(1)} onChoose={vi.fn<OnChoose>()} />
        <Sheet row={pic(2)} onChoose={vi.fn<OnChoose>()} />
      </>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Show the pictures of message 1 larger" }));
    const viewer = () => within(screen.getByRole("dialog"));
    expect(viewer().queryByRole("button", { name: "Previous card" })).toBeNull();
    fireEvent.click(viewer().getByRole("button", { name: "Next card" }));
    expect(viewer().getByRole("img").getAttribute("src")).toBe("/full/2");
    expect(viewer().queryByRole("button", { name: "Next card" })).toBeNull();
    fireEvent.click(viewer().getByRole("button", { name: "Previous card" }));
    expect(viewer().getByRole("img").getAttribute("src")).toBe("/full/1");
  });

  it("starts fetching the next card's large pictures as soon as a viewer opens", () => {
    const fetched: string[] = [];
    vi.stubGlobal("Image", class {
      set src(src: string) {
        fetched.push(src);
      }
    });
    render(
      <>
        <Sheet row={row(1, "no_match", { images: ["/thumb/1"] })} onChoose={vi.fn<OnChoose>()} />
        <Sheet row={row(2, "would_favorite", { images: ["/thumb/2"], matches: [match] })}
               onChoose={vi.fn<OnChoose>()} />
      </>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Show the pictures of message 1 larger" }));
    expect(fetched).toEqual(["/full/2", "/e621/7?size=large"]);
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Next card" }));
    expect(fetched).toHaveLength(2);  // the last card has none after it
  });

  it("offers the card's choices, and opens the next card after a favorite or skip but not after an undo", () => {
    const e621 = (post: string, state: Match["state"]): Match => ({ ...match, post, state });
    const onChoose = vi.fn<OnChoose>();
    render(
      <>
        <Sheet row={row(1, "would_favorite", { images: ["/thumb/1"], matches: [e621("7", "would_favorite")] })}
               onChoose={onChoose} />
        <Sheet row={row(2, "favorited", { images: ["/thumb/2"], matches: [e621("8", "favorited")] })}
               onChoose={onChoose} />
        <Sheet row={row(3, "would_favorite", { images: ["/thumb/3"], matches: [e621("9", "would_favorite")] })}
               onChoose={onChoose} />
      </>,
    );
    const viewer = () => within(screen.getByRole("dialog"));
    const mine = () => viewer().getAllByRole("img")[0].getAttribute("src");
    fireEvent.click(screen.getByRole("button", { name: "Show the pictures of message 1 larger" }));
    fireEvent.click(viewer().getByRole("button", { name: "Add" }));
    expect(onChoose).toHaveBeenLastCalledWith(1, "7", undefined, "favorite");
    expect(mine()).toBe("/full/2");
    fireEvent.click(viewer().getByRole("button", { name: "More options" }));
    fireEvent.click(viewer().getByRole("button", { name: "Undo e621 favorite" }));
    expect(onChoose).toHaveBeenLastCalledWith(2, "8", undefined, "undo");
    expect(mine()).toBe("/full/2");
    fireEvent.click(viewer().getByRole("button", { name: "Next card" }));
    fireEvent.click(viewer().getByRole("button", { name: "Skip" }));
    expect(onChoose).toHaveBeenLastCalledWith(3, "9", undefined, "skip");
    // The last card has none after it, so its viewer stays open.
    expect(mine()).toBe("/full/3");
  });
});
