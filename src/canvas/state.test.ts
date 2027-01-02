import { beforeEach, describe, expect, it, vi } from "vitest";
import type { CanvasCard } from "./model";
import type { Tab } from "../app/tabState";

// The Rust side is a map of canvas id -> cards; `push` adds one and fires canvas:changed.
const rust = vi.hoisted(() => ({ cards: {} as Record<string, unknown[]>, changed: (_id: string) => {}, watch: [] as string[][], gc: [] as string[][], focused: [] as string[], copied: [] as string[], formatted: [] as string[], page: (_e: object) => {}, pages: [] as string[], row: 0 }));
const ipc = vi.hoisted(() => ({ watch: null as null | ((ids: string[]) => Promise<void>), list: null as null | ((id: string) => Promise<unknown[]>), copy: null as null | (() => Promise<string>), page: null as null | (() => Promise<void>), popout: null as null | (() => Promise<void>) }));
vi.mock("../lib/ipc", () => ({
  files: {},
  projects: {},
  canvas: {
    watch: async (ids: string[]) => {
      rust.watch.push(ids);
      await ipc.watch?.(ids);
    },
    list: async (id: string) => (ipc.list ? ipc.list(id) : [...(rust.cards[id] ?? [])]),
    copyImage: async () => void (ipc.copy ? await ipc.copy() : rust.copied.push("image")),
    copyPng: async (_id: string, card: string, png: string) => void rust.copied.push(`${card}: ${png}`),
    text: async () => (ipc.copy ? ipc.copy() : "<svg/>"),
    path: async () => (ipc.copy ? ipc.copy() : "/p/shot.png"),
    remove: async (id: string, card: string) => void (rust.cards[id] = rust.cards[id].filter((c) => (c as CanvasCard).id !== card)),
    clear: async (id: string) => void (rust.cards[id] = []),
    gc: async (keep: string[]) => void rust.gc.push(keep),
    popout: async (id: string, card: string) => (rust.pages.push(`popout ${id} ${card}`), ipc.popout?.()),
    openPage: async (id: string, card: string) => (rust.pages.push(`open ${id} ${card}`), ipc.page?.()),
    closePage: async (id: string, card: string) => (rust.pages.push(`close ${id} ${card}`), ipc.page?.()),
    onPage: async (cb: (e: object) => void) => ((rust.page = cb), () => {}),
    onChanged: async (cb: (id: string) => void) => ((rust.changed = cb), () => {}),
  },
}));
vi.mock("../lib/popoutIpc", async () => ({ cardIpc: (await import("../lib/ipc")).canvas }));
vi.mock("./chart/export", async (original) => ({ ...(await original<object>()), svgToPngBase64: async (svg: string) => `png of ${svg}` }));
vi.mock("./document/format", () => ({ formatMarkdown: async (text: string) => (rust.formatted.push(text), { plain: "it takes too long to format" }) }));
vi.mock("../app/terminals", () => ({ focusTerminal: (key: string) => rust.focused.push(key) }));

