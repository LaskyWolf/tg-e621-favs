import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Fallback } from "./Pictures";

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
