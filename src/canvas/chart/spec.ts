// Chart spec (CONTRACT.md "Chart spec"): the types, the validation and the x
// type inference. Pure. The Rust side validates with the same rules and the
// same wording when a card is added; this is the defensive second parse.

export const CHART_TYPES = ["line", "area", "bar", "scatter", "pie"] as const;
export const X_TYPES = ["category", "number", "time"] as const;
export const MAX_SERIES = 12;
export const MAX_POINTS = 5000;

export type ChartType = (typeof CHART_TYPES)[number];
export type XType = (typeof X_TYPES)[number];
export type ChartX = string | number;
/** One point; a null y is a gap. */
export type ChartPoint = [x: ChartX, y: number | null];
export type ChartSeries = { name: string; data: ChartPoint[] };
export type ChartSpec = {
  type: ChartType;
  x?: { label?: string; type?: XType };
  y?: { label?: string; unit?: string; min?: number; max?: number };
  series: ChartSeries[];
  stacked?: boolean;
  horizontal?: boolean;
};

export type ParseResult = { ok: true; spec: ChartSpec } | { ok: false; error: string };

const ISO = /^(\d{4})-(\d{2})-(\d{2})(?:T(\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?(Z|[+-]\d{2}:\d{2})?)?$/;

/**
 * Epoch ms of an ISO 8601 date ("2026-01-31") or date-time
 * ("2026-01-31T09:30[:15[.250]][Z|+02:00]"); null for anything else, including
 * days that do not exist. Without an offset the value is local time, a plain
 * date local midnight, so a date is labelled as the day it names.
 */
export function parseIsoTime(s: string): number | null {
  const m = ISO.exec(s);
  if (!m) return null;
  const [year, month, day, hour, minute, second] = m.slice(1, 7).map((v) => Number(v ?? 0));
  const ms = Math.floor(Number(`0.${m[7] ?? 0}`) * 1000);
  if (month < 1 || month > 12 || day < 1 || hour > 23 || minute > 59 || second > 59) return null;
  // setUTCFullYear and setFullYear: the constructors read the years 0 to 99 as 19xx.
  const utc = new Date(0);
  utc.setUTCFullYear(year, month - 1, day);
  if (utc.getUTCMonth() !== month - 1) return null;
  const zone = m[8];
  if (!zone) {
    const local = new Date(2000, 0, 1);
    local.setFullYear(year, month - 1, day);
    local.setHours(hour, minute, second, ms);
    return local.getTime();
  }
  let offset = 0;
  if (zone !== "Z") {
    const h = Number(zone.slice(1, 3));
    const min = Number(zone.slice(4, 6));
    if (h > 23 || min > 59) return null;
    offset = (zone[0] === "-" ? -1 : 1) * (h * 60 + min);
  }
  return utc.getTime() + ((hour * 60 + minute - offset) * 60 + second) * 1000 + ms;
}

/** The x type in force: `x.type`, else inferred from the values. */
export function xTypeOf(spec: Pick<ChartSpec, "x" | "series">): XType {
  if (spec.x?.type) return spec.x.type;
  const all = (ok: (x: ChartX) => boolean) => spec.series.every((s) => s.data.every(([x]) => ok(x)));
  if (!spec.series.some((s) => s.data.length > 0)) return "category";
  if (all((x) => typeof x === "number")) return "number";
  if (all((x) => typeof x === "string" && parseIsoTime(x) !== null)) return "time";
  return "category";
}

/** The name to show for a series; an empty one is numbered. */
export function seriesName(spec: Pick<ChartSpec, "series">, i: number): string {
  return spec.series[i]?.name.trim() || `Series ${i + 1}`;
}

/** One x with every series' value there: undefined = the series has no such point. */
export type Row = { x: ChartX; at: number; values: (number | null | undefined)[] };

/**
 * The series lined up on their x values. Number and time rows are sorted;
 * categories keep the order they first appear in. `at` is the number, the
 * epoch ms or the category's index. An x that repeats within one series gets a
 * row per occurrence, so no value is lost or summed.
 */
export function alignRows(spec: ChartSpec): Row[] {
  const type = xTypeOf(spec);
  const rows = new Map<string, Row>();
  spec.series.forEach((s, si) => {
    const seen = new Map<string, number>();
    for (const [x, y] of s.data) {
      const at = type === "number" ? Number(x) : type === "time" ? (parseIsoTime(String(x)) ?? 0) : 0;
      const id = type === "category" ? String(x) : String(at);
      const nth = seen.get(id) ?? 0;
      seen.set(id, nth + 1);
      const key = `${nth}:${id}`;
      let row = rows.get(key);
      if (!row) {
        row = { x, at: type === "category" ? rows.size : at, values: spec.series.map(() => undefined) };
        rows.set(key, row);
      }
      row.values[si] = y;
    }
  });
  const out = [...rows.values()];
  return type === "category" ? out : out.sort((a, b) => a.at - b.at);
}

class SpecError extends Error {}
const fail = (message: string): never => {
  throw new SpecError(message);
};

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);
const isNum = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);

