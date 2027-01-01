import { describe, expect, it } from "vitest";
import { fitText, layoutChart, MAX_SLICES, nearestPoint, pieHeight, pieSlices, placeReadout, readoutOf, readoutSize, segmentsOf, seriesStyle, textWidth, type ChartLayout, type Label, type Rect } from "./layout";
import { alignRows, type ChartPoint, type ChartSpec } from "./spec";

const W = 480;
const H = 300;
const chart = (type: ChartSpec["type"], data: ChartPoint[][], more: Partial<ChartSpec> = {}): ChartSpec => ({ type, series: data.map((d, i) => ({ name: `s${i}`, data: d })), ...more });
const range = (n: number, x: (i: number) => string | number, y: (i: number) => number | null): ChartPoint[] => Array.from({ length: n }, (_, i) => [x(i), y(i)]);
const labels = (l: ChartLayout) => l.labels.map((t) => t.text);
/** The labels under the plot, left to right. */
const bottom = (l: ChartLayout) => l.labels.filter((t) => t.y > l.plot.y + l.plot.h + 6 && !t.rotate).sort((a, b) => a.x - b.x);
const moves = (d: string) => d.split("M").length - 1;

describe("bars", () => {
  it("always start at zero", () => {
    const l = layoutChart(chart("bar", [[["a", 95], ["b", 100]]], { y: { min: 90 } }), W, H);
    expect(labels(l)).toContain("0");
    const base = l.plot.y + l.plot.h;
    for (const b of l.bars) expect(b.y + b.h).toBeCloseTo(base);
    expect(l.bars[0].h / l.bars[1].h).toBeCloseTo(0.95);
  });
  it("hang negative values from the zero line", () => {
    const l = layoutChart(chart("bar", [[["a", 10], ["b", -5]]]), W, H);
    const zero = l.axes[0].y1;
    expect(l.bars[0].y + l.bars[0].h).toBeCloseTo(zero);
    expect(l.bars[1].y).toBeCloseTo(zero);
    expect(l.bars[0].h).toBeCloseTo(l.bars[1].h * 2);
  });
  it("stand side by side when grouped, and leave a null out", () => {
    const l = layoutChart(chart("bar", [[["a", 1], ["b", 2]], [["a", 3], ["b", null]]]), W, H);
    expect(l.bars).toHaveLength(3);
    const [a, , b] = l.bars;
    expect(a.x + a.w).toBeLessThanOrEqual(b.x);
  });
  it("stack up and down from zero", () => {
    const spec = chart("bar", [[["a", 2], ["b", -1]], [["a", 3], ["b", -4]], [["a", -1], ["b", null]]], { stacked: true });
    expect(segmentsOf(spec, alignRows(spec))).toEqual([
      [{ from: 0, to: 2 }, { from: 0, to: -1 }],
      [{ from: 2, to: 5 }, { from: -1, to: -5 }],
      [{ from: 0, to: -1 }, null],
    ]);
    const l = layoutChart(spec, W, H);
    expect(new Set(l.bars.filter((b) => b.row === 0).map((b) => b.x)).size).toBe(1);
  });
  it("run sideways with the first category on top", () => {
    const l = layoutChart(chart("bar", [[["a", 5], ["b", 10]]], { horizontal: true }), W, H);
    expect(l.bars[0].y).toBeLessThan(l.bars[1].y);
    for (const b of l.bars) expect(b.x).toBeCloseTo(l.plot.x);
    expect(l.bars[1].w).toBeCloseTo(l.bars[0].w * 2);
  });
  it("cut a bar at a given maximum", () => {
    const l = layoutChart(chart("bar", [[["a", 500]]], { y: { max: 100 } }), W, H);
    expect(l.bars[0].y).toBeCloseTo(l.plot.y);
  });
});

