import { beforeEach, describe, expect, it, vi } from "vitest";
import type { CanvasCard } from "./model";
import type { Tab } from "../app/tabState";

// The Rust side is a map of canvas id -> cards; `push` adds one and fires canvas:changed.
const rust = vi.hoisted(() => ({ cards: {} as Record<string, unknown[]>, changed: (_id: string) => {}, watch: [] as string[][], gc: [] as string[][], focused: [] as string[] }));
vi.mock("../lib/ipc", () => ({
  files: {},
  projects: {},
  canvas: {
    watch: async (ids: string[]) => void rust.watch.push(ids),
    list: async (id: string) => [...(rust.cards[id] ?? [])],
    remove: async (id: string, card: string) => void (rust.cards[id] = rust.cards[id].filter((c) => (c as CanvasCard).id !== card)),
    clear: async (id: string) => void (rust.cards[id] = []),
    gc: async (keep: string[]) => void rust.gc.push(keep),
    onChanged: async (cb: (id: string) => void) => ((rust.changed = cb), () => {}),
  },
}));
vi.mock("../app/terminals", () => ({ focusTerminal: (key: string) => rust.focused.push(key) }));

const { store } = await import("../app/store");
const { activeKeyAtom, tabsAtom, updateTab } = await import("../app/tabState");
const { prefsAtom } = await import("../app/prefs");
const s = await import("./state");

const tab = (key: string): Tab =>
  ({ id: null, key, title: key, cwd: "/", command: "claude", args: [], status: "alive", exitCode: null, error: null, pid: null, sessionId: null, resumeSession: null, canvas: `c-${key}`, canvasOpen: false });
const settle = () => new Promise((r) => setTimeout(r, 0));
let n = Date.now() + 60_000;
const push = async (id: string, createdMs = ++n) => {
  const card = { v: 1, id: `${createdMs}-0000000a`, kind: "image", title: "", createdMs, source: "cli", mime: "image/png", bytes: 1, sha256: null, origin: null, media: null };
  rust.cards[id] = [card, ...(rust.cards[id] ?? [])];
  rust.changed(id);
  await settle();
  return card.id;
};
const isOpen = (key: string) => store.get(tabsAtom).find((t) => t.key === key)!.canvasOpen;

beforeEach(async () => {
  vi.stubGlobal("document", { activeElement: null, body: {} });
  store.set(tabsAtom, []);
  await settle();
  rust.cards = { "c-a": [{ id: "0000000000001-0000000a", createdMs: 1, kind: "image" }] };
  rust.focused = [];
  store.set(prefsAtom, { ...store.get(prefsAtom), canvasAutoOpen: true });
  store.set(tabsAtom, [tab("a"), tab("b")]);
  store.set(activeKeyAtom, "a");
  await s.startCanvas();
  await settle();
});

describe("canvas state", () => {
  it("watches the open tabs and keeps their canvases in gc; cards from before are not new", () => {
    expect(rust.gc).toEqual([["c-a", "c-b"]]);
    expect(rust.watch[rust.watch.length - 1]).toEqual(["c-a", "c-b"]);
    expect(store.get(s.cardsAtom)["c-a"]).toHaveLength(1);
    expect(store.get(s.unseenAtom)).toEqual({});
    expect(isOpen("a")).toBe(false);
  });

  it("opens the pane for a card on the active tab without touching the focus", async () => {
    await push("c-a");
    expect(isOpen("a")).toBe(true);
    expect(store.get(s.unseenAtom)).toEqual({});
    expect(rust.focused).toEqual([]);
  });

  it("counts cards of another tab and opens its pane on the switch", async () => {
    await push("c-b");
    await push("c-b");
    expect(store.get(s.unseenAtom)).toEqual({ "c-b": 2 });
    expect([isOpen("a"), isOpen("b")]).toEqual([false, false]);
    store.set(activeKeyAtom, "b");
    expect(isOpen("b")).toBe(true);
    expect(store.get(s.unseenAtom)).toEqual({});
  });

  it("only counts with the pref off, until the pane is shown", async () => {
    store.set(prefsAtom, { ...store.get(prefsAtom), canvasAutoOpen: false });
    await push("c-a");
    await push("c-b");
    store.set(activeKeyAtom, "b");
    store.set(activeKeyAtom, "a");
    expect([isOpen("a"), isOpen("b")]).toEqual([false, false]);
    expect(store.get(s.unseenAtom)).toEqual({ "c-a": 1, "c-b": 1 });
    s.toggleCanvas();
    expect(store.get(s.unseenAtom)).toEqual({ "c-b": 1 });
    expect(rust.focused).toEqual([]);
    s.toggleCanvas();
    expect(isOpen("a")).toBe(false);
    expect(rust.focused).toEqual(["a"]);
  });

  it("returns to the list when the expanded card goes, and forgets closed tabs", async () => {
    const id = await push("c-a");
    s.expandCard(id);
    expect(store.get(s.expandedAtom)).toEqual({ "c-a": id });
    await s.removeCard(id);
    expect(store.get(s.expandedAtom)).toEqual({});
    s.requestClear();
    expect(store.get(s.clearConfirmAtom)).toBe("c-a");
    expect(s.escapeCanvas()).toBe(true);
    expect(store.get(s.clearConfirmAtom)).toBeNull();
    expect(s.escapeCanvas()).toBe(false);
    await s.clearCanvas();
    expect(store.get(s.cardsAtom)["c-a"]).toEqual([]);
    store.set(activeKeyAtom, "b");
    store.set(tabsAtom, (tabs) => tabs.filter((t) => t.key !== "a"));
    expect("c-a" in store.get(s.cardsAtom)).toBe(false);
    expect(rust.watch[rust.watch.length - 1]).toEqual(["c-b"]);
  });

  it("does not read or watch again when a tab changes but the canvases do not", () => {
    const before = rust.watch.length;
    updateTab("a", { title: "x" });
    expect(rust.watch.length).toBe(before);
  });
});
