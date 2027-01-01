// Chart layout (CONTRACT.md "Chart spec"): a parsed spec and a size in, every
// coordinate of the drawing out. Pure, no DOM and no text measuring: widths are
// estimated from character counts. The view is ChartView.tsx.
import { alignRows, seriesName, xTypeOf, type ChartSpec, type Row, type XType } from "./spec";
import {
  bandScale,
  extentOf,
  formatPercent,
  formatTicks,
  formatTime,
  formatValue,
  linearScale,
  niceTicks,
  tame,
  timeLabels,
  timeTicks,
  timeUnitOf,
  type Nice,
  type Scale,
  type TickCount,
} from "./scale";

/** Text size of every label, in px. */
export const FONT_PX = 11;
/** Estimated width of an average character, as a share of the font size (on the wide side for a UI sans). */
export const CHAR_EM = 0.58;
/** The layout's rhythm: margins and gaps are multiples of it. */
export const GAP = 8;
/** Height of a legend row, an axis label row and a line of tick labels. */
const ROW = 16;
/** More slices than this are grouped, the smallest as "Other" (which counts as one). */
export const MAX_SLICES = 8;
/** A line shows its points when they are at least this far apart. */
const DOT_SPACING = 16;
const MAX_BAR = 48;
const MIN_W = 120;
const MIN_H = 80;

// ---- series styles ----

/**
 * The order with the largest smallest CIEDE2000 distance among the first 2, 3
 * and 4 series, over both bundled themes, for normal vision, deuteranopia and
 * protanopia (Machado 2009): 43.7, 12.8 and 5.6. Green and yellow (0.9) and
 * blue and magenta (0.3) look alike to some readers, so each pair's second
 * colour comes last.
 */
const TOKENS = ["blue", "yellow", "red", "cyan", "green", "magenta"];

export type SeriesStyle = {
  /** A CSS colour: `var(--t-blue)`. */
  color: string;
  /** Series 7 to 12 use the bright tokens, which many themes set equal to the
   * normal ones: dashed lines and paler fills keep them apart. */
  second: boolean;
};

export function seriesStyle(i: number): SeriesStyle {
  const n = ((i % 12) + 12) % 12;
  return { color: `var(--t-${n >= 6 ? "b" : ""}${TOKENS[n % 6]})`, second: n >= 6 };
}

const OTHER_STYLE: SeriesStyle = { color: "var(--fg-muted)", second: false };

// ---- the drawing ----

export type Rect = { x: number; y: number; w: number; h: number };
export type Line = { x1: number; y1: number; x2: number; y2: number };
export type Label = { x: number; y: number; text: string; anchor: "start" | "middle" | "end"; /** Degrees around (x, y). */ rotate?: number };
export type PathMark = { series: number; d: string };
export type BarMark = Rect & { series: number; row: number };
export type SliceMark = { index: number; name: string; value: number; share: number; style: SeriesStyle; d: string; /** Radians, clockwise from 12 o'clock. */ from: number; to: number; leader: string };
export type LegendItem = { series: number; name: string; style: SeriesStyle; /** Left edge of the swatch and the middle of the row. */ x: number; y: number };
/** A data point with its place in the drawing. `row` groups the points that share an x. */
export type Hit = { series: number; row: number; x: number; y: number; value: number };

export type ChartLayout = {
  type: ChartSpec["type"];
  width: number;
  height: number;
  plot: Rect;
  /** Nothing to draw (no points, all gaps, a pie that sums to zero). */
  empty: boolean;
  grid: Line[];
  axes: Line[];
  /** Tick, category, slice and axis labels. */
  labels: Label[];
  areas: PathMark[];
  lines: PathMark[];
  /** Points as zero-length subpaths, to be stroked with round caps. */
  dots: PathMark[];
  bars: BarMark[];
  /** The bars again as one path per series. */
  barPaths: PathMark[];
  slices: SliceMark[];
  legend: LegendItem[];
  hits: Hit[];
  horizontal: boolean;
  pie: { cx: number; cy: number; r: number } | null;
  /** What the readout needs to put a hit into words. */
  info: { rows: Row[]; xType: XType; unit?: string; names: string[] };
};