describe("lines and areas", () => {
  it("break at null, and keep a lone point as a dot", () => {
    const data = range(200, (i) => i, (i) => (i === 50 || i === 52 ? null : i));
    const l = layoutChart(chart("line", [data]), W, H);
    expect(moves(l.lines[0].d)).toBe(2);
    expect(moves(l.dots[0].d)).toBe(1);
    expect(l.hits).toHaveLength(198);
  });
  it("connect across an x that only another series has", () => {
    const l = layoutChart(chart("line", [[[1, 1], [3, 3]], [[2, 2], [3, 1]]]), W, H);
    expect(moves(l.lines[0].d)).toBe(1);
  });
  it("show points only when they can be told apart", () => {
    expect(layoutChart(chart("line", [range(10, (i) => i, (i) => i)]), W, H).dots).toHaveLength(1);
    expect(layoutChart(chart("line", [range(100, (i) => i, (i) => i)]), W, H).dots).toHaveLength(0);
  });
  it("use the extent of the data, not zero, and respect y.min and y.max", () => {
    expect(labels(layoutChart(chart("line", [[[1, 100], [2, 104]]]), W, H))).not.toContain("0");
    const l = layoutChart(chart("line", [[[1, 5], [2, 50]]], { y: { min: 0, max: 10 } }), W, H);
    expect(l.hits.map((p) => p.value)).toEqual([5]);
  });
  it("sum stacked areas from zero and read a missing x off the line", () => {
    const spec = chart("area", [[[0, 10], [2, 20]], [[0, 1], [1, 1], [2, 1]]], { stacked: true });
    const [a, b] = segmentsOf(spec, alignRows(spec));
    expect(a[1]).toEqual({ from: 0, to: 15, filled: true });
    expect(b.map((s) => s && [s.from, s.to])).toEqual([[10, 11], [15, 16], [20, 21]]);
    const l = layoutChart(spec, W, H);
    expect(labels(l)).toContain("0");
    expect(l.hits).toHaveLength(5);
  });
  it("add nothing to a stack at null", () => {
    const spec = chart("area", [[["a", 10], ["b", null]], [["a", 1], ["b", 1]]], { stacked: true });
    expect(segmentsOf(spec, alignRows(spec))[1][1]).toMatchObject({ from: 0, to: 1 });
  });
  it("close an area onto the bottom when zero is out of view", () => {
    const l = layoutChart(chart("area", [[[0, 100], [1, 110]]]), W, H);
    expect(l.axes[0].y1).toBeCloseTo(l.plot.y + l.plot.h);
  });
});

describe("any data", () => {
  const values: Record<string, ChartPoint[]> = {
    "one point": [[1, 5]],
    "all equal": range(5, (i) => i, () => 7),
    "all zero": range(5, (i) => i, () => 0),
    negative: range(5, (i) => i, (i) => -100 - i),
    tiny: range(5, (i) => i * 1e-9, (i) => i * 1e-12),
    huge: [[0, -1.7e308], [1, 1.7e308]],
    "one time": [["2026-01-01T10:00:00Z", 3]],
    categories: range(300, (i) => `a category ${i}`, (i) => i),
    "5000 points": range(5000, (i) => i, (i) => Math.sin(i)),
  };
  for (const [name, data] of Object.entries(values)) {
    it.each(["line", "area", "bar", "scatter"] as const)(`draws ${name} as %s inside the plot`, (type) => {
      for (const more of type === "bar" ? [{}, { stacked: true }, { horizontal: true }] : [{}]) {
        for (const [w, h] of [[W, H], [200, 125], [20, 10]]) {
          const l = layoutChart(chart(type, [data, data], more), w, h);
          expect(JSON.stringify({ ...l, info: null })).not.toMatch(/NaN|Infinity/);
          expect(l.hits.every((p) => Number.isFinite(p.x) && Number.isFinite(p.y))).toBe(true);
          expect(l.hits.every((p) => p.y >= l.plot.y - 0.1 && p.y <= l.plot.y + l.plot.h + 0.1)).toBe(true);
          expect(l.hits).toHaveLength(data.length * 2);
        }
      }
    });
  }
  it("is empty without a value", () => {
    for (const data of [[], [["a", null]]] as ChartPoint[][]) expect(layoutChart(chart("line", [data]), W, H).empty).toBe(true);
    expect(layoutChart(chart("pie", [[["a", 0]]]), W, H).empty).toBe(true);
  });
});

