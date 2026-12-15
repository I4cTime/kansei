import { describe, expect, it } from "vitest";
import { FailureStreaks } from "./streaks";

describe("FailureStreaks", () => {
  it("reports the first failure of a streak only", () => {
    const s = new FailureStreaks();
    expect([s.fail("a"), s.fail("a"), s.fail("a")]).toEqual([true, false, false]);
  });

  it("starts a new streak after a success", () => {
    const s = new FailureStreaks();
    s.fail("a");
    s.ok("a");
    expect(s.fail("a")).toBe(true);
    expect(s.fail("a")).toBe(false);
  });

  it("keeps keys apart", () => {
    const s = new FailureStreaks();
    expect(s.fail("pty:1")).toBe(true);
    expect(s.fail("pty:2")).toBe(true);
    s.ok("pty:1");
    expect(s.fail("pty:2")).toBe(false);
  });

  it("forgets a dropped key", () => {
    const s = new FailureStreaks();
    s.fail("a");
    s.drop("a");
    expect(s.fail("a")).toBe(true);
  });

  it("success without a failure is harmless", () => {
    const s = new FailureStreaks();
    s.ok("a");
    expect(s.fail("a")).toBe(true);
  });
});
