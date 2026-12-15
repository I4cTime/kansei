// Launch options (CONTRACT.md "Launch options"): pure rules for the "New tab
// with options" sheet, tested in launch.test.ts. The form becomes the tab's
// ordinary args (argsFromForm), so tabs.json keeps them and a restored tab
// starts the same way; resume.ts and hooks.ts still merge `--resume <id>` and
// `--settings <file>` at spawn time. Chips are derived from the args
// (launchChips), never stored. The last choice per folder lives in
// prefs.launchMemory (rememberLaunch / recallLaunch).
//
// No Tauri imports, so the tests need no Tauri.

/**
 * Model aliases offered in the Model select, in this order. Source: `claude
 * --help` (Claude Code 2.1.347: "an alias for the latest model (e.g. 'fable',
 * 'opus', or 'sonnet')") and the "Model aliases" table of
 * https://code.claude.com/docs/en/model-config, read 2026-12-14. Left out:
 * `default` (the Default choice, no flag) and `best` (the docs: "Uses the same
 * model as opus"). This list ages: a new alias can always go in Other.
 */
export const MODEL_ALIASES = ["fable", "opus", "sonnet", "haiku", "opusplan", "opus[1m]", "sonnet[1m]"] as const;

/**
 * `--permission-mode` values, from `claude --help` 2.1.347 (choices: acceptEdits,
 * auto, bypassPermissions, manual, dontAsk, plan) and
 * https://code.claude.com/docs/en/cli-reference (also `default`, of which
 * `manual` is an alias), read 2026-12-14. Default (no flag) starts in the mode
 * the settings' defaultMode picks; `manual` forces the asking mode.
 */
export const PERMISSION_MODES = ["plan", "acceptEdits", "auto", "dontAsk", "bypassPermissions", "manual"] as const;

/**
 * `--effort` levels, from `claude --help` 2.1.347 ("low, medium, high, xhigh,
 * max"), read 2026-12-14. The docs also list `ultracode` (a setting more than a
 * level); it is not offered.
 */
export const EFFORT_LEVELS = ["low", "medium", "high", "xhigh", "max"] as const;

/** What the sheet's Model select holds: "" = Default, an alias, or OTHER (then `modelId`). */
export const OTHER = "other";

export type LaunchForm = {
  /** "" (Default: no --model), one of MODEL_ALIASES, or OTHER. */
  model: string;
  /** The full model id when `model` is OTHER. */
  modelId: string;
  /** "" (Default) or one of PERMISSION_MODES. */
  permissionMode: string;
  /** "" (Default) or one of EFFORT_LEVELS. */
  effort: string;
  /** Start in a git worktree (`--worktree <name>`). */
  worktree: boolean;
  /** The worktree name; "" = the generated one the sheet shows. */
  worktreeName: string;
  /** More arguments, split shell-style (splitArgs). */
  extra: string;
};

export const DEFAULT_FORM: LaunchForm = {
  model: "",
  modelId: "",
  permissionMode: "",
  effort: "",
  worktree: false,
  worktreeName: "",
  extra: "",
};

/** Plain folder names only (what sessions.rs `valid_worktree_name` accepts). */
export const WORKTREE_NAME_RE = /^[A-Za-z0-9_][A-Za-z0-9._-]{0,63}$/;

/** A worktree name for a tab: "kansei-" and 4 hex digits from `rand` (0..1). */
export function generatedWorktreeName(rand: () => number = Math.random): string {
  return `kansei-${Math.floor(rand() * 0x10000)
    .toString(16)
    .padStart(4, "0")}`;
}

// ---------------------------------------------------------------------------
// shell-style splitting

/**
 * Split `s` like a POSIX shell does words, without expansion: whitespace
 * separates; '...' is literal; "..." keeps spaces and lets a backslash escape
 * `"`, `\`, `$` and a backtick; outside quotes a backslash escapes the next
 * character. Adjacent pieces join (`--x="a b"` is one word). An unclosed quote
 * or a trailing backslash is an error.
 */
