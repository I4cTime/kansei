import { beforeEach, describe, expect, it, vi } from "vitest";

// tabs.ts against a fake disk and a fake canvas backend: closing a tab next to unseen cards, and what a restore can vouch for.
const disk = vi.hoisted(() => ({
  text: null as string | null,
  written: [] as string[],
  paths: async (): Promise<unknown> => ({ home: "/home/me", appData: "/data" }),
  exists: null as null | (() => Promise<boolean>),
  read: null as null | (() => Promise<string>),
  cards: {} as Record<string, unknown[]>,
  changed: (_id: string) => {},
  gc: [] as string[][],
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: async () => null }));
vi.mock("./terminals", () => ({ focusTerminal: () => {}, disposeTerminal: () => {}, restartTerminal: () => {} }));
vi.mock("../lib/ipc", () => ({
  projects: {},
  activity: {},
  pty: { kill: async () => null },
  files: {
    paths: () => disk.paths(),
    exists: async () => (disk.exists ? disk.exists() : disk.text !== null),
    readText: async () => (disk.read ? disk.read() : disk.text),
    writeText: async (_path: string, text: string) => void disk.written.push(text),
  },
  canvas: {
    watch: async () => null,
    list: async (id: string) => disk.cards[id] ?? [],
    gc: async (keep: string[]) => void disk.gc.push(keep),
    onChanged: async (cb: (id: string) => void) => ((disk.changed = cb), () => {}),
    onPage: async () => () => {},
  },
}));

const settle = () => new Promise((r) => setTimeout(r, 0));
const entry = (canvas?: string, over: object = {}) => ({ title: "t", cwd: "/w", command: "claude", args: [], ...(canvas ? { canvas } : {}), ...over });
const file = (...tabs: unknown[]) => JSON.stringify({ version: 1, active: 0, tabs });

/** A fresh app start: new module state each time, as both functions run once per start. */
async function boot() {
  vi.resetModules();
  const tabs = await import("./tabs");
  const canvas = await import("../canvas/state");
  const { store } = await import("./store");
  const trusted = await tabs.restoreTabs();
  await canvas.startCanvas(trusted);
  await settle();
  return { tabs, canvas, store, trusted, list: () => store.get(tabs.tabsAtom) };
}

beforeEach(() => {
  vi.stubGlobal("document", { activeElement: null, body: {}, hasFocus: () => true, querySelector: () => null });
  Object.assign(disk, { text: null, written: [], exists: null, read: null, cards: {}, gc: [], paths: async () => ({ home: "/home/me", appData: "/data" }) });
});

describe("closeTab", () => {
  it("keeps the pane that opened on the neighbour with unseen cards", async () => {
    disk.text = file(entry("c-a"), entry("c-b"));
    const app = await boot();
    disk.cards["c-b"] = [{ id: "1", createdMs: Date.now() + 1000, kind: "image" }];
    disk.changed("c-b");
    await settle();
    expect(app.store.get(app.canvas.unseenAtom)).toEqual({ "c-b": 1 });
    app.tabs.closeTab(app.list()[0].key);
    expect(app.list().map((t) => [t.canvas, t.canvasOpen])).toEqual([["c-b", true]]);
    expect(app.store.get(app.tabs.activeTabAtom)?.canvas).toBe("c-b");
    expect(app.store.get(app.canvas.unseenAtom)).toEqual({});
  });
});

describe("restoreTabs", () => {
  it("vouches for a complete file and for no file, and gc runs", async () => {
    disk.text = file(entry("c-a"), entry("c-b", { canvasOpen: true }));
    const app = await boot();
    expect(app.trusted).toBe(true);
    expect(app.list().map((t) => [t.canvas, t.canvasOpen])).toEqual([["c-a", false], ["c-b", true]]);
    expect(disk.gc).toEqual([["c-a", "c-b"]]);
    expect(disk.written).toEqual([]);
    disk.text = null;
    expect((await boot()).trusted).toBe(true);
    expect(disk.gc).toHaveLength(2);
  });

  const no = async () => Promise.reject(new Error("no"));
  it.each([
    ["the text is not JSON", () => (disk.text = "{ broken")],
    ["the file has no tab list", () => (disk.text = "{}")],
    ["an entry is dropped", () => (disk.text = file(entry("c-a"), { title: "no cwd" }))],
    ["the file cannot be read", () => Object.assign(disk, { text: file(entry("c-a")), read: no })],
    ["the check for the file fails", () => Object.assign(disk, { exists: no })],
    ["the data dir is unknown", () => Object.assign(disk, { paths: no })],
  ])("does not vouch for the tabs, so nothing is removed, when %s", async (_why, arrange) => {
    arrange();
    const app = await boot();
    expect(app.trusted).toBe(false);
    expect(disk.gc).toEqual([]);
    expect(disk.written).toEqual([]);
  });

  it("gives a repeated canvas id to its first tab only, and saves the new one", async () => {
    disk.text = file(entry("c-a"), entry("c-a"), entry());
    const app = await boot();
    const got = app.list().map((t) => t.canvas);
    expect(got[0]).toBe("c-a");
    expect(new Set(got).size).toBe(3);
    expect(disk.written).toHaveLength(1);
    expect(JSON.parse(disk.written[0]).tabs.map((t: { canvas: string }) => t.canvas)).toEqual(got);
  });
});
