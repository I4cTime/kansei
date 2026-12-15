import { describe, expect, it } from "vitest";
import { ReloadGate, failureToast, knownAreas, watchArgs, watchingAreas, type GateEnv } from "./watchGate";
import type { WatchStatus } from "../lib/ipc";

/** A fake clock and timer list; `tick(ms)` advances and fires due timers. */
function fakeEnv() {
  let now = 1_000;
  let hidden = false;
  let timers: { at: number; fn: () => void; id: number }[] = [];
  let next = 1;
  const env: GateEnv = {
    hidden: () => hidden,
    now: () => now,
    setTimer: (fn, ms) => {
      const id = next++;
      timers.push({ at: now + ms, fn, id });
      return id;
    },
    clearTimer: (id) => {
      timers = timers.filter((t) => t.id !== id);
    },
  };
  return {
    env,
    setHidden: (h: boolean) => (hidden = h),
    tick: (ms: number) => {
      now += ms;
      const due = timers.filter((t) => t.at <= now);
      timers = timers.filter((t) => t.at > now);
      due.forEach((t) => t.fn());
    },
    timerCount: () => timers.length,
  };
}

describe("ReloadGate", () => {
  it("reloads on every bump while visible and unthrottled", () => {
    const f = fakeEnv();
    let runs = 0;
    const g = new ReloadGate(() => runs++, f.env);
    g.bump();
    g.bump();
    expect(runs).toBe(2);
  });

  it("collapses bumps while hidden into one reload when shown", () => {
    const f = fakeEnv();
    let runs = 0;
    const g = new ReloadGate(() => runs++, f.env);
    f.setHidden(true);
    for (let i = 0; i < 10; i++) g.bump();
    expect(runs).toBe(0);
    expect(g.isPending()).toBe(true);
    f.setHidden(false);
    g.flush();
    g.flush();
    expect(runs).toBe(1);
    expect(g.isPending()).toBe(false);
  });

  it("holds a reload while paused (unsaved edits) and runs it once on unpause", () => {
    const f = fakeEnv();
    let runs = 0;
    const g = new ReloadGate(() => runs++, f.env);
    g.setPaused(true);
    g.bump();
    g.bump();
    expect(runs).toBe(0);
    g.setPaused(false);
    expect(runs).toBe(1);
    g.setPaused(false);
    expect(runs).toBe(1);
  });

  it("unpausing without a change does not reload", () => {
    const f = fakeEnv();
    let runs = 0;
    const g = new ReloadGate(() => runs++, f.env);
    g.setPaused(true);
    g.setPaused(false);
    expect(runs).toBe(0);
  });

  it("throttles to minIntervalMs with a trailing reload", () => {
    const f = fakeEnv();
    let runs = 0;
    const g = new ReloadGate(() => runs++, f.env, 60_000);
    g.bump();
    expect(runs).toBe(1);
    g.bump();
    f.tick(1_000);
    g.bump();
    expect(runs).toBe(1);
    expect(f.timerCount()).toBe(1);
    f.tick(58_999);
    expect(runs).toBe(1);
    f.tick(1);
    expect(runs).toBe(2);
    expect(g.isPending()).toBe(false);
  });

  it("a trailing reload that comes due while hidden waits for the document", () => {
    const f = fakeEnv();
    let runs = 0;
    const g = new ReloadGate(() => runs++, f.env, 5_000);
    g.bump();
    g.bump();
    f.setHidden(true);
    f.tick(5_000);
    expect(runs).toBe(1);
    f.setHidden(false);
    g.flush();
    expect(runs).toBe(2);
  });

  it("per-area intervals: sessions at most once per 15 s, projects at once", () => {
    const f = fakeEnv();
    const runs: string[][] = [];
    const g = new ReloadGate((a) => runs.push(a), f.env, { sessions: 15_000 });
    g.bump("sessions");
    expect(runs).toEqual([["sessions"]]);
    // A busy session: an event every 2 s for a minute is four reloads (0, 15, 30, 45 s) plus the trailing one.
    for (let i = 0; i < 30; i++) {
      f.tick(2_000);
      g.bump("sessions");
    }
    f.tick(15_000);
    expect(runs.length).toBe(5);
    // A projects change runs at once even inside the sessions interval, and serves a pending sessions bump.
    g.bump("sessions");
    expect(runs.length).toBe(5);
    g.bump("projects");
    expect(runs.length).toBe(6);
    expect(runs[5].sort()).toEqual(["projects", "sessions"]);
    expect(g.isPending()).toBe(false);
    // The served sessions bump does not come back as a trailing reload.
    f.tick(20_000);
    expect(runs.length).toBe(6);
  });

  it("a shorter pending interval brings the timer forward", () => {
    const f = fakeEnv();
    let runs = 0;
    const g = new ReloadGate(() => runs++, f.env, { sessions: 15_000, memory: 1_000 });
    g.bump("sessions");
    g.bump("sessions");
    expect(runs).toBe(1);
    g.bump("memory");
    f.tick(1_000);
    expect(runs).toBe(2);
    expect(f.timerCount()).toBe(0);
  });

  it("sessions list: at most one sessions reload per 5 s (trailing)", () => {
    const f = fakeEnv();
    let runs = 0;
    const g = new ReloadGate(() => runs++, f.env, 5_000);
    // An event every 2 s (the Rust window) for 60 s.
    for (let i = 0; i <= 30; i++) {
      g.bump("sessions");
      f.tick(2_000);
    }
    f.tick(5_000);
    expect(runs).toBeLessThanOrEqual(13);
    expect(runs).toBeGreaterThanOrEqual(12);
  });

  it("dispose drops the pending reload and its timer", () => {
    const f = fakeEnv();
    let runs = 0;
    const g = new ReloadGate(() => runs++, f.env, 5_000);
    g.bump();
    g.bump();
    g.dispose();
    f.tick(10_000);
    expect(runs).toBe(1);
    expect(f.timerCount()).toBe(0);
  });
});