const { store } = await import("../app/store");
const { toastsAtom } = await import("../lib/overlay");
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
  vi.stubGlobal("document", { activeElement: null, body: {}, querySelector: () => ({ clientWidth: rust.row }) });
  vi.stubGlobal("navigator", { clipboard: { writeText: async (t: string) => void rust.copied.push(t) } });
  Object.assign(ipc, { watch: null, list: null, copy: null, page: null, popout: null });
  Object.assign(rust, { copied: [], formatted: [], pages: [], row: 1600 });
  store.set(toastsAtom, []);
  store.set(tabsAtom, []);
  await settle();
  rust.cards = { "c-a": [{ id: "0000000000001-0000000a", createdMs: 1, kind: "image" }] };
  rust.focused = [];
  store.set(prefsAtom, { ...store.get(prefsAtom), canvasAutoOpen: true });
  store.set(tabsAtom, [tab("a"), tab("b")]);
  store.set(activeKeyAtom, "a");
  await s.startCanvas(true);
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
    await settle();
    expect(rust.watch[rust.watch.length - 1]).toEqual(["c-b"]);
  });

  it("does not read or watch again when a tab changes but the canvases do not", () => {
    const before = rust.watch.length;
    updateTab("a", { title: "x" });
    expect(rust.watch.length).toBe(before);
  });

  it("does not open by itself in a row under 640 px, but does by hand", async () => {
    rust.row = 639;
    await push("c-a");
    await push("c-b");
    store.set(activeKeyAtom, "b");
    store.set(activeKeyAtom, "a");
    expect([isOpen("a"), isOpen("b")]).toEqual([false, false]);
    expect(store.get(s.unseenAtom)).toEqual({ "c-a": 1, "c-b": 1 });
    s.openCanvas();
    expect(isOpen("a")).toBe(true);
  });

  it("marks an arrival under an expanded card until the list is back", async () => {
    const id = await push("c-a");
    expect(store.get(s.freshAtom)).toEqual({});
    s.expandCard(id);
    await push("c-a");
    expect(store.get(s.freshAtom)).toEqual({ "c-a": true });
    expect(store.get(s.expandedAtom)).toEqual({ "c-a": id });
    s.escapeCanvas();
    expect(store.get(s.freshAtom)).toEqual({});
  });
});

/** A list call answered by hand. */
type Call = { ok: (cards: unknown[]) => void; fail: (e: unknown) => void };
function manualList(): Call[] {
  const calls: Call[] = [];
  ipc.list = () => new Promise((ok, fail) => calls.push({ ok, fail }));
  return calls;
}
const ids = (id: string) => store.get(s.cardsAtom)[id]?.map((c) => c.id);
const at = (id: string) => ({ id, createdMs: 1, kind: "image" });
const toasts = () => store.get(toastsAtom).map((t) => `${t.kind}: ${t.text}`);

describe("canvas reads", () => {
  it("drops an older read only once a newer one has worked", async () => {
    const calls = manualList();
    void s.loadCards("c-b");
    void s.loadCards("c-b");
    calls[1].ok([at("2"), at("1")]);
    await settle();
    calls[0].ok([at("1")]);
    await settle();
    expect(ids("c-b")).toEqual(["2", "1"]);

    void s.loadCards("c-b");
    void s.loadCards("c-b");
    calls[3].fail("disk gone");
    await settle();
    calls[2].ok([at("3")]);
    await settle();
    expect(ids("c-b")).toEqual(["3"]);
    // The newest read failed, so Retry stays on offer until one works.
    expect(store.get(s.errorsAtom)).toEqual({ "c-b": "Could not read the canvas: disk gone" });
    void s.loadCards("c-b");
    calls[4].ok([at("4")]);
    await settle();
    expect(store.get(s.errorsAtom)).toEqual({});
    expect(ids("c-b")).toEqual(["4"]);
  });

  it("keeps the cards on a failure, toasts once, and ignores a late failure of an older read", async () => {
    const calls = manualList();
    void s.loadCards("c-a");
    void s.loadCards("c-a");
    calls[0].fail(new Error("no"));
    calls[1].fail(new Error("no"));
    await settle();
    expect(store.get(s.errorsAtom)).toEqual({ "c-a": "Could not read the canvas: no" });
    expect(ids("c-a")).toHaveLength(1);
    expect(toasts()).toEqual(["error: Could not read the canvas: no"]);
    void s.loadCards("c-a");
    void s.loadCards("c-a");
    calls[3].ok([]);
    await settle();
    calls[2].fail("late");
    await settle();
    expect(store.get(s.errorsAtom)).toEqual({});
  });

  it("ignores the answer for a tab closed meanwhile", async () => {
    const calls = manualList();
    void s.loadCards("c-b");
    void s.loadCards("c-b");
    store.set(tabsAtom, (tabs) => tabs.filter((t) => t.key !== "b"));
    calls[0].ok([at("1")]);
    calls[1].fail("gone");
    await settle();
    expect("c-b" in store.get(s.cardsAtom)).toBe(false);
    expect(store.get(s.errorsAtom)).toEqual({});
    expect(toasts()).toEqual([]);
  });
});

