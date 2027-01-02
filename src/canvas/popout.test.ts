import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CanvasCard } from "./model";
import { parsePopout } from "./popout";

const rust = vi.hoisted(() => ({ calls: [] as [string, Record<string, unknown>][] }));
vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: () => "kcanvas://localhost/",
  invoke: async (command: string, args: Record<string, unknown>) => void rust.calls.push([command, args]),
  Channel: class {
    onmessage: ((m: unknown) => void) | null = null;
  },
}));
const { nextLoaded, PopoutCard, PopoutView } = await import("./PopoutCard");
const { onCardChanged, startFeed } = await import("./popoutFeed");
const { cardIpc, POPOUT_COMMANDS } = await import("../lib/popoutIpc");
const { readTheme } = await import("../app/theme/dom");
const { PRESETS } = await import("../app/theme/presets");

const ID = "0000000000001-0000000a";

describe("parsePopout", () => {
  it("is null for the app's own window", () => {
    expect(parsePopout("")).toBeNull();
    expect(parsePopout("?a=b")).toBeNull();
  });

  it("reads the card, also percent-encoded", () => {
    expect(parsePopout(`?popout=c-a_1/${ID}`)).toEqual({ canvasId: "c-a_1", cardId: ID });
    expect(parsePopout(`?popout=c%2F${ID}`)).toEqual({ canvasId: "c", cardId: ID });
  });

  it("is invalid, and never the app, for anything else", () => {
    for (const bad of ["", "c", "c/", `/${ID}`, "c/1", `c/${ID}/x`, `../${ID}`, `c/${ID.toUpperCase()}`, `${"c".repeat(129)}/${ID}`, `c/${ID}%0A`, `c d/${ID}`]) {
      expect(parsePopout(`?popout=${bad}`), bad).toBe("invalid");
    }
  });
});

