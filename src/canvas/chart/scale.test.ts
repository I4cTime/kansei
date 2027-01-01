import { describe, expect, it } from "vitest";
import { bandScale, extentOf, formatPercent, formatTicks, formatTime, formatValue, linearScale, niceTicks, timeLabels, timeTicks, timeUnitOf } from "./scale";

const at = (y: number, m = 1, d = 1, h = 0, min = 0, s = 0) => new Date(y, m - 1, d, h, min, s).getTime();

describe("scales", () => {
  it("maps linearly, and a domain without width onto the start", () => {
    const s = linearScale([10, 20], [100, 0]);
    expect([s(10), s(15), s(20)]).toEqual([100, 50, 0]);
    expect(linearScale([5, 5], [10, 90])(5)).toBe(10);
  });
  it("splits a range into padded bands", () => {
    const b = bandScale(4, [0, 200], 0.2);
    expect([b.step, b.width, b.center(0), b.start(1)]).toEqual([50, 40, 25, 55]);
  });
  it("finds the extent, null for nothing", () => {
    expect(extentOf([3, -2, 8])).toEqual([-2, 8]);
    expect(extentOf([])).toBeNull();
  });
});

describe("niceTicks", () => {
  it("rounds outwards to round steps", () => {
    expect(niceTicks(0, 97)).toMatchObject({ domain: [0, 100], ticks: [0, 25, 50, 75, 100] });
    expect(niceTicks(-37, 42).ticks).toEqual([-50, -25, 0, 25, 50]);
    expect(niceTicks(0, 0.3).ticks).toEqual([0, 0.1, 0.2, 0.3]);
  });

  it("gives 4 to 6 ticks around the data for any range", () => {
    let seed = 7;
    const rand = () => (seed = (seed * 48271) % 2147483647) / 2147483647;
    for (let i = 0; i < 3000; i++) {
      const mag = 10 ** (rand() * 30 - 15);
      const a = (rand() - 0.5) * mag;
      const b = a + rand() * mag + mag * 1e-3;
      const n = niceTicks(a, b);
      expect(n.ticks.length).toBeGreaterThanOrEqual(4);
      expect(n.ticks.length).toBeLessThanOrEqual(6);
      expect(n.domain[0]).toBeLessThanOrEqual(a + mag * 1e-9);
      expect(n.domain[1]).toBeGreaterThanOrEqual(b - mag * 1e-9);
    }
  });

  it("opens a range without width", () => {
    for (const v of [42, -42, 1e-9, 1e12]) {
      const { domain, ticks } = niceTicks(v, v);
      expect(domain[0]).toBeLessThan(v);
      expect(domain[1]).toBeGreaterThan(v);
      expect(ticks.length).toBeGreaterThanOrEqual(4);
    }
    expect(niceTicks(0, 0).domain).toEqual([0, 1]);
  });

  it("survives the ends of the number range", () => {
    for (const [a, b] of [[-1.7e308, 1.7e308], [0, 5e-324], [1e300, 1.7e308]]) {
      const { domain, ticks } = niceTicks(a, b);
      expect([...domain, ...ticks].every(Number.isFinite)).toBe(true);
      expect(domain[1]).toBeGreaterThan(domain[0]);
    }
  });

  it("holds the ends it is told to hold, ticks inside", () => {
    const n = niceTicks(3, 97, { fixMin: true, fixMax: true });
    expect(n.domain).toEqual([3, 97]);
    expect(n.ticks).toEqual([20, 40, 60, 80]);
    expect(niceTicks(3, 97, { fixMin: true }).domain).toEqual([3, 100]);
  });

  it("leaves the least room above the data", () => {
    expect(niceTicks(1200, 3100).ticks).toEqual([1000, 1500, 2000, 2500, 3000, 3500]);
    expect(niceTicks(0, 3100, { stretch: 8 })).toMatchObject({ domain: [0, 3500], step: 500 });
    // No more ticks than usual when they save nothing, or without leave.
    expect(niceTicks(0, 2750, { stretch: 8 }).ticks).toEqual([0, 1000, 2000, 3000]);
    expect(niceTicks(0, 3100).ticks).toEqual([0, 1000, 2000, 3000, 4000]);
    expect(niceTicks(0, 3100, { stretch: 8, fixMax: true }).domain).toEqual([0, 3100]);
  });

  it("prefers whole steps for whole numbers", () => {
    expect(niceTicks(0, 10, { integers: true }).ticks.every(Number.isInteger)).toBe(true);
  });
});

