import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import Dropdown from "./Dropdown";

const options: ["a" | "b" | "c", string][] = [["a", "Alpha"], ["b", "Beta"], ["c", "Gamma"]];

function show() {
  const onChange = vi.fn<(value: string) => void>();
  render(<Dropdown label="Letter" value="a" options={options} onChange={onChange} />);
  return { onChange, button: screen.getByRole("button", { name: "Letter: Alpha" }) };
}

describe("Dropdown", () => {
  afterEach(cleanup);

  it("opens on click and picks an option", () => {
    const { onChange, button } = show();
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(screen.getByRole("option", { name: "Gamma" }));
    expect(onChange).toHaveBeenCalledWith("c");
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("moves with the arrow keys, picks with Enter and closes with Escape", () => {
    const { onChange, button } = show();
    fireEvent.keyDown(button, { key: "ArrowDown" });
    fireEvent.keyDown(button, { key: "ArrowDown" });
    fireEvent.keyDown(button, { key: "Enter" });
    expect(onChange).toHaveBeenCalledWith("b");
    fireEvent.keyDown(button, { key: "ArrowDown" });
    fireEvent.keyDown(button, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("closes when the pointer goes down elsewhere", () => {
    const { button } = show();
    fireEvent.click(button);
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("listbox")).toBeNull();
  });
});