describe("canvas watch", () => {
  it("sends the sets one after the other", async () => {
    const before = rust.watch.length;
    const done: (() => void)[] = [];
    ipc.watch = () => new Promise((r) => done.push(r));
    store.set(tabsAtom, (tabs) => [...tabs, tab("c")]);
    store.set(tabsAtom, (tabs) => [...tabs, tab("d")]);
    await settle();
    expect(rust.watch.slice(before)).toEqual([["c-a", "c-b", "c-c"]]);
    done[0]();
    await settle();
    expect(rust.watch.slice(before)).toEqual([
      ["c-a", "c-b", "c-c"],
      ["c-a", "c-b", "c-c", "c-d"],
    ]);
    done[1]();
    await settle();
    expect(ids("c-d")).toEqual([]);
  });

  it("still reads after a rejection, and the next change of the tabs retries and reads what was missed", async () => {
    ipc.watch = async () => {
      throw "no poller";
    };
    store.set(tabsAtom, (tabs) => [...tabs, tab("c")]);
    await settle();
    expect(ids("c-c")).toEqual([]);
    expect(toasts()).toEqual(["error: Could not watch the canvas: no poller"]);
    ipc.watch = null;
    rust.cards["c-b"] = [at("5")];
    const before = rust.watch.length;
    updateTab("a", { title: "x" });
    await settle();
    expect(rust.watch.slice(before)).toEqual([["c-a", "c-b", "c-c"]]);
    expect(ids("c-b")).toEqual(["5"]);
  });
});

describe("copyCard", () => {
  const card = (mime: string, kind = "image") => ({ id: "1", kind, mime, origin: null }) as CanvasCard;

  it("copies the image, an SVG's source and the path, and says so", async () => {
    expect(await s.copyCard(card("image/png"), "c-a")).toBe(true);
    expect(await s.copyCard(card("image/svg+xml"), "c-a")).toBe(true);
    expect(await s.copyCard(card("image/png"), "c-a", "path")).toBe(true);
    expect(rust.copied).toEqual(["image", "<svg/>", "/p/shot.png"]);
    expect(toasts()).toEqual(["info: Copied", "info: Copied", "info: Copied"]);
  });

  it("toasts Rust's reason for every action, and a refused clipboard", async () => {
    ipc.copy = async () => {
      throw "This card was deleted";
    };
    expect(await s.copyCard(card("image/png"), "c-a", "image")).toBe(false);
    expect(await s.copyCard(card("image/svg+xml"), "c-a", "source")).toBe(false);
    expect(await s.copyCard(card("image/png"), "c-a", "path")).toBe(false);
    expect(toasts()).toEqual(Array(3).fill("error: This card was deleted"));
    ipc.copy = null;
    vi.stubGlobal("navigator", { clipboard: { writeText: async () => Promise.reject(new Error("denied")) } });
    expect(await s.copyCard(card("image/png"), "c-a", "path")).toBe(false);
    expect(toasts()[3]).toBe("error: denied");
  });

  it("copies a document's text and a page's source as stored", async () => {
    ipc.copy = async () => "# As stored";
    expect(await s.copyCard(card("text/markdown", "document"), "c-a")).toBe(true);
    expect(await s.copyCard(card("text/html", "page"), "c-a")).toBe(true);
    expect(rust.copied).toEqual(["# As stored", "# As stored"]);
    expect(toasts()).toEqual(["info: Copied", "info: Copied"]);
  });

  it("does nothing for an action the card does not offer", async () => {
    expect(await s.copyCard(card("image/png"), "c-a", "source")).toBe(false);
    expect(await s.copyCard(card("", "later"), "c-a")).toBe(false);
    expect(await s.copyCard(card("image/png"), "c-a", "png")).toBe(false);
    expect([rust.copied, toasts()]).toEqual([[], []]);
  });
});