describe("number formats", () => {
  it("is compact with the decimals the step needs", () => {
    expect(formatTicks([0, 500, 1000, 1500])).toEqual(["0", "500", "1K", "1.5K"]);
    expect(formatTicks([0, 2e6, 4e6])).toEqual(["0", "2M", "4M"]);
    expect(formatTicks([0, 0.25, 0.5])).toEqual(["0", "0.25", "0.5"]);
    expect(formatTicks([1_000_000, 1_000_500])).toEqual(["1M", "1.0005M"]);
    expect(formatTicks([-20, 0, 20])).toEqual(["-20", "0", "20"]);
  });
  it("turns scientific at both ends", () => {
    expect(formatTicks([0, 1e-9, 2e-9])).toEqual(["0", "1E-9", "2E-9"]);
    expect(formatTicks([0, 5e20])).toEqual(["0", "5E20"]);
  });
  it("appends the unit, a word with a space", () => {
    expect(formatTicks([0, 50], "%")).toEqual(["0%", "50%"]);
    expect(formatTicks([1500], "ms")).toEqual(["1.5K ms"]);
    expect(formatValue(1234.5, "ms")).toBe("1,234.5 ms");
  });
  it("keeps years plain on an x axis", () => {
    expect(formatTicks([2024, 2025, 2026], undefined, true)).toEqual(["2024", "2025", "2026"]);
    expect(formatTicks([0, 50_000], undefined, true)).toEqual(["0", "50K"]);
  });
  it("writes single values and shares", () => {
    expect([formatValue(0), formatValue(-0), formatValue(0.012345), formatValue(3.14159265), formatValue(1e-7)]).toEqual(["0", "0", "0.01235", "3.1416", "1E-7"]);
    expect([formatPercent(0.256), formatPercent(1), formatPercent(0.0001)]).toEqual(["25.6%", "100%", "<0.1%"]);
  });
});

describe("time ticks", () => {
  const cases: [string, number, number, string][] = [
    ["decades", at(1950), at(2026), "year"],
    ["a year", at(2026), at(2026, 12, 31), "month"],
    ["three weeks", at(2026, 3, 2), at(2026, 3, 22), "day"],
    ["five days", at(2026, 6, 1), at(2026, 6, 6), "day"],
    ["a day", at(2026, 6, 1), at(2026, 6, 2), "hour"],
    ["an hour", at(2026, 6, 1, 9, 7), at(2026, 6, 1, 10, 7), "minute"],
    ["a minute", at(2026, 6, 1, 9, 7), at(2026, 6, 1, 9, 8), "second"],
    ["half a second", at(2026), at(2026) + 500, "ms"],
  ];
  it.each(cases)("picks the unit for %s", (_, from, to, unit) => {
    const t = timeTicks(from, to);
    expect(t.unit).toBe(unit);
    expect(t.ticks.length).toBeGreaterThanOrEqual(3);
    expect(t.ticks.length).toBeLessThanOrEqual(6);
    expect(t.ticks.every((x) => x >= from && x <= to)).toBe(true);
  });
  it("stands on calendar boundaries", () => {
    expect(timeTicks(at(2026, 1, 15), at(2026, 6, 20)).ticks).toEqual([2, 3, 4, 5, 6].map((m) => at(2026, m)));
    expect(timeTicks(at(2026, 1, 1), at(2026, 2, 5)).ticks.every((t) => new Date(t).getDay() === 1)).toBe(true);
  });
  it("ends for a span without width and for far years", () => {
    expect(timeTicks(5, 5).ticks).toEqual([5]);
    expect(timeTicks(at(1000), at(9999)).ticks.length).toBeGreaterThan(2);
  });
  it("names the larger unit where it changes", () => {
    expect(timeLabels([at(2026, 11), at(2026, 12), at(2027, 1)], "month")).toEqual(["Nov 2026", "Dec", "Jan 2027"]);
    expect(timeLabels([at(2026, 1, 5, 18), at(2026, 1, 5, 21), at(2026, 1, 6)], "hour")).toEqual(["Jan 5 18:00", "21:00", "Jan 6"]);
    expect(timeLabels([at(2026, 12, 30), at(2027, 1, 1)], "day")).toEqual(["Dec 30", "Jan 1 2027"]);
  });
  it("finds the unit a set of times falls on", () => {
    expect(timeUnitOf([at(2025), at(2026)])).toBe("year");
    expect(timeUnitOf([at(2026, 1), at(2026, 2)])).toBe("month");
    expect(timeUnitOf([at(2026, 1, 1), at(2026, 1, 2)])).toBe("day");
    expect(timeUnitOf([at(2026, 1, 1, 9)])).toBe("minute");
  });
  it("writes one time in full", () => {
    expect(formatTime(at(2026, 1, 5))).toBe("Jan 5, 2026");
    expect(formatTime(at(2026, 1, 5, 14, 30))).toBe("Jan 5, 2026 14:30");
  });
});
