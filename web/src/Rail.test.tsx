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
  };
  const chats = [{ id: "me" as const, name: "Saved Messages", kind: "saved" as const }, { id: -10, name: "Art", kind: "channel" as const }];
  render(<Rail hub={hub({ chats, active: -10, ...extra })} open={open} error={error} {...props} />);
  return props;
}

afterEach(cleanup);

describe("Rail", () => {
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

  it("shows which accounts are connected and opens their connection", () => {
    const { onBluesky, onX, onFa } = show(true, null, { bluesky: "fox.bsky.social", x: true, fa: true });
    fireEvent.click(screen.getByRole("button", { name: /^Fur Affinity.*Signed in$/ }));
    expect(onFa).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /^Bluesky.*@fox\.bsky\.social$/ }));
    fireEvent.click(screen.getByRole("button", { name: /^X.*Signed in$/ }));
    expect(onBluesky).toHaveBeenCalled();
    expect(onX).toHaveBeenCalled();
  });

  it("offers to connect accounts that are not", () => {
    show(true);
    expect(screen.getByRole("button", { name: /^Bluesky.*Connect$/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^X.*Sign in$/ })).toBeTruthy();
  });

  it("keeps only its toggle when closed", () => {
    const { onOpen } = show(false);
    expect(screen.queryByRole("button", { name: "Art" })).toBeNull();
    const toggle = screen.getByRole("button", { name: "Show the chats" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(toggle);
    expect(onOpen).toHaveBeenCalledWith(true);
  });
});
