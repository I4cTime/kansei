import { describe, expect, it } from "vitest";
import type { SessionBreakdown, SessionThread, UsageBucket, UsageDay } from "../../lib/ipc";
import { allTokens, modelRows, outputSplit, percent, sessionSplit, shortModel, splitLine, sumModels, threadLabel, threadModels } from "./models";

const b = (turns: number, input: number, cacheCreate: number, cacheRead: number, output: number): UsageBucket => ({ turns, input, cacheCreate, cacheRead, output });
const ZERO = b(0, 0, 0, 0, 0);

function thread(kind: "main" | "subagent", models: Record<string, UsageBucket>, agentType: string | null = null): SessionThread {
  const total = Object.values(models).reduce((t, m) => b(t.turns + m.turns, t.input + m.input, t.cacheCreate + m.cacheCreate, t.cacheRead + m.cacheRead, t.output + m.output), ZERO);
  return { kind, agentId: null, agentType, description: null, parentAgentId: null, depth: kind === "main" ? 0 : 1, models, total, toolUses: 0, startTs: null };
}

describe("shortModel", () => {
  it("strips the claude- prefix and a date suffix, by rule", () => {
    expect(shortModel("claude-fable-5-2")).toBe("fable-5-2");
    expect(shortModel("claude-sonnet-4-5-20250929")).toBe("sonnet-4-5");
    expect(shortModel("claude-3-5-haiku@20241022")).toBe("3-5-haiku");
    expect(shortModel("claude-brand-new-model-9")).toBe("brand-new-model-9");
  });
  it("keeps ids it has no rule for", () => {
    expect(shortModel("unknown")).toBe("unknown");
    expect(shortModel("<synthetic>")).toBe("<synthetic>");
    expect(shortModel("gpt-x")).toBe("gpt-x");
    expect(shortModel("claude-")).toBe("claude-");
    // A short number at the end is a version, not a date.
    expect(shortModel("claude-opus-5-5")).toBe("opus-5-5");
  });
});

describe("shares", () => {
  it("percent rounds, marks tiny parts and needs a whole", () => {
    expect(percent(1, 4)).toBe("25");
    expect(percent(1, 1000)).toBe("<1");
    expect(percent(0, 10)).toBe("0");
    expect(percent(5, 0)).toBeNull();
  });
  it("outputSplit adds up to 100 and clamps", () => {
    expect(outputSplit(b(3, 0, 0, 0, 1000), b(1, 0, 0, 0, 220))).toEqual({ main: 78, subagents: 22 });
    expect(outputSplit(b(3, 0, 0, 0, 3), b(1, 0, 0, 0, 1))).toEqual({ main: 67, subagents: 33 });
    expect(outputSplit(b(1, 0, 0, 0, 10), ZERO)).toEqual({ main: 100, subagents: 0 });
    expect(outputSplit(b(1, 0, 0, 0, 10), b(1, 0, 0, 0, 20))).toEqual({ main: 0, subagents: 100 });
    expect(outputSplit(b(1, 5, 0, 0, 0), ZERO)).toBeNull();
    expect(splitLine({ main: 78, subagents: 22 })).toBe("main 78 % / subagents 22 %");
  });
});

describe("modelRows", () => {
  it("sorts by all tokens, then id, with shares of the whole and the subagent part", () => {
    const rows = modelRows(
      { "claude-b": b(1, 10, 0, 0, 10), "claude-a": b(1, 10, 0, 0, 10), "claude-big": b(2, 100, 50, 30, 20), idle: b(0, 0, 0, 0, 0) },
      { "claude-a": b(1, 10, 0, 0, 10) },
    );
    expect(rows.map((r) => r.short)).toEqual(["big", "a", "b"]);
    expect(rows[0].share).toBeCloseTo(200 / 240);
    expect(rows[1].subagents).toEqual(b(1, 10, 0, 0, 10));
    expect(rows[2].subagents).toEqual(ZERO);
    expect(allTokens(rows[0].usage)).toBe(200);
  });
  it("is empty without turns", () => {
    expect(modelRows({})).toEqual([]);
  });
});

describe("sumModels", () => {
  it("sums days, tolerating days without subagent fields", () => {
    const d1: UsageDay = { date: "2026-12-13", total: b(2, 1, 1, 1, 10), projects: {}, models: { x: b(1, 1, 0, 0, 4), y: b(1, 0, 1, 1, 6) }, subagents: b(1, 0, 1, 1, 6), subagentModels: { y: b(1, 0, 1, 1, 6) } };
    const old = { date: "2026-12-14", total: b(1, 2, 0, 0, 5), projects: {}, models: { x: b(1, 2, 0, 0, 5) } } as unknown as UsageDay;
    const s = sumModels([d1, old]);
    expect(s.total).toEqual(b(3, 3, 1, 1, 15));
    expect(s.subagents).toEqual(b(1, 0, 1, 1, 6));
    expect(s.models.x).toEqual(b(2, 3, 0, 0, 9));
    expect(s.subagentModels).toEqual({ y: b(1, 0, 1, 1, 6) });
    expect(outputSplit(s.total, s.subagents)).toEqual({ main: 60, subagents: 40 });
  });
});

describe("session helpers", () => {
  it("splits a session's output and names its threads", () => {
    const main = thread("main", { "claude-fable-5-2": b(3, 1, 1, 1, 30), "claude-opus-5-5": b(1, 9, 9, 9, 5) });
    const sub = thread("subagent", { "claude-sonnet-5-5": b(2, 0, 0, 0, 15) }, "Explore");
    const bd: SessionBreakdown = { sessionId: "s", main, subagents: [sub, thread("subagent", {})], total: b(6, 10, 10, 10, 50), files: 2, bytes: 1 };
    expect(sessionSplit(bd)).toEqual({ main: 70, subagents: 30 });
    expect(threadModels(main)).toBe("fable-5-2, opus-5-5");
    expect(threadLabel(main)).toBe("main");
    expect(threadLabel(sub)).toBe("Explore");
    expect(threadLabel(thread("subagent", {}))).toBe("subagent");
    // Main only: all of it is main.
    expect(sessionSplit({ ...bd, subagents: [], total: main.total })).toEqual({ main: 100, subagents: 0 });
  });
});
