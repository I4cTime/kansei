// File watching, the wiring (CONTRACT.md "File watching"): configure the Rust
// watcher from prefs.watchFiles, the selected project and the scanned
// workspace roots; fan `watch:changed` out to per-area listeners; keep the
// status (`watch:status`) and toast a failure once per streak. Panels use useAreaReload / useWatching (and
// useLoad's `watch` option in src/panels/shared/hooks.ts). Pure parts in
// watchGate.ts.
import { useEffect, useRef } from "react";
import { atom, useAtomValue } from "jotai";
import { WATCH_AREAS, watch as watchIpc, type WatchArea, type WatchStatus } from "../lib/ipc";
import { prefsAtom } from "./prefs";
import { projectAtom, refreshProject } from "./project";
import { treeAtom } from "../panels/projects/workspaceStore";
import { store, toastError } from "./store";
import { streaks } from "./streaks";
import { ReloadGate, failureToast, knownAreas, watchArgs, watchingAreas, type GateEnv, type MinInterval } from "./watchGate";

const zeros = (): Record<WatchArea, number> => Object.fromEntries(WATCH_AREAS.map((a) => [a, 0])) as Record<WatchArea, number>;

/** The last watch_configure / watch_status result; null until the first one. */
export const watchStatusAtom = atom<WatchStatus | null>(null);
/** Events per area since start (one per `watch:changed` naming the area). */
export const areaVersionsAtom = atom<Record<WatchArea, number>>(zeros());

/** Reloads actually run (not events received), by area and by `name:area` (dev driver). */
const reloadCounts = new Map<string, number>();
export function reloadsRun(): Record<string, number> {
  return Object.fromEntries([...reloadCounts].sort(([a], [b]) => a.localeCompare(b)));
}
function countReload(name: string | undefined, areas: readonly (WatchArea | "")[]): void {
  for (const a of areas) {
    if (!a) continue;
    reloadCounts.set(a, (reloadCounts.get(a) ?? 0) + 1);
    if (name) reloadCounts.set(`${name}:${a}`, (reloadCounts.get(`${name}:${a}`) ?? 0) + 1);
  }
}

const listeners = new Map<WatchArea, Set<() => void>>();
const lastChange = zeros();
const waiters: { area: WatchArea; resolve: (v: { area: WatchArea; at: number } | null) => void }[] = [];

/** Call `cb` on every change of `area`; returns the unsubscribe function. */
export function onAreaChanged(area: WatchArea, cb: () => void): () => void {
  let set = listeners.get(area);
  if (!set) listeners.set(area, (set = new Set()));
  set.add(cb);
  return () => set.delete(cb);
}

/** Epoch ms of the last change reported for `area`; 0 when none yet. */
export function lastAreaChange(area: WatchArea): number {
  return lastChange[area];
}

/** Resolve with the next event for `area`, or null after `timeoutMs` (dev driver). */
export function nextAreaChange(area: WatchArea, timeoutMs = 5000): Promise<{ area: WatchArea; at: number } | null> {
  return new Promise((resolve) => {
    const w = { area, resolve };
    waiters.push(w);
    setTimeout(() => {
      const i = waiters.indexOf(w);
      if (i >= 0) {
        waiters.splice(i, 1);
        resolve(null);
      }
    }, timeoutMs);
  });
}

/** Handle one `watch:changed` payload. */
export function dispatchAreas(names: readonly unknown[]): void {
  const areas = knownAreas(names);
  if (areas.length === 0) return;
  const at = Date.now();
  const versions = { ...store.get(areaVersionsAtom) };
  for (const a of areas) {
    versions[a] += 1;
    lastChange[a] = at;
  }
  store.set(areaVersionsAtom, versions);
  // The selected project's `exists` flags (Settings > Project, scope switches).
  if (areas.includes("project")) void refreshProject();
  for (const a of areas) {
    for (const cb of [...(listeners.get(a) ?? [])]) {
      try {
        cb();
      } catch (e) {
        console.error("watch listener failed", e);
      }
    }
    for (let i = waiters.length - 1; i >= 0; i--) {
      if (waiters[i].area === a) waiters.splice(i, 1)[0].resolve({ area: a, at });
    }
  }
}

function setStatus(s: WatchStatus): void {
  store.set(watchStatusAtom, s);
  const text = failureToast(s, store.get(prefsAtom).watchFiles);
  if (text === null) streaks.ok("watch");
  else if (streaks.fail("watch")) toastError(text);
}

