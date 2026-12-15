// File watching, the pure part (CONTRACT.md "File watching"): when a panel
// reloads after its areas changed, whether a panel can rely on the watcher,
// and the failure toast text. Tested in watchGate.test.ts; the wiring
// (event, configure, hooks) is in watch.ts.
import { WATCH_AREAS, type WatchArea, type WatchStatus } from "../lib/ipc";

export type GateEnv = {
  /** The document is hidden: reloads wait until it shows again. */
  hidden: () => boolean;
  now: () => number;
  setTimer: (fn: () => void, ms: number) => unknown;
  clearTimer: (t: unknown) => void;
};

/** A gate's minimum gap between reloads: one for every area, or per area (missing: 0). */
export type MinInterval = number | Partial<Record<WatchArea, number>>;

/**
 * One panel's reload trigger. `bump(area)` (an area changed) reloads at once
 * when the document is visible, the gate is not paused and the area's minimum
 * interval has passed since the gate's last reload; otherwise one reload is
 * pending, however many bumps arrive. Any reload serves every pending area,
 * so a slow area (sessions on Projects) never reloads more often than its
 * interval, while a fast one (projects) reloads at once. A pending reload
 * runs on `flush()` (the document became visible), on unpause, or when the
 * smallest pending interval has passed. `run` gets the areas it serves.
 */
export class ReloadGate {
  private pending = new Set<WatchArea | "">();
  private paused = false;
  private last = Number.NEGATIVE_INFINITY;
  private timer: unknown = null;
  private timerAt = 0;

  constructor(
    private readonly run: (areas: (WatchArea | "")[]) => void,
    private readonly env: GateEnv,
    private readonly minIntervalMs: MinInterval = 0,
  ) {}

  private interval(a: WatchArea | ""): number {
    const m = this.minIntervalMs;
    if (typeof m === "number") return m;
    return a === "" ? 0 : (m[a] ?? 0);
  }

  bump(area: WatchArea | "" = ""): void {
    this.pending.add(area);
    this.flush();
  }

  flush(): void {
    if (this.pending.size === 0 || this.paused || this.env.hidden()) return;
    const now = this.env.now();
    const wait = Math.min(...[...this.pending].map((a) => this.last + this.interval(a) - now));
    if (wait > 0) {
      const at = now + wait;
      if (this.timer !== null && this.timerAt <= at) return;
      if (this.timer !== null) this.env.clearTimer(this.timer);
      this.timerAt = at;
      this.timer = this.env.setTimer(() => {
        this.timer = null;
        this.flush();
      }, wait);
      return;
    }
    if (this.timer !== null) this.env.clearTimer(this.timer);
    this.timer = null;
    const served = [...this.pending];
    this.pending.clear();
    this.last = now;
    this.run(served);
  }

  setPaused(paused: boolean): void {
    this.paused = paused;
    if (!paused) this.flush();
  }

  /** True while a reload waits (hidden, paused or inside the interval). */
  isPending(): boolean {
    return this.pending.size > 0;
  }

  dispose(): void {
    if (this.timer !== null) this.env.clearTimer(this.timer);
    this.timer = null;
    this.pending.clear();
  }
}

/** The pref is on, the watcher runs, and no failure names one of `areas`. */
export function watchingAreas(status: WatchStatus | null, enabled: boolean, areas: readonly WatchArea[]): boolean {
  if (!enabled || !status?.running) return false;
  return !status.failures.some((f) => f.areas.some((a) => areas.includes(a)));
}

/** Known area names from an event payload (unknown names dropped, order kept, no duplicates). */
export function knownAreas(names: readonly unknown[]): WatchArea[] {
  const out: WatchArea[] = [];
  for (const n of names) if ((WATCH_AREAS as readonly unknown[]).includes(n) && !out.includes(n as WatchArea)) out.push(n as WatchArea);
  return out;
}

/** The configuration watch_configure gets, as a comparable key and its args. */
export function watchArgs(enabled: boolean, project: string | null, roots: readonly string[]): { enabled: boolean; project: string | null; roots: string[] } {
  return enabled ? { enabled, project, roots: [...roots] } : { enabled: false, project: null, roots: [] };
}

/** The toast for a status that has failures while watching is on; null when there is nothing to say. */
export function failureToast(status: WatchStatus | null, enabled: boolean): string | null {
  if (!enabled || !status || status.failures.length === 0) return null;
  const f = status.failures[0];
  const more = status.failures.length > 1 ? ` and ${status.failures.length - 1} more` : "";
  return `File watching is partly off: ${f.reason} (${f.path}${more}). Affected panels refresh on a timer.`;
}
