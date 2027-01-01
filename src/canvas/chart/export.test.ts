import { describe, expect, it } from "vitest";
import { chartToCsv, chartToJson, inlineTokens } from "./export";
import { parseChartSpec, type ChartSpec } from "./spec";

describe("chartToCsv", () => {
  it("has one x column and one column per series, a gap empty", () => {
    const spec: ChartSpec = { type: "line", x: { label: "Day" }, series: [{ name: "a", data: [["2026-01-02", 2], ["2026-01-01", 1.5]] }, { name: "b", data: [["2026-01-02", null], ["2026-01-03", -3]] }] };
    expect(chartToCsv(spec)).toBe("Day,a,b\r\n2026-01-01,1.5,\r\n2026-01-02,2,\r\n2026-01-03,,-3\r\n");
  });
  it("quotes commas, quotes and line breaks", () => {
    const spec: ChartSpec = { type: "bar", series: [{ name: 'say "hi"', data: [["a,b", 1], ["two\nlines", 2], ["plain", 3]] }] };
    expect(chartToCsv(spec)).toBe('x,"say ""hi"""\r\n"a,b",1\r\n"two\nlines",2\r\nplain,3\r\n');
  });
  it("keeps every pie slice and every repeated x", () => {
    const data = Array.from({ length: 12 }, (_, i): [string, number] => [`p${i}`, i]);
    expect(chartToCsv({ type: "pie", series: [{ name: "n", data }] }).trim().split("\r\n")).toHaveLength(13);
    expect(chartToCsv({ type: "scatter", series: [{ name: "n", data: [[1, 1], [1, 2]] }] })).toBe("x,n\r\n1,1\r\n1,2\r\n");
  });
});

it("chartToJson round trips through the parser", () => {
  const spec: ChartSpec = { type: "bar", y: { unit: "%" }, series: [{ name: "a", data: [["x", 1]] }], stacked: true };
  expect(parseChartSpec(JSON.parse(chartToJson(spec)))).toEqual({ ok: true, spec });
  expect(chartToJson(spec)).toContain('\n  "type"');
});

it("inlineTokens writes the theme's values in", () => {
  const read = (n: string) => (n === "--t-blue" ? " #7aa2f7" : "");
  expect(inlineTokens("var(--t-blue)", read)).toBe("#7aa2f7");
  expect(inlineTokens("var(--nope, red) var( --t-blue )", read)).toBe("red #7aa2f7");
  expect(inlineTokens("var(--nope)", read)).toBe("currentColor");
  expect(inlineTokens("url(#clip)", read)).toBe("url(#clip)");
});