/** Estimated width in px; CJK and emoji count as a full em. */
export function textWidth(text: string, px = FONT_PX): number {
  let em = 0;
  for (const ch of text) em += ch.codePointAt(0)! >= 0x1100 ? 1 : CHAR_EM;
  return em * px;
}

/** Cuts a text to a width, with "..." at the end when something was cut. */
export function fitText(text: string, width: number): string {
  if (textWidth(text) <= width) return text;
  const chars = [...text];
  while (chars.length > 1 && textWidth(`${chars.join("")}...`) > width) chars.pop();
  return `${chars.join("").trimEnd()}...`;
}

const n1 = (v: number) => String(Math.round(v * 10) / 10 + 0);

type Spot = { at: number; text: string; width: number };

/** True when neighbours, `GAP` apart at least, do not touch. */
function fits(spots: Spot[]): boolean {
  return spots.every((s, i) => i === 0 || s.at - s.width / 2 - (spots[i - 1].at + spots[i - 1].width / 2) >= GAP);
}

/** Centred labels under a horizontal axis, pushed inside the drawing's edges. */
function spotsOf(at: number[], texts: string[], width: number): Spot[] {
  return at.map((x, i) => {
    const w = textWidth(texts[i]);
    return { at: Math.max(w / 2 + 2, Math.min(width - w / 2 - 2, x)), text: texts[i], width: w };
  });
}

/** Every k-th label with the smallest k that fits; `label` names the ones that stay. */
function thin(at: number[], label: (kept: number[]) => string[], width: number): Spot[] {
  const all = at.map((_, i) => i);
  for (let k = 1; k < at.length; k++) {
    const kept = all.filter((i) => i % k === 0);
    const spots = spotsOf(kept.map((i) => at[i]), label(kept), width);
    if (fits(spots)) return spots;
  }
  return at.length ? spotsOf([at[0]], label([0]), width) : [];
}

function legendOf(names: string[], width: number, height: number): { items: LegendItem[]; rows: number } {
  if (names.length < 2) return { items: [], rows: 0 };
  let best: { items: LegendItem[]; rows: number } | null = null;
  // Shorter names before a legend that eats the chart, but only when cutting them saves a row.
  for (const cap of [200, 120, 80]) {
    const items: LegendItem[] = [];
    let x = GAP * 2;
    let row = 0;
    names.forEach((full, series) => {
      const name = fitText(full, Math.min(cap, width - GAP * 6));
      const w = GAP * 2 + textWidth(name);
      if (x > GAP * 2 && x + w > width - GAP * 2) {
        x = GAP * 2;
        row++;
      }
      items.push({ series, name, style: seriesStyle(series), x, y: GAP + row * ROW + ROW / 2 });
      x += w + GAP * 2;
    });
    if (!best || row + 1 < best.rows) best = { items, rows: row + 1 };
    if (best.rows * ROW <= height * 0.25) break;
  }
  return best!;
}

function blank(spec: ChartSpec, width: number, height: number, rows: Row[], xType: XType, names: string[]): ChartLayout {
  return {
    type: spec.type,
    width,
    height,
    plot: { x: GAP * 2, y: GAP * 2, w: width - GAP * 4, h: height - GAP * 4 },
    empty: true,
    grid: [],
    axes: [],
    labels: [],
    areas: [],
    lines: [],
    dots: [],
    bars: [],
    barPaths: [],
    slices: [],
    legend: [],
    hits: [],
    horizontal: false,
    pie: null,
    info: { rows, xType, unit: spec.y?.unit, names },
  };
}

/** The whole drawing for a spec at a size. */
export function layoutChart(spec: ChartSpec, width: number, height: number): ChartLayout {
  const w = Math.max(MIN_W, width || 0);
  const h = Math.max(MIN_H, height || 0);
  return spec.type === "pie" ? layoutPie(spec, w, h) : layoutPlot(spec, w, h);
}

