import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { Doc } from "./document/cache";
import type { CanvasCard } from "./model";

const docs = vi.hoisted(() => ({ known: null as unknown, asked: [] as string[] }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: async () => {} }));
vi.mock("../app/store", () => ({ toastError: () => {} }));
vi.mock("../lib/ipc", () => ({ canvas: { url: (_c: string, id: string) => (docs.asked.push(id), "kcanvas://x") } }));
vi.mock("./state", async () => ({
  approvedAtom: (await import("jotai")).atom({}),
  peekDocument: () => docs.known,
  loadDocument: async () => null,
}));
const { Card } = await import("./Card");

const draw = (kind: string, expanded: boolean) => {
  const card = { v: 1, id: "1", kind, title: "A card", createdMs: 1, source: "cli", mime: "text/html", bytes: 1, sha256: null, origin: null, media: null } as CanvasCard;
  return renderToStaticMarkup(createElement(Card, { card, canvasId: "c", now: 2, expanded }));
};

describe("Card", () => {
  it("says that a page, or a kind it does not know, is not supported in this build", () => {
    for (const kind of ["page", "media", "later"]) {
      for (const expanded of [false, true]) {
        const out = draw(kind, expanded);
        expect(out).toContain(`data-card-kind="${kind}"`);
        expect(out).toContain("data-card-unsupported");
        expect(out).toContain("This card type arrives in a later build");
        expect(out).not.toMatch(/<i?frame|srcdoc|kcanvas:/i);
        expect(docs.asked).toEqual([]);
      }
    }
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
