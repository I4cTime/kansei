import { describe, expect, it } from "vitest";
import {
  arrivedIds,
  canvasIdOf,
  cardAge,
  cardBytes,
  cardRender,
  cardTitle,
  cardUrl,
  chartExpandedHeight,
  chartListHeight,
  chartWidthBasis,
  clampCanvasWidth,
  clearQuestion,
  copyActions,
  imageLabel,
  kindLabel,
  listBodyLive,
  nextUnseen,
  pageFrame,
  pageListHeight,
  pixelSize,
  readErrorText,
  roomToAutoOpen,
  sortCards,
  unseenText,
  type CanvasCard,
} from "./model";

const card = (ms: number, patch: Partial<CanvasCard> = {}): CanvasCard => ({
  v: 1,
  id: `${String(ms).padStart(13, "0")}-0000000a`,
  kind: "image",
  title: "shot",
  createdMs: ms,
  source: "cli",
  mime: "image/png",
  bytes: 10,
  sha256: null,
  origin: null,
  media: null,
  ...patch,
});
const A = card(1000);
const B = card(2000);
const C = card(3000);

describe("sortCards", () => {
  it("puts the newest first without changing the input", () => {
    const input = [B, A, C];
    expect(sortCards(input)).toEqual([C, B, A]);
    expect(input).toEqual([B, A, C]);
  });

  it("breaks a tie in the same millisecond by the id's suffix", () => {
    const x = card(1000, { id: "0000000001000-00000001" });
    const y = card(1000, { id: "0000000001000-00000002" });
    expect(sortCards([x, y])).toEqual([y, x]);
  });
});

describe("arrivedIds", () => {
  it("is what the previous list did not have", () => {
    expect(arrivedIds([A], [C, B, A], 0)).toEqual([C.id, B.id]);
    expect(arrivedIds([B, A], [B], 0)).toEqual([]);
    expect(arrivedIds([], [A], 9999)).toEqual([A.id]);
  });

  it("on the first read counts only cards made since the canvas was followed", () => {
    expect(arrivedIds(null, [C, B, A], 2500)).toEqual([C.id]);
    expect(arrivedIds(null, [B, A], 2500)).toEqual([]);
  });
});

describe("nextUnseen", () => {
  it("adds arrivals while hidden and clears when visible", () => {
    expect(nextUnseen([A.id], [B, A], [B.id], false)).toEqual([B.id, A.id]);
    expect(nextUnseen([A.id], [B, A], [B.id], true)).toEqual([]);
  });

  it("does not count a card twice and drops deleted ones", () => {
    expect(nextUnseen([A.id], [A], [A.id], false)).toEqual([A.id]);
    expect(nextUnseen([B.id, A.id], [B], [], false)).toEqual([B.id]);
    expect(nextUnseen([B.id, A.id], [], [], false)).toEqual([]);
  });

  it("caps the shown count", () => {
    expect([unseenText(3), unseenText(99), unseenText(100)]).toEqual(["3", "99", "99+"]);
  });
});

describe("clampCanvasWidth", () => {
  it("keeps 320 px to 60 % of the row, rounded", () => {
    expect(clampCanvasWidth(480, 1600)).toBe(480);
    expect(clampCanvasWidth(100, 1600)).toBe(320);
    expect(clampCanvasWidth(2000, 1600)).toBe(960);
    expect(clampCanvasWidth(400.6, 1600)).toBe(401);
  });

  it("keeps the minimum in a narrow row and the prefs range without a measure", () => {
    expect(clampCanvasWidth(480, 400)).toBe(320);
    expect(clampCanvasWidth(2000, 0)).toBe(2000);
    expect(clampCanvasWidth(9000, 0)).toBe(4000);
    expect(clampCanvasWidth(Number.NaN, 0)).toBe(480);
  });
});

describe("readErrorText", () => {
  it("says the prefix once", () => {
    expect(readErrorText("no")).toBe("Could not read the canvas: no");
    expect(readErrorText("could not read the canvas: /x/cards is not a directory")).toBe("Could not read the canvas: /x/cards is not a directory");
    expect(readErrorText("  ")).toBe("Could not read the canvas");
  });
});