describe("labels", () => {
  it("never touch along the bottom", () => {
    const specs = [
      chart("bar", [range(60, (i) => `2026-0${1 + Math.floor(i / 28)}-${String((i % 28) + 1).padStart(2, "0")}`, (i) => i)]),
      chart("line", [range(90, (i) => `2026-01-01T${String(i % 24).padStart(2, "0")}:00`, (i) => i)]),
      chart("scatter", [range(50, (i) => i * 123456, (i) => i)]),
      chart("bar", [range(8, (i) => `n${i}`, (i) => i * 1e6)], { horizontal: true, y: { unit: "requests" } }),
    ];
    for (const spec of specs) {
      for (const w of [320, 480, 900]) {
        const row = bottom(layoutChart(spec, w, H));
        expect(row.length).toBeGreaterThan(1);
        row.forEach((t, i) => {
          expect(t.x - textWidth(t.text) / 2).toBeGreaterThanOrEqual(0);
          expect(t.x + textWidth(t.text) / 2).toBeLessThanOrEqual(w);
          if (i) expect(t.x - row[i - 1].x).toBeGreaterThan((textWidth(t.text) + textWidth(row[i - 1].text)) / 2);
        });
      }
    }
  });
  it("turn crowded categories and drop some when there are too many", () => {
    const turned = (n: number) => layoutChart(chart("bar", [range(n, (i) => `Category ${i}`, () => 1)]), W, H).labels.filter((t) => t.rotate === -45).length;
    expect(turned(3)).toBe(0);
    expect(turned(12)).toBe(12);
    expect(turned(200)).toBeLessThan(30);
  });
  it("draw axis titles only when given", () => {
    const plain = layoutChart(chart("line", [[[1, 1], [2, 2]]]), W, H);
    const titled = layoutChart(chart("line", [[[1, 1], [2, 2]]], { x: { label: "Run" }, y: { label: "Time" } }), W, H);
    expect(titled.labels.length).toBe(plain.labels.length + 2);
    expect(titled.labels.find((t) => t.text === "Time")?.rotate).toBe(-90);
  });
  it("estimate and cut text", () => {
    expect(textWidth("ab", 10)).toBeCloseTo(11.6);
    expect(fitText("abcdefghij", 40)).toBe("abcd...");
    // Narrow and wide characters are not one average: a name with many thin letters fits where an average would cut it.
    expect(textWidth("illi")).toBeLessThan(textWidth("abcd"));
    expect(textWidth("WWMM")).toBeGreaterThan(textWidth("abcd"));
    expect(textWidth("ProtonShift")).toBeLessThan(64);
    expect(textWidth("日本")).toBe(22);
    expect(fitText("abc", 40)).toBe("abc");
  });
  it("list the series in order from two series on", () => {
    expect(layoutChart(chart("line", [[[1, 1]]]), W, H).legend).toEqual([]);
    const l = layoutChart(chart("line", Array(12).fill([[1, 1]])), W, H);
    expect(l.legend.map((i) => i.name)).toEqual(Array.from({ length: 12 }, (_, i) => `s${i}`));
    expect(Math.max(...l.legend.map((i) => i.y))).toBeLessThan(l.plot.y);
  });
  it("colour by series index", () => {
    expect([0, 1, 2, 3, 4, 5, 6].map((i) => seriesStyle(i).color)).toEqual(["blue", "yellow", "red", "cyan", "green", "magenta", "bblue"].map((c) => `var(--t-${c})`));
  });
});

