import { describe, expect, it } from "vitest";
import { matchShortcut, panelShortcut } from "./shortcuts";

const key = (code: string, mods: Partial<KeyboardEvent> = { ctrlKey: true, shiftKey: true }) =>
  ({ code, key: "", altKey: false, metaKey: false, ctrlKey: false, shiftKey: false, ...mods }) as KeyboardEvent;

describe("shortcuts", () => {
  it("maps digits to ten fixed panels and letters to Hooks and Settings", () => {
    expect(matchShortcut(key("Digit1"))).toEqual({ type: "panel", id: "projects" });
    expect(matchShortcut(key("Digit9"))).toEqual({ type: "panel", id: "skills" });
    expect(matchShortcut(key("Digit0"))).toEqual({ type: "panel", id: "workflows" });
    expect(matchShortcut(key("KeyH"))).toEqual({ type: "panel", id: "hooks" });
    expect(matchShortcut(key("Comma"))).toEqual({ type: "panel", id: "settings" });
    expect(matchShortcut(key("KeyH", { ctrlKey: true }))).toBeNull();
  });

  it("maps Ctrl+Shift+P to the palette and leaves Ctrl+K to the terminal", () => {
    expect(matchShortcut(key("KeyP"))).toEqual({ type: "palette" });
    expect(matchShortcut(key("KeyP", { ctrlKey: true }))).toBeNull();
    expect(matchShortcut(key("KeyK", { ctrlKey: true, key: "k" }))).toBeNull();
    expect(matchShortcut(key("KeyK"))).toBeNull();
  });

  it("maps Ctrl+Shift+Backslash to the split toggle", () => {
    expect(matchShortcut(key("Backslash"))).toEqual({ type: "toggleSplit" });
    expect(matchShortcut(key("Backslash", { ctrlKey: true }))).toBeNull();
  });

  it("maps Ctrl+Shift+Space to the scratchpad and leaves Ctrl+Enter and Ctrl+L to the editor", () => {
    expect(matchShortcut(key("Space"))).toEqual({ type: "toggleScratch" });
    expect(matchShortcut(key("Space", { ctrlKey: true }))).toBeNull();
    expect(matchShortcut(key("Enter", { ctrlKey: true, key: "Enter" }))).toBeNull();
    expect(matchShortcut(key("Enter", { ctrlKey: true, shiftKey: true, key: "Enter" }))).toBeNull();
    expect(matchShortcut(key("KeyL", { ctrlKey: true, key: "l" }))).toBeNull();
  });

  it("maps Ctrl+Shift+G to the canvas and leaves Ctrl+G to the terminal", () => {
    expect(matchShortcut(key("KeyG"))).toEqual({ type: "toggleCanvas" });
    expect(matchShortcut(key("KeyG", { ctrlKey: true, key: "g" }))).toBeNull();
    expect(matchShortcut(key("KeyG", { ctrlKey: true, shiftKey: true, altKey: true }))).toBeNull();
  });

  it("maps Ctrl+Shift+N to the new tab with options sheet and leaves Ctrl+N to the terminal", () => {
    expect(matchShortcut(key("KeyN"))).toEqual({ type: "newTabWithOptions" });
    expect(matchShortcut(key("KeyN", { ctrlKey: true, key: "n" }))).toBeNull();
    expect(matchShortcut(key("KeyT"))).toEqual({ type: "newTab" });
  });

  it("maps Ctrl+Shift+F to find in terminal and leaves Ctrl+F to the terminal", () => {
    expect(matchShortcut(key("KeyF"))).toEqual({ type: "find" });
    expect(matchShortcut(key("KeyF", { ctrlKey: true, key: "f" }))).toBeNull();
    expect(matchShortcut(key("KeyF", { ctrlKey: true, shiftKey: true, altKey: true }))).toBeNull();
  });

  it("labels the nav hints", () => {
    expect(panelShortcut("board")).toBe("Ctrl+Shift+2");
    expect(panelShortcut("workflows")).toBe("Ctrl+Shift+0");
    expect(panelShortcut("hooks")).toBe("Ctrl+Shift+H");
    expect(panelShortcut("settings")).toBe("Ctrl+Shift+,");
    // Plugins sits between Skills and Workflows in the nav and has no key; Workflows keeps 0.
    expect(panelShortcut("plugins")).toBeNull();
    expect(panelShortcut("other")).toBeNull();
  });
});
