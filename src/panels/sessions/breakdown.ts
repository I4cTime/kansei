// Session breakdown (CONTRACT.md "Model breakdown", Front end): the main
// thread and subagent runs of one session, read on demand when its row is
// expanded and cached by session id. A cached result is kept while the
// transcript keeps its size, and for at least BREAKDOWN_MIN_AGE_MS while a
// live session's transcript grows, so an expanded live row does not reread a
// large session on every list refresh.
import { atom } from "jotai";
import { sessions, type SessionBreakdown } from "../../lib/ipc";
import { store } from "../../app/store";

/** A growing transcript is read again at most this often. */
export const BREAKDOWN_MIN_AGE_MS = 60_000;

export type BreakdownEntry = { bytes: number; at: number; data: SessionBreakdown };

/** Loaded breakdowns by session id. */
export const breakdownsAtom = atom<Map<string, BreakdownEntry>>(new Map());
/** Session ids being read. */
export const breakdownLoadingAtom = atom<Set<string>>(new Set<string>());

/** True when `entry` can be shown for a transcript of `bytes` bytes at `now`. */
export function isFresh(entry: BreakdownEntry | undefined, bytes: number, now: number, minAgeMs = BREAKDOWN_MIN_AGE_MS): boolean {
  if (!entry) return false;
  return entry.bytes === bytes || now - entry.at < minAgeMs;
}

const inflight = new Map<string, Promise<SessionBreakdown>>();

function setLoading(id: string, on: boolean) {
  const next = new Set(store.get(breakdownLoadingAtom));
  if (on) next.add(id);
  else next.delete(id);
  store.set(breakdownLoadingAtom, next);
}

/**
 * The breakdown of session `id` whose transcript has `bytes` bytes: the
 * cached one when fresh (or `force` is false and it is), else read through
 * session_breakdown. Concurrent calls for one id share the read.
 */
export function loadBreakdown(id: string, bytes: number, force = false): Promise<SessionBreakdown> {
  const cached = store.get(breakdownsAtom).get(id);
  if (!force && isFresh(cached, bytes, Date.now())) return Promise.resolve(cached!.data);
  const running = inflight.get(id);
  if (running) return running;
  setLoading(id, true);
  const p = sessions
    .breakdown(id)
    .then((data) => {
      const next = new Map(store.get(breakdownsAtom));
      next.set(id, { bytes, at: Date.now(), data });
      store.set(breakdownsAtom, next);
      return data;
    })
    .finally(() => {
      inflight.delete(id);
      setLoading(id, false);
    });
  inflight.set(id, p);
  return p;
}