describe("pie", () => {
  it("sums the smallest slices as Other beyond eight", () => {
    const spec = chart("pie", [range(11, (i) => `p${i}`, (i) => i + 1)]);
    const s = pieSlices(spec);
    expect(s).toHaveLength(MAX_SLICES);
    expect(s.slice(0, 7).map((x) => x.name)).toEqual(["p4", "p5", "p6", "p7", "p8", "p9", "p10"]);
    expect(s[7]).toEqual({ name: "Other", value: 1 + 2 + 3 + 4, other: true });
    expect(pieSlices(chart("pie", [range(8, (i) => `p${i}`, () => 1)])).some((x) => x.other)).toBe(false);
  });
  it("shares add up to the full circle, labels do not touch", () => {
    const l = layoutChart(chart("pie", [range(20, (i) => `slice ${i}`, (i) => (i === 0 ? 1000 : 1))]), 480, 200);
    expect(l.slices.reduce((sum, s) => sum + s.share, 0)).toBeCloseTo(1);
    expect(l.slices[l.slices.length - 1].to).toBeCloseTo(Math.PI * 2);
    for (const side of ["start", "end"]) {
      const ys = l.labels.filter((t) => t.anchor === side).map((t) => t.y).sort((a, b) => a - b);
      ys.forEach((y, i) => i && expect(y - ys[i - 1]).toBeGreaterThanOrEqual(11));
    }
  });
  it("draws a single slice as a full circle", () => {
    const l = layoutChart(chart("pie", [[["all", 3]]]), W, H);
    expect(l.slices[0].d.match(/A/g)).toHaveLength(2);
    expect(labels(l)).toEqual(["all 100%"]);
  });
});

describe("nearestPoint", () => {
  it("goes by x first for lines, then by y", () => {
    const l = layoutChart(chart("line", [[[0, 0], [10, 0]], [[0, 10], [10, 10]]]), W, H);
    const top = l.hits.find((p) => p.series === 1 && p.row === 1)!;
    expect(nearestPoint(l, top.x - 20, top.y + 10)).toBe(top);
    expect(nearestPoint(l, 1, 1)).toBeNull();
  });
  it("goes by distance for scatter and by the band for bars", () => {
    const s = layoutChart(chart("scatter", [[[0, 0], [5, 10], [10, 0]]]), W, H);
    expect(nearestPoint(s, s.hits[1].x + 5, s.hits[1].y + 5)?.row).toBe(1);
    const b = layoutChart(chart("bar", [[["a", 1], ["b", 9]]], { horizontal: true }), W, H);
    expect(nearestPoint(b, b.plot.x + b.plot.w - 5, b.hits[0].y)?.row).toBe(0);
  });
  it("finds the slice under the pointer", () => {
    const l = layoutChart(chart("pie", [[["a", 1], ["b", 1]]]), W, H);
    const { cx, cy, r } = l.pie!;
    expect(nearestPoint(l, cx + r / 2, cy)?.row).toBe(0);
    expect(nearestPoint(l, cx - r / 2, cy)?.row).toBe(1);
    expect(nearestPoint(l, cx + r + 5, cy)).toBeNull();
  });
  it("reads out every series at the x, with the unit", () => {
    const l = layoutChart(chart("line", [[["2026-01-05", 1200]], [["2026-01-05", 3]]], { y: { unit: "ms" } }), W, H);
    const r = readoutOf(l, l.hits[1]);
    expect(r.title).toBe("Jan 5, 2026");
    expect(r.rows.map((x) => [x.name, x.value, x.active])).toEqual([["s0", "1,200 ms", false], ["s1", "3 ms", true]]);
  });
});

// ---- polish ----