describe("roomToAutoOpen", () => {
  it("needs 640 px, and does not hold back an unmeasured row", () => {
    expect([639, 640, 1600, 0].map(roomToAutoOpen)).toEqual([false, true, true, true]);
  });
});

describe("card texts", () => {
  it("falls back from the title to the file name to the kind", () => {
    expect(cardTitle({ title: " Plot ", origin: "/a/b.png", kind: "image" })).toBe("Plot");
    expect(cardTitle({ title: "  ", origin: "/a/b.png", kind: "image" })).toBe("b.png");
    expect(["image", "chart", "document", "page", "media"].map((kind) => cardTitle({ title: "", origin: null, kind: kind as CanvasCard["kind"] }))).toEqual([
      "Image",
      "Chart",
      "Document",
      "Page",
      "Media",
    ]);
    expect(kindLabel("hologram")).toBe("Card");
  });

  it("formats age, bytes and pixels", () => {
    const now = new Date(2026, 11, 31, 12).getTime();
    expect(cardAge(now - 5_000, now)).toBe("just now");
    expect(cardAge(now + 5_000, now)).toBe("just now");
    expect(cardAge(now - 5 * 60_000, now)).toBe("5 min ago");
    expect([cardBytes(512), cardBytes(3482), cardBytes(2_202_010)]).toEqual(["512 B", "3.4 KB", "2.1 MB"]);
    expect(pixelSize({ w: 1280, h: 720 })).toBe("1280 x 720");
    expect(pixelSize({ w: 0, h: 0 })).toBeNull();
    expect(pixelSize(null)).toBeNull();
    expect(imageLabel({ mime: "image/png" }, { w: 1280, h: 720 })).toBe("1280 x 720");
    expect(imageLabel({ mime: "image/png" }, null)).toBeNull();
    expect(imageLabel({ mime: "image/svg+xml" }, { w: 300, h: 150 })).toBe("SVG");
  });

  it("asks about one or several cards", () => {
    expect([clearQuestion(1), clearQuestion(12)]).toEqual(["Clear 1 card?", "Clear 12 cards?"]);
  });
});

describe("cardRender", () => {
  const SVG = "image/svg+xml";
  it("is what Rust says", () => {
    for (const mime of ["image/png", SVG]) {
      for (const render of ["auto", "ask"] as const) expect(cardRender({ kind: "image", mime, render })).toBe(render);
    }
  });

  it("asks for an SVG only, when the value is missing or unknown", () => {
    for (const render of [undefined, null, "later"] as unknown as undefined[]) {
      expect(cardRender({ kind: "image", mime: "image/png", render })).toBe("auto");
      expect(cardRender({ kind: "image", mime: "image/avif", render })).toBe("auto");
      expect(cardRender({ kind: "image", mime: SVG, render })).toBe("ask");
      expect(cardRender({ kind: "image", mime: "Image/SVG+XML; charset=utf-8", render })).toBe("ask");
    }
  });
});

describe("pages", () => {
  const page = (render?: unknown) => ({ kind: "page", mime: "text/html; charset=utf-8", render }) as CanvasCard;

  it("get a frame without scripts only when Rust says auto", () => {
    expect(pageFrame(page("auto"), false)).toEqual({ sandbox: "" });
    expect(pageFrame(page("auto"), true)).toEqual({ sandbox: "" });
  });

  it("get no frame before the click, also for a missing or unknown value", () => {
    for (const render of ["ask", undefined, null, "", "AUTO", "later", 1]) {
      expect(cardRender(page(render))).toBe("ask");
      expect(pageFrame(page(render), false)).toBeNull();
      expect(pageFrame(page(render), true)).toEqual({ sandbox: "allow-scripts" });
    }
  });

  it("are 16:10 in the list, within 180 to 440 px", () => {
    expect([0, 200, 400, 2000].map(pageListHeight)).toEqual([0, 180, 250, 440]);
  });

  it("and media leave the list while any card is expanded, the other kinds stay", () => {
    for (const kind of ["page", "media"]) {
      expect([null, undefined, "x"].map((id) => listBodyLive(id, kind))).toEqual([true, true, false]);
    }
    for (const kind of ["image", "chart", "document", "later"]) expect(listBodyLive("x", kind)).toBe(true);
  });
});

