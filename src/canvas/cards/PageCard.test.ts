import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { CanvasCard } from "../model";

const asked = vi.hoisted(() => [] as string[]);
vi.mock("../../lib/ipc", () => ({ canvas: { url: (c: string, id: string) => (asked.push(id), `kcanvas://localhost/${c}/${id}/asset`) } }));
vi.mock("../state", async () => ({ approvedAtom: (await import("jotai")).atom({ ran: true }), approveCard: () => {} }));
const { PageCard } = await import("./PageCard");

const draw = (id: string, render: unknown, more: object = {}) => {
  asked.length = 0;
  const card = { id, kind: "page", mime: "text/html; charset=utf-8", title: "A page", origin: null, render } as CanvasCard;
  return renderToStaticMarkup(createElement(PageCard, { card, canvasId: "c", expanded: true, live: true, ...more }));
};

describe("PageCard", () => {
  it("frames a static page without any permission", () => {
    const out = draw("p", "auto");
    expect(out).toContain('sandbox=""');
    expect(out).toMatch(/referrerpolicy="no-referrer"/i);
    expect(out).toContain('title="A page"');
    expect(out).toContain('src="kcanvas://localhost/c/p/asset"');
    expect(out).not.toMatch(/\sallow[=\s]/);
  });

  it("asks before any other page, and makes no frame and no address", () => {
    for (const render of ["ask", undefined, "later"]) {
      for (const expanded of [true, false]) {
        const out = draw("p", render, { expanded });
        expect(out).toContain("This page has scripts or other active content, which can freeze Kansei.");
        expect(out).toMatch(/data-canvas-render="true"[^>]*>Run page</);
        expect(out).not.toContain("<iframe");
        expect(asked).toEqual([]);
      }
    }
  });

  it("runs an approved page in a sandbox that allows scripts only", () => {
    const out = draw("ran", "ask");
    expect(out).toContain('sandbox="allow-scripts"');
    expect(out).not.toMatch(/\sallow[=\s]/);
  });
});
