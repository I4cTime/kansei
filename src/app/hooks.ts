// Hook events (CONTRACT.md "Tab status and context gauge"): pure rules, tested
// in hooks.test.ts. A Claude tab Kansei spawns gets `--settings <file>`, where
// the file (written by hook_events.rs into the data dir) holds only a `hooks`
// block that relays Claude Code's hook events to Kansei. The settings file adds
// to the user's own settings; it never replaces them. The persisted args never
// change: this runs at spawn time only, after the resume rules.
//
// No Tauri imports, so the tests need no Tauri.

/** The logical Claude command (prefs.ts CLAUDE; repeated to keep this module free of Tauri imports). */
const CLAUDE = "claude";

/** True when the args already pass their own `--settings` (as `--settings <x>` or `--settings=<x>`). */
export function hasSettingsFlag(args: readonly string[]): boolean {
  for (const a of args) {
    if (a === "--") return false;
    if (a === "--settings" || a.startsWith("--settings=")) return true;
  }
  return false;
}

/**
 * The args for this spawn and whether they carry Kansei's hooks. A tab gets
 * `--settings <settingsPath>` in front of its args when the pref is on, it runs
 * the logical `claude`, the hook files exist (settingsPath is not null) and the
 * args have no `--settings` of their own (that tab keeps the poll). In front, so
 * a `--` or a prompt among the args never swallows it; `--resume <id>` from the
 * resume rules follows it.
 */
export function hookArgs(a: {
  command: string;
  args: readonly string[];
  settingsPath: string | null;
  enabled: boolean;
}): { args: string[]; hookEvents: boolean } {
  const args = [...a.args];
  if (!a.enabled || a.command !== CLAUDE || !a.settingsPath || hasSettingsFlag(args)) return { args, hookEvents: false };
  return { args: ["--settings", a.settingsPath, ...args], hookEvents: true };
}
