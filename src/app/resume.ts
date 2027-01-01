// Resume on restart (CONTRACT.md "Resume on restart"): pure rules, tested in
// resume.test.ts. Each tab remembers the newest Claude session id seen on its
// pty (activity.ts feeds it); tabs.json keeps it as an optional `sessionId`
// per tab; terminals.ts asks session_resumable and merges `--resume <id>` into
// the spawn args of a restored Claude tab. The persisted args never change.
//
// Type imports and pure modules only, so the tests need no Tauri.
import type { TabActivity } from "../lib/ipc";
import type { Tab } from "./tabState";
import { canvasIdOf } from "../canvas/model";

/** The logical Claude command (prefs.ts CLAUDE; repeated here to keep this module free of Tauri imports). */
const CLAUDE = "claude";

/** A Claude Code session id: 8-4-4-4-12 hex (what sessions.rs `looks_like_uuid` accepts). */
export const SESSION_ID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** `v` when it is a session id, else null. */
export function sessionIdOf(v: unknown): string | null {
  return typeof v === "string" && SESSION_ID_RE.test(v) ? v : null;
}

/**
 * One entry of tabs.json `tabs`. `sessionId` is absent when the tab has none (and in files written before it);
 * `canvas` (the tab's canvas id) in files written before the canvas, `canvasOpen` while the pane is closed.
 */
export type TabEntry = { title: string; cwd: string; command: string; args: string[]; sessionId?: string; canvas?: string; canvasOpen?: boolean };

/** Parse one tabs.json entry; null when it lacks a string cwd or command. A malformed sessionId or canvas id is dropped. */
export function parseTabEntry(raw: unknown): TabEntry | null {
  if (!raw || typeof raw !== "object") return null;
  const t = raw as Record<string, unknown>;
  if (typeof t.cwd !== "string" || typeof t.command !== "string") return null;
  const entry: TabEntry = {
    title: typeof t.title === "string" ? t.title : "",
    cwd: t.cwd,
    command: t.command,
    args: Array.isArray(t.args) ? t.args.filter((a): a is string => typeof a === "string") : [],
  };
  const id = sessionIdOf(t.sessionId);
  if (id) entry.sessionId = id;
  const canvas = canvasIdOf(t.canvas);
  if (canvas) entry.canvas = canvas;
  if (t.canvasOpen === true) entry.canvasOpen = true;
  return entry;
}

/** The tabs.json entry for a tab; `sessionId` only when the tab has one, `canvasOpen` only when it is open. */
export function tabEntry(tab: Pick<Tab, "title" | "cwd" | "command" | "args" | "sessionId"> & Partial<Pick<Tab, "canvas" | "canvasOpen">>): TabEntry {
  const entry: TabEntry = { title: tab.title, cwd: tab.cwd, command: tab.command, args: tab.args };
  if (tab.sessionId) entry.sessionId = tab.sessionId;
  if (tab.canvas) entry.canvas = tab.canvas;
  if (tab.canvasOpen) entry.canvasOpen = true;
  return entry;
}

/** The entries with a repeated `canvas` id removed after its first tab (a copied entry), so the restore makes a new one. */
export function uniqueCanvases(entries: readonly TabEntry[]): TabEntry[] {
  const seen = new Set<string>();
  return entries.map((e) => {
    if (!e.canvas) return e;
    if (!seen.has(e.canvas)) {
      seen.add(e.canvas);
      return e;
    }
    const { canvas: _repeated, ...rest } = e;
    return rest;
  });
}

/** Flags that pick the conversation; replaced by `--resume <id>`. */
const RESUME_FLAGS = new Set(["--resume", "-r"]);
/** Flags that only make sense with the conversation they came with. */
const DROPPED_FLAGS = new Set(["--continue", "-c", "--fork-session"]);

/**
 * `args` with `--resume <id>` first. An existing `--resume <old>`, `-r <old>`
 * or `--resume=<old>` is removed (a bare `--resume` / `-r` without a value
 * too, the next argument being another flag or nothing), and so are
 * `--continue`, `-c` and `--fork-session`. Everything else keeps its order.
 */
export function withResume(args: readonly string[], id: string): string[] {
  const rest: string[] = [];
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (RESUME_FLAGS.has(a)) {
      const next = args[i + 1];
      if (next !== undefined && !next.startsWith("-")) i++;
      continue;
    }
    if (a.startsWith("--resume=") || DROPPED_FLAGS.has(a)) continue;
    rest.push(a);
  }
  return ["--resume", id, ...rest];
}

/**
 * The session a tab should resume on this spawn, or null: the tab was restored
 * with a remembered session (`resumeSession`), runs Claude, and the pref is on.
 * The transcript check (session_resumable) comes after this.
 */
export function resumeCandidate(tab: Pick<Tab, "command" | "resumeSession">, enabled: boolean): string | null {
  if (!enabled || tab.command !== CLAUDE) return null;
  return sessionIdOf(tab.resumeSession);
}

/** The spawn args: `withResume` when the candidate's transcript is resumable, else the tab's own args. */
export function spawnArgs(args: string[], candidate: string | null, resumable: boolean): string[] {
  return candidate && resumable ? withResume(args, candidate) : args;
}

/**
 * Tabs whose session id changed in a `tabs:activity` list: [tab key, new id]
 * for each tab whose pid has an entry with a different session id. The newest
 * id wins (after /clear or an in-session resume the pid reports the new one).
 */
export function sessionUpdates(
  tabs: readonly Pick<Tab, "key" | "pid" | "sessionId">[],
  list: readonly Pick<TabActivity, "pid" | "sessionId">[],
): [string, string][] {
  const byPid = new Map<number, string>();
  for (const a of list) {
    const id = sessionIdOf(a.sessionId);
    if (id) byPid.set(a.pid, id);
  }
  const out: [string, string][] = [];
  for (const t of tabs) {
    const id = t.pid != null ? byPid.get(t.pid) : undefined;
    if (id && id !== t.sessionId) out.push([t.key, id]);
  }
  return out;
}
