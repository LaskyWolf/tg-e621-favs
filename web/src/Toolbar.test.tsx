import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { State } from "./api";
import { json, serve, sent, state } from "./testing";
import Toolbar from "./Toolbar";

type Act = (action: () => Promise<State>) => void;

function show(board: State | null, { offline = false, workers = 4 } = {}) {
  const act = vi.fn<Act>((action) => void action());
  const onWorkers = vi.fn<(workers: number) => void>();
  render(<Toolbar state={board} offline={offline} workers={workers} onWorkers={onWorkers} act={act} />);
  return { act, onWorkers };
}
const button = (name: string | RegExp) => screen.getByRole("button", { name }) as HTMLButtonElement;
const lamps = () => [...document.querySelectorAll(".lamp")].map((lamp) => lamp.className);

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("Toolbar", () => {
  it("starts a check with the chosen workers, and offers Stop while one runs", () => {
    const fetch = serve({ "/api/": json(state()) });
    show(state(), { workers: 8 });
    fireEvent.click(button("Start check"));
    expect(sent(fetch, "/api/start")).toEqual([expect.objectContaining({ workers: 8, everything: true, misses: false })]);
    cleanup();
    show(state({ running: true }));
    fireEvent.click(button("Stop"));
    expect(sent(fetch, "/api/stop")).toEqual([{ auto: false }]);
  });

  it("can't start before the program answers or while it is away", () => {
    show(null);
    expect(button("Start check").disabled).toBe(true);
    cleanup();
    show(state(), { offline: true });
    expect(button("Start check").disabled).toBe(true);
  });

  it("changes the workers, but not during a check", () => {
    const { onWorkers } = show(state());
    fireEvent.change(screen.getByLabelText("Checks at one time"), { target: { value: "2" } });
    expect(onWorkers).toHaveBeenCalledWith(2);
    cleanup();
    show(state({ running: true }));
    expect((screen.getByLabelText("Checks at one time") as HTMLSelectElement).disabled).toBe(true);
  });

  it("counts the misses to check again and searches them", () => {
    const fetch = serve({ "/api/": json(state()) });
    show(state({}, { no_match: 1234 }));
    fireEvent.click(button(`Check again (${(1234).toLocaleString()})`));
    expect(sent(fetch, "/api/start")).toEqual([expect.objectContaining({ misses: true })]);
    cleanup();
    show(state());
    expect(button("Check again").disabled).toBe(true);
  });

  it("checks each source on its own: the chat, X and Bluesky", () => {
    const fetch = serve({ "/api/": json(state()) });
    show(state());
    fireEvent.click(button("Telegram"));
    fireEvent.click(button("Twitter"));
    fireEvent.click(button("Bluesky"));
    expect(sent(fetch, "/api/start")).toEqual([
      expect.objectContaining({ everything: false, misses: false }), expect.objectContaining({ likes: "x" }),
      expect.objectContaining({ likes: "bluesky" })]);
    cleanup();
    show(state({ running: true }));
    expect(button("Twitter").disabled).toBe(true);
    expect(button("Telegram").disabled).toBe(true);
  });

  it("deletes the finished messages only after asking", () => {
    const fetch = serve({ "/api/": json(state()) });
    const confirm = vi.spyOn(window, "confirm").mockReturnValueOnce(false).mockReturnValueOnce(true);
    show(state({ to_clear: 3 }));
    fireEvent.click(button("Delete finished messages from Telegram (3)"));
    expect(sent(fetch, "/api/start")).toEqual([]);
    fireEvent.click(button("Delete finished messages from Telegram (3)"));
    expect(confirm).toHaveBeenCalledTimes(2);
    expect(sent(fetch, "/api/start")).toEqual([expect.objectContaining({ clear: true })]);
  });

  it("hides the delete button when nothing is finished", () => {
    show(state());
    expect(screen.queryByRole("button", { name: /Delete finished/ })).toBeNull();
  });

  it("asks for the rule before auto-favoriting, prefilled with the one in use", () => {
    const fetch = serve({ "/api/": json(state()) });
    show(state({ auto_rule: { match: 0.925, score: 50, fa_ratio: 0.031, fa_views: 200 } }, { would_favorite: 7 }));
    fireEvent.click(button("Auto-favorites"));
    const dialog = screen.getByRole("dialog", { name: "Auto-favorites" });
    expect((within(dialog).getByLabelText("Closest match, at least (%)") as HTMLInputElement).value).toBe("92.5");
    expect((within(dialog).getByLabelText("Post score, at least") as HTMLInputElement).value).toBe("50");
    expect((within(dialog).getByLabelText("Favorites per view, at least (%)") as HTMLInputElement).value).toBe("3.1");
    expect((within(dialog).getByLabelText("Views, at least") as HTMLInputElement).value).toBe("200");
    fireEvent.change(within(dialog).getByLabelText("Closest match, at least (%)"), { target: { value: "97" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Auto-favorite 7 waiting" }));
    expect(sent(fetch, "/api/start")).toEqual([
      expect.objectContaining({ auto: true, rule: { match: 0.97, score: 50, fa_ratio: 0.031, fa_views: 200 } }),
    ]);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("closes the rule without starting on Cancel", () => {
    const fetch = serve({});
    show(state({}, { would_favorite: 1 }));
    fireEvent.click(button("Auto-favorites"));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("has nothing to auto-favorite when no match waits", () => {
    show(state());
    expect(button("Auto-favorites").disabled).toBe(true);
  });

  it("turns Auto-favorites into Nuke all review while Ctrl+Shift is held", () => {
    const fetch = serve({ "/api/": json(state()) });
    vi.spyOn(window, "confirm").mockReturnValue(true);
    show(state({}, { would_favorite: 5 }));
    fireEvent.keyDown(window, { key: "Shift", ctrlKey: true, shiftKey: true });
    fireEvent.click(button("Nuke all review"));
    expect(sent(fetch, "/api/start")).toEqual([expect.objectContaining({ nuke: true })]);
    fireEvent.keyUp(window, { key: "Shift", ctrlKey: true, shiftKey: false });
    expect(button("Auto-favorites")).toBeTruthy();
    fireEvent.keyDown(window, { key: "Shift", ctrlKey: true, shiftKey: true });
    fireEvent.blur(window);
    expect(button("Auto-favorites")).toBeTruthy();
  });

  it("nukes nothing when the question is declined", () => {
    const fetch = serve({});
    vi.spyOn(window, "confirm").mockReturnValue(false);
    show(state({}, { would_favorite: 5 }));
    fireEvent.keyDown(window, { key: "Control", ctrlKey: true, shiftKey: true });
    fireEvent.click(button("Nuke all review"));
    expect(fetch).not.toHaveBeenCalled();
  });

  it("stops the automatic favorites, naming a nuke", () => {
    const fetch = serve({ "/api/": json(state()) });
    show(state({ auto_running: true }));
    fireEvent.click(button("Stop auto-favoriting"));
    expect(sent(fetch, "/api/stop")).toEqual([{ auto: true }]);
    cleanup();
    show(state({ auto_running: true, nuking: true }));
    expect(button("Stop nuking")).toBeTruthy();
  });

  it("lights one lamp per running job and says what runs", () => {
    show(state({ running: true, job: "check", auto_running: true, nuking: true }));
    expect(lamps()).toEqual(["lamp lamp-check lamp-on", "lamp lamp-auto lamp-on lamp-nuke", "lamp lamp-again"]);
    expect(screen.getByText("Checking · 4 at once · Nuking review")).toBeTruthy();
    cleanup();
    show(state({ running: true, job: "recheck" }));
    expect(lamps()).toEqual(["lamp lamp-check", "lamp lamp-auto", "lamp lamp-again lamp-on"]);
    cleanup();
    show(null);
    expect(lamps()).toEqual(["lamp lamp-check", "lamp lamp-auto", "lamp lamp-again"]);
    expect(screen.getByText("Connecting…")).toBeTruthy();
  });
});
