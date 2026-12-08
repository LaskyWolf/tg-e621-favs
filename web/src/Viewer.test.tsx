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
    fireEvent.loadedData(video);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("Your video · from Telegram")).toBeTruthy();
    fireEvent.error(video);
    expect(screen.getByRole("alert").textContent).toContain("The video can't be played");
  });

  it("keeps waiting no longer once the video has started", () => {
    vi.useFakeTimers();
    show({ video: 1 });
    fireEvent.loadedData(screen.getByLabelText("Your video"));
    act(() => vi.advanceTimersByTime(60_000));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("moves to the card before or after with the arrow keys", () => {
    const pic = (message: number) => row(message, "no_match", { images: [`/thumb/${message}`] });
    render(
      <>
        <Sheet row={pic(1)} baseline={0} onChoose={vi.fn<OnChoose>()} />
        <Sheet row={row(2)} baseline={0} onChoose={vi.fn<OnChoose>()} />
        <Sheet row={pic(3)} baseline={0} onChoose={vi.fn<OnChoose>()} />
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
});
