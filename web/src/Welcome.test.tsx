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
    fireEvent.click(screen.getByRole("button", { name: "Skip for now" }));
    await screen.findByText("Art");
    fireEvent.change(screen.getByLabelText("Search your chats"), { target: { value: "art" } });
    expect(screen.queryByText("Saved Messages")).toBeNull();
    fireEvent.click(screen.getByLabelText(/Saved Messages|Art/));
    expect((screen.getByRole("button", { name: /Open/ }) as HTMLButtonElement).disabled).toBe(false);
  });
});

describe("Welcome sign-in", () => {
  const sentTo = (fetch: ReturnType<typeof reply>) =>
    fetch.mock.calls.map(([url, init]) => [String(url), JSON.parse(String(init?.body))]);

  it("sends the phone number", async () => {
    const fetch = reply(hub({ step: "code" }));
    const onHub = vi.fn<(hub: Hub) => void>();
    render(<Welcome hub={hub({ step: "phone" })} onHub={onHub} />);
    fireEvent.change(screen.getByLabelText("Country"), { target: { value: "IT" } });
    fireEvent.change(screen.getByLabelText("Phone number"), { target: { value: "3713456255" } });
    expect((screen.getByLabelText("Phone number") as HTMLInputElement).value).toBe("371 345 6255");
    fireEvent.click(screen.getByRole("button", { name: "Send the code" }));
    await waitFor(() => expect(onHub).toHaveBeenCalledWith(hub({ step: "code" })));
    expect(sentTo(fetch)).toEqual([["/api/hub/phone", { phone: "+393713456255" }]]);
  });

  it("picks the country from a pasted number with its code", () => {
    render(<Welcome hub={hub({ step: "phone" })} onHub={vi.fn<(hub: Hub) => void>()} />);
    fireEvent.change(screen.getByLabelText("Phone number"), { target: { value: "+44 7400 123456" } });
    expect((screen.getByLabelText("Country") as HTMLSelectElement).value).toBe("GB");
    expect((screen.getByLabelText("Phone number") as HTMLInputElement).value).toBe("7400 123456");
  });

  it("goes back to the phone number from the code", async () => {
    const fetch = reply(hub({ step: "phone" }));
    const onHub = vi.fn<(hub: Hub) => void>();
    render(<Welcome hub={hub({ step: "code" })} onHub={onHub} />);
    fireEvent.click(screen.getByRole("button", { name: "Use another number" }));
    await waitFor(() => expect(onHub).toHaveBeenCalled());
    expect(sentTo(fetch)).toEqual([["/api/hub/restart", {}]]);
  });

  it("says where the code went and asks for it another way", async () => {
    const fetch = reply(hub({ step: "code", code_sent_by: "Telegram is calling +39 333.", code_other_way: false }));
    const onHub = vi.fn<(hub: Hub) => void>();
    render(<Welcome hub={hub({ step: "code", code_sent_by: "Telegram sent the code by SMS to +39 333.", code_other_way: true })}
                    onHub={onHub} />);
    expect(screen.getByText("Telegram sent the code by SMS to +39 333.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Send it another way" }));
    await waitFor(() => expect(onHub).toHaveBeenCalled());
    expect(sentTo(fetch)).toEqual([["/api/hub/code-again", {}]]);
  });

  it("switches to a QR code and asks until the phone has scanned it", async () => {
    const fetch = reply(hub({ step: "qr", qr: "<svg></svg>" }));
    const onHub = vi.fn<(hub: Hub) => void>();
    const { rerender } = render(<Welcome hub={hub({ step: "phone" })} onHub={onHub} />);
    fireEvent.click(screen.getByRole("button", { name: "Use a QR code instead" }));
    await waitFor(() => expect(onHub).toHaveBeenCalledWith(hub({ step: "qr", qr: "<svg></svg>" })));
    expect(sentTo(fetch)).toEqual([["/api/hub/qr", {}]]);

    vi.useFakeTimers();
    rerender(<Welcome hub={hub({ step: "qr", qr: "<svg></svg>" })} onHub={onHub} />);
    expect(screen.getByRole("img", { name: "QR code to sign in to Telegram" })).toBeTruthy();
    fetch.mockResolvedValue(new Response(JSON.stringify(hub({ step: "chats", account: "Ann" })), { status: 200 }));
    await vi.advanceTimersByTimeAsync(2000);
    vi.useRealTimers();
    expect(onHub).toHaveBeenLastCalledWith(hub({ step: "chats", account: "Ann" }));
    expect(String(fetch.mock.calls.at(-1)?.[0])).toBe("/api/hub");
  });

  it("sends the two-step password", async () => {
    const fetch = reply(hub({ step: "chats" }));
    const onHub = vi.fn<(hub: Hub) => void>();
    render(<Welcome hub={hub({ step: "password" })} onHub={onHub} />);
    fireEvent.change(screen.getByLabelText("Password"), { target: { value: "secret" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    await waitFor(() => expect(onHub).toHaveBeenCalled());
    expect(sentTo(fetch)).toEqual([["/api/hub/password", { password: "secret" }]]);
  });

  it("tries Telegram again", async () => {
    const fetch = reply(hub({ step: "chats" }));
    const onHub = vi.fn<(hub: Hub) => void>();
    render(<Welcome hub={hub({ problem: "Telegram could not be reached" })} onHub={onHub} />);
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(onHub).toHaveBeenCalled());
    expect(String(fetch.mock.calls[0][0])).toBe("/api/hub/retry");
  });

  it("marks the steps done so far", () => {
    render(<Welcome hub={hub({ step: "code" })} onHub={vi.fn<(hub: Hub) => void>()} />);
    const steps = screen.getByRole("list", { name: "Setup steps" }).querySelectorAll("li");
    expect([...steps].map((step) => [step.className, step.getAttribute("aria-current")]))
      .toEqual([["done", null], ["", "step"], ["", null]]);
  });
});

describe("the likes step", () => {
  it("lists the accounts before the chats the first time, and can be skipped", () => {
    render(<Welcome hub={hub({ step: "chats" })} onHub={vi.fn<(hub: Hub) => void>()} />);
    expect(screen.getByRole("heading", { name: "Your accounts" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Skip for now" }));
    expect(screen.queryByRole("heading", { name: "Your accounts" })).toBeNull();
  });

  it("is left out when the chats are reopened later", () => {
    render(<Welcome hub={hub({ step: "ready" })} onHub={vi.fn<(hub: Hub) => void>()} onClose={vi.fn<() => void>()} />);
    expect(screen.queryByRole("heading", { name: "Your accounts" })).toBeNull();
  });

  it("opens X's window from its button and shows what is connected", async () => {
    const fetch = reply(hub({ step: "chats", x: true }));
    const onHub = vi.fn<(hub: Hub) => void>();
    render(<Welcome hub={hub({ step: "chats", bluesky: "fox.bsky.social" })} onHub={onHub} />);
    expect(screen.getByText("@fox.bsky.social")).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Sign in" })[0]);
    await waitFor(() => expect(onHub).toHaveBeenCalled());
    expect(String(fetch.mock.calls[0][0])).toBe("/api/hub/x");
  });
});

describe("ChatPicker", () => {
  const chats = [{ id: "me", name: "Saved Messages", kind: "saved" }, { id: -10, name: "Art", kind: "group" }];
  function routes(choose: Response) {
    return vi.spyOn(globalThis, "fetch").mockImplementation(async (input) =>
      String(input) === "/api/hub/chats" ? new Response(JSON.stringify(chats)) : choose.clone());
  }

  it("opens the chosen chats with the delete options", async () => {
    const fetch = routes(new Response(JSON.stringify(hub({ step: "ready" }))));
    const onHub = vi.fn<(hub: Hub) => void>();
    render(<Welcome hub={hub({ step: "chats" })} onHub={onHub} />);
    fireEvent.click(screen.getByRole("button", { name: "Skip for now" }));
    fireEvent.click(await screen.findByLabelText(/Art/));
    const skipped = screen.getByLabelText(/Also delete it when I skip/) as HTMLInputElement;
    expect(skipped.disabled).toBe(true);
    fireEvent.click(screen.getByLabelText(/Delete a message from Telegram after I favorite/));
    fireEvent.click(skipped);
    fireEvent.click(screen.getByRole("button", { name: "Open 2 chats" }));
    await waitFor(() => expect(onHub).toHaveBeenCalledWith(hub({ step: "ready" })));
    const choose = fetch.mock.calls.find(([url]) => String(url) === "/api/hub/choose");
    expect(JSON.parse(String(choose?.[1]?.body))).toEqual({ ids: ["me", -10], delete_after: true, delete_skipped: true });
  });

  it("starts from the chats already chosen, and can't open none", async () => {
    routes(new Response("{}"));
    render(<Welcome hub={hub({ step: "ready", chats: [{ id: -10, name: "Art", kind: "group" }] })}
                    onHub={vi.fn<(hub: Hub) => void>()} onClose={vi.fn<() => void>()} />);
    expect(screen.getByRole("status").textContent).toBe("Loading your chats…");
    fireEvent.click(await screen.findByLabelText(/Art/));
    expect((screen.getByRole("button", { name: "Open the board" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("says why the chats could not be opened or listed", async () => {
    routes(new Response("Telegram said no", { status: 400 }));
    render(<Welcome hub={hub({ step: "chats" })} onHub={vi.fn<(hub: Hub) => void>()} />);
    fireEvent.click(screen.getByRole("button", { name: "Skip for now" }));
    await screen.findByText("Art");
    fireEvent.click(screen.getByRole("button", { name: "Open the board" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Telegram said no");
    cleanup();
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response("Not signed in", { status: 401 }));
    render(<Welcome hub={hub({ step: "chats" })} onHub={vi.fn<(hub: Hub) => void>()} />);
    fireEvent.click(screen.getByRole("button", { name: "Skip for now" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Not signed in");
    expect(screen.queryByRole("status")).toBeNull();
  });
});
