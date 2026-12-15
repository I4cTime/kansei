import { describe, expect, it } from "vitest";
import { counterText, EMPTY_FIND, HIGHLIGHT_LIMIT, matchColors, queryError, searchOptions, toHex6 } from "./find";

const st = (query: string, results: { index: number; count: number } | null, regex = false) => ({ ...EMPTY_FIND, query, results, regex });

describe("queryError", () => {
  it("accepts any plain query and valid patterns", () => {
    expect(queryError("(", false)).toBeNull();
    expect(queryError("", true)).toBeNull();
    expect(queryError("err(or)?s?", true)).toBeNull();
  });

  it("rejects invalid patterns and patterns that match empty text", () => {
    expect(queryError("(", true)).toBe("Invalid pattern");
    expect(queryError("[a-", true)).toBe("Invalid pattern");
    expect(queryError("a*", true)).toBe("Matches empty text");
    expect(queryError("^", true)).toBe("Matches empty text");
  });
});

describe("counterText", () => {
  it("is empty without a query or before a search", () => {
    expect(counterText(st("", { index: 0, count: 3 }))).toEqual({ text: "", tone: "muted" });
    expect(counterText(st("foo", null))).toEqual({ text: "", tone: "muted" });
  });

  it("counts from 1 and says No results in the danger tone", () => {
    expect(counterText(st("foo", { index: 2, count: 17 }))).toEqual({ text: "3 of 17", tone: "muted" });
    expect(counterText(st("foo", { index: 0, count: 1 }))).toEqual({ text: "1 of 1", tone: "muted" });
    expect(counterText(st("foo", { index: -1, count: 0 }))).toEqual({ text: "No results", tone: "danger" });
  });

  it("shows the total while no match is selected, and the limit as 1000+", () => {
    expect(counterText(st("foo", { index: -1, count: 5 })).text).toBe("5 matches");
    expect(counterText(st("foo", { index: -1, count: 1 })).text).toBe("1 match");
    expect(counterText(st("foo", { index: 4, count: HIGHLIGHT_LIMIT })).text).toBe("5 of 1000+");
  });

  it("shows the pattern error before any results", () => {
    expect(counterText(st("(", { index: 0, count: 2 }, true))).toEqual({ text: "Invalid pattern", tone: "danger" });
  });
});

describe("colours", () => {
  it("normalises CSS colours to #rrggbb", () => {
    expect(toHex6("#ABC")).toBe("#aabbcc");
    expect(toHex6(" #7aa2f7 ")).toBe("#7aa2f7");
    expect(toHex6("#7aa2f74d")).toBe("#7aa2f7");
    expect(toHex6("rgb(255, 0, 16)")).toBe("#ff0010");
    expect(toHex6("rgba(1 2 3 / 50%)")).toBe("#010203");
    expect(toHex6("oklch(0.7 0.1 200)")).toBeNull();
    expect(toHex6("")).toBeNull();
  });

  it("mixes the accent and warn tokens into the background", () => {
    const c = matchColors({ bg: "#000000", accent: "#ffffff", warn: "#ff0000" });
    expect(c).toEqual({ match: "#4d4d4d", matchBorder: "#ffffff", active: "#730000", activeBorder: "#ff0000" });
  });

  it("falls back to the default dark tokens for unreadable values", () => {
    const c = matchColors({ bg: "", accent: "var(--x)", warn: "oklch(1 0 0)" });
    expect(c.matchBorder).toBe("#7aa2f7");
    expect(c.activeBorder).toBe("#e0af68");
    for (const v of Object.values(c)) expect(v).toMatch(/^#[0-9a-f]{6}$/);
  });
});

describe("searchOptions", () => {
  it("maps the flags and always enables decorations", () => {
    const colors = matchColors({ bg: "#0f1115", accent: "#7aa2f7", warn: "#e0af68" });
    const o = searchOptions({ caseSensitive: true, regex: false }, colors, true);
    expect(o).toMatchObject({ caseSensitive: true, regex: false, incremental: true });
    expect(o.decorations).toMatchObject({
      matchBackground: colors.match,
      matchBorder: colors.matchBorder,
      activeMatchBackground: colors.active,
      activeMatchBorder: colors.activeBorder,
    });
    expect(searchOptions({ caseSensitive: false, regex: true }, colors).incremental).toBe(false);
  });
});
