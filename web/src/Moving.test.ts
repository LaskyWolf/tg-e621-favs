import { describe, expect, it, vi } from "vitest";
import { playOnce, Together } from "./Moving";
import { loopingGif } from "./testing";

describe("Together", () => {
  it("starts each as it can play, starts all over when a later one is ready, and again once all are done", () => {
    const together = new Together();
    const yours = vi.fn<() => void>();
    const found = vi.fn<() => void>();
    together.join("yours", yours);
    together.ready("yours");
    expect(yours).toHaveBeenCalledTimes(1); // it doesn't wait for the e621 side
    together.join("found", found);
    together.ready("found");
    expect([yours.mock.calls.length, found.mock.calls.length]).toEqual([2, 1]);
    together.ready("yours"); // said again after its restart
    expect(yours).toHaveBeenCalledTimes(2);
    together.finished("found"); // the shorter one waits
    expect(yours).toHaveBeenCalledTimes(2);
    together.finished("yours");
    expect([yours.mock.calls.length, found.mock.calls.length]).toEqual([3, 2]);
  });

  it("pauses and resumes the others that are still playing their round", () => {
    const together = new Together();
    const held = vi.fn<(paused: boolean) => void>();
    const waiting = vi.fn<(paused: boolean) => void>();
    together.join("yours", vi.fn<() => void>());
    together.join("found", vi.fn<() => void>(), held);
    together.join("third", vi.fn<() => void>(), waiting);
    for (const key of ["yours", "found", "third"]) together.ready(key);
    together.finished("third"); // done with its round: it waits on its last frame
    together.hold("yours", true);
    together.hold("yours", false);
    expect(held.mock.calls).toEqual([[true], [false]]);
    expect(waiting).not.toHaveBeenCalled();
  });

  it("doesn't start one still loading when the other leaves", () => {
    const together = new Together();
    const yours = vi.fn<() => void>();
    together.join("yours", yours);
    together.join("found", vi.fn<() => void>());
    together.leave("found");
    expect(yours).not.toHaveBeenCalled();
    together.ready("yours");
    expect(yours).toHaveBeenCalledTimes(1);
  });

  it("lets the waiting one start over when the other fails", () => {
    const together = new Together();
    const yours = vi.fn<() => void>();
    together.join("yours", yours);
    together.join("found", vi.fn<() => void>());
    together.ready("yours");
    together.ready("found");
    together.finished("yours");
    expect(yours).toHaveBeenCalledTimes(2); // alone at first, then with the other
    together.leave("found");
    expect(yours).toHaveBeenCalledTimes(3);
    together.finished("yours");
    expect(yours).toHaveBeenCalledTimes(4); // alone, it loops
  });
});

describe("playOnce", () => {
  it("adds up one round, counting a frame with no delay as 100 ms, and stops the GIF looping", () => {
    const gif = loopingGif();
    const { bytes, ms } = playOnce(gif);
    expect(ms).toBe(150);
    expect(String.fromCharCode(...bytes.subarray(16, 24))).toBe("XETSCAPE");
    expect(gif[16]).toBe(0x4e); // the original is left as it was
  });
});