const MONTHS = ["2026-09-01", "2026-10-01", "2026-11-01", "2026-12-01", "2027-01-01"];
const users = chart("line", [[1200, 1850, 1700, 2400, 3100].map((v, i) => [MONTHS[i], v]), [400, 380, 520, null, 700].map((v, i) => [MONTHS[i], v])], {
  x: { label: "Month" },
  y: { label: "Active users", unit: " users" },
});
const downloads = chart("bar", [[["MineUI", 420], ["Cryo", 180], ["ProtonShift", 950], ["q-ring", 1300]], [["MineUI", 1100], ["Cryo", 640], ["ProtonShift", 2100], ["q-ring", 2750]]], { x: { label: "Product" }, y: { label: "Downloads" } });
const systems = chart("pie", [[["Linux", 52], ["Windows", 27], ["macOS", 12], ["Android", 6], ["Other", 3]]]);
const longNames = (n: number): ChartPoint[] => range(n, (i) => `${String.fromCharCode(65 + i)} rather long product name`, (i) => i + 1);

/** The corners of a label's box, generous above and below the baseline. */
function corners(t: Label): [number, number][] {
  const w = textWidth(t.text);
  const x0 = t.anchor === "end" ? -w : t.anchor === "middle" ? -w / 2 : 0;
  const a = ((t.rotate ?? 0) * Math.PI) / 180;
  return [[x0, -9], [x0 + w, -9], [x0 + w, 3], [x0, 3]].map(([x, y]) => [t.x + x * Math.cos(a) - y * Math.sin(a), t.y + x * Math.sin(a) + y * Math.cos(a)]);
}
/** Separating axis test for two label boxes. */
function touch(a: Label, b: Label): boolean {
  const [p, q] = [corners(a), corners(b)];
  return ![a, b].some((t) =>
    [0, 90].some((turn) => {
      const r = (((t.rotate ?? 0) + turn) * Math.PI) / 180;
      const on = (pts: [number, number][]) => pts.map(([x, y]) => x * Math.cos(r) + y * Math.sin(r));
      const [u, v] = [on(p), on(q)];
      return Math.max(...u) <= Math.min(...v) || Math.max(...v) <= Math.min(...u);
    }),
  );
}
const meets = (a: Rect, b: Rect) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;

describe("value axis", () => {
  it("names the unit on the highest tick only", () => {
    expect(labels(layoutChart(users, 431, 269)).filter((t) => /users$/.test(t))).toEqual(["3.5K users", "Active users"]);
    const l = layoutChart(chart("bar", [range(4, (i) => `n${i}`, (i) => i * 30)], { horizontal: true, y: { unit: "ms" } }), W, H);
    const row = bottom(l).map((t) => t.text);
    expect(row.filter((t) => t.endsWith(" ms"))).toEqual([row[row.length - 1]]);
  });
  it("does not widen the column for a long unit", () => {
    const bare = layoutChart({ ...users, y: { label: "Active users" } }, 431, 269);
    const l = layoutChart(users, 431, 269);
    expect(l.plot.x).toBe(bare.plot.x);
    const top = l.labels.find((t) => t.text === "3.5K users")!;
    expect(top.y).toBeLessThan(l.plot.y);
    for (const item of l.legend) expect(top.y - 9).toBeGreaterThanOrEqual(item.y + 4);
  });
  it("ends 3,100 at 3.5K, and a given maximum where it is given", () => {
    const ticks = (l: ChartLayout) => l.grid.filter((g) => g.y1 === g.y2).length;
    const l = layoutChart(users, 431, 269);
    expect(ticks(l)).toBe(8);
    expect(labels(layoutChart({ ...users, y: { max: 5000 } }, 431, 269))).toContain("5K");
    // A low plot keeps to the usual number.
    expect(ticks(layoutChart(users, 275, 180))).toBeLessThanOrEqual(6);
  });
  it("never meets the labels under the plot", () => {
    const specs = [
      users,
      downloads,
      chart("bar", [longNames(12)], { y: { unit: "requests per second" } }),
      chart("scatter", [range(20, (i) => i * 1e6, (i) => i - 5)], { y: { unit: "ms" } }),
      chart("bar", [longNames(6)], { horizontal: true, y: { unit: "ms" } }),
    ];
    for (const spec of specs) {
      for (const [w, h] of [[200, 180], [275, 180], [431, 269], [900, 440]]) {
        const l = layoutChart(spec, w, h);
        const under = l.labels.filter((t) => t.y > l.plot.y + l.plot.h + 6);
        const left = l.labels.filter((t) => !under.includes(t) && t.rotate !== -90);
        expect(under.length).toBeGreaterThan(0);
        for (const a of left) for (const b of under) expect(touch(a, b), `${spec.type} ${w}: ${a.text} / ${b.text}`).toBe(false);
      }
    }
  });
});

