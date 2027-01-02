import { getDefaultStore } from "jotai";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { Doc } from "./document/cache";
import type { CanvasCard } from "./model";
import type { PageState } from "./state";

const docs = vi.hoisted(() => ({ known: null as unknown, asked: [] as string[] }));
vi.mock("../app/store", () => ({ toastError: () => {} }));
vi.mock("../lib/ipc", () => ({ canvas: { url: (_c: string, id: string) => (docs.asked.push(id), "kcanvas://x") } }));
vi.mock("./state", async () => ({ pagesAtom: (await import("jotai")).atom({}) }));
vi.mock("./cardState", async () => ({
  approvedAtom: (await import("jotai")).atom({}),
  peekDocument: () => docs.known,
  loadDocument: async () => null,
}));
const { Card } = await import("./Card");
const { pagesAtom } = await import("./state");
const setPages = (pages: Record<string, PageState>) => getDefaultStore().set(pagesAtom, pages);

const draw = (kind: string, expanded: boolean, more: Partial<CanvasCard> = {}) => {
  const card = { v: 1, id: "1", kind, title: "A card", createdMs: 1, source: "cli", mime: "text/html", bytes: 1, sha256: null, origin: null, media: null, ...more } as CanvasCard;
  return renderToStaticMarkup(createElement(Card, { card, canvasId: "c", now: 2, expanded }));
};

describe("Card", () => {
  it("says that a kind it does not know is not supported in this build", () => {
    for (const expanded of [false, true]) {
      const out = draw("later", expanded);
      expect(out).toContain('data-card-kind="later"');
      expect(out).toContain("data-card-unsupported");
      expect(out).toContain("This card type arrives in a later build");
      expect(out).not.toMatch(/<i?frame|srcdoc|kcanvas:|data-card-action="popout"/i);
      expect(docs.asked).toEqual([]);
    }
  });

  it("offers a window for every kind it knows, a page its own", () => {
    for (const kind of ["image", "chart", "document", "media"]) expect(draw(kind, false), kind).toMatch(/<button[^>]*aria-label="Pop out"[^>]*data-card-action="popout"/);
    expect(draw("page", false)).toMatch(/<button[^>]*aria-label="Open page"[^>]*data-card-action="popout"/);
    expect(draw("image", true)).not.toMatch(/<button[^>]* disabled=""/);
    docs.asked.length = 0;
  });

  it("draws a media card without a player or a request", () => {
    for (const expanded of [false, true]) {
      const out = draw("media", expanded, { mime: "video/mp4", media: "video", origin: "/v/clip.mp4" });
      expect(out).toContain("data-canvas-play");
      expect(out).toContain('aria-label="Copy path"');
      expect(out).not.toMatch(/<video|<audio|kcanvas:|data-card-unsupported/);
      expect(docs.asked).toEqual([]);
    }
  });

  it("offers to open a page, and draws and requests nothing of it", () => {
    for (const expanded of [false, true]) {
      setPages({});
      const closed = draw("page", expanded);
      expect(closed).toContain("HTML page, 1 B");
      expect(closed).toMatch(/data-canvas-open="true">Open page</);
      expect(closed).toContain('aria-label="Copy source"');
      expect(closed).not.toMatch(/data-canvas-page-close|data-canvas-page-reason|data-card-unsupported|<i?frame|srcdoc|kcanvas:/i);

      setPages({ "1": { status: "open" } });
      const open = draw("page", expanded);
      expect(open).toContain("Open in its own window");
      expect(open).toMatch(/data-canvas-page-close="true">Close page</);
      expect(open).not.toContain("data-canvas-open");

      setPages({ "1": { status: "opening" } });
      expect(draw("page", expanded)).toMatch(/<button[^>]* disabled=""[^>]*>Opening\.\.\.</);

      setPages({ "1": { status: "closed", reason: "This page stopped working" } });
      const ended = draw("page", expanded);
      expect(ended).toMatch(/Open page<\/button><div data-canvas-page-reason="true"[^>]*>This page stopped working</);
    }
    expect(docs.asked).toEqual([]);
  });

  it("draws a document in the list only near the visible part, and keeps its room", () => {
    const text = "Some words";
    docs.known = { text, cut: false, formatted: { tree: { type: "root", children: [{ type: "text", value: text }] }, elements: 0 } } satisfies Doc;
    const far = draw("document", false);
    expect(far).toContain('data-canvas-doc-far="true" style="height:480px"');
    expect(far).not.toContain(text);
    expect(draw("document", true)).toContain(">Some words</div>");
  });

  it("says why a document is plain text", () => {
    docs.known = { text: "one", cut: false, formatted: { plain: "it has too many parts", over: true } } satisfies Doc;
    expect(draw("document", true)).toMatch(/data-canvas-doc-plain.*Shown as plain text: it has too many parts\.<\/p><pre[^>]*>one</);
  });
});
