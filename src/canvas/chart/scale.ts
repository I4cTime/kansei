// Scales, ticks and number and time formats for the charts. Pure.

export type Scale = (v: number) => number;
/** Fewest and most ticks wanted. */
export type TickCount = readonly [min: number, max: number];
export const TICKS: TickCount = [4, 6];

const LOCALE = "en-US";

/** Linear map of a domain onto a pixel range (time uses it with epoch ms). */
export function linearScale(domain: readonly [number, number], range: readonly [number, number]): Scale {
  const span = domain[1] - domain[0];
  const k = span === 0 ? 0 : (range[1] - range[0]) / span;
  return (v) => range[0] + (v - domain[0]) * k;
}

export type BandScale = { step: number; width: number; start: (i: number) => number; center: (i: number) => number };

/** `count` equal bands over a range, each with `padding` (0..1) of its step left free. */
export function bandScale(count: number, range: readonly [number, number], padding = 0): BandScale {
  const step = (range[1] - range[0]) / Math.max(1, count);
  const width = step * (1 - padding);
  const center = (i: number) => range[0] + (i + 0.5) * step;
  return { step, width, center, start: (i) => center(i) - width / 2 };
}

/** Values are held inside this, so that no span or stacked sum overflows. */
const HUGE = 1e300;
export const tame = (v: number) => (Math.abs(v) < 1 / HUGE ? 0 : Math.max(-HUGE, Math.min(HUGE, v)));

/** Min and max of the values, or null when there are none. */
export function extentOf(values: Iterable<number>): [number, number] | null {
  let lo = Infinity;
  let hi = -Infinity;
  for (const v of values) {
    if (v < lo) lo = v;
    if (v > hi) hi = v;
  }
  return lo <= hi ? [lo, hi] : null;
}

export type NiceOptions = {
  /** Keep this end exactly as given instead of rounding it outwards. */
  fixMin?: boolean;
  fixMax?: boolean;
  /** Prefer whole-number steps (the data is all integers). */
  integers?: boolean;
  count?: TickCount;
  /** Ticks allowed beyond `count` when they take away a clear piece of the empty room above the data. */
  stretch?: number;
};
export type Nice = { domain: [number, number]; ticks: number[]; step: number };

/** Opens a range that has no width (one point, all values equal). */
function widen(min: number, max: number, o: NiceOptions): [number, number] {
  const lo = tame(min);
  const hi = tame(max);
  const size = Math.max(Math.abs(lo), Math.abs(hi));
  if (hi - lo > size * 1e-12) return [lo, hi];
  if (size === 0) return o.fixMax && !o.fixMin ? [-1, 0] : [0, 1];
  const pad = size * 0.1;
  return [o.fixMin ? lo : Math.min(lo, hi) - pad, o.fixMax && !o.fixMin ? hi : Math.max(lo, hi) + pad];
}

/**
 * A domain rounded outwards to a 1, 2, 2.5 or 5 x 10^n step, with its ticks.
 * The step is the one that gives the wanted number of ticks and leaves the
 * least room above the data, then below it. Ends held by fixMin and fixMax stay, with the ticks inside.
 */
