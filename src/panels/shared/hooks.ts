import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useSetAtom } from "jotai";
import { files, type Paths } from "../../lib/ipc";
import { pushToastAtom } from "../../lib/overlay";
import type { WatchArea } from "../../lib/ipc";
import { useAreaReload } from "../../app/watch";

export function errText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  try {
    return JSON.stringify(e);
  } catch {
    return String(e);
  }
}

export function useToast() {
  const push = useSetAtom(pushToastAtom);
  return useMemo(
    () => ({
      info: (text: string) => push({ kind: "info", text }),
      error: (e: unknown, context?: string) => push({ kind: "error", text: (context ? context + ": " : "") + errText(e) }),
    }),
    [push],
  );
}

let pathsPromise: Promise<Paths> | null = null;
export function getPaths(): Promise<Paths> {
  if (!pathsPromise) {
    pathsPromise = files.paths().catch((e) => {
      pathsPromise = null;
      throw e;
    });
  }
  return pathsPromise;
}

export function usePaths(): Paths | null {
  const [p, setP] = useState<Paths | null>(null);
  const toast = useToast();
  useEffect(() => {
    let live = true;
    getPaths().then(
      (x) => live && setP(x),
      (e) => toast.error(e, "Could not resolve Claude paths"),
    );
    return () => {
      live = false;
    };
  }, [toast]);
  return p;
}

/**
 * Load async data on mount (and when deps change), toast errors, expose reload.
 * `refresh()` is the silent reload a file change triggers (CONTRACT.md "File
 * watching"): no spinner, the old data stays until the new data is in, and a
 * failure keeps the old data and toasts once per failure streak. With
 * `opts.watch`, a change in one of those areas calls `refresh()` while the
 * component is mounted (useAreaReload). Only the result of the newest load
 * (by start) lands in `data`; the load function must only return data, never
 * set component state (form drafts seed from `data`: ./draft.ts). `error` is
 * the newest manual load's failure (cleared by a success); with
 * `opts.showsErrors` the component shows it and a manual load does not toast.
 */
export function useLoad<T>(
  fn: (() => Promise<T>) | null,
  deps: unknown[],
  opts: { watch?: readonly WatchArea[]; showsErrors?: boolean } = {},
) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const toast = useToast();
  const seq = useRef(0);
  const failing = useRef(false);
  const fnRef = useRef(fn);
  fnRef.current = fn;
  const showsErrors = !!opts.showsErrors;

  const reload = useCallback(async () => {
    const f = fnRef.current;
    if (!f) return;
    const my = ++seq.current;
    setLoading(true);
    try {
      const v = await f();
      if (my === seq.current) {
        setData(v);
        setError(null);
      }
      failing.current = false;
    } catch (e) {
      if (my === seq.current) {
        setError(errText(e));
        if (!showsErrors) toast.error(e);
      }
      failing.current = true;
    } finally {
      if (my === seq.current) setLoading(false);
    }
  }, [toast, showsErrors]);

  const refresh = useCallback(async () => {
    const f = fnRef.current;
    if (!f) return;
    const my = ++seq.current;
    try {
      const v = await f();
      if (my === seq.current) {
        setData(v);
        setError(null);
      }
      failing.current = false;
    } catch (e) {
      // The old data stays; one toast per failure streak.
      if (my === seq.current && !failing.current) toast.error(e);
      failing.current = true;
    } finally {
      // A manual load that this refresh superseded left its spinner on.
      if (my === seq.current) setLoading(false);
    }
  }, [toast]);

  useAreaReload(opts.watch ?? [], () => void refresh());

  useEffect(() => {
    if (!fnRef.current) {
      setData(null);
      return;
    }
    void reload();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [reload, fn === null, ...deps]);

  return { data, error, loading, reload, refresh, setData };
}

/** Read a JSON object file; missing file -> {}. Throws on invalid JSON. */
export async function readJsonObject(path: string): Promise<Record<string, unknown>> {
  if (!(await files.exists(path))) return {};
  const text = await files.readText(path);
  if (!text.trim()) return {};
  const v: unknown = JSON.parse(text);
  if (!v || typeof v !== "object" || Array.isArray(v)) throw new Error(`${path} is not a JSON object`);
  return v as Record<string, unknown>;
}

export function writeJson(path: string, value: unknown): Promise<null> {
  return files.writeText(path, JSON.stringify(value, null, 2) + "\n");
}
