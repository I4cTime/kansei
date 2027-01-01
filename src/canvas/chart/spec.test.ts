import { describe, expect, it } from "vitest";
import { alignRows, parseChartSpec, parseChartText, parseIsoTime, seriesName, xTypeOf, type ChartSpec } from "./spec";

const one = (data: unknown, more: object = {}) => ({ type: "line", series: [{ name: "a", data }], ...more });
const errorOf = (input: unknown) => {
  const r = parseChartSpec(input);
  return r.ok ? null : r.error;
};
const specOf = (input: unknown): ChartSpec => {
  const r = parseChartSpec(input);
  if (!r.ok) throw new Error(r.error);
  return r.spec;
};

describe("parseChartSpec", () => {
  it("keeps a valid spec and drops unknown keys and nulls", () => {
    const input = { type: "area", title: "x", x: { label: "Day", type: null }, y: { unit: "ms", min: 0 }, series: [{ name: "a", color: "red", data: [["a", 1], ["b", null]] }], stacked: true, horizontal: null };
    expect(specOf(input)).toEqual({ type: "area", x: { label: "Day" }, y: { unit: "ms", min: 0 }, series: [{ name: "a", data: [["a", 1], ["b", null]] }], stacked: true });
  });

  it("accepts the limits and empty data", () => {
    const points = Array.from({ length: 5000 }, (_, i) => [i, i]);
    expect(errorOf({ type: "line", series: Array.from({ length: 12 }, () => ({ name: "s", data: points })) })).toBeNull();
    expect(errorOf(one([]))).toBeNull();
  });

  it("accepts flags that are off on any type", () => {
    expect(errorOf(one([[1, 2]], { stacked: false, horizontal: false }))).toBeNull();
    expect(errorOf(one([[1, 2]], { type: "bar", stacked: true, horizontal: true }))).toBeNull();
  });

  const sparse: unknown[] = [];
  sparse.length = 2;
  sparse[0] = [1, 1];
  const cases: [string, unknown, string][] = [
    ["not an object", [1], "chart must be an object"],
    ["null", null, "chart must be an object"],
    ["no type", { series: [] }, "type must be one of line, area, bar, scatter, pie"],
    ["a bad type", { type: "donut" }, "type must be one of line, area, bar, scatter, pie"],
    ["x", one([], { x: "Day" }), "x must be an object"],
    ["x.label", one([], { x: { label: 1 } }), "x.label must be a string"],
    ["x.type", one([], { x: { type: "date" } }), "x.type must be one of category, number, time"],
    ["y", one([], { y: [] }), "y must be an object"],
    ["y.label", one([], { y: { label: {} } }), "y.label must be a string"],
    ["y.unit", one([], { y: { unit: 5 } }), "y.unit must be a string"],
    ["y.min", one([], { y: { min: "0" } }), "y.min must be a finite number"],
    ["y.max", one([], { y: { max: Infinity } }), "y.max must be a finite number"],
    ["min over max", one([], { y: { min: 2, max: 2 } }), "y.min must be less than y.max"],
    ["stacked", one([], { stacked: "yes" }), "stacked must be true or false"],
    ["horizontal", one([], { horizontal: 1 }), "horizontal must be true or false"],
    ["a stacked line", one([], { stacked: true }), "stacked must be false or left out for type line (only bar and area stack)"],
    ["a horizontal area", one([], { type: "area", horizontal: true }), "horizontal must be false or left out for type area (only bar can be horizontal)"],
    ["no series", { type: "line" }, "series must be an array"],
    ["zero series", { type: "line", series: [] }, "series must have 1 to 12 entries, got 0"],
    ["13 series", { type: "line", series: Array(13).fill({ name: "a", data: [] }) }, "series must have 1 to 12 entries, got 13"],
    ["a series", { type: "line", series: [3] }, "series[0] must be an object"],
    ["a name", { type: "line", series: [{ data: [] }] }, "series[0].name must be a string"],
    ["data", { type: "line", series: [{ name: "a", data: [] }, { name: "b" }] }, "series[1].data must be an array"],
    ["5001 points", one(Array(5001).fill([1, 1])), "series[0].data must have at most 5000 points, got 5001"],
    ["a point", one([[1, 1], 5]), "series[0].data[1] must be an [x, y] pair"],
    ["a long point", one([[1, 1, 1]]), "series[0].data[0] must be an [x, y] pair"],
    ["a hole in the data", one(sparse), "series[0].data[1] must be an [x, y] pair"],
    ["an x", one([[null, 1]]), "series[0].data[0][0] must be a string or a finite number"],
    ["a NaN x", one([[NaN, 1]]), "series[0].data[0][0] must be a string or a finite number"],
    ["a y", one([["a", 1], ["b", "2"]]), "series[0].data[1][1] must be a finite number or null"],
    ["an infinite y", one([["a", Infinity]]), "series[0].data[0][1] must be a finite number or null"],
    ["text for a number x", one([["1", 1]], { x: { type: "number" } }), "series[0].data[0][0] must be a finite number when x.type is number"],
    ["text for a time x", one([["today", 1]], { x: { type: "time" } }), "series[0].data[0][0] must be an ISO 8601 date or date-time string when x.type is time"],
    ["a number for a time x", one([[1767225600, 1]], { x: { type: "time" } }), "series[0].data[0][0] must be an ISO 8601 date or date-time string when x.type is time"],
    ["a pie of two", { type: "pie", series: [{ name: "a", data: [] }, { name: "b", data: [] }] }, "series must have exactly 1 entry for type pie, got 2"],
    ["a negative slice", one([["a", 1], ["b", -1]], { type: "pie" }), "series[0].data[1][1] must be a finite number of 0 or more for type pie"],
    ["a null slice", one([["a", null]], { type: "pie" }), "series[0].data[0][1] must be a finite number of 0 or more for type pie"],
  ];
  it.each(cases)("names the field: %s", (_, input, message) => {
    expect(errorOf(input)).toBe(message);
  });
});

