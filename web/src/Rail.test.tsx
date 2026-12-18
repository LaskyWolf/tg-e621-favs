import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ChatId, Hub } from "./api";
import Rail from "./Rail";
import { hub } from "./testing";

function show(open: boolean, error: string | null = null, extra: Partial<Hub> = {}) {
  const props = {
    onOpen: vi.fn<(open: boolean) => void>(), onActivate: vi.fn<(id: ChatId) => void>(),
    onChooseChats: vi.fn<() => void>(), onSignOut: vi.fn<() => void>(),
    onBluesky: vi.fn<() => void>(), onX: vi.fn<() => void>(), onFa: vi.fn<() => void>(),
    onImportLikes: vi.fn<(on: boolean) => void>(),
  };
  const chats = [{ id: "me" as const, name: "Saved Messages", kind: "saved" as const }, { id: -10, name: "Art", kind: "channel" as const }];
  render(<Rail hub={hub({ chats, active: -10, ...extra })} open={open} error={error} {...props} />);
  return props;
}

afterEach(cleanup);

describe("Rail", () => {
  it("keeps an icon per chat and per account when closed, each doing what its full button does", () => {
    const props = show(false, null, { bluesky: "ann.bsky.social", x: true });
    expect(screen.queryByRole("heading", { name: "Accounts" })).toBeNull();
    expect(document.querySelector('img[src="/api/hub/chat/-10/photo"]')).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Saved Messages" }));
    expect(props.onActivate).toHaveBeenCalledWith("me");
    fireEvent.click(screen.getByRole("button", { name: "Bluesky" }));
    fireEvent.click(screen.getByRole("button", { name: "Twitter" }));
    fireEvent.click(screen.getByRole("button", { name: "Fur Affinity" }));
    fireEvent.click(screen.getByRole("button", { name: "Choose chats" }));
    expect([props.onBluesky, props.onX, props.onFa, props.onChooseChats].map((f) => f.mock.calls.length)).toEqual([1, 1, 1, 1]);
    fireEvent.error(document.querySelector("img.chat-icon")!);
    expect(screen.getByRole("button", { name: "Art" }).textContent).toBe("A");  // no picture: its first letter
  });

  it("lists the chats, marks the active one and switches to another", () => {
    const { onActivate } = show(true);
    expect(screen.getByRole("button", { name: "Art" }).getAttribute("aria-current")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Art" }));
    expect(onActivate).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Saved Messages" }));
    expect(onActivate).toHaveBeenCalledWith("me");
  });

  it("opens the chat choice, signs out, and shows a failed switch", () => {
    const { onChooseChats, onSignOut } = show(true, "Telegram said no");
    fireEvent.click(screen.getByRole("button", { name: "Choose chats" }));
    fireEvent.click(screen.getByRole("button", { name: "Sign out (Ann)" }));
    expect(onChooseChats).toHaveBeenCalled();
    expect(onSignOut).toHaveBeenCalled();
    expect(screen.getByRole("alert").textContent).toBe("Telegram said no");
  });

  it("leaves the likes out of Start check until you tick the box", () => {
    const { onImportLikes } = show(true);
    const box = screen.getByRole("checkbox", { name: /Start check reads my likes/ });
    expect((box as HTMLInputElement).checked).toBe(false);
    fireEvent.click(box);
    expect(onImportLikes).toHaveBeenCalledWith(true);
    cleanup();
    show(true, null, { import_likes: true });
    expect((screen.getByRole("checkbox", { name: /Start check reads my likes/ }) as HTMLInputElement).checked).toBe(true);
  });

  it("shows which accounts are connected and opens their connection", () => {
    const { onBluesky, onX, onFa } = show(true, null, { bluesky: "fox.bsky.social", x: true, fa: true });
    fireEvent.click(screen.getByRole("button", { name: /^Fur Affinity.*Signed in$/ }));
    expect(onFa).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /^Bluesky.*@fox\.bsky\.social$/ }));
    fireEvent.click(screen.getByRole("button", { name: /^Twitter.*Signed in$/ }));
    expect(onBluesky).toHaveBeenCalled();
    expect(onX).toHaveBeenCalled();
  });

  it("offers to connect accounts that are not", () => {
    show(true);
    expect(screen.getByRole("button", { name: /^Bluesky.*Connect$/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^Twitter.*Sign in$/ })).toBeTruthy();
  });

  it("shows no names or sign-out when closed, and its toggle opens it", () => {
    const { onOpen } = show(false);
    expect(screen.queryByRole("button", { name: /Sign out/ })).toBeNull();
    const toggle = screen.getByRole("button", { name: "Show the chats" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(toggle);
    expect(onOpen).toHaveBeenCalledWith(true);
  });
});
