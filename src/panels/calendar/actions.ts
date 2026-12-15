// Calendar side effects: read schedule.json at boot, save every change
// through schedule_write (which also renders SCHEDULE.md), keep the date
// current so the Today strip and SCHEDULE.md roll over at midnight, and keep
// today's usage fresh for the Today strip when the Calendar is not loading it
// (while the watcher covers `sessions`: only after a change, at most once a
// minute; otherwise every 5 minutes, CONTRACT.md "File watching").
import { schedule as scheduleIpc, type Schedule } from "../../lib/ipc";
import { store, toastError } from "../../app/store";
import { streaks } from "../../app/streaks";
import { sanitizeSchedule, scheduleAtom, todayAtom, todayYmd } from "./model";
import { USAGE_REFRESH_MS, loadUsage, usageIsStale, usageLoadedAt } from "./usage";
import { lastAreaChange, watchingNow } from "../../app/watch";

/** Wait after boot before the first usage refresh, so it does not compete with the first paint. */
const USAGE_BOOT_DELAY_MS = 3_000;
/**
 * While watching: a sessions change newer than the last load is needed, and
 * that load must be as old as the timer interval was (no more work than before).
 */
const USAGE_WATCH_MIN_MS = USAGE_REFRESH_MS;

/** True when today's usage should be read again now. */
function todayUsageDue(today: string): boolean {
  if (!watchingNow(["sessions"])) return usageIsStale(today);
  const at = usageLoadedAt();
  if (at === null || usageIsStale(today, Date.now(), Number.POSITIVE_INFINITY)) return true;
  return lastAreaChange("sessions") > at && usageIsStale(today, Date.now(), USAGE_WATCH_MIN_MS);
}

/** Load today's usage when it is due (one toast per failure streak). */
function refreshTodayUsage(): void {
  const today = store.get(todayAtom);
  if (document.hidden || !todayUsageDue(today)) return;
  loadUsage(today, today).then(
    () => streaks.ok("usage:today"),
    (e) => {
      if (streaks.fail("usage:today")) toastError(e, "Could not refresh today's usage");
    },
  );
}

export async function loadSchedule(): Promise<void> {
  try {
    store.set(scheduleAtom, sanitizeSchedule(await scheduleIpc.read()));
  } catch (e) {
    toastError(e, "Could not read schedule.json");
  }
}

/** Save the schedule (optimistic; rolled back with a toast on failure). */
export async function saveSchedule(next: Schedule): Promise<boolean> {
  const before = store.get(scheduleAtom);
  store.set(scheduleAtom, next);
  try {
    store.set(scheduleAtom, sanitizeSchedule(await scheduleIpc.write(next)));
    return true;
  } catch (e) {
    const msg = String(e instanceof Error ? e.message : e);
    // schedule.json was written; only SCHEDULE.md failed. Keep the change.
    if (!msg.startsWith("schedule saved")) store.set(scheduleAtom, before);
    toastError(msg, "Could not save the schedule");
    return false;
  }
}

let started = false;
/** At boot: read the schedule and start the clock. */
export function startCalendar(): void {
  if (started) return;
  started = true;
  void loadSchedule();
  window.setTimeout(refreshTodayUsage, USAGE_BOOT_DELAY_MS);
  window.setInterval(() => {
    refreshTodayUsage();
    const now = todayYmd();
    if (store.get(todayAtom) === now) return;
    store.set(todayAtom, now);
    // A new day: Today in SCHEDULE.md moves on too.
    scheduleIpc.render().then(
      () => streaks.ok("schedule:render"),
      (e) => {
        if (streaks.fail("schedule:render")) toastError(e, "Could not update SCHEDULE.md");
      },
    );
  }, 60_000);
}