// Optional fields: a missing one and null mean the same.
function optObject(v: unknown, field: string): Obj | undefined {
  if (v === undefined || v === null) return undefined;
  return isObj(v) ? v : fail(`${field} must be an object`);
}
function optString(v: unknown, field: string): string | undefined {
  if (v === undefined || v === null) return undefined;
  return typeof v === "string" ? v : fail(`${field} must be a string`);
}
function optNumber(v: unknown, field: string): number | undefined {
  if (v === undefined || v === null) return undefined;
  return isNum(v) ? v : fail(`${field} must be a finite number`);
}
function optBool(v: unknown, field: string): boolean | undefined {
  if (v === undefined || v === null) return undefined;
  return typeof v === "boolean" ? v : fail(`${field} must be true or false`);
}
function oneOf<T extends string>(v: unknown, list: readonly T[], field: string): T {
  return list.includes(v as T) ? (v as T) : fail(`${field} must be one of ${list.join(", ")}`);
}

/** Drops undefined entries; undefined when nothing is left. */
function compact<T extends object>(o: T): T | undefined {
  const entries = Object.entries(o).filter(([, v]) => v !== undefined);
  return entries.length ? (Object.fromEntries(entries) as T) : undefined;
}

function parse(input: unknown): ChartSpec {
  if (!isObj(input)) return fail("chart must be an object");
  const type = oneOf(input.type, CHART_TYPES, "type");

  const xIn = optObject(input.x, "x");
  const x = xIn && {
    label: optString(xIn.label, "x.label"),
    type: xIn.type === undefined || xIn.type === null ? undefined : oneOf(xIn.type, X_TYPES, "x.type"),
  };
  const yIn = optObject(input.y, "y");
  const y = yIn && {
    label: optString(yIn.label, "y.label"),
    unit: optString(yIn.unit, "y.unit"),
    min: optNumber(yIn.min, "y.min"),
    max: optNumber(yIn.max, "y.max"),
  };
  if (y?.min !== undefined && y.max !== undefined && y.min >= y.max) fail("y.min must be less than y.max");

  const stacked = optBool(input.stacked, "stacked");
  if (stacked && type !== "bar" && type !== "area") fail(`stacked must be false or left out for type ${type} (only bar and area stack)`);
  const horizontal = optBool(input.horizontal, "horizontal");
  if (horizontal && type !== "bar") fail(`horizontal must be false or left out for type ${type} (only bar can be horizontal)`);

  if (!Array.isArray(input.series)) return fail("series must be an array");
  const count = input.series.length;
  if (count < 1 || count > MAX_SERIES) fail(`series must have 1 to ${MAX_SERIES} entries, got ${count}`);
  if (type === "pie" && count !== 1) fail(`series must have exactly 1 entry for type pie, got ${count}`);

  const series = Array.from(input.series, (s: unknown, i): ChartSeries => {
    const at = `series[${i}]`;
    if (!isObj(s)) return fail(`${at} must be an object`);
    if (typeof s.name !== "string") return fail(`${at}.name must be a string`);
    if (!Array.isArray(s.data)) return fail(`${at}.data must be an array`);
    if (s.data.length > MAX_POINTS) fail(`${at}.data must have at most ${MAX_POINTS} points, got ${s.data.length}`);
    const data = Array.from(s.data, (p: unknown, j): ChartPoint => {
      const pt = `${at}.data[${j}]`;
      if (!Array.isArray(p) || p.length !== 2) return fail(`${pt} must be an [x, y] pair`);
      const px: unknown = p[0];
      const py: unknown = p[1];
      if (typeof px !== "string" && !isNum(px)) return fail(`${pt}[0] must be a string or a finite number`);
      if (x?.type === "number" && typeof px !== "number") fail(`${pt}[0] must be a finite number when x.type is number`);
      if (x?.type === "time" && (typeof px !== "string" || parseIsoTime(px) === null)) {
        fail(`${pt}[0] must be an ISO 8601 date or date-time string when x.type is time`);
      }
      if (type === "pie") {
        if (!isNum(py) || py < 0) return fail(`${pt}[1] must be a finite number of 0 or more for type pie`);
      } else if (py !== null && !isNum(py)) return fail(`${pt}[1] must be a finite number or null`);
      return [px, py as number | null];
    });
    return { name: s.name, data };
  });

  return compact({ type, x: x && compact(x), y: y && compact(y), series, stacked, horizontal }) as ChartSpec;
}

/** A chart card's stored text, parsed and validated again. */
export function parseChartText(text: string): ParseResult {
  let input: unknown;
  try {
    input = JSON.parse(text);
  } catch {
    return { ok: false, error: "the file is not valid JSON" };
  }
  return parseChartSpec(input);
}

/** Validates and normalises a chart spec; unknown keys are dropped. */
export function parseChartSpec(input: unknown): ParseResult {
  try {
    return { ok: true, spec: parse(input) };
  } catch (e) {
    if (e instanceof SpecError) return { ok: false, error: e.message };
    throw e;
  }
}
