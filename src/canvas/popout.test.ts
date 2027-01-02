import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { CanvasCard } from "./model";
import { parsePopout } from "./popout";

vi.mock("../lib/ipc", () => ({ canvas: { url: () => "kcanvas://localhost/c/1/asset" } }));
const { nextLoaded, PopoutCard, PopoutView } = await import("./PopoutCard");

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
    for (const m of sources[file].matchAll(/^(?:import|export)\s+(?!type\b)(?:[^"';]*?\sfrom\s+)?"([^"]+)"|\bimport\("([^"]+)"\)/gm)) {
      const name = m[1] ?? m[2];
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

describe("what a pop-out window loads", () => {
  it("is the card's code only: no tabs, prefs, terminals, panels' stores or plugins", () => {
    const { own, packages } = loads("canvas/PopoutCard.tsx", "canvas/popoutTheme.ts");
    expect(own).toMatchInlineSnapshot(`
      [
        "app/ToastHost.tsx",
        "app/store.ts",
        "app/theme/dom.ts",
        "app/theme/palette.ts",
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
        "canvas/popoutTheme.ts",
        "lib/ipc.ts",
        "lib/overlay.ts",
        "panels/shared/format.ts",
        "panels/shared/paths.ts",
      ]
    `);
    expect(packages).toMatchInlineSnapshot(`
      [
        "@tauri-apps/api/core",
        "@tauri-apps/api/event",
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