describe("parseChartText", () => {
  it("parses the JSON and then the spec", () => {
    expect(parseChartText(JSON.stringify(one([[1, 2]])))).toEqual({ ok: true, spec: one([[1, 2]]) });
    expect(parseChartText('{"type":"donut"}')).toEqual({ ok: false, error: "type must be one of line, area, bar, scatter, pie" });
  });
  it("says so when it is not JSON", () => {
    for (const text of ["", "{", "chart"]) expect(parseChartText(text)).toEqual({ ok: false, error: "the file is not valid JSON" });
  });
});

describe("xTypeOf", () => {
  const typeOf = (...xs: (string | number)[]) => xTypeOf(specOf(one(xs.map((x) => [x, 1]))));
  it("infers the type from every x", () => {
    expect(typeOf(1, 2.5)).toBe("number");
    expect(typeOf("2026-01-01", "2026-01-02T10:00:00Z")).toBe("time");
    expect(typeOf("2026-01-01", "later")).toBe("category");
    expect(typeOf(1, "2")).toBe("category");
    expect(typeOf("2026")).toBe("category");
    expect(typeOf()).toBe("category");
  });
  it("looks at all series and lets x.type win", () => {
    expect(xTypeOf({ series: [{ name: "a", data: [[1, 1]] }, { name: "b", data: [["x", 1]] }] })).toBe("category");
    expect(xTypeOf(specOf(one([[1, 1]], { x: { type: "category" } })))).toBe("category");
  });
});

describe("parseIsoTime", () => {
  it("reads dates as local days and honours offsets", () => {
    expect(parseIsoTime("2026-03-05")).toBe(new Date(2026, 2, 5).getTime());
    expect(parseIsoTime("2026-03-05T14:30")).toBe(new Date(2026, 2, 5, 14, 30).getTime());
    expect(parseIsoTime("2026-03-05T14:30:15.25Z")).toBe(Date.UTC(2026, 2, 5, 14, 30, 15, 250));
    expect(parseIsoTime("2026-03-05T14:30:00+02:00")).toBe(Date.UTC(2026, 2, 5, 12, 30));
    expect(parseIsoTime("2026-03-05T14:30:00-05:30")).toBe(Date.UTC(2026, 2, 5, 20, 0));
  });
  it("refuses what is not a real date", () => {
    for (const s of ["2026-02-29", "2026-13-01", "2026-00-10", "2026-01-01T24:00", "2026-01-01T10", "2026-01-01 10:00", "20260101", "2026-01", "", "2026-01-01T10:00+25:00"]) expect(parseIsoTime(s)).toBeNull();
    expect(parseIsoTime("2028-02-29")).not.toBeNull();
  });
});

describe("alignRows", () => {
  it("lines series up, sorted for numbers", () => {
    const rows = alignRows({ type: "line", series: [{ name: "a", data: [[3, 30], [1, 10]] }, { name: "b", data: [[2, 5], [3, null]] }] });
    expect(rows).toEqual([
      { x: 1, at: 1, values: [10, undefined] },
      { x: 2, at: 2, values: [undefined, 5] },
      { x: 3, at: 3, values: [30, null] },
    ]);
  });
  it("keeps category order and gives a repeated x its own row", () => {
    const rows = alignRows({ type: "bar", series: [{ name: "a", data: [["z", 1], ["a", 2], ["z", 3]] }] });
    expect(rows.map((r) => [r.x, r.at, r.values[0]])).toEqual([["z", 0, 1], ["a", 1, 2], ["z", 2, 3]]);
  });
});

it("numbers a series without a name", () => {
  expect(seriesName({ series: [{ name: " ", data: [] }] }, 0)).toBe("Series 1");
});
