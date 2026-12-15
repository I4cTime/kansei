import { describe, expect, it } from "vitest";
import type { ContextItem } from "../../lib/ipc";
import { aboutTokens, barPercent, canOpen, compactNumber, estimateTokens, headline, importedBy, kindLabel, linesLabel, maxLoaded, sectionOf, sortItems, totals } from "./model";

const item = (path: string, over: Partial<ContextItem> = {}): ContextItem => {
  const chars = over.loadedChars ?? 400;
  return {
    path,
    kind: "project",
    parent: null,
    depth: 0,
    bytes: chars,
    chars,
    lines: 10,
    loadedBytes: chars,
    loadedChars: chars,
    loadedLines: 10,
    capped: false,
    onDemand: false,
    counted: true,
    note: null,
    editable: true,
    ...over,
  };
};

const STACK: ContextItem[] = [
  item("/home/me/.claude/CLAUDE.md", { kind: "user", loadedChars: 2400, loadedLines: 42 }),
  item("/home/me/.claude/rules/qring/env.md", { kind: "rule", loadedChars: 650, onDemand: true, counted: false, note: "Has paths" }),
  item("/home/me/.claude/rules/qring/workflow.md", { kind: "rule", loadedChars: 860, loadedLines: 9 }),
  item("/home/me/Develop/CLAUDE.md", { kind: "ancestor", loadedChars: 272, loadedLines: 7 }),
  item("/home/me/Develop/FOCUS.md", { kind: "import", parent: "/home/me/Develop/CLAUDE.md", depth: 1, loadedChars: 8891, loadedLines: 92 }),
  item("/home/me/Develop/qring_dev", { kind: "import", parent: "/home/me/Develop/FOCUS.md", depth: 2, bytes: 0, chars: 0, lines: 0, loadedChars: 0, loadedLines: 0, counted: false, note: "Not found" }),
  item("/home/me/Develop/lab/kansei/CLAUDE.md", { loadedChars: 594, loadedLines: 11 }),
  item("/home/me/Develop/SCHEDULE.md", { kind: "import", parent: "/home/me/Develop/CLAUDE.md", depth: 1, bytes: 2282, chars: 0, loadedChars: 0, counted: false, note: "Already loaded above" }),
  item("/home/me/.claude/projects/x/memory/MEMORY.md", { kind: "memory", lines: 250, loadedChars: 624, loadedLines: 200, capped: true }),
];

describe("estimates", () => {
  it("is characters / 4, rounded", () => {
    expect(estimateTokens(0)).toBe(0);
    expect(estimateTokens(6)).toBe(2); // 1.5 rounds up
    expect(estimateTokens(5)).toBe(1);
    expect(estimateTokens(-3)).toBe(0);
  });

  it("compacts and always says about", () => {
    expect(compactNumber(950)).toBe("950");
    expect(compactNumber(1234)).toBe("1.2k");
    expect(compactNumber(9999)).toBe("10k");
    expect(compactNumber(12_345)).toBe("12k");
    expect(compactNumber(1_500_000)).toBe("1.5M");
    expect(aboutTokens(4)).toBe("about 1 token");
    expect(aboutTokens(4000)).toBe("about 1k tokens");
    expect(aboutTokens(0)).toBe("about 0 tokens");
  });
});

describe("sortItems", () => {
  it("lists counted largest first, then on demand, then what does not load in load order", () => {
    const sorted = sortItems(STACK).map((i) => i.path.split("/").slice(-1)[0]);
    expect(sorted).toEqual(["FOCUS.md", "CLAUDE.md", "workflow.md", "MEMORY.md", "CLAUDE.md", "CLAUDE.md", "env.md", "qring_dev", "SCHEDULE.md"]);
    const counted = sortItems(STACK).filter((i) => i.counted);
    expect(counted.map((i) => i.loadedChars)).toEqual([8891, 2400, 860, 624, 594, 272]);
  });

  it("keeps load order on ties and does not mutate", () => {
    const a = item("/a", { loadedChars: 10 });
    const b = item("/b", { loadedChars: 10 });
    const input = [a, b];
    expect(sortItems(input)).toEqual([a, b]);
    expect(input).toEqual([a, b]);
  });

  it("sections", () => {
    expect(STACK.map(sectionOf)).toEqual(["counted", "onDemand", "counted", "counted", "counted", "skipped", "counted", "skipped", "counted"]);
  });
});

describe("totals", () => {
  it("sums only counted items and reports on demand separately", () => {
    const t = totals(STACK);
    expect(t).toEqual({
      files: 6,
      chars: 2400 + 860 + 272 + 8891 + 594 + 624,
      tokens: Math.round((2400 + 860 + 272 + 8891 + 594 + 624) / 4),
      lines: 42 + 9 + 7 + 92 + 11 + 200,
      onDemandFiles: 1,
      onDemandChars: 650,
      onDemandTokens: 163,
      skipped: 2,
      capped: 1,
    });
    expect(headline(t)).toBe("about 3.4k tokens before your first message");
    expect(totals([])).toMatchObject({ files: 0, tokens: 0, skipped: 0 });
  });
});

describe("bars and labels", () => {
  it("bars are relative to the largest counted item", () => {
    const max = maxLoaded(STACK);
    expect(max).toBe(8891);
    expect(barPercent(STACK[4], max)).toBe(100);
    expect(barPercent(STACK[3], max)).toBe(3);
    expect(barPercent(item("/tiny", { loadedChars: 1 }), max)).toBe(1);
    expect(barPercent(STACK[5], max)).toBe(0);
    expect(barPercent(STACK[0], 0)).toBe(0);
    // An on-demand rule bigger than every counted item still caps at 100.
    expect(barPercent(item("/big", { loadedChars: 20_000, counted: false, onDemand: true }), max)).toBe(100);
  });

  it("kind chip marks user rules", () => {
    expect(kindLabel(STACK[2], "/home/me/.claude")).toBe("user rule");
    expect(kindLabel(STACK[2], "/home/me/.claude/")).toBe("user rule");
    expect(kindLabel(item("/p/.claude/rules/a.md", { kind: "rule" }), "/home/me/.claude")).toBe("rule");
    expect(kindLabel(STACK[4])).toBe("import");
  });

  it("lines, parent and openable", () => {
    expect(linesLabel(STACK[0])).toBe("42 lines");
    expect(linesLabel(item("/one", { loadedLines: 1 }))).toBe("1 line");
    expect(linesLabel(STACK[8])).toBe("200 of 250 lines");
    expect(linesLabel(STACK[7])).toBe("10 lines");
    expect(importedBy(STACK[4])).toBe("imported by CLAUDE.md");
    expect(importedBy(STACK[0])).toBeNull();
    expect(canOpen(STACK[5])).toBe(false);
    expect(canOpen(STACK[7])).toBe(true);
  });
});