export function niceTicks(min: number, max: number, options: NiceOptions = {}): Nice {
  const [lo, hi] = widen(min, max, options);
  const [fewest, most] = options.count ?? TICKS;
  const limit = Math.max(most, options.stretch ?? 0);
  const span = hi - lo;
  const low = Math.floor(Math.log10(span / most)) - 1;
  const high = Math.ceil(Math.log10(span / Math.max(1, fewest - 1))) + 1;
  let best: Nice | null = null;
  let bestCost = Infinity;
  for (let e = low; e <= high; e++) {
    for (const m of [1, 2, 2.5, 5]) {
      const step = Number(`${m}e${e}`);
      if (!(step > 0)) continue;
      // A hair of tolerance: 0.3 / 0.1 is not quite 3.
      const a = options.fixMin ? Math.ceil(lo / step - 1e-9) : Math.floor(lo / step + 1e-9);
      const b = options.fixMax ? Math.floor(hi / step + 1e-9) : Math.ceil(hi / step - 1e-9);
      const n = b - a + 1;
      if (n < 1 || n > 50) continue;
      const from = options.fixMin ? lo : a * step;
      const to = options.fixMax ? hi : b * step;
      const off = n < fewest ? fewest - n : n > limit ? n - limit : 0;
      const cost =
        off * 100 +
        (options.integers && !Number.isInteger(step) ? 10 : 0) +
        (to - hi) / span +
        ((lo - from) / span) * 0.25 +
        (n > most ? 0.1 : 0) +
        Math.abs(n - (fewest + most) / 2) * 0.01;
      if (cost >= bestCost) continue;
      bestCost = cost;
      const ticks = Array.from({ length: n }, (_, i) => round((a + i) * step));
      best = { domain: [options.fixMin ? lo : ticks[0], options.fixMax ? hi : ticks[n - 1]], ticks, step };
    }
  }
  return best ?? { domain: [lo, hi], ticks: [lo, hi], step: span };
}

/** Removes the float noise of i * step, and -0. */
const round = (v: number) => Number(v.toPrecision(14)) + 0;

// ---- numbers ----

const formats = new Map<string, Intl.NumberFormat>();
function intl(o: Intl.NumberFormatOptions): Intl.NumberFormat {
  const key = JSON.stringify(o);
  let f = formats.get(key);
  if (!f) formats.set(key, (f = new Intl.NumberFormat(LOCALE, o)));
  return f;
}