export function splitArgs(s: string): { args: string[] } | { error: string } {
  const args: string[] = [];
  let cur = "";
  let inWord = false;
  let i = 0;
  while (i < s.length) {
    const c = s[i];
    if (c === " " || c === "\t" || c === "\n" || c === "\r") {
      if (inWord) args.push(cur);
      cur = "";
      inWord = false;
      i++;
      continue;
    }
    inWord = true;
    if (c === "'") {
      const end = s.indexOf("'", i + 1);
      if (end < 0) return { error: "Unclosed ' quote" };
      cur += s.slice(i + 1, end);
      i = end + 1;
      continue;
    }
    if (c === '"') {
      i++;
      let closed = false;
      while (i < s.length) {
        const d = s[i];
        if (d === '"') {
          closed = true;
          i++;
          break;
        }
        if (d === "\\" && i + 1 < s.length && '"\\$`'.includes(s[i + 1])) {
          cur += s[i + 1];
          i += 2;
          continue;
        }
        cur += d;
        i++;
      }
      if (!closed) return { error: 'Unclosed " quote' };
      continue;
    }
    if (c === "\\") {
      if (i + 1 >= s.length) return { error: "Trailing backslash" };
      cur += s[i + 1];
      i += 2;
      continue;
    }
    cur += c;
    i++;
  }
  if (inWord) args.push(cur);
  return { args };
}