// ---- line, area, bar, scatter ----

/** A value's extent on the value axis; `gap` rows have none. */
type Seg = { from: number; to: number; /** Interpolated: part of the shape, not a data point. */ filled?: boolean } | null;

/**
 * Bottom and top of every value, per series and row. Stacked bars pile the
 * positive values up and the negative ones down from zero; stacked areas are
 * running sums, where a series without a point at some x is read off its own
 * line there (a null stays a gap and adds nothing).
 */
export function segmentsOf(spec: ChartSpec, rows: Row[]): Seg[][] {
  const up = rows.map(() => 0);
  const down = rows.map(() => 0);
  return spec.series.map((_, s) => {
    const values = rows.map((r): { v: number; filled?: boolean } | null => {
      const v = r.values[s];
      return typeof v === "number" ? { v: tame(v) } : null;
    });
    if (!spec.stacked) return values.map((e) => e && { from: 0, to: e.v });
    if (spec.type === "area") {
      let last = -1;
      rows.forEach((r, i) => {
        if (r.values[s] === undefined) return;
        const a = last >= 0 ? values[last] : null;
        const b = values[i];
        if (a && b) {
          for (let k = last + 1; k < i; k++) {
            const t = (rows[k].at - rows[last].at) / (r.at - rows[last].at || 1);
            values[k] = { v: a.v + (b.v - a.v) * t, filled: true };
          }
        }
        last = i;
      });
    }
    return values.map((e, i) => {
      if (!e) return null;
      const pile = spec.type === "bar" && e.v < 0 ? down : up;
      const from = pile[i];
      pile[i] = tame(from + e.v);
      return { from, to: pile[i], filled: e.filled };
    });
  });
}

function valueNice(spec: ChartSpec, segs: Seg[][], count: TickCount): Nice {
  const zero = spec.type === "bar" || !!spec.stacked;
  const values: number[] = [];
  let integers = true;
  for (const list of segs) {
    for (const seg of list) {
      if (!seg) continue;
      values.push(seg.to);
      integers &&= Number.isInteger(seg.to);
    }
  }
  if (zero) values.push(0);
  let [lo, hi] = extentOf(values) ?? [0, 1];
  let { min, max } = spec.y ?? {};
  // Bars start at zero, whatever the spec says.
  if (spec.type === "bar") {
    if (min !== undefined) min = Math.min(0, min);
    if (max !== undefined) max = Math.max(0, max);
    if (min === max) min = max = undefined;
  }
  if (min !== undefined) lo = tame(min);
  if (max !== undefined) hi = tame(max);
  // One given end beyond all the data: open the other side.
  if (lo >= hi && min !== undefined && max === undefined) hi = lo + Math.max(Math.abs(lo) * 0.1, 1);
  if (lo >= hi && max !== undefined && min === undefined) lo = hi - Math.max(Math.abs(hi) * 0.1, 1);
  return niceTicks(lo, hi, { fixMin: min !== undefined, fixMax: max !== undefined, integers, count });
}

const COUNTS: TickCount[] = [[4, 6], [3, 4], [2, 3]];

