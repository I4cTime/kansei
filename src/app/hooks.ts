// Session wiring (CONTRACT.md "Tab status and context gauge" and "Canvas",
// Session wiring): pure rules, tested in hooks.test.ts. A Claude tab Kansei
// spawns gets `--settings <file>` (hook events, the canvas permission and hook)
// and `--mcp-config <file>` (the canvas tools); Rust writes the files into the
// data dir at start. They add to the user's own settings and servers and never
// replace them. The persisted args never change: this runs at spawn time only,
// after the resume rules.
//
// No Tauri imports, so the tests need no Tauri.

/** The logical Claude command (prefs.ts CLAUDE; repeated to keep this module free of Tauri imports). */
const CLAUDE = "claude";

/** Where `flag` (as `--flag` or `--flag=value`) stands in the args, before any `--`; -1 when it does not. */
function flagIndex(args: readonly string[], flag: string): number {
  const end = args.indexOf("--");
  const i = args.findIndex((a) => a === flag || a.startsWith(`${flag}=`));
  return end >= 0 && i > end ? -1 : i;
}

/** True when the args already pass their own `--settings` (as `--settings <x>` or `--settings=<x>`). */
export function hasSettingsFlag(args: readonly string[]): boolean {
  return flagIndex(args, "--settings") >= 0;
}

/** True when the args pick their own MCP servers: `--mcp-config` or `--strict-mcp-config`. */
export function hasMcpFlag(args: readonly string[]): boolean {
  return flagIndex(args, "--mcp-config") >= 0 || flagIndex(args, "--strict-mcp-config") >= 0;
}

const CONFINED = ["--restricted", "--safe-mode", "--bare"];

/**
 * True when the args ask for a confined Claude (`--restricted`, `--safe-mode`,
 * `--bare`, also with `=value`). Looks past a `--` too: when unsure, a tab gets
 * less from Kansei, not more.
 */
export function isConfined(args: readonly string[]): boolean {
  return args.some((a) => CONFINED.includes(a.split("=", 1)[0]));
}

/** The files Rust writes into the data dir. */
export function sessionFiles(dataDir: string) {
  const dir = dataDir.replace(/\/+$/, "");
  return {
    hooks: `${dir}/hooks/settings.json`,
    canvas: `${dir}/canvas/settings.json`,
    canvasHooks: `${dir}/canvas/settings-hooks.json`,
    mcp: `${dir}/canvas/mcp.json`,
  };
}

/**
 * The args for this spawn and whether they carry Kansei's hook events. Only a
 * tab that runs the logical `claude` gets any, in front of its own args:
 * - `--mcp-config <file>` with `canvas`, unless the args have `--mcp-config` or
 *   `--strict-mcp-config`;
 * - `--settings <file>` with `hookEvents`, `canvas` or both, unless the args
 *   have `--settings` (that tab keeps the status poll).
 * `hookEvents` and `canvas` are the pref and its files being there; a confined
 * tab (isConfined) counts as `canvas` off.
 *
 * `--mcp-config` takes every following word up to the next flag, and anywhere
 * but the very front it could split one of the user's flags from its value. So
 * it goes first or not at all: the word after its file must be Kansei's own
 * `--settings` or a long flag of the user's.
 */
export function sessionArgs(a: {
  command: string;
  args: readonly string[];
  dataDir: string;
  hookEvents: boolean;
  canvas: boolean;
}): { args: string[]; hookEvents: boolean } {
  const args = [...a.args];
  if (a.command !== CLAUDE) return { args, hookEvents: false };
  const files = sessionFiles(a.dataDir);
  const canvas = a.canvas && !isConfined(args);
  const mcp = canvas && !hasMcpFlag(args) ? ["--mcp-config", files.mcp] : [];
  if (hasSettingsFlag(args)) {
    const longFlagFirst = args[0].startsWith("--") && args[0] !== "--";
    return { args: longFlagFirst ? [...mcp, ...args] : args, hookEvents: false };
  }
  const settings = a.hookEvents ? (canvas ? files.canvasHooks : files.hooks) : canvas ? files.canvas : null;
  return { args: [...mcp, ...(settings ? ["--settings", settings] : []), ...args], hookEvents: a.hookEvents };
}