describe("category names", () => {
  it("stay level when they fit shortened", () => {
    const l = layoutChart(downloads, 275, 180);
    expect(l.labels.some((t) => t.rotate === -45)).toBe(false);
    expect(bottom(l).map((t) => t.text)).toEqual(expect.arrayContaining(["MineUI", "Cryo", "q-ring"]));
    expect(labels(l).some((t) => /^Prot.*\.\.\.$/.test(t))).toBe(true);
    const hit = l.hits.find((p) => p.row === 2)!;
    expect(readoutOf(l, hit).title).toBe("ProtonShift");
  });
  it("are not shortened until two read the same", () => {
    const l = layoutChart(chart("bar", [range(4, (i) => `Category number ${i}`, () => 1)]), 275, 180);
    expect(l.labels.filter((t) => t.rotate === -45).length).toBeGreaterThan(0);
  });
  it("take at most 30 % of the height", () => {
    for (const n of [5, 12, 40]) {
      for (const [w, h] of [[275, 180], [431, 269], [560, 420], [300, 100]]) {
        const l = layoutChart(chart("bar", [longNames(n)]), w, h);
        const base = l.plot.y + l.plot.h;
        const low = Math.max(...l.labels.filter((t) => t.y > base + 6).flatMap(corners).map(([, y]) => y));
        expect(low - base).toBeLessThanOrEqual(h * 0.3 + 0.01);
        expect(h - base - 8).toBeLessThanOrEqual(h * 0.3 + 0.01);
      }
    }
  });
});

describe("pie labels", () => {
  it("leave no empty bands at the height the pie asks for", () => {
    for (const w of [275, 431, 560]) {
      const h = pieHeight(systems, w);
      const l = layoutChart(systems, w, h);
      const top = Math.min(l.pie!.cy - l.pie!.r, ...l.labels.map((t) => t.y - 9));
      const low = Math.max(l.pie!.cy + l.pie!.r, ...l.labels.map((t) => t.y + 3));
      expect(top).toBeLessThanOrEqual(16);
      expect(h - low).toBeLessThanOrEqual(17);
      expect(l.pie!.r * 2).toBeGreaterThanOrEqual(w / 2);
    }
    expect(pieHeight(chart("pie", [[["a", 0]]]), 400)).toBe(0);
  });
  it("go under the pie when they would take half the width", () => {
    const l = layoutChart(systems, 275, pieHeight(systems, 275));
    expect(l.labels.map((t) => t.text)).toEqual(["Linux 52%", "Windows 27%", "macOS 12%", "Android 6%", "Other 3%"]);
    for (const t of l.labels) expect(t.y - 9).toBeGreaterThan(l.pie!.cy + l.pie!.r);
    expect(l.slices.every((s) => s.leader === "")).toBe(true);
    expect(layoutChart(systems, 431, 300).slices.every((s) => s.leader !== "")).toBe(true);
  });
  it("carry their slice's colour and stay inside the drawing", () => {
    for (const spec of [systems, chart("pie", [longNames(12)])]) {
      for (const w of [200, 275, 431, 900]) {
        const l = layoutChart(spec, w, Math.min(440, Math.max(180, pieHeight(spec, w))));
        expect(l.keys.map((k) => k.style.color).sort()).toEqual(l.slices.map((s) => s.style.color).sort());
        l.labels.forEach((t, i) => {
          expect(Math.abs(t.y - l.keys[i].y)).toBeLessThan(5);
          for (const [x, y] of corners(t)) {
            expect(x).toBeGreaterThanOrEqual(0);
            expect(x).toBeLessThanOrEqual(w);
            expect(y).toBeLessThanOrEqual(l.height);
          }
        });
      }
    }
  });
  it("have leaders that do not cross the pie", () => {
    const l = layoutChart(chart("pie", [[["Big", 80], ...range(7, (i) => `s${i}`, () => 1)]]), 431, 300);
    const { cx, cy, r } = l.pie!;
    for (const s of l.slices) {
      const [x0, y0, x1, y1] = s.leader.match(/([\d.-]+) ([\d.-]+)L([\d.-]+) ([\d.-]+)$/)!.slice(1).map(Number);
      for (let t = 0; t <= 1; t += 0.05) expect(Math.hypot(x0 + (x1 - x0) * t - cx, y0 + (y1 - y0) * t - cy)).toBeGreaterThan(r);
    }
  });
});

