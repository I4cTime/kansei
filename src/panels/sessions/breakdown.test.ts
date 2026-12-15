import { beforeEach, describe, expect, it, vi } from "vitest";
import type { SessionBreakdown } from "../../lib/ipc";

const ipc = vi.hoisted(() => ({ breakdown: vi.fn<(id: string) => Promise<SessionBreakdown>>() }));
vi.mock("../../lib/ipc", () => ({ sessions: ipc }));

import { store } from "../../app/store";
import { BREAKDOWN_MIN_AGE_MS, breakdownLoadingAtom, breakdownsAtom, isFresh, loadBreakdown } from "./breakdown";

const ZERO = { turns: 0, input: 0, cacheCreate: 0, cacheRead: 0, output: 0 };
const main = { kind: "main" as const, agentId: null, agentType: null, description: null, parentAgentId: null, depth: 0, models: {}, total: ZERO, toolUses: 0, startTs: null };
const data = (id: string): SessionBreakdown => ({ sessionId: id, main, subagents: [], total: ZERO, files: 1, bytes: 10 });

describe("isFresh", () => {
  it("keeps a result while the size holds, or while it is young", () => {
    const e = { bytes: 100, at: 1_000, data: data("a") };
    expect(isFresh(undefined, 100, 1_000)).toBe(false);
    expect(isFresh(e, 100, 1_000 + 10 * BREAKDOWN_MIN_AGE_MS)).toBe(true);
    expect(isFresh(e, 200, 1_000 + BREAKDOWN_MIN_AGE_MS - 1)).toBe(true);
    expect(isFresh(e, 200, 1_000 + BREAKDOWN_MIN_AGE_MS)).toBe(false);
  });
});

describe("loadBreakdown", () => {
  beforeEach(() => {
    ipc.breakdown.mockReset();
    store.set(breakdownsAtom, new Map());
    store.set(breakdownLoadingAtom, new Set());
  });

  it("reads once, shares a running read and serves the cache after", async () => {
    ipc.breakdown.mockImplementation(async (id) => data(id));
    const [a, b] = await Promise.all([loadBreakdown("s1", 5), loadBreakdown("s1", 5)]);
    expect(a).toBe(b);
    expect(ipc.breakdown).toHaveBeenCalledTimes(1);
    expect(ipc.breakdown).toHaveBeenCalledWith("s1");
    expect(store.get(breakdownsAtom).get("s1")?.bytes).toBe(5);
    expect(store.get(breakdownLoadingAtom).size).toBe(0);
    await loadBreakdown("s1", 5);
    expect(ipc.breakdown).toHaveBeenCalledTimes(1);
    // force reads again.
    await loadBreakdown("s1", 5, true);
    expect(ipc.breakdown).toHaveBeenCalledTimes(2);
  });

  it("rejects on a failed read and caches nothing", async () => {
    ipc.breakdown.mockRejectedValue("this session has no transcript");
    await expect(loadBreakdown("s2", 1)).rejects.toBe("this session has no transcript");
    expect(store.get(breakdownsAtom).has("s2")).toBe(false);
    expect(store.get(breakdownLoadingAtom).size).toBe(0);
  });
});