function layoutPlot(spec: ChartSpec, width: number, height: number): ChartLayout {
  const xType = xTypeOf(spec);
  const rows = alignRows(spec);
  const names = spec.series.map((_, i) => seriesName(spec, i));
  const out = blank(spec, width, height, rows, xType, names);
  const segs = segmentsOf(spec, rows);
  if (!segs.some((list) => list.some(Boolean))) return out;
  out.empty = false;

  const bar = spec.type === "bar";
  const flat = bar && !!spec.horizontal;
  out.horizontal = flat;
  const unit = spec.y?.unit;
  const legend = legendOf(names, width, height);
  out.legend = legend.items;
  const top = legend.rows ? GAP + legend.rows * ROW + GAP : GAP * 2;

  // The axis labels: x belongs to the bottom axis, except for horizontal bars.
  const bottomTitle = (flat ? spec.y?.label : spec.x?.label)?.trim();
  const leftTitle = (flat ? spec.x?.label : spec.y?.label)?.trim();
  const leftPad = GAP + (leftTitle ? ROW : 0);
  const bottomPad = GAP + (bottomTitle ? ROW : 0);
  const right = width - GAP * 2;

  // Categories, and for bars every x, sit in bands. Repeated categories of a
  // scatter share one; elsewhere each row is its own.
  const banded = bar || xType === "category";
  let bandOf = rows.map((_, i) => i);
  let bandX = rows.map((r) => r.x);
  if (banded && spec.type === "scatter") {
    const at = new Map<string, number>();
    bandX = [];
    bandOf = rows.map((r) => {
      const key = String(r.x);
      if (!at.has(key)) {
        at.set(key, bandX.length);
        bandX.push(r.x);
      }
      return at.get(key)!;
    });
  }
  const times = xType === "time" && banded ? rows.map((r) => r.at) : [];
  const bandUnit = timeUnitOf(times);
  const bandLabels = (kept: number[]): string[] => {
    if (xType === "time") return timeLabels(kept.map((i) => times[i]), bandUnit);
    if (xType === "number") return formatTicks(kept.map((i) => rows[i].at), undefined, true);
    return kept.map((i) => String(bandX[i]));
  };

  let plot: Rect;
  let vScale: Scale;
  let nice: Nice;
  let center: (row: number) => number;
  let band = bandScale(1, [0, 1]);

  if (flat) {
    // Bands down the left side, values along the bottom.
    const all = bandLabels(bandX.map((_, i) => i));
    const labelW = Math.min(width * 0.4, Math.max(...all.map((t) => textWidth(t))) + 1);
    const x = leftPad + labelW + GAP;
    plot = { x, y: top, w: right - x, h: height - bottomPad - ROW - top };
    nice = valueNice(spec, segs, COUNTS[0]);
    let spots: Spot[] = [];
    for (const count of COUNTS) {
      nice = valueNice(spec, segs, count);
      const s = linearScale(nice.domain, [plot.x, plot.x + plot.w]);
      spots = spotsOf(nice.ticks.map(s), formatTicks(nice.ticks, unit), width);
      if (fits(spots)) break;
    }
    vScale = linearScale(nice.domain, [plot.x, plot.x + plot.w]);
    if (!fits(spots)) spots = thin(nice.ticks.map(vScale), (kept) => formatTicks(kept.map((i) => nice.ticks[i]), unit), width);
    const base = plot.y + plot.h;
    for (const s of spots) out.labels.push({ x: s.at, y: base + ROW - 2, text: s.text, anchor: "middle" });
    for (const t of nice.ticks) out.grid.push({ x1: vScale(t), x2: vScale(t), y1: plot.y, y2: base });
    band = bandScale(bandX.length, [plot.y, base], 0.25);
    center = (r) => band.center(bandOf[r]);
    const every = Math.max(1, Math.ceil((FONT_PX + 3) / band.step));
    const kept = bandX.map((_, i) => i).filter((i) => i % every === 0);
    bandLabels(kept).forEach((text, i) => {
      out.labels.push({ x: plot.x - GAP, y: band.center(kept[i]) + FONT_PX * 0.35, text: fitText(text, labelW), anchor: "end" });
    });
  } else {
    // Fewer value ticks when the plot is low.
    const room = height - top - bottomPad - ROW;
    nice = valueNice(spec, segs, room >= 96 ? COUNTS[0] : room >= 56 ? COUNTS[1] : COUNTS[2]);
    const valueTexts = formatTicks(nice.ticks, unit);
    const labelW = Math.min(width * 0.3, Math.max(0, ...valueTexts.map((t) => textWidth(t))) + 1);
    let x = leftPad + labelW + GAP;
    let bottom = bottomPad + ROW;
    let spots: Spot[] = [];
    let slanted: Label[] = [];

    if (banded) {
      const all = bandX.map((_, i) => i);
      band = bandScale(all.length, [x, right], bar ? 0.25 : 0);
      const at = all.map(band.center);
      const texts = bandLabels(all);
      if (xType !== "category") spots = thin(at, bandLabels, width);
      else if (fits(spotsOf(at, texts, width))) spots = spotsOf(at, texts, width);
      else {
        // Crowded names turn by 45 degrees; when even those touch, every k-th stays.
        const slope = Math.SQRT1_2;
        const reach = Math.min(112, height * 0.35) / slope;
        const cut = texts.map((t) => fitText(t, reach));
        x = Math.min(width * 0.35, Math.max(x, textWidth(cut[0]) * slope - band.step / 2 + GAP));
        band = bandScale(all.length, [x, right], bar ? 0.25 : 0);
        const every = Math.max(1, Math.ceil((FONT_PX + 4) / slope / band.step));
        const kept = all.filter((i) => i % every === 0);
        slanted = kept.map((i) => {
          const cx = band.center(i) + 3;
          return { x: cx, y: 0, text: fitText(cut[i], (cx - 4) / slope), anchor: "end", rotate: -45 };
        });
        bottom = bottomPad + GAP + Math.max(...slanted.map((l) => textWidth(l.text))) * slope + 4;
      }
      center = (r) => band.center(bandOf[r]);
    } else {
      const ats = rows.filter((r) => r.values.some((v) => typeof v === "number")).map((r) => tame(r.at));
      const [lo, hi] = extentOf(ats)!;
      let domain: [number, number] = [lo, hi];
      const scatter = spec.type === "scatter";
      let ticks: number[] = [];
      if (xType === "time") {
        // A single time gets a day around it; scatter points keep off the edges.
        const pad = hi === lo ? 12 * 3_600_000 : scatter ? (hi - lo) * 0.03 : 0;
        domain = [lo - pad, hi + pad];
      }
      const range: [number, number] = [x, right];
      let label: (kept: number[]) => string[] = () => [];
      for (const count of COUNTS) {
        if (xType === "time") {
          const t = timeTicks(domain[0], domain[1], count);
          ticks = t.ticks;
          label = (kept) => timeLabels(kept.map((i) => ticks[i]), t.unit);
        } else {
          const hold = !scatter && hi > lo;
          const n = niceTicks(lo, hi, { fixMin: hold, fixMax: hold, integers: ats.every(Number.isInteger), count });
          domain = n.domain;
          ticks = n.ticks;
          label = (kept) => formatTicks(kept.map((i) => ticks[i]), undefined, true);
        }
        const s = linearScale(domain, range);
        spots = spotsOf(ticks.map(s), label(ticks.map((_, i) => i)), width);
        if (fits(spots)) break;
      }
      const s = linearScale(domain, range);
      if (!fits(spots)) spots = thin(ticks.map(s), label, width);
      center = (r) => s(tame(rows[r].at));
      if (scatter) for (const t of ticks) out.grid.push({ x1: s(t), x2: s(t), y1: top, y2: 0 });
    }

    plot = { x, y: top, w: right - x, h: Math.max(24, height - bottom - top) };
    const base = plot.y + plot.h;
    for (const g of out.grid) g.y2 = base;
    vScale = linearScale(nice.domain, [base, plot.y]);
    nice.ticks.forEach((t, i) => {
      out.grid.push({ x1: plot.x, x2: right, y1: vScale(t), y2: vScale(t) });
      out.labels.push({ x: plot.x - GAP, y: vScale(t) + FONT_PX * 0.35, text: fitText(valueTexts[i], labelW), anchor: "end" });
    });
    for (const s of spots) out.labels.push({ x: s.at, y: base + ROW - 2, text: s.text, anchor: "middle" });
    for (const l of slanted) out.labels.push({ ...l, y: base + GAP + 4 });
  }

  out.plot = plot;
  const base = plot.y + plot.h;
  if (leftTitle) out.labels.push({ x: GAP + FONT_PX / 2 + 2, y: plot.y + plot.h / 2, text: fitText(leftTitle, plot.h), anchor: "middle", rotate: -90 });
  if (bottomTitle) out.labels.push({ x: plot.x + plot.w / 2, y: height - GAP, text: fitText(bottomTitle, plot.w), anchor: "middle" });

  // The axis line stands where the marks stand: at zero when it is in view,
  // else at the low end of the values.
  const [vMin, vMax] = nice.domain;
  const inside = (v: number) => Math.max(vMin, Math.min(vMax, v));
  const zero = vScale(inside(0));
  const grounded = bar || spec.type === "area";
  const line = (v: number): Line => (flat ? { x1: v, x2: v, y1: plot.y, y2: base } : { x1: plot.x, x2: plot.x + plot.w, y1: v, y2: v });
  out.axes.push(line(grounded ? zero : vScale(vMin)));

  // ---- marks ----
  segs.forEach((list, series) => {
    list.forEach((seg, row) => {
      if (!seg || seg.filled) return;
      const v = vScale(inside(seg.to));
      const c = center(row);
      const value = rows[row].values[series] as number;
      // A point outside a given y.min or y.max is not in the picture (a bar still is, cut off).
      const edge = (vMax - vMin) * 1e-9;
      if (!bar && (seg.to < vMin - edge || seg.to > vMax + edge)) return;
      out.hits.push({ series, row, value, x: flat ? v : c, y: flat ? c : v });
    });
  });

  if (bar) {
    const lanes = spec.stacked ? 1 : spec.series.length;
    const lane = Math.min(MAX_BAR, band.width / lanes);
    const gap = lane >= 6 ? 2 : lane >= 3 ? 1 : 0;
    const size = Math.max(0.5, lane - (spec.stacked ? 0 : gap));
    const offset = new Map<number, number>();
    segs.forEach((list, series) => {
      let d = "";
      list.forEach((seg, row) => {
        if (!seg) return;
        const a = vScale(inside(seg.from));
        const b = vScale(inside(seg.to));
        const along = center(row) + (spec.stacked ? 0 : (series - (lanes - 1) / 2) * lane);
        let lo = Math.min(a, b);
        let len = Math.abs(a - b);
        // Stacked segments: a hairline of surface at the end away from zero's side.
        if (spec.stacked && seg.from !== 0 && len > 3) {
          if (a < b) lo += 1;
          len -= 1;
        }
        const r: BarMark = flat ? { series, row, x: lo, y: along - size / 2, w: len, h: size } : { series, row, x: along - size / 2, y: lo, w: size, h: len };
        out.bars.push(r);
        offset.set(series * rows.length + row, along);
        if (len > 0) d += `M${n1(r.x)} ${n1(r.y)}h${n1(r.w)}v${n1(r.h)}h${n1(-r.w)}z`;
      });
      if (d) out.barPaths.push({ series, d });
    });
    for (const hit of out.hits) {
      const along = offset.get(hit.series * rows.length + hit.row)!;
      if (flat) hit.y = along;
      else hit.x = along;
    }
    return out;
  }

  if (spec.type === "scatter") {
    spec.series.forEach((_, series) => {
      const d = out.hits.filter((p) => p.series === series).map(dot).join("");
      if (d) out.dots.push({ series, d });
    });
    return out;
  }

  const most = Math.max(...segs.map((list) => list.filter((s) => s && !s.filled).length));
  const showDots = most <= Math.max(1, plot.w / DOT_SPACING);
  segs.forEach((list, series) => {
    // Runs between gaps. A row this series does not have is no gap, just no point.
    const runs: { x: number; lo: number; hi: number }[][] = [[]];
    list.forEach((seg, row) => {
      if (seg) runs[runs.length - 1].push({ x: center(row), lo: spec.stacked ? vScale(seg.from) : zero, hi: vScale(seg.to) });
      else if (rows[row].values[series] === null) runs.push([]);
    });
    const poly = (pts: [number, number][]) => pts.map(([px, py], i) => `${i ? "L" : "M"}${n1(px)} ${n1(py)}`).join("");
    const drawn = runs.filter((run) => run.length > 1);
    if (spec.type === "area" && drawn.length) {
      out.areas.push({
        series,
        d: drawn.map((run) => `${poly([...run.map((p): [number, number] => [p.x, p.hi]), ...run.map((p): [number, number] => [p.x, p.lo]).reverse()])}Z`).join(""),
      });
    }
    if (drawn.length) out.lines.push({ series, d: drawn.map((run) => poly(run.map((p) => [p.x, p.hi]))).join("") });
    // A lone point between two gaps has no line: it always gets its dot.
    const lone = new Set(runs.filter((run) => run.length === 1).map((run) => `${run[0].x}:${run[0].hi}`));
    const d = out.hits
      .filter((p) => p.series === series && (showDots || lone.has(`${p.x}:${p.y}`)))
      .map(dot)
      .join("");
    if (d) out.dots.push({ series, d });
  });
  return out;
}