describe("placeReadout", () => {
  const place = (l: ChartLayout, i: number, at = { x: l.hits[i].x, y: l.hits[i].y }): Rect => {
    const size = readoutSize(readoutOf(l, l.hits[i]), l.width);
    return { ...placeReadout(l, l.hits[i], at, size), ...size };
  };
  const specs = { users, downloads, sideways: { ...downloads, horizontal: true }, piled: { ...downloads, stacked: true }, scatter: chart("scatter", [range(30, (i) => i, (i) => (i * 7) % 30)]) };
  for (const [name, spec] of Object.entries(specs)) {
    it(`stays inside and off the hovered mark: ${name}`, () => {
      for (const [w, h] of [[275, 180], [431, 269], [1000, 440]]) {
        const l = layoutChart(spec, w, h);
        l.hits.forEach((hit, i) => {
          const b = place(l, i);
          expect(b.x).toBeGreaterThanOrEqual(0);
          expect(b.y).toBeGreaterThanOrEqual(0);
          expect(b.x + b.w).toBeLessThanOrEqual(w);
          expect(b.y + b.h).toBeLessThanOrEqual(h);
          const mark = l.bars.find((m) => m.series === hit.series && m.row === hit.row) ?? { x: hit.x - 5, y: hit.y - 5, w: 10, h: 10 };
          expect(meets(b, mark), `${w}: ${i}`).toBe(false);
        });
      }
    });
  }
  it("takes the side with more room and leaves the group's other bars free", () => {
    const l = layoutChart(downloads, 431, 269);
    l.hits.forEach((hit, i) => {
      const b = place(l, i);
      if (hit.row === 0) expect(b.x).toBeGreaterThan(hit.x);
      if (hit.row === 3) expect(b.x + b.w).toBeLessThan(hit.x);
      for (const m of l.bars.filter((x) => x.row === hit.row)) expect(meets(b, m)).toBe(false);
    });
  });
  it("is off the pie when a corner is free, else far from the pointer", () => {
    const wide = layoutChart(systems, 560, pieHeight(systems, 560));
    wide.hits.forEach((_, i) => {
      const b = place(wide, i);
      const { cx, cy, r } = wide.pie!;
      expect(Math.hypot(Math.max(b.x - cx, 0, cx - b.x - b.w), Math.max(b.y - cy, 0, cy - b.y - b.h))).toBeGreaterThanOrEqual(r);
    });
    const tight = layoutChart(chart("pie", [[["one", 1]]]), 180, 180);
    const b = placeReadout(tight, tight.hits[0], { x: 20, y: 20 }, { w: 100, h: 60 });
    expect(b).toEqual({ x: 76, y: 116 });
  });
  it("wraps a long title instead of cutting it", () => {
    const l = layoutChart(chart("bar", [[["A category with a name that is much too long for one line", 1]]]), 431, 269);
    const one = layoutChart(chart("bar", [[["A", 1]]]), 431, 269);
    expect(readoutSize(readoutOf(l, l.hits[0]), 431).h).toBe(readoutSize(readoutOf(one, one.hits[0]), 431).h + 16);
  });
});