describe("copyActions", () => {
  const ids = (patch: Partial<CanvasCard>) => copyActions(card(1, patch)).map((a) => a.id);

  it("offers the image and its path, with or without an origin", () => {
    expect(ids({})).toEqual(["image", "path"]);
    expect(ids({ origin: "/a/b.png" })).toEqual(["image", "path"]);
  });

  it("offers an SVG's source instead of the image", () => {
    expect(ids({ mime: "image/svg+xml", origin: "/a/b.svg" })).toEqual(["source", "path"]);
    expect(ids({ mime: "image/svg+xml; charset=utf-8" })).toEqual(["source", "path"]);
  });

  it("offers a chart's drawing, data and spec", () => {
    expect(copyActions(card(1, { kind: "chart", mime: "application/json" })).map((a) => `${a.id}: ${a.label}`)).toEqual(["png: Copy as image", "csv: Copy data as CSV", "json: Copy spec as JSON"]);
  });

  it("offers a document's text and a page's source, whatever its render value", () => {
    expect(copyActions(card(1, { kind: "document", mime: "text/markdown; charset=utf-8" }))).toEqual([{ id: "text", label: "Copy text" }]);
    for (const render of ["auto", "ask"] as const) expect(copyActions(card(1, { kind: "page", mime: "text/html", render }))).toEqual([{ id: "source", label: "Copy source" }]);
  });

  it("offers nothing yet for the other kinds", () => {
    for (const kind of ["media", "later" as "media"] as const) expect(ids({ kind, origin: "/a/b" })).toEqual([]);
  });
});

describe("chart size", () => {
  it("is 16:10, a pie what it needs, within 180 to 440 px", () => {
    expect(chartListHeight("line", 400)).toBe(250);
    expect(chartListHeight(null, 400)).toBe(250);
    expect([300, 50, 900].map((need) => chartListHeight("pie", 400, need))).toEqual([300, 180, 440]);
    expect([chartListHeight("bar", 200), chartListHeight("bar", 2000), chartListHeight("bar", 0)]).toEqual([180, 440, 0]);
  });

  it("is at most 4:3 when expanded, a pie square, and never more than the room", () => {
    expect(chartExpandedHeight("line", 450, 980)).toBe(337);
    expect(chartExpandedHeight("line", 1200, 700)).toBe(700);
    expect(chartExpandedHeight("pie", 450, 980, 300)).toBe(300);
    expect(chartExpandedHeight("pie", 450, 980, 600)).toBe(450);
    expect(chartExpandedHeight("pie", 450, 200, 600)).toBe(200);
  });

  it("keeps its height when a scrollbar comes or goes", () => {
    expect(chartWidthBasis(0, 400)).toBe(400);
    expect([chartWidthBasis(400, 392), chartWidthBasis(400, 408)]).toEqual([400, 400]);
    expect([chartWidthBasis(400, 387), chartWidthBasis(400, 413)]).toEqual([387, 413]);
  });
});

describe("cardUrl / canvasIdOf", () => {
  it("joins under the base with plain slashes", () => {
    expect(cardUrl("kcanvas://localhost/", "c1", A.id)).toBe(`kcanvas://localhost/c1/${A.id}/asset`);
    expect(cardUrl("kcanvas://localhost", "c1", A.id, "media")).toBe(`kcanvas://localhost/c1/${A.id}/media`);
  });

  it("accepts the tab key alphabet only", () => {
    expect(canvasIdOf("aB3_-")).toBe("aB3_-");
    for (const bad of ["", "../x", "a/b", "a b", "x".repeat(129), 5, null, undefined]) expect(canvasIdOf(bad)).toBeNull();
  });
});