const status = (over: Partial<WatchStatus> = {}): WatchStatus => ({ running: true, watched: 10, failures: [], ...over });

describe("watchingAreas", () => {
  it("needs the pref, a running watcher and no failure in the areas", () => {
    expect(watchingAreas(status(), true, ["sessions"])).toBe(true);
    expect(watchingAreas(status(), false, ["sessions"])).toBe(false);
    expect(watchingAreas(null, true, ["sessions"])).toBe(false);
    expect(watchingAreas(status({ running: false }), true, ["sessions"])).toBe(false);
    const failing = status({ failures: [{ path: "/h/.claude/projects", reason: "limit", areas: ["sessions", "memory"] }] });
    expect(watchingAreas(failing, true, ["sessions"])).toBe(false);
    expect(watchingAreas(failing, true, ["user"])).toBe(true);
    expect(watchingAreas(failing, true, ["user", "memory"])).toBe(false);
  });
});

describe("knownAreas", () => {
  it("keeps known names once, in order", () => {
    expect(knownAreas(["user", "nope", 3, "user", "sessions"])).toEqual(["user", "sessions"]);
  });
});

describe("watchArgs", () => {
  it("drops the project and roots when off", () => {
    expect(watchArgs(false, "/p", ["/r"])).toEqual({ enabled: false, project: null, roots: [] });
    expect(watchArgs(true, "/p", ["/r"])).toEqual({ enabled: true, project: "/p", roots: ["/r"] });
  });
});

describe("failureToast", () => {
  it("names the first failure and counts the rest", () => {
    expect(failureToast(status(), true)).toBeNull();
    const s = status({
      failures: [
        { path: "/a", reason: "inotify watch limit reached (fs.inotify.max_user_watches)", areas: ["sessions"] },
        { path: "/b", reason: "x", areas: ["user"] },
      ],
    });
    expect(failureToast(s, false)).toBeNull();
    expect(failureToast(s, true)).toBe(
      "File watching is partly off: inotify watch limit reached (fs.inotify.max_user_watches) (/a and 1 more). Affected panels refresh on a timer.",
    );
  });
});
