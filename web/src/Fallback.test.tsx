import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Fallback, picturesOf } from "./Pictures";

const show = (srcs: string[]) =>
  render(<Fallback pics={srcs.map((src) => ({ src, from: "Telegram" }))} alt="pic" wrap={(image) => image} />);
const failImage = () => fireEvent.error(screen.getByRole("img"));

describe("Fallback", () => {
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("asks for a failed picture once more before trying the next", () => {
    vi.useFakeTimers();
    show(["/thumb/1", "/e621/2?size=large"]);
    failImage();
    act(() => vi.advanceTimersByTime(3000));
    expect(screen.getByRole("img").getAttribute("src")).toBe("/thumb/1?retry=1");
    failImage();
    expect(screen.getByRole("img").getAttribute("src")).toBe("/e621/2?size=large");
    failImage();
    act(() => vi.advanceTimersByTime(3000));
    expect(screen.getByRole("img").getAttribute("src")).toBe("/e621/2?size=large&retry=1");
  });

  it("keeps the picture behind a spinner until it has loaded", () => {
    show(["/thumb/1"]);
    const frame = () => screen.getByRole("img").parentElement!;
    expect(frame().className).toContain("pic-loading");
    fireEvent.load(screen.getByRole("img"));
    expect(frame().className).not.toContain("pic-loading");
  });

  it("says why when no picture loads", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response("Deleted from e621", { status: 404 })));
    vi.useFakeTimers();
    show(["/e621/2"]);
    failImage();
    act(() => vi.advanceTimersByTime(3000));
    failImage();
    vi.useRealTimers();
    expect(await screen.findByText("Deleted from e621")).toBeTruthy();
  });
});

describe("picturesOf", () => {
  const fa = { post: "70", via: "fluffle", score: 0.9, trusted: true, site: "furaffinity" } as const;
  const e621 = { post: "8", via: "fluffle", score: 0.9, trusted: true } as const;

  it("tries Fluffle's preview of a Fur Affinity post through the program, then the post, then its e621 twin", () => {
    const pics = picturesOf({ ...fa, thumb: "https://content.fluffle.xyz/a/b.jpg" }, [fa, e621], true);
    expect(pics.map((pic) => pic.src)).toEqual(["/fluffle/a/b.jpg", "/fa/70", "/e621/8?size=large"]);
  });

  it("keeps a thumbnail from elsewhere as it is, and has no twin without an e621 match", () => {
    expect(picturesOf({ ...fa, thumb: "https://example.org/t.jpg" }, [fa]).map((pic) => pic.src))
      .toEqual(["https://example.org/t.jpg", "/fa/70"]);
  });
});

describe("a missing picture", () => {
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("says only that it is unavailable when the reason can't be read", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => {
      throw new TypeError("offline");
    }));
    vi.useFakeTimers();
    show(["/thumb/1"]);
    failImage();
    act(() => vi.advanceTimersByTime(3000));
    failImage();
    vi.useRealTimers();
    expect(await screen.findByText("Image unavailable")).toBeTruthy();
  });
});
