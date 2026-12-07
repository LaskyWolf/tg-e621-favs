import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Root from "./Root";
import { hub, json, serve, sent, state } from "./testing";

const chats = [{ id: "me" as const, name: "Saved Messages", kind: "saved" as const }, { id: -10, name: "Art", kind: "channel" as const }];

beforeEach(() => localStorage.clear());
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("Root", () => {
  it("says it connects, then that the program is away when it doesn't answer", async () => {
    serve({ "/api/hub": new Response("", { status: 500 }) });
    render(<Root />);
    expect(screen.getByRole("status").textContent).toBe("Connecting…");
    expect((await screen.findByRole("alert")).textContent).toContain("Can't reach the program");
  });

  it("shows the welcome screen until the setup is done", async () => {
    serve({ "/api/hub": json(hub({ step: "phone" })) });
    render(<Root />);
    expect(await screen.findByLabelText("Phone number, with the country code")).toBeTruthy();
  });

  it("opens the board of the active chat", async () => {
    serve({ "/api/hub": json(hub()), "/api/state": json(state()) });
    render(<Root />);
    expect(await screen.findByRole("button", { name: "Start check" })).toBeTruthy();
    expect(screen.getByRole("complementary", { name: "Chats" })).toBeTruthy();
  });

  it("remembers a closed rail for the next visit", async () => {
    serve({ "/api/hub": json(hub()), "/api/state": json(state()) });
    const { unmount } = render(<Root />);
    fireEvent.click(await screen.findByRole("button", { name: "Hide the chats" }));
    expect(localStorage.getItem("rail")).toBe("closed");
    unmount();
    render(<Root />);
    expect(await screen.findByRole("button", { name: "Show the chats" })).toBeTruthy();
  });

  it("switches chat, and says why when Telegram refuses", async () => {
    const fetch = serve({
      "/api/hub/activate": (init) =>
        (JSON.parse(String(init?.body)) as { id: number }).id === -10
          ? json(hub({ chats, active: -10 }))
          : new Response("No such chat", { status: 400 }),
      "/api/hub": json(hub({ chats })),
      "/api/state": json(state()),
    });
    render(<Root />);
    fireEvent.click(await screen.findByRole("button", { name: "Art" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Art" }).getAttribute("aria-current")).toBe("true"));
    expect(sent(fetch, "/api/hub/activate")).toEqual([{ id: -10 }]);
    fireEvent.click(screen.getByRole("button", { name: "Saved Messages" }));
    expect(await screen.findByText("No such chat")).toBeTruthy();
  });

  it("opens the chat choice from the board and leaves it on Cancel", async () => {
    serve({ "/api/hub/chats": json(chats), "/api/hub": json(hub({ chats })), "/api/state": json(state()) });
    render(<Root />);
    fireEvent.click(await screen.findByRole("button", { name: "Choose chats" }));
    expect(screen.getByRole("heading", { name: "Choose the chats to check" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(await screen.findByRole("button", { name: "Choose chats" })).toBeTruthy();
  });

  it("signs out only after asking", async () => {
    const fetch = serve({
      "/api/hub/logout": json(hub({ step: "phone", account: null })),
      "/api/hub": json(hub()),
      "/api/state": json(state()),
    });
    vi.spyOn(window, "confirm").mockReturnValueOnce(false).mockReturnValueOnce(true);
    render(<Root />);
    fireEvent.click(await screen.findByRole("button", { name: "Sign out (Ann)" }));
    expect(sent(fetch, "/api/hub/logout")).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "Sign out (Ann)" }));
    expect(await screen.findByLabelText("Phone number, with the country code")).toBeTruthy();
  });
});