/** Re-read watch_status (also after a resync found or cleared failures). */
export async function refreshWatchStatus(): Promise<WatchStatus | null> {
  try {
    const s = await watchIpc.status();
    setStatus(s);
    return s;
  } catch {
    return null;
  }
}

let appliedKey: string | null = null;
let chain: Promise<unknown> = Promise.resolve();

/** Send the current configuration when it differs from the last one applied. */
export function reconfigure(force = false): Promise<unknown> {
  chain = chain.then(async () => {
    const prefs = store.get(prefsAtom);
    // Roots as the last workspace scan found them: watch_configure accepts only scanned roots.
    const roots = (store.get(treeAtom) ?? []).map((n) => n.path);
    const args = watchArgs(prefs.watchFiles, store.get(projectAtom)?.root ?? null, roots);
    const key = JSON.stringify(args);
    if (!force && key === appliedKey) return;
    appliedKey = key;
    try {
      setStatus(await watchIpc.configure(args));
    } catch (e) {
      appliedKey = null;
      const s: WatchStatus = { running: false, watched: 0, failures: [{ path: "watch_configure", reason: String(e instanceof Error ? e.message : e), areas: [...WATCH_AREAS] }] };
      setStatus(s);
    }
  });
  return chain;
}

let started = false;
/** At boot, after prefs load: listen, configure, follow prefs and the selected project. */
export async function startWatch(): Promise<void> {
  if (started) return;
  started = true;
  await watchIpc.onChanged(dispatchAreas);
  await watchIpc.onStatus(setStatus);
  store.sub(prefsAtom, () => void reconfigure());
  store.sub(projectAtom, () => void reconfigure());
  store.sub(treeAtom, () => void reconfigure());
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) void refreshWatchStatus();
  });
  await reconfigure();
}

const browserEnv: GateEnv = {
  hidden: () => document.hidden,
  now: () => Date.now(),
  setTimer: (fn, ms) => window.setTimeout(fn, ms),
  clearTimer: (t) => window.clearTimeout(t as number),
};

export type AreaReloadOptions = {
  /** Hold reloads (unsaved edits); one pending reload runs when unpaused. */
  paused?: boolean;
  /** At most one reload per this many ms (trailing), for every area or per area. */
  minIntervalMs?: MinInterval;
  /** Counted under this name too in `t.watch.reloads()`. */
  name?: string;
};

/**
 * Call `reload` when one of `areas` changes while this component is mounted
 * and the document is visible (a hidden document reloads once when it shows).
 */
export function useAreaReload(areas: readonly WatchArea[], reload: () => void, opts: AreaReloadOptions = {}): void {
  const reloadRef = useRef(reload);
  reloadRef.current = reload;
  const pausedRef = useRef(!!opts.paused);
  pausedRef.current = !!opts.paused;
  const gateRef = useRef<ReloadGate | null>(null);
  const key = areas.join(",");
  const interval = JSON.stringify(opts.minIntervalMs ?? 0);
  const name = opts.name;

  useEffect(() => {
    if (!key) return;
    const gate = new ReloadGate(
      (served) => {
        countReload(name, served);
        reloadRef.current();
      },
      browserEnv,
      JSON.parse(interval) as MinInterval,
    );
    gate.setPaused(pausedRef.current);
    gateRef.current = gate;
    const offs = (key.split(",") as WatchArea[]).map((a) => onAreaChanged(a, () => gate.bump(a)));
    const onVisible = () => gate.flush();
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      offs.forEach((off) => off());
      document.removeEventListener("visibilitychange", onVisible);
      gate.dispose();
      if (gateRef.current === gate) gateRef.current = null;
    };
  }, [key, interval, name]);

  useEffect(() => {
    gateRef.current?.setPaused(!!opts.paused);
  }, [opts.paused]);
}

/** True while the watcher covers `areas` (pref on, running, none of them failing). */
export function useWatching(areas: readonly WatchArea[]): boolean {
  const status = useAtomValue(watchStatusAtom);
  const enabled = useAtomValue(prefsAtom).watchFiles;
  return watchingAreas(status, enabled, areas);
}

/** The same outside React. */
export function watchingNow(areas: readonly WatchArea[]): boolean {
  return watchingAreas(store.get(watchStatusAtom), store.get(prefsAtom).watchFiles, areas);
}