const dot = (p: { x: number; y: number }) => `M${n1(p.x)} ${n1(p.y)}h.01`;

// ---- pie ----

export type Slice = { name: string; value: number; other: boolean };

/** The slices to draw: zeros left out, and beyond MAX_SLICES the smallest summed as "Other", last. */
export function pieSlices(spec: ChartSpec): Slice[] {
  const all = spec.series[0].data.filter(([, y]) => y !== null && tame(y) > 0).map(([x, y]) => ({ name: String(x), value: tame(y as number), other: false }));
  if (all.length <= MAX_SLICES) return all;
  const kept = new Set([...all].sort((a, b) => b.value - a.value).slice(0, MAX_SLICES - 1));
  const rest = all.filter((s) => !kept.has(s));
  return [...all.filter((s) => kept.has(s)), { name: "Other", value: rest.reduce((sum, s) => tame(sum + s.value), 0), other: true }];
}

function layoutPie(spec: ChartSpec, width: number, height: number): ChartLayout {
  const slices = pieSlices(spec);
  const rows: Row[] = slices.map((s, at) => ({ x: s.name, at, values: [s.value] }));
  const out = blank(spec, width, height, rows, "category", [seriesName(spec, 0)]);
  const biggest = Math.max(0, ...slices.map((s) => s.value));
  if (biggest === 0) return out;
  out.empty = false;
  // Against the biggest slice first, so that the sum cannot overflow.
  const total = slices.reduce((sum, s) => sum + s.value / biggest, 0);
  const shares = slices.map((s) => s.value / biggest / total);

  // Labels stand left and right of the pie, next to their slices.
  const cap = width * 0.3;
  const texts = slices.map((s, i) => {
    const pct = ` ${formatPercent(shares[i])}`;
    return fitText(s.name, cap - textWidth(pct)) + pct;
  });
  const side = Math.max(...texts.map((t) => textWidth(t))) + GAP * 3;
  const r = Math.max(16, Math.min(height / 2 - GAP * 2, width / 2 - side));
  const cx = width / 2;
  const cy = height / 2;
  out.pie = { cx, cy, r };
  out.plot = { x: cx - r, y: cy - r, w: r * 2, h: r * 2 };

  const at = (angle: number, radius: number): [number, number] => [cx + Math.sin(angle) * radius, cy - Math.cos(angle) * radius];
  const text = ([x, y]: [number, number]) => `${n1(x)} ${n1(y)}`;
  let angle = 0;
  const spots = slices.map((s, i) => {
    const from = angle;
    const to = i === slices.length - 1 ? Math.PI * 2 : from + shares[i] * Math.PI * 2;
    angle = to;
    const mid = (from + to) / 2;
    const arc = (end: number, large: number) => `A${n1(r)} ${n1(r)} 0 ${large} 1 ${text(at(end, r))}`;
    const d =
      slices.length === 1
        ? `M${text(at(0, r))}${arc(Math.PI, 1)}${arc(Math.PI * 2, 1)}Z`
        : `M${text([cx, cy])}L${text(at(from, r))}${arc(to, to - from > Math.PI ? 1 : 0)}Z`;
    out.slices.push({ index: i, name: s.name, value: s.value, share: shares[i], style: s.other ? OTHER_STYLE : seriesStyle(i), d, from, to, leader: "" });
    const [hx, hy] = at(mid, r * 0.6);
    out.hits.push({ series: 0, row: i, value: s.value, x: hx, y: hy });
    return { i, mid, right: mid <= Math.PI, y: at(mid, r + GAP)[1] };
  });

  for (const right of [true, false]) {
    const list = spots.filter((s) => s.right === right).sort((a, b) => a.y - b.y);
    const line = Math.min(FONT_PX + 4, (height - GAP) / Math.max(1, list.length));
    // Push touching labels down, then back up from the bottom edge.
    let limit = GAP;
    for (const s of list) limit = (s.y = Math.max(s.y, limit)) + line;
    limit = height - GAP;
    for (const s of [...list].reverse()) limit = (s.y = Math.min(s.y, limit)) - line;
    const dir = right ? 1 : -1;
    for (const s of list) {
      const lx = cx + dir * (r + GAP * 2);
      out.slices[s.i].leader = `M${text(at(s.mid, r + 2))}L${text([lx - dir * 4, s.y])}`;
      out.labels.push({ x: lx, y: s.y + FONT_PX * 0.35, text: texts[s.i], anchor: right ? "start" : "end" });
    }
  }
  return out;
}