/** "12" + "ms" -> "12 ms", "12" + "%" -> "12%". A word gets a space, a symbol none. */
export function withUnit(text: string, unit?: string): string {
  const u = unit?.trim();
  if (!u) return text;
  return /^[\p{L}\d(]/u.test(u) ? `${text} ${u}` : text + u;
}

/**
 * Labels for a set of ticks: compact (1.5K, 2M) with just enough decimals to
 * tell them apart. `plain` keeps numbers under 10,000 as they are and without
 * grouping: an x axis of years reads 2026, not 2.026K.
 */
export function formatTicks(ticks: number[], unit?: string, plain = false): string[] {
  const size = Math.max(0, ...ticks.map(Math.abs));
  let gap = Infinity;
  for (let i = 1; i < ticks.length; i++) gap = Math.min(gap, Math.abs(ticks[i] - ticks[i - 1]) || Infinity);
  if (gap === Infinity) gap = size;
  const scientific = size >= 1e15 || (size > 0 && size < 1e-3);
  const small = plain && size < 10_000;
  const exponent = (v: number) => {
    const a = Math.abs(v);
    if (a === 0 || small) return 0;
    return scientific ? Math.floor(Math.log10(a)) : Math.max(0, Math.min(12, Math.floor(Math.log10(a) / 3 + 1e-12) * 3));
  };
  let digits = 0;
  const exact = (v: number) => {
    const unitSize = 10 ** exponent(v);
    return Math.abs(Number((v / unitSize).toFixed(digits)) - v / unitSize) * unitSize <= gap * 0.01;
  };
  while (digits < 12 && !ticks.every(exact)) digits++;
  const f = intl({ notation: small ? "standard" : scientific ? "scientific" : "compact", useGrouping: false, maximumFractionDigits: digits });
  return ticks.map((v) => withUnit(v === 0 ? "0" : f.format(v), unit));
}

/** One value in full for the hover readout: 1,234.5 ms. */
export function formatValue(v: number, unit?: string): string {
  const a = Math.abs(v);
  const o: Intl.NumberFormatOptions =
    a >= 1e15 || (a > 0 && a < 1e-4)
      ? { notation: "scientific", maximumFractionDigits: 4 }
      : a >= 1
        ? { maximumFractionDigits: a >= 100 ? 2 : 4 }
        : { maximumSignificantDigits: 4 };
  return withUnit(intl(o).format(v + 0), unit);
}

export function formatPercent(share: number): string {
  if (share > 0 && share < 0.001) return "<0.1%";
  return intl({ style: "percent", maximumFractionDigits: 1 }).format(share);
}

// ---- time ----

export type TimeUnit = "ms" | "second" | "minute" | "hour" | "day" | "month" | "year";
export type TimeTicks = { unit: TimeUnit; ticks: number[] };

const SECOND = 1000;
const MINUTE = 60 * SECOND;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

const STEPS: { unit: TimeUnit; every: number; ms: number }[] = [
  ...[1, 5, 15, 30].map((every) => ({ unit: "second" as const, every, ms: every * SECOND })),
  ...[1, 2, 5, 10, 15, 30].map((every) => ({ unit: "minute" as const, every, ms: every * MINUTE })),
  ...[1, 2, 3, 6, 12].map((every) => ({ unit: "hour" as const, every, ms: every * HOUR })),
  ...[1, 2, 7, 14].map((every) => ({ unit: "day" as const, every, ms: every * DAY })),
  ...[1, 2, 3, 6].map((every) => ({ unit: "month" as const, every, ms: every * 30.44 * DAY })),
];

/** Local calendar day as a running number (days since 1970-01-01, a Thursday). */
const dayNumber = (d: Date) => Math.round(Date.UTC(d.getFullYear(), d.getMonth(), d.getDate()) / DAY);

/** The local calendar's multiples of one step inside [from, to], at most `limit` + 1 of them. */
function calendarTicks(from: number, to: number, unit: TimeUnit, every: number, limit: number): number[] {
  const d = new Date(from);
  const out: number[] = [];
  const push = (t: number) => {
    if (t >= from && t <= to && out[out.length - 1] !== t) out.push(t);
  };
  if (unit === "year") {
    for (let y = Math.floor(d.getFullYear() / every) * every; out.length <= limit; y += every) {
      const t = new Date(2000, 0, 1);
      t.setFullYear(y);
      if (!(t.getTime() <= to)) break;
      push(t.getTime());
    }
  } else if (unit === "month") {
    const first = Math.floor(d.getMonth() / every) * every;
    for (let i = 0; out.length <= limit; i++) {
      const t = new Date(d.getFullYear(), first + i * every, 1).getTime();
      if (!(t <= to)) break;
      push(t);
    }
  } else if (unit === "day") {
    // Weeks start on Monday: day -3 was one.
    const shift = every % 7 === 0 ? 3 : 0;
    const n = dayNumber(d) + shift;
    const back = ((n % every) + every) % every;
    for (let i = 0; out.length <= limit; i++) {
      const t = new Date(d.getFullYear(), d.getMonth(), d.getDate() - back + i * every).getTime();
      if (!(t <= to)) break;
      push(t);
    }
  } else if (unit === "hour") {
    // By wall clock, so that 06:00 stays 06:00 across a clock change.
    const first = Math.floor(d.getHours() / every) * every;
    for (let i = 0; out.length <= limit; i++) {
      const t = new Date(d.getFullYear(), d.getMonth(), d.getDate(), first + i * every).getTime();
      if (!(t <= to)) break;
      push(t);
    }
  } else {
    // Whole minutes and seconds line up with the local hour.
    const step = every * (unit === "minute" ? MINUTE : SECOND);
    const base = new Date(d.getFullYear(), d.getMonth(), d.getDate(), d.getHours()).getTime();
    for (let t = base + Math.ceil((from - base) / step) * step; t <= to && out.length <= limit; t += step) push(t);
  }
  return out;
}

/** Ticks on calendar boundaries inside [from, to] (local time), the unit chosen from the span. */
export function timeTicks(from: number, to: number, count: TickCount = TICKS): TimeTicks {
  const span = to - from;
  const [fewest, most] = count;
  if (!(span > 0)) return { unit: "minute", ticks: [from] };
  if (span < fewest * SECOND) {
    const base = Math.floor(from / SECOND) * SECOND;
    const nice = niceTicks(from - base, to - base, { fixMin: true, fixMax: true, integers: true, count });
    return { unit: "ms", ticks: nice.ticks.map((t) => base + t) };
  }
  const years = span / (365.25 * DAY);
  const yearSteps = [1, 2, 5, 10, 20, 25, 50, 100, 200, 500, 1000, 2000, 5000];
  const candidates = [...STEPS, ...yearSteps.map((every) => ({ unit: "year" as const, every, ms: every * 365.25 * DAY }))];
  let best: TimeTicks = { unit: "year", ticks: [] };
  let bestCost = Infinity;
  for (const c of candidates) {
    if (span / c.ms > most * 2 || (c.unit === "year" && c.every > years + 1)) continue;
    const ticks = calendarTicks(from, to, c.unit, c.every, most * 2);
    const n = ticks.length;
    if (n === 0) continue;
    const off = n < fewest ? fewest - n : n > most ? n - most : 0;
    const cost = off * 10 + Math.abs(n - (fewest + most) / 2);
    if (cost < bestCost) {
      bestCost = cost;
      best = { unit: c.unit, ticks };
    }
  }
  return best.ticks.length ? best : { unit: "day", ticks: [from] };
}

/** The coarsest unit that every one of these times falls on (bars over time). */
export function timeUnitOf(times: number[]): TimeUnit {
  const all = (ok: (d: Date) => boolean) => times.every((t) => ok(new Date(t)));
  if (!all((d) => d.getMilliseconds() === 0)) return "ms";
  if (!all((d) => d.getSeconds() === 0)) return "second";
  if (!all((d) => d.getHours() === 0 && d.getMinutes() === 0)) return "minute";
  if (times.length < 2 || !all((d) => d.getDate() === 1)) return "day";
  return all((d) => d.getMonth() === 0) ? "year" : "month";
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const two = (n: number) => String(n).padStart(2, "0");
const dayText = (d: Date) => `${MONTHS[d.getMonth()]} ${d.getDate()}`;

function clock(d: Date, unit: TimeUnit): string {
  let s = `${two(d.getHours())}:${two(d.getMinutes())}`;
  if (unit === "second" || unit === "ms") s += `:${two(d.getSeconds())}`;
  if (unit === "ms") s += `.${String(d.getMilliseconds()).padStart(3, "0")}`;
  return s;
}

/**
 * Short labels for a run of times. The larger unit is named once, where it
 * starts or changes: "Nov 2026, Dec, Jan 2027" or "Jan 5 18:00, 21:00, Jan 6".
 */
export function timeLabels(times: number[], unit: TimeUnit): string[] {
  return times.map((t, i) => {
    const d = new Date(t);
    const prev = i > 0 ? new Date(times[i - 1]) : null;
    const newYear = !prev || prev.getFullYear() !== d.getFullYear();
    if (unit === "year") return String(d.getFullYear());
    if (unit === "month") return newYear ? `${MONTHS[d.getMonth()]} ${d.getFullYear()}` : MONTHS[d.getMonth()];
    if (unit === "day") return prev && newYear ? `${dayText(d)} ${d.getFullYear()}` : dayText(d);
    const newDay = !prev || dayNumber(prev) !== dayNumber(d);
    if (!newDay) return clock(d, unit);
    return prev && d.getHours() === 0 && d.getMinutes() === 0 && d.getSeconds() === 0 && d.getMilliseconds() === 0 ? dayText(d) : `${dayText(d)} ${clock(d, unit)}`;
  });
}

/** One time in full for the hover readout: "Jan 5, 2026" or "Jan 5, 2026 14:30". */
export function formatTime(t: number): string {
  const d = new Date(t);
  const day = `${dayText(d)}, ${d.getFullYear()}`;
  const unit = timeUnitOf([t]);
  return unit === "day" ? day : `${day} ${clock(d, unit)}`;
}
