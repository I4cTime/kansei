// Form drafts over loaded files (CONTRACT.md "File watching", Reload rules):
// the load function only returns data; the draft is seeded here, in one
// place, from the result useLoad accepted (its seq guard drops stale ones).
// A new result for the same file reseeds an untouched draft and leaves a
// touched one alone (its base stays the result it started from, so the
// save-time conflict check still sees that the disk moved); a result for
// another file (scope or project switch) always reseeds. "Touched" is
// stricter than the panel's `same` (which answers "is there anything to
// save" and may ignore an empty row the user just added): it is structural
// equality with the draft of the base (`sameShape`), after the panel's
// `shapeOf` dropped what holds no input (a hook group without rows).
import { useCallback, useEffect, useState } from "react";

export type SeedDecision = "seed" | "keep";

/** Seed the draft from a new result for `nextKey`, or keep the edit? */
export function seedDecision(seededKey: string | null, nextKey: string, touched: boolean): SeedDecision {
  if (seededKey !== nextKey) return "seed";
  return touched ? "keep" : "seed";
}

/**
 * Structural equality of two drafts. Drafts are plain JSON data (the hooks
 * map, the permission lists, the Claude settings fields), so this compares
 * their JSON with object keys sorted and object entries holding an empty
 * array dropped: a hook event the user added a row to and emptied again
 * (`Stop: []`) is the same shape as no `Stop` at all.
 */
export function sameShape(a: unknown, b: unknown): boolean {
  return JSON.stringify(normal(a)) === JSON.stringify(normal(b));
}

function normal(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(normal);
  if (v && typeof v === "object") {
    const out: Record<string, unknown> = {};
    for (const k of Object.keys(v).sort()) {
      const x = (v as Record<string, unknown>)[k];
      if (x === undefined || (Array.isArray(x) && x.length === 0)) continue;
      out[k] = normal(x);
    }
    return out;
  }
  return v;
}

export type DraftState<T, D> = {
  /** The file the draft belongs to. */
  key: string;
  /** The result the draft was seeded from: dirty check and save conflict check use it. */
  base: T;
  draft: D;
  /** The newest result for this key (Revert goes to it). */
  latest: T;
  /** A newer result came in while the draft was edited. */
  diskMoved: boolean;
  /** The next result seeds whatever the draft holds (after the panel's own save). */
  reseed?: boolean;
};

export type DraftSpec<T, D> = {
  /** Which file a result belongs to (path, or scope and root). */
  keyOf: (data: T) => string;
  /** A fresh draft from a result (must not share objects with it). */
  draftOf: (data: T) => D;
  same: (a: D, b: D) => boolean;
  /** The draft without the parts that hold no input, for the touched check. Default: the draft as is. */
  shapeOf?: (d: D) => D;
};

/** Does the draft have the shape of a fresh one from `data`? */
function hasShapeOf<T, D>(draft: D, data: T, spec: DraftSpec<T, D>): boolean {
  const shape = spec.shapeOf ?? ((d: D) => d);
  return sameShape(shape(draft), shape(spec.draftOf(data)));
}

/** The state after a result arrives. Pure. */
export function onLoaded<T, D>(s: DraftState<T, D> | null, data: T, spec: DraftSpec<T, D>): DraftState<T, D> {
  const key = spec.keyOf(data);
  // Touched: not the shape of the result it started from, nor of the new one
  // (the form's own save without reseedNext), and no reseed asked for.
  const touched = !!s && !s.reseed && !hasShapeOf(s.draft, s.base, spec) && !hasShapeOf(s.draft, data, spec);
  if (!s || seedDecision(s.key, key, touched) === "seed") {
    return { key, base: data, draft: spec.draftOf(data), latest: data, diskMoved: false };
  }
  return { ...s, latest: data, diskMoved: s.diskMoved || data !== s.base };
}

/**
 * The user's edit `fn`. When it brings the draft back to the shape of its base
 * while a newer result is waiting, the form goes to that result at once (as
 * Revert would), so it never sits on stale data without an Unsaved bar. Pure.
 */
export function edited<T, D>(s: DraftState<T, D>, fn: (d: D) => D, spec: DraftSpec<T, D>): DraftState<T, D> {
  const draft = fn(s.draft);
  if (s.diskMoved && hasShapeOf(draft, s.base, spec)) return reverted(s, spec);
  return { ...s, draft };
}

/** Back to the newest result (a clean draft). Pure. */
export function reverted<T, D>(s: DraftState<T, D>, spec: DraftSpec<T, D>): DraftState<T, D> {
  return { key: s.key, base: s.latest, draft: spec.draftOf(s.latest), latest: s.latest, diskMoved: false };
}

/**
 * A form draft over `data` (useLoad's `data`). `currentKey` is the file the
 * panel shows now: until a result for it is in, `base` and `draft` are null,
 * so another scope's data never reaches the form or a save.
 */
export function useDraft<T, D>(data: T | null, currentKey: string, spec: DraftSpec<T, D>) {
  const [state, setState] = useState<DraftState<T, D> | null>(null);
  // `spec` is built inline by callers; its functions are pure, so the first one serves.
  const [s0] = useState(spec);
  useEffect(() => {
    if (data !== null) setState((s) => onLoaded(s, data, s0));
  }, [data, s0]);
  const live = state && state.key === currentKey ? state : null;
  const setDraft = useCallback((fn: (d: D) => D) => setState((s) => (s ? edited(s, fn, s0) : s)), [s0]);
  const revert = useCallback(() => setState((s) => (s ? reverted(s, s0) : s)), [s0]);
  /** Call before reloading after the panel's own save: the next result seeds the draft. */
  const reseedNext = useCallback(() => setState((s) => (s ? { ...s, reseed: true } : s)), []);
  // Dirty (something to save: the Unsaved bar, the paused gate) uses the panel's `same`.
  const dirty = !!live && !s0.same(live.draft, s0.draftOf(live.base));
  return { base: live?.base ?? null, draft: live?.draft ?? null, dirty, diskMoved: !!live?.diskMoved, setDraft, revert, reseedNext };
}
