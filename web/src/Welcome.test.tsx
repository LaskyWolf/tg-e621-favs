import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import Welcome from "./Welcome";
import type { Hub } from "./api";

const hub = (over: Partial<Hub>): Hub => ({
  step: "keys", problem: null, account: null, chats: [], active: null, delete_after: false, delete_skipped: false, e621_user: null, ...over,
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function reply(body: unknown) {
  return vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(JSON.stringify(body), { status: 200 }));
}

describe("Welcome", () => {
  it("asks for the keys first and sends them", async () => {
    const fetch = reply(hub({ step: "phone" }));
    const onHub = vi.fn<(hub: Hub) => void>();
    render(<Welcome hub={hub({})} onHub={onHub} />);
    fireEvent.change(screen.getByLabelText("api_id"), { target: { value: "123" } });
    fireEvent.change(screen.getByLabelText("api_hash"), { target: { value: "abc" } });
    fireEvent.change(screen.getByLabelText("Username"), { target: { value: "ann" } });
    fireEvent.change(screen.getByLabelText("API key"), { target: { value: "key" } });
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    await waitFor(() => expect(onHub).toHaveBeenCalled());
    expect(String(fetch.mock.calls[0][0])).toContain("/api/hub/keys");
    expect(JSON.parse(String(fetch.mock.calls[0][1]?.body)).saucenao_key).toBe("");
  });

  it("sends the optional SauceNAO key when given", async () => {
    const fetch = reply(hub({ step: "phone" }));
    const onHub = vi.fn<(hub: Hub) => void>();
    render(<Welcome hub={hub({})} onHub={onHub} />);
    fireEvent.change(screen.getByLabelText("api_id"), { target: { value: "123" } });
    fireEvent.change(screen.getByLabelText("api_hash"), { target: { value: "abc" } });
    fireEvent.change(screen.getByLabelText("Username"), { target: { value: "ann" } });
    fireEvent.change(screen.getByLabelText("API key"), { target: { value: "key" } });
    fireEvent.change(screen.getByLabelText("SauceNAO API key"), { target: { value: "sauce" } });
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    await waitFor(() => expect(onHub).toHaveBeenCalled());
    expect(JSON.parse(String(fetch.mock.calls[0][1]?.body)).saucenao_key).toBe("sauce");
  });

  it("shows a refusal as text and keeps the form", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response("That code is wrong.", { status: 400 }));
    render(<Welcome hub={hub({ step: "code" })} onHub={vi.fn<(hub: Hub) => void>()} />);
    fireEvent.change(screen.getByLabelText("Login code"), { target: { value: "000" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect((await screen.findByRole("alert")).textContent).toContain("That code is wrong.");
  });

  it("offers Try again when Telegram is unreachable", () => {
    render(<Welcome hub={hub({ problem: "Telegram could not be reached" })} onHub={vi.fn<(hub: Hub) => void>()} />);
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("lists chats, filters them and needs at least one", async () => {
    reply([
      { id: "me", name: "Saved Messages", kind: "saved" },
      { id: -10, name: "Art", kind: "channel" },
    ]);
    render(<Welcome hub={hub({ step: "chats", account: "Ann" })} onHub={vi.fn<(hub: Hub) => void>()} />);
    await screen.findByText("Art");
    fireEvent.change(screen.getByLabelText("Search your chats"), { target: { value: "art" } });
    expect(screen.queryByText("Saved Messages")).toBeNull();
    fireEvent.click(screen.getByLabelText(/Saved Messages|Art/));
    expect((screen.getByRole("button", { name: /Open/ }) as HTMLButtonElement).disabled).toBe(false);
  });
});
