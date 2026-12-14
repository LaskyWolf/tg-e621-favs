import { describe, expect, it, vi } from "vitest";
import { playOnce, Together } from "./Moving";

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
  // A 1×1 GIF that loops forever: header, screen with no colour table, NETSCAPE loop block, then two frames of
  // 50 ms and 0 ms.
  const frame = (delay: number) => [0x21, 0xf9, 4, 0, delay, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x4c, 1, 0];
  const gif = new Uint8Array([
    ...[0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 1, 0, 1, 0, 0, 0, 0],
    ...[0x21, 0xff, 11, ...[..."NETSCAPE2.0"].map((c) => c.charCodeAt(0)), 3, 1, 0, 0, 0],
    ...frame(5), ...frame(0), 0x3b,
  ]);

  it("adds up one round, counting a frame with no delay as 100 ms, and stops the GIF looping", () => {
    const { bytes, ms } = playOnce(gif);
    expect(ms).toBe(150);
    expect(String.fromCharCode(...bytes.subarray(16, 24))).toBe("XETSCAPE");
    expect(gif[16]).toBe(0x4e); // the original is left as it was
  });
});