describe("popoutCard", () => {
  it("asks for the window, and shows why Rust refused", async () => {
    expect(await s.popoutCard("1", "c-a")).toBe(true);
    expect([rust.pages, toasts()]).toEqual([["popout c-a 1"], []]);
    ipc.popout = async () => {
      throw "Close a pop-out window first: 6 are open";
    };
    expect(await s.popoutCard("1", "c-a")).toBe(false);
    expect(toasts()).toEqual(["error: Close a pop-out window first: 6 are open"]);
  });
});

describe("page windows", () => {
  const ID = "0000000000001-0000000a";
  const pages = () => store.get(s.pagesAtom);
  const event = (open: boolean, reason?: string, cardId = ID) => rust.page({ canvasId: "c-a", cardId, open, reason });

  it("is opening until Rust answers, open after it, and closed without a trace", async () => {
    const opened = s.openPage(ID, "c-a");
    expect(pages()).toEqual({ [ID]: { status: "opening" } });
    expect(await s.openPage(ID, "c-a")).toBe(false); // a double click asks once
    expect(await opened).toBe(true);
    event(true);
    expect(pages()).toEqual({ [ID]: { status: "open" } });
    expect(await s.closePage(ID, "c-a")).toBe(true);
    expect(pages()).toEqual({ [ID]: { status: "open" } });
    event(false);
    expect(pages()).toEqual({});
    event(true);
    event(false, "closed");
    expect(pages()).toEqual({});
    expect(rust.pages).toEqual([`open c-a ${ID}`, `close c-a ${ID}`]);
    expect(toasts()).toEqual([]);
  });

  it("keeps why a window ended until the next attempt", async () => {
    const reason = "This page was stopped: it used too much memory";
    event(true);
    event(false, reason);
    expect(pages()).toEqual({ [ID]: { status: "closed", reason } });
    const again = s.openPage(ID, "c-a");
    expect(pages()).toEqual({ [ID]: { status: "opening" } });
    // A window that ends before the command answers stays ended.
    event(true);
    event(false, reason);
    await again;
    expect(pages()).toEqual({ [ID]: { status: "closed", reason } });
  });

  it("shows why Rust refused, with a toast only for a limit", async () => {
    const refuse = async (reason: string) => {
      ipc.page = async () => {
        throw reason;
      };
      expect(await s.openPage(ID, "c-a")).toBe(false);
    };
    const missing = "Could not open the page: systemd-run was not found";
    await refuse(missing);
    expect(pages()).toEqual({ [ID]: { status: "closed", reason: missing } });
    expect(toasts()).toEqual([]);
    const full = "Close a page window first: 4 are open";
    await refuse(full);
    expect(pages()).toEqual({ [ID]: { status: "closed", reason: full } });
    await refuse("This page is already open");
    expect(pages()).toEqual({ [ID]: { status: "open" } });
    expect(toasts()).toEqual([`error: ${full}`, "error: This page is already open"]);
    expect(await s.closePage(ID, "c-a")).toBe(false);
    expect(toasts()[2]).toBe("error: Could not close the page: This page is already open");
  });

  it("forgets a card that is deleted, cleared or in a closed tab, also when its window ends later", async () => {
    event(true);
    await s.removeCard(ID, "c-a");
    expect(pages()).toEqual({});
    event(false, "This page stopped working");
    expect(pages()).toEqual({});

    const second = await push("c-a");
    event(true, undefined, second);
    await s.clearCanvas("c-a");
    expect(pages()).toEqual({});

    const third = await push("c-a");
    event(false, "This page stopped working", third);
    expect(pages()).toHaveProperty(third);
    store.set(tabsAtom, (tabs) => tabs.filter((t) => t.key !== "a"));
    await settle();
    expect(pages()).toEqual({});
  });
});