// ---- hover ----

/**
 * The data point nearest to a pointer position, null outside the plot. Lines,
 * areas and bars go by the x axis first (the category axis for horizontal
 * bars), scatter by plain distance, a pie by the slice under the pointer.
 */
export function nearestPoint(layout: ChartLayout, px: number, py: number): Hit | null {
  if (layout.pie) {
    const { cx, cy, r } = layout.pie;
    if (Math.hypot(px - cx, py - cy) > r) return null;
    const angle = (Math.atan2(px - cx, cy - py) + Math.PI * 2) % (Math.PI * 2);
    const slice = layout.slices.find((s) => angle >= s.from && angle < s.to);
    return slice ? layout.hits[slice.index] : null;
  }
  const { plot, hits, horizontal, type } = layout;
  if (px < plot.x - GAP || px > plot.x + plot.w + GAP || py < plot.y - GAP || py > plot.y + plot.h + GAP) return null;
  let best: Hit | null = null;
  let bestMain = Infinity;
  let bestCross = Infinity;
  for (const p of hits) {
    const dx = Math.abs(p.x - px);
    const dy = Math.abs(p.y - py);
    const main = type === "scatter" ? Math.hypot(dx, dy) : horizontal ? dy : dx;
    const cross = type === "scatter" ? 0 : horizontal ? dx : dy;
    if (main < bestMain - 0.01 || (main <= bestMain + 0.01 && cross < bestCross)) {
      best = p;
      bestMain = main;
      bestCross = cross;
    }
  }
  return best;
}

export type ReadoutRow = { series: number; name: string; value: string; style: SeriesStyle; active: boolean };
export type Readout = { title: string; rows: ReadoutRow[] };

/** The hover readout in words: the x, and the value of every series there (scatter and pie: of the point). */
export function readoutOf(layout: ChartLayout, hit: Hit): Readout {
  const { rows, xType, unit, names } = layout.info;
  const row = rows[hit.row];
  const title = xType === "time" ? formatTime(row.at) : xType === "number" ? (Math.abs(row.at) < 10_000 ? formatTicks([row.at], undefined, true)[0] : formatValue(row.at)) : String(row.x);
  if (layout.pie) {
    const s = layout.slices[hit.row];
    return { title: s.name, rows: [{ series: 0, name: names[0], value: `${formatValue(s.value, unit)} (${formatPercent(s.share)})`, style: s.style, active: true }] };
  }
  const out: ReadoutRow[] = [];
  row.values.forEach((v, series) => {
    if (typeof v !== "number" || (layout.type === "scatter" && series !== hit.series)) return;
    out.push({ series, name: names[series], value: formatValue(v, unit), style: seriesStyle(series), active: series === hit.series });
  });
  return { title, rows: out };
}