/** One word quoted so splitArgs gives it back: bare when safe, else in single quotes. */
export function quoteArg(a: string): string {
  if (a !== "" && /^[A-Za-z0-9_@%+=:,./[\]-]+$/.test(a)) return a;
  return `'${a.replace(/'/g, `'\\''`)}'`;
}

/** `args` as one line splitArgs reads back to the same list. */
export function joinArgs(args: readonly string[]): string {
  return args.map(quoteArg).join(" ");
}

// ---------------------------------------------------------------------------
// form -> args

/** Flags Kansei manages: resume.ts (--resume, --continue) and hooks.ts (--settings). */
const MANAGED: Record<string, string> = {
  "--resume": "Kansei resumes tabs itself; use the Sessions panel to resume a conversation",
  "-r": "Kansei resumes tabs itself; use the Sessions panel to resume a conversation",
  "--continue": "Kansei resumes tabs itself; use the Sessions panel to resume a conversation",
  "-c": "Kansei resumes tabs itself; use the Sessions panel to resume a conversation",
  "--fork-session": "Kansei resumes tabs itself; use the Sessions panel to resume a conversation",
  "--settings": "Kansei passes its own --settings for the tab status hooks",
};

/** Flags that have a field in the sheet. */
const FIELD_FLAGS: Record<string, string> = {
  "--model": "Model",
  "--permission-mode": "Permission mode",
  "--effort": "Effort",
  "--worktree": "Worktree",
  "-w": "Worktree",
};

/** The flag part of a word: `--x=y` is `--x`. */
function flagOf(word: string): string {
  if (!word.startsWith("-")) return word;
  const eq = word.indexOf("=");
  return eq > 0 && word.startsWith("--") ? word.slice(0, eq) : word;
}

/** The extra arguments, or the message to show under the field. */
export function parseExtra(extra: string): { args: string[] } | { error: string } {
  const split = splitArgs(extra);
  if ("error" in split) return split;
  for (const a of split.args) {
    const f = flagOf(a);
    if (MANAGED[f]) return { error: `${f} is not allowed here: ${MANAGED[f]}.` };
    if (FIELD_FLAGS[f]) return { error: `${f}: use the ${FIELD_FLAGS[f]} field above.` };
  }
  return split;
}

/**
 * The tab's args for a form, each flag only when not Default, in this order:
 * --model, --permission-mode, --effort, --worktree <name>, then the extra
 * arguments. `fallbackName` is the worktree name when the field is empty.
 */
export function argsFromForm(form: LaunchForm, fallbackName = ""): { args: string[] } | { error: string; field: keyof LaunchForm } {
  const args: string[] = [];
  if (form.model === OTHER) {
    const id = form.modelId.trim();
    if (!id) return { error: "Type a model id, or pick Default.", field: "modelId" };
    if (/\s/.test(id) || id.startsWith("-")) return { error: "A model id is one word, like claude-sonnet-5.", field: "modelId" };
    args.push("--model", id);
  } else if (form.model) {
    args.push("--model", form.model);
  }
  if (form.permissionMode) args.push("--permission-mode", form.permissionMode);
  if (form.effort) args.push("--effort", form.effort);
  if (form.worktree) {
    const name = form.worktreeName.trim() || fallbackName;
    if (!WORKTREE_NAME_RE.test(name)) return { error: "A worktree name is letters, digits, dots, dashes and underscores (at most 64).", field: "worktreeName" };
    args.push("--worktree", name);
  }
  const extra = parseExtra(form.extra);
  if ("error" in extra) return { error: extra.error, field: "extra" };
  args.push(...extra.args);
  return { args };
}

// ---------------------------------------------------------------------------
// args -> form, chips

/** A flag that takes one value, as `--x v` or `--x=v`; returns [value, words used] or null. */
function valueOf(args: readonly string[], i: number, names: readonly string[]): [string, number] | null {
  const a = args[i];
  for (const n of names) {
    if (a === n) {
      const v = args[i + 1];
      return v !== undefined && !v.startsWith("-") ? [v, 2] : null;
    }
    if (n.startsWith("--") && a.startsWith(`${n}=`)) return [a.slice(n.length + 1), 1];
  }
  return null;
}

/**
 * Read args back into a form: the first --model, --permission-mode, --effort and
 * --worktree / -w fill their fields (a model that is not an alias goes to Other,
 * an unknown mode or level stays in the extra arguments); everything else is
 * the extra arguments, quoted with joinArgs.
 */
export function formFromArgs(args: readonly string[]): LaunchForm {
  const form: LaunchForm = { ...DEFAULT_FORM };
  const rest: string[] = [];
  const seen = new Set<string>();
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (a === "--") {
      rest.push(...args.slice(i));
      break;
    }
    const model = !seen.has("model") ? valueOf(args, i, ["--model"]) : null;
    if (model) {
      seen.add("model");
      if ((MODEL_ALIASES as readonly string[]).includes(model[0])) form.model = model[0];
      else {
        form.model = OTHER;
        form.modelId = model[0];
      }
      i += model[1] - 1;
      continue;
    }
    const mode = !seen.has("mode") ? valueOf(args, i, ["--permission-mode"]) : null;
    if (mode && (PERMISSION_MODES as readonly string[]).includes(mode[0])) {
      seen.add("mode");
      form.permissionMode = mode[0];
      i += mode[1] - 1;
      continue;
    }
    const effort = !seen.has("effort") ? valueOf(args, i, ["--effort"]) : null;
    if (effort && (EFFORT_LEVELS as readonly string[]).includes(effort[0])) {
      seen.add("effort");
      form.effort = effort[0];
      i += effort[1] - 1;
      continue;
    }
    if (!seen.has("worktree") && (a === "--worktree" || a === "-w" || a.startsWith("--worktree="))) {
      seen.add("worktree");
      form.worktree = true;
      const wt = valueOf(args, i, ["--worktree", "-w"]);
      if (wt) {
        form.worktreeName = wt[0];
        i += wt[1] - 1;
      }
      continue;
    }
    rest.push(a);
  }
  form.extra = joinArgs(rest);
  return form;
}

/** Short labels for the permission modes, as chips. */
const MODE_CHIP: Record<string, string> = {
  plan: "plan",
  acceptEdits: "accept edits",
  auto: "auto",
  dontAsk: "dont ask",
  bypassPermissions: "bypass",
  manual: "manual",
};

/** Flags that never get a chip: the conversation (the title says "resumed") and Kansei's hooks. */
const NO_CHIP_VALUE = new Set(["--resume", "-r", "--settings"]);
const NO_CHIP = new Set(["--continue", "-c", "--fork-session"]);

/**
 * A tab's args as short chips, for the rail and the tab tooltip: the model
 * ("opus", a full id without its "claude-" prefix), the permission mode
 * ("plan", "accept edits", "bypass" also for --dangerously-skip-permissions),
 * the effort ("high effort"), the worktree ("worktree <name>"), "+N dirs" for
 * --add-dir, and "+N args" for the rest (N counts the flags, at least 1).
 * --resume, --continue and --settings give none.
 */
export function launchChips(args: readonly string[]): string[] {
  const form = formFromArgs(args);
  const chips: string[] = [];
  if (form.model === OTHER) chips.push(form.modelId.replace(/^claude-/, ""));
  else if (form.model) chips.push(form.model);
  if (form.permissionMode) chips.push(MODE_CHIP[form.permissionMode] ?? form.permissionMode);
  if (form.effort) chips.push(`${form.effort} effort`);
  if (form.worktree) chips.push(form.worktreeName ? `worktree ${form.worktreeName}` : "worktree");
  const rest = splitArgs(form.extra);
  const words = "args" in rest ? rest.args : [];
  let dirs = 0;
  let others = 0;
  let positional = false;
  let bypass = false;
  for (let i = 0; i < words.length; i++) {
    const w = words[i];
    const f = flagOf(w);
    if (NO_CHIP_VALUE.has(f)) {
      if (w === f && words[i + 1] !== undefined && !words[i + 1].startsWith("-")) i++;
      continue;
    }
    if (NO_CHIP.has(f)) continue;
    if (f === "--dangerously-skip-permissions") {
      bypass = true;
      continue;
    }
    if (f === "--add-dir") {
      // --add-dir takes one or more folders.
      if (w !== f) dirs++;
      while (words[i + 1] !== undefined && !words[i + 1].startsWith("-")) {
        dirs++;
        i++;
      }
      continue;
    }
    if (w.startsWith("-")) others++;
    else positional = true;
  }
  if (bypass && !form.permissionMode) chips.push("bypass");
  if (dirs > 0) chips.push(`+${dirs} ${dirs === 1 ? "dir" : "dirs"}`);
  if (others > 0 || positional) chips.push(`+${Math.max(1, others)} ${Math.max(1, others) === 1 ? "arg" : "args"}`);
  return chips;
}

// ---------------------------------------------------------------------------
// per-folder memory (prefs.launchMemory)

/** Most folders prefs.launchMemory keeps; the oldest is dropped. */
export const LAUNCH_MEMORY_MAX = 30;

export type LaunchMemoryEntry = { folder: string; form: LaunchForm };

/** A folder as a memory key: trailing slashes trimmed ("/" stays). */
export function folderKey(folder: string): string {
  return folder.replace(/\/+$/, "") || (folder.startsWith("/") ? "/" : "");
}

/** The form a remembered value may hold: unknown values fall back to Default, the worktree name is never kept. */
export function sanitizeForm(raw: unknown): LaunchForm {
  const r = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const str = (v: unknown) => (typeof v === "string" ? v : "");
  const model = str(r.model);
  const modelId = str(r.modelId).trim();
  const okModel = model === OTHER ? !!modelId : (MODEL_ALIASES as readonly string[]).includes(model);
  return {
    model: okModel ? model : "",
    modelId: okModel && model === OTHER ? modelId : "",
    permissionMode: (PERMISSION_MODES as readonly string[]).includes(str(r.permissionMode)) ? str(r.permissionMode) : "",
    effort: (EFFORT_LEVELS as readonly string[]).includes(str(r.effort)) ? str(r.effort) : "",
    worktree: r.worktree === true,
    worktreeName: "",
    extra: str(r.extra),
  };
}

/** True when the form starts a plain `claude` (nothing to remember). */
export function isDefaultForm(form: LaunchForm): boolean {
  const f = sanitizeForm(form);
  return !f.model && !f.permissionMode && !f.effort && !f.worktree && !f.extra.trim();
}

/** prefs.launchMemory from JSON: absolute folders, newest first, one entry per folder, at most LAUNCH_MEMORY_MAX. */
export function sanitizeLaunchMemory(raw: unknown): LaunchMemoryEntry[] {
  if (!Array.isArray(raw)) return [];
  const out: LaunchMemoryEntry[] = [];
  for (const x of raw) {
    if (!x || typeof x !== "object") continue;
    const e = x as Record<string, unknown>;
    if (typeof e.folder !== "string") continue;
    const folder = folderKey(e.folder.trim());
    if (!folder.startsWith("/") || out.some((o) => o.folder === folder)) continue;
    const form = sanitizeForm(e.form);
    if (isDefaultForm(form)) continue;
    out.push({ folder, form });
    if (out.length >= LAUNCH_MEMORY_MAX) break;
  }
  return out;
}

/**
 * The memory after starting a tab in `folder` with `form`: the folder moves to
 * the front with the form (worktree name dropped: the next tab gets its own
 * worktree), or leaves the list when the form is all Default. Oldest dropped
 * past LAUNCH_MEMORY_MAX.
 */
export function rememberLaunch(list: readonly LaunchMemoryEntry[], folder: string, form: LaunchForm): LaunchMemoryEntry[] {
  const key = folderKey(folder);
  const rest = list.filter((e) => e.folder !== key);
  const clean = sanitizeForm(form);
  if (isDefaultForm(clean)) return rest;
  return [{ folder: key, form: clean }, ...rest].slice(0, LAUNCH_MEMORY_MAX);
}

/** The starting values for `folder`: its remembered form, else Default. */
export function recallLaunch(list: readonly LaunchMemoryEntry[], folder: string): LaunchForm {
  const key = folderKey(folder);
  const hit = list.find((e) => e.folder === key);
  return hit ? { ...hit.form } : { ...DEFAULT_FORM };
}

/** The worktree name in a tab's args (`--worktree <name>`, `-w <name>`, `--worktree=<name>`), or null. */
export function worktreeOf(args: readonly string[]): string | null {
  const f = formFromArgs(args);
  return f.worktree && WORKTREE_NAME_RE.test(f.worktreeName) ? f.worktreeName : null;
}