describe("loadDocument", () => {
  it("formats a card once in a run, until the card is gone", async () => {
    const get = (view: "list" | "whole") => s.loadDocument("c-a", id, view, new AbortController().signal);
    const id = await push("c-a");
    const first = await get("list");
    expect(first).toMatchObject({ text: "<svg/>", formatted: { plain: "it takes too long to format" } });
    expect(await get("list")).toBe(first);
    expect(await get("whole")).toEqual(first);
    expect(s.peekDocument(id, "list")).toBe(first);
    expect(rust.formatted).toHaveLength(1);
    await s.removeCard(id, "c-a");
    rust.changed("c-a");
    await settle();
    expect(s.peekDocument(id, "list")).toBeNull();
  });
});

describe("chart cards", () => {
  const card = { id: "1", kind: "chart", mime: "application/json", origin: null } as CanvasCard;
  const spec = { type: "bar", series: [{ name: "n", data: [["a", 1], ["b", null]] }] };
  const draw = (...drawn: string[]) => vi.stubGlobal("document", { querySelector: (q: string) => drawn.find((d) => q.startsWith(`[data-canvas-${d}="1"] `)) ?? null });

  it("reads the spec, and says why one cannot be used", async () => {
    ipc.copy = async () => JSON.stringify(spec);
    expect(await s.loadChart("c-a", "1")).toEqual({ ok: true, spec });
    ipc.copy = async () => '{"type":"bar"}';
    expect(await s.loadChart("c-a", "1")).toEqual({ ok: false, error: "series must be an array" });
  });

  it("copies the data and the spec", async () => {
    ipc.copy = async () => JSON.stringify(spec);
    expect(await s.copyCard(card, "c-a", "csv")).toBe(true);
    expect(await s.copyCard(card, "c-a", "json")).toBe(true);
    expect(rust.copied).toEqual(["x,n\r\na,1\r\nb,\r\n", JSON.stringify(spec, null, 2)]);
    ipc.copy = async () => "{";
    expect(await s.copyCard(card, "c-a", "csv")).toBe(false);
    expect(toasts()).toEqual(["info: Copied", "info: Copied", "error: This chart could not be read: the file is not valid JSON"]);
  });

  it("copies the drawing on screen: the expanded one first", async () => {
    draw("card", "expanded");
    expect(await s.copyCard(card, "c-a")).toBe(true);
    draw("card");
    expect(await s.copyCard(card, "c-a", "png")).toBe(true);
    expect(rust.copied).toEqual(["1: png of expanded", "1: png of card"]);
    draw();
    expect(await s.copyCard(card, "c-a", "png")).toBe(false);
    expect(toasts()[2]).toBe("error: The chart is not drawn, so there is no image to copy");
  });
});

describe("loadText", () => {
  it("gives the text, or Rust's reason, and never rejects", async () => {
    ipc.copy = async () => "text";
    expect(await s.loadText("c-a", "1")).toEqual({ text: "text" });
    ipc.copy = async () => Promise.reject("This card was deleted");
    expect(await s.loadText("c-a", "1")).toEqual({ error: "This card was deleted" });
    ipc.copy = async () => Promise.reject(new Error("gone"));
    expect(await s.loadText("c-a", "1")).toEqual({ error: "gone" });
  });
});

describe("approved cards", () => {
  it("starts empty and keeps an approval through new cards", async () => {
    expect(store.get(s.approvedAtom)).toEqual({});
    const id = await push("c-a");
    s.approveCard(id);
    await push("c-a");
    expect(store.get(s.approvedAtom)).toEqual({ [id]: true });
    await s.removeCard(id, "c-a");
  });

  it("forgets a card that was deleted and the cards of a closed tab, and only those", async () => {
    const gone = await push("c-a");
    const kept = await push("c-a");
    const other = await push("c-b");
    for (const id of [gone, kept, other]) s.approveCard(id);
    await s.removeCard(gone, "c-a");
    expect(store.get(s.approvedAtom)).toEqual({ [kept]: true, [other]: true });
    store.set(tabsAtom, [tab("a")]);
    await settle();
    expect(store.get(s.approvedAtom)).toEqual({ [kept]: true });
    await s.clearCanvas("c-a");
    expect(store.get(s.approvedAtom)).toEqual({});
  });
});