describe("PopoutCard", () => {
  const card = (kind: string, more: object = {}) => ({ v: 1, id: ID, kind, title: "A card", createdMs: 1, source: "cli", mime: "image/png", bytes: 1, sha256: null, origin: null, media: null, ...more }) as CanvasCard;
  const draw = (c: Parameters<typeof PopoutView>[0]["card"]) => renderToStaticMarkup(createElement(PopoutView, { card: c, canvasId: "c" }));

  it("loads first, and says when there is no card", () => {
    const target = { canvasId: "c", cardId: ID };
    expect(renderToStaticMarkup(createElement(PopoutCard, { target }))).toMatch(/data-canvas-popout="loading"[^>]*>Loading\.\.\.</);
    expect(renderToStaticMarkup(createElement(PopoutCard, { target: "invalid" }))).toContain("This window has no card to show");
    expect(draw({ failed: "This card was deleted" })).toMatch(/data-canvas-popout="failed"[^>]*>This card was deleted</);
  });

  it("keeps the card on show for every later answer but its deletion", () => {
    const a = card("image");
    const deleted = { failed: "This card was deleted" };
    expect(nextLoaded(null, a)).toBe(a);
    expect(nextLoaded(null, { failed: "x" })).toEqual({ failed: "x" });
    expect(nextLoaded({ failed: "x" }, a)).toBe(a);
    expect(nextLoaded(a, { ...a })).toBe(a);
    expect(nextLoaded(a, { failed: "x" })).toBe(a);
    expect(nextLoaded(a, deleted)).toBe(deleted);
  });

  it("draws each kind's body under a header with its copy actions, and nothing of the pane or the app", () => {
    const bodies: [CanvasCard, RegExp, string][] = [
      [card("image"), /<img[^>]* src="kcanvas:/, "Copy"],
      [card("chart"), /data-canvas-chart/, "Copy"],
      [card("document"), /data-canvas-doc-scroll/, "Copy text"],
      [card("media", { media: "audio", mime: "audio/mpeg", origin: "/a/b.mp3" }), /data-canvas-play/, "Copy path"],
    ];
    for (const [c, body, copy] of bodies) {
      const out = draw(c);
      expect(out, c.kind).toMatch(body);
      expect(out).toContain('data-canvas-popout="card"');
      expect(out).toContain(`data-canvas-expanded="${ID}"`);
      expect(out).toContain(`aria-label="${copy}"`);
      expect(out).not.toMatch(/data-canvas-pane|data-canvas-row|data-card-action="(popout|delete|expand)"|data-canvas-back/);
    }
    for (const kind of ["page", "later"]) expect(draw(card(kind))).toContain("This card cannot be shown in a window of its own");
  });
});

/** Every source file by its path in src/. */
const sources = Object.fromEntries(Object.entries(import.meta.glob<string>("../**/*.{ts,tsx}", { query: "?raw", import: "default", eager: true })).map(([path, text]) => [new URL(path, "file:///canvas/").pathname.slice(1), text]));

/** The modules some files load, themselves included: static and dynamic imports, without `import type` and the worker. */
function loads(...entries: string[]): { own: string[]; packages: string[] } {
  const own = new Set<string>();
  const packages = new Set<string>();
  const visit = (file: string) => {
    if (own.has(file)) return;
    own.add(file);
    for (const m of sources[file].matchAll(/^(?:import|export)\s+(?!type\b)(?:[^"';]*?\sfrom\s+)?(["'])([^"']+)\1|\bimport\(\s*(["'])([^"']+)\3\s*\)/gm)) {
      const name = m[2] ?? m[4];
      if (!name.startsWith(".")) {
        packages.add(name);
        continue;
      }
      const base = new URL(name, `file:///${file}`).pathname.slice(1);
      const found = [base, `${base}.ts`, `${base}.tsx`, `${base}/index.ts`, `${base}/index.tsx`].find((f) => f in sources);
      if (!found) throw new Error(`${file}: ${name}`);
      visit(found);
    }
  };
  entries.forEach(visit);
  return { own: [...own].sort(), packages: [...packages].sort() };
}

describe("the feed of a pop-out window", () => {
  const html = { set: {} as Record<string, string>, style: { setProperty: (k: string, v: string) => void (html.set[k] = v), removeProperty: (k: string) => void delete html.set[k] }, setAttribute: (k: string, v: string) => void (html.set[k] = v), removeAttribute: (k: string) => void delete html.set[k] };
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal("document", { documentElement: html });
    html.set = {};
    rust.calls.length = 0;
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });
  const start = () => {
    const ready = vi.fn();
    void startFeed().then(ready);
    expect(rust.calls.map((c) => c[0])).toEqual(["canvas_popout_feed"]);
    const send = (rust.calls[0][1].onEvent as { onmessage: (m: unknown) => void }).onmessage;
    return { ready, send };
  };
  const night = { source: "preset", name: PRESETS[0].name, palette: PRESETS[0].palette, effects: { glow: true } };

  it("paints each theme, and is ready with the first one", async () => {
    const { ready, send } = start();
    await vi.advanceTimersByTimeAsync(0);
    expect(ready).not.toHaveBeenCalled();
    send({ kind: "theme", theme: night });
    await vi.advanceTimersByTimeAsync(0);
    expect(ready).toHaveBeenCalled();
    expect(html.set).toMatchObject({ "--bg": PRESETS[0].palette.background, "data-theme": "dark", "data-fx-glow": "" });
    send({ kind: "theme", theme: { source: "light", name: "Light", palette: null, effects: {} } });
    expect(html.set).toEqual({ "data-theme": "light" });
  });

  it("ignores what is no theme, and is ready without one", async () => {
    const { ready, send } = start();
    for (const theme of [null, "dark", {}, { ...night, source: "x" }, { ...night, palette: undefined }, { ...night, palette: { ...night.palette, background: "url(http://a.b)" } }]) send({ kind: "theme", theme });
    send({ kind: "later" });
    expect(html.set).toEqual({});
    await vi.advanceTimersByTimeAsync(500);
    expect(ready).toHaveBeenCalled();
  });

  it("lets only known tokens, colours and effects through", () => {
    const t = readTheme({ ...night, palette: { ...night.palette, muted: "red;--x:1", "--evil": "#000000" }, effects: { glow: "yes", square: true, evil: true } });
    expect(t?.effects).toEqual({ square: true });
    expect(Object.keys(t!.palette!).sort()).toEqual(Object.keys(night.palette).sort());
    for (const [k, v] of Object.entries(t!.palette!)) expect(v, k).toMatch(k === "mode" ? /^dark$/ : /^#[0-9a-f]{6}$/);
    expect(readTheme(night)).toEqual(night);
  });

  it("tells the card about a change, and once when the feed has begun", async () => {
    const read = vi.fn();
    const stop = onCardChanged(read);
    const { send } = start();
    await vi.advanceTimersByTimeAsync(0);
    expect(read).toHaveBeenCalledTimes(1);
    send({ kind: "changed" });
    expect(read).toHaveBeenCalledTimes(2);
    stop();
    send({ kind: "changed" });
    expect(read).toHaveBeenCalledTimes(2);
  });
});

/** Code in a file that loads other code in a way `loads` cannot follow. */
function hiddenLoads(text: string): string[] {
  const rest = text.replace('new Worker(new URL("./markdown.worker.ts", import.meta.url)', "");
  return [/\bimport\s*\((?!\s*(["'])[^"'\n]+\1\s*\))/g, /\bimport\.meta\.glob/g, /\bnew\s+(?:\w+\s*\.\s*)*(?:Shared)?Worker\b/g].flatMap((r) => rest.match(r) ?? []);
}

// The barrier is Rust: the empty permission list and the invoke guard for
// `canvas-*` windows. These tests only keep the page honest, so that it never
// comes to need more; script that runs in a pop-out is not bound by them.
describe("what a pop-out window may ask of Rust", () => {
  const graph = loads("canvas/PopoutCard.tsx", "canvas/popoutFeed.ts", "canvas/popout.ts", "canvas/document/markdown.worker.ts");

  it("is nine commands, each of them used", async () => {
    rust.calls.length = 0;
    for (const f of Object.values(cardIpc)) await (f as (...a: unknown[]) => unknown)("a", "b", "c");
    const nine = ["canvas_card", "canvas_copy_image", "canvas_copy_png", "canvas_media_info", "canvas_media_url", "canvas_open_link", "canvas_path", "canvas_popout_feed", "canvas_text"];
    expect([...POPOUT_COMMANDS].sort()).toEqual(nine);
    expect(rust.calls.map((c) => c[0]).sort()).toEqual(nine);
  });

  it("goes through lib/popoutIpc.ts only, with no events, windows or plugins", () => {
    expect(graph.packages.filter((p) => p.startsWith("@tauri-apps"))).toEqual(["@tauri-apps/api/core"]);
    expect(graph.own.filter((f) => /@tauri-apps|__TAURI|\binvoke\b/.test(sources[f]))).toEqual(["lib/popoutIpc.ts"]);
    // One call, and its command is one of the list by type.
    expect(sources["lib/popoutIpc.ts"].match(/\binvoke\s*[<(]/g)).toHaveLength(1);
    expect(graph.own).not.toContain("lib/ipc.ts");
    for (const f of graph.own) expect(hiddenLoads(sources[f]), f).toEqual([]);
    // The scan does see them in the app's own window.
    expect(loads("app/App.tsx").packages).toEqual(expect.arrayContaining(["@tauri-apps/api/event", "@tauri-apps/plugin-opener"]));
  });
});

describe("hiddenLoads", () => {
  it("finds what the walk over the imports cannot follow", () => {
    for (const ok of ['import("./a")', "import('./a')", 'import( "./a" )', 'import { a } from "./a"', 'new Worker(new URL("./markdown.worker.ts", import.meta.url), {})']) expect(hiddenLoads(ok), ok).toEqual([]);
    for (const bad of ["import(name)", "import(`./a`)", 'import("./" + name)', 'import.meta.glob("./*")', "new Worker(url)", 'new Worker(new URL("./other.ts", import.meta.url))', "new SharedWorker(url)", "new window.Worker(url)"]) expect(hiddenLoads(bad), bad).toHaveLength(1);
  });
});

describe("what a pop-out window loads", () => {
  it("is the card's code only: no tabs, prefs, terminals, panels' stores or plugins", () => {
    const { own, packages } = loads("canvas/PopoutCard.tsx", "canvas/popoutFeed.ts");
    expect(own).toMatchInlineSnapshot(`
      [
        "app/ToastHost.tsx",
        "app/theme/dom.ts",
        "app/theme/palette.ts",
        "app/toasts.ts",
        "app/ui.tsx",
        "canvas/PopoutCard.tsx",
        "canvas/cardParts.tsx",
        "canvas/cardState.ts",
        "canvas/cards/ChartCard.tsx",
        "canvas/cards/DocumentCard.tsx",
        "canvas/cards/ImageCard.tsx",
        "canvas/cards/MediaCard.tsx",
        "canvas/cards/useNear.ts",
        "canvas/chart/ChartView.tsx",
        "canvas/chart/export.ts",
        "canvas/chart/layout.ts",
        "canvas/chart/scale.ts",
        "canvas/chart/spec.ts",
        "canvas/document/MarkdownView.tsx",
        "canvas/document/cache.ts",
        "canvas/document/entities.ts",
        "canvas/document/format.ts",
        "canvas/document/markdown.ts",
        "canvas/model.ts",
        "canvas/popoutFeed.ts",
        "lib/overlay.ts",
        "lib/popoutIpc.ts",
        "panels/shared/format.ts",
        "panels/shared/paths.ts",
      ]
    `);
    expect(packages).toMatchInlineSnapshot(`
      [
        "@tauri-apps/api/core",
        "jotai",
        "lucide-react",
        "react",
        "react-markdown",
      ]
    `);
  });

  it("is chosen in main.tsx before anything of the app is imported", () => {
    const fixed = [...sources["main.tsx"].matchAll(/^import .*?"([^"]+)";$/gm)].map((m) => m[1]);
    expect(fixed).toEqual(["react", "react-dom/client", "./index.css", "./canvas/popout"]);
    // The scan does see what the app's own window loads.
    expect(loads("app/App.tsx").own).toEqual(expect.arrayContaining(["app/prefs.ts", "app/tabs.ts", "app/terminals.ts", "canvas/state.ts"]));
  });
});
