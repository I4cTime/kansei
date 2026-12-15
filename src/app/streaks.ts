// Failure streaks: a background action that keeps failing (keystrokes to a
// dead pty, a refresh every minute) is reported once when it starts failing,
// and again only after it has worked in between. Pure, see streaks.test.ts.

export class FailureStreaks {
  private failing = new Set<string>();

  /** Record a failure of `key`; true when it starts a streak (report this one). */
  fail(key: string): boolean {
    if (this.failing.has(key)) return false;
    this.failing.add(key);
    return true;
  }

  /** Record a success of `key`: its next failure is reported again. */
  ok(key: string): void {
    this.failing.delete(key);
  }

  /** Forget `key` (its owner is gone). */
  drop(key: string): void {
    this.failing.delete(key);
  }
}

/** The app-wide streaks; keys are namespaced by caller ("pty:<tab key>", "usage:today"). */
export const streaks = new FailureStreaks();
