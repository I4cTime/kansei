// The cases src-tauri checks its own validator with: both must give the same
// answer, and the same words, for every one.
import { describe, expect, it } from "vitest";
import raw from "./fixtures/validation.json?raw";
import { CHART_TYPES, parseChartSpec } from "./spec";

type Case = { name: string; input: unknown; ok?: true; error?: string };
const cases = JSON.parse(raw) as Case[];

describe("validation.json", () => {
  it.each(cases.map((c) => [c.name, c] as const))("%s", (_, c) => {
    const r = parseChartSpec(c.input);
    expect(r.ok ? { ok: true } : { error: r.error }).toEqual(c.ok ? { ok: true } : { error: c.error });
  });

  it("has a valid spec of every chart type and no name twice", () => {
    const types = cases.filter((c) => c.ok).map((c) => (c.input as { type: string }).type);
    for (const t of CHART_TYPES) expect(types).toContain(t);
    expect(new Set(cases.map((c) => c.name)).size).toBe(cases.length);
  });
});
