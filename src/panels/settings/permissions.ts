// Pure model for the `permissions` block of Claude Code settings files
// (CONTRACT.md "Permissions editor"). Rule syntax, modes and precedence follow
// https://code.claude.com/docs/en/permissions and https://code.claude.com/docs/en/settings
// as read on 2026-12-14:
// - a rule is `Tool` or `Tool(specifier)` and must end at the closing ")";
//   parentheses inside the specifier are literal
// - rules are evaluated deny, then ask, then allow; the first match wins and
//   specificity does not change the order
// - lists merge across settings files (user, project, project local), so the
//   evaluation order decides between scopes too
// - `defaultMode` is a plain key: the highest file that sets it wins (local,
//   then project, then user), but `auto` and `bypassPermissions` do not take
//   effect from project or local files

export type ListName = "allow" | "ask" | "deny";
/** Evaluation order: the first list with a matching rule decides. */
export const EVAL_ORDER: readonly ListName[] = ["deny", "ask", "allow"];
/** Display order in the editor. */
export const LISTS: readonly ListName[] = ["allow", "ask", "deny"];

export const LIST_INFO: Record<ListName, string> = {
  allow: "Runs without asking.",
  ask: "Always asks, even when an allow rule also matches.",
  deny: "Never runs. A bare tool name removes the tool from Claude's context.",
};

export const MODES = ["default", "acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"] as const;
export type Mode = (typeof MODES)[number];

export const MODE_INFO: Record<Mode, string> = {
  default: "Manual: asks before most edits, shell commands and network requests.",
  acceptEdits: "Accepts file edits and common filesystem commands in the working directories.",
  plan: "Reads and explores, does not edit.",
  auto: "No routine prompts; a classifier checks shell commands and network requests first.",
  dontAsk: "Denies every call that would otherwise ask. Allow rules still run.",
  bypassPermissions: "Skips permission prompts. Only for isolated containers or VMs.",
};

/** Modes Claude Code ignores in project and project local files. */
export const USER_ONLY_MODES: readonly string[] = ["auto", "bypassPermissions"];

export type FileScope = "user" | "project" | "local";
/** Highest precedence first (managed settings and --settings are not read here). */
export const SCOPE_ORDER: readonly FileScope[] = ["local", "project", "user"];
export const SCOPE_LABEL: Record<FileScope, string> = { user: "User", project: "Project", local: "Local" };
export const SCOPE_FILE: Record<FileScope, string> = {
  user: "~/.claude/settings.json",
  project: ".claude/settings.json",
  local: ".claude/settings.local.json",
};

/** The part of `permissions` this editor owns. Everything else in the file is kept as is. */
export type PermDraft = { allow: string[]; ask: string[]; deny: string[]; defaultMode: string | null };

export const emptyDraft = (): PermDraft => ({ allow: [], ask: [], deny: [], defaultMode: null });

/** Canonical tool names from https://code.claude.com/docs/en/tools-reference, plus Cd (rule only) and legacy names. */
export const KNOWN_TOOLS: ReadonlySet<string> = new Set([
  "Agent", "Artifact", "AskUserQuestion", "Bash", "Cd", "CronCreate", "CronDelete", "CronList", "Edit", "EndConversation",
  "EnterPlanMode", "EnterWorktree", "ExitPlanMode", "ExitWorktree", "Glob", "Grep", "ListAgents", "ListMcpResourcesTool",
  "ListPlugins", "ListSkills", "LSP", "Monitor", "MultiEdit", "NotebookEdit", "PowerShell", "PushNotification", "Read",
  "ReadMcpResourceTool", "RemoteTrigger", "REPL", "ReportFindings", "ScheduleWakeup", "SearchPlugins", "SearchSkills",
  "SendFeedback", "SendMessage", "SendUserFile", "ShareOnboardingGuide", "Skill", "SubagentHandback", "SubagentStart",
  "SuggestPluginInstall", "SuggestSkills", "Task", "TaskCreate", "TaskGet", "TaskList", "TaskOutput", "TaskStop",
  "TaskUpdate", "TodoWrite", "ToolSearch", "WaitForMcpServers", "WebFetch", "WebSearch", "Workflow", "Write",
]);

/** The primary content field of each tool: `Tool(field:value)` on it is ignored by Claude Code. */
const PRIMARY_FIELD: Record<string, string> = {
  Bash: "command",
  PowerShell: "command",
  Read: "file_path",
  Edit: "file_path",
  Write: "file_path",
  Grep: "path",
  Glob: "path",
  NotebookEdit: "notebook_path",
  WebFetch: "url",
};

/** Tools whose specifier is a command (Bash-style wildcards). */
const COMMAND_TOOLS = new Set(["Bash", "PowerShell"]);
/** Tools whose specifier is a path pattern that Claude Code matches. */
const PATH_TOOLS = new Set(["Read", "Edit", "Cd"]);
/** Tools that accept a path rule but never match it (use Read or Edit instead). */
const NON_MATCHING_PATH_TOOLS: Record<string, string> = { Write: "Edit", NotebookEdit: "Edit", MultiEdit: "Edit", Glob: "Read", Grep: "Read" };

export type ParsedRule = { tool: string; specifier: string | null };

/**
 * Split a rule into its tool name and specifier. Returns null when the rule is
 * not `Tool` or `Tool(specifier)` ending at the closing parenthesis.
 */
export function parseRule(rule: string): ParsedRule | null {
  const r = rule.trim();
  if (!r) return null;
  const open = r.indexOf("(");
  if (open === -1) return /[()\s]/.test(r) ? null : { tool: r, specifier: null };
  if (!r.endsWith(")") || open === 0) return null;
  const tool = r.slice(0, open);
  if (/\s/.test(tool)) return null;
  return { tool, specifier: r.slice(open + 1, -1) };
}

export type Check = { errors: string[]; warnings: string[] };

const hasGlob = (s: string) => s.includes("*");

/**
 * Check one rule against the documented syntax. Errors are rules Claude Code
 * skips or never matches (the editor refuses to add them); warnings are rules
 * that load but probably do not do what they look like.
 */
export function validateRule(raw: string, list: ListName, scope: FileScope): Check {
  const errors: string[] = [];
  const warnings: string[] = [];
  const rule = raw.trim();
  if (!rule) return { errors: ["Empty rule"], warnings };
  const p = parseRule(rule);
  if (!p) {
    if (/\s/.test(rule.split("(")[0])) errors.push("Tool names have no spaces. Use the canonical name, such as TaskStop for Stop Task.");
    else errors.push("Rules take the form Tool or Tool(specifier) and must end at the closing ).");
    return { errors, warnings };
  }
  const { tool, specifier } = p;
  if (!/^[A-Za-z0-9_*-]+$/.test(tool)) {
    errors.push(
      tool.includes(".")
        ? "Tool names have no dots. In MCP tool names a . in the server name becomes _."
        : "The tool name may only hold letters, digits, _, - and *.",
    );
    return { errors, warnings };
  }
  if (specifier !== null && specifier.trim() === "") errors.push("Empty specifier. Write the bare tool name to match every use.");

  const isMcp = tool.startsWith("mcp__");
  if (isMcp && specifier !== null) errors.push("Claude Code skips mcp__ rules with parentheses. Write mcp__server__tool, or mcp__server__* for every tool.");

  if (hasGlob(tool) && list === "allow") {
    // Allow rules accept tool-name globs only after a literal, glob-free mcp__<server>__ prefix.
    if (!/^mcp__[^*]+?__/.test(tool)) errors.push("Allow rules accept a * in the tool name only after mcp__<server>__, such as mcp__github__*. Claude Code skips this one.");
  }

  if (specifier !== null && !isMcp) {
    const field = PRIMARY_FIELD[tool];
    const param = /^\s*([A-Za-z_][A-Za-z0-9_]*)\s*:/.exec(specifier);
    if (field && param && param[1] === field) {
      errors.push(`Claude Code ignores ${tool}(${field}:...). Write ${tool === "WebFetch" ? "WebFetch(domain:host)" : `${tool}(pattern)`} instead.`);
    } else if (param && list === "allow" && !COMMAND_TOOLS.has(tool) && tool !== "WebFetch" && !PATH_TOOLS.has(tool) && !(tool in NON_MATCHING_PATH_TOOLS)) {
      warnings.push(`${tool}(${param[1]}:...) is a parameter rule; those match only in ask and deny.`);
    }

    if (COMMAND_TOOLS.has(tool)) {
      const colon = specifier.indexOf(":*");
      if (colon !== -1 && colon !== specifier.length - 2) warnings.push(":* is a wildcard only at the end; here the colon is a literal character.");
      const star = specifier.indexOf("*");
      const trailing = specifier.endsWith("*") && star === specifier.length - 1;
      if (list === "allow" && star !== -1 && !trailing && specifier.trim() !== "*") {
        warnings.push("A * in the middle is a wildcard for any text, spaces included (Bash(git * main) also allows git -c ... main). Put it after the subcommand.");
      }
    }
    if (tool === "WebFetch" && !/^\s*domain\s*:/.test(specifier)) warnings.push("WebFetch rules match with domain:host, such as WebFetch(domain:example.com).");
    const instead = NON_MATCHING_PATH_TOOLS[tool];
    if (instead && specifier.trim() !== "*" && !param) warnings.push(`Claude Code does not match ${tool}(path) rules. Write ${instead}(${specifier}) instead.`);
    if (PATH_TOOLS.has(tool) && scope === "user" && specifier.startsWith("/") && !specifier.startsWith("//")) {
      warnings.push(`In user settings ${tool}(/path) means ~/.claude/path. Use //path for an absolute path or ~/path for your home.`);
    }
  }

  if (!hasGlob(tool) && !tool.includes("_") && !KNOWN_TOOLS.has(tool)) warnings.push(`${tool} is not a Claude Code tool name. Rules match the canonical name only.`);
  return { errors, warnings };
}

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** Read the editable part of `settings.permissions`. Throws when the shape is not editable here. */
export function readPermissions(settings: Record<string, unknown>): PermDraft {
  const raw = settings.permissions;
  if (raw === undefined || raw === null) return emptyDraft();
  if (!isObj(raw)) throw new Error("permissions is not an object; open the file raw to fix it");
  const out = emptyDraft();
  for (const l of LISTS) {
    const v = raw[l];
    if (v === undefined || v === null) continue;
    if (!Array.isArray(v)) throw new Error(`permissions.${l} is not a list; open the file raw to fix it`);
    v.forEach((x, i) => {
      if (typeof x !== "string") throw new Error(`permissions.${l}[${i}] is not a string; open the file raw to fix it`);
    });
    out[l] = [...(v as string[])];
  }
  const m = raw.defaultMode;
  if (m !== undefined && m !== null) {
    if (typeof m !== "string") throw new Error("permissions.defaultMode is not a string; open the file raw to fix it");
    out.defaultMode = m;
  }
  return out;
}

/**
 * Return a new settings object with the managed `permissions` keys (allow,
 * ask, deny, defaultMode) replaced. Every other key, inside and outside
 * `permissions`, keeps its value and its position; additionalDirectories is
 * never touched. An empty list is written as [] only when the file already had
 * that key, and `permissions` is added only when there is something to put in it.
 */
export function applyPermissions(settings: Record<string, unknown>, draft: PermDraft): Record<string, unknown> {
  const had = isObj(settings.permissions) ? settings.permissions : null;
  const perms: Record<string, unknown> = {};
  const want = (k: ListName | "defaultMode"): unknown => {
    if (k === "defaultMode") return draft.defaultMode ?? undefined;
    const list = draft[k];
    if (list.length) return [...list];
    return had && k in had ? [] : undefined;
  };
  const managed = new Set<string>([...LISTS, "defaultMode"]);
  if (had) {
    for (const [k, v] of Object.entries(had)) {
      if (!managed.has(k)) perms[k] = v;
      else {
        const nv = want(k as ListName | "defaultMode");
        if (nv !== undefined) perms[k] = nv;
      }
    }
  }
  for (const k of [...LISTS, "defaultMode"] as const) {
    if (k in perms) continue;
    const nv = want(k);
    if (nv !== undefined) perms[k] = nv;
  }
  const out: Record<string, unknown> = {};
  let placed = false;
  for (const [k, v] of Object.entries(settings)) {
    if (k === "permissions") {
      placed = true;
      if (had || Object.keys(perms).length) out.permissions = perms;
      else out.permissions = v; // not an object: readPermissions refused it, keep it as is
    } else out[k] = v;
  }
  if (!placed && Object.keys(perms).length) out.permissions = perms;
  return out;
}

export const sameDraft = (a: PermDraft, b: PermDraft) =>
  a.defaultMode === b.defaultMode && LISTS.every((l) => a[l].length === b[l].length && a[l].every((r, i) => r === b[l][i]));

export type AddResult = { ok: true; draft: PermDraft; warnings: string[] } | { ok: false; error: string };

/** Add a rule to a list: trimmed, validated, refused when already in that list. */
export function addRule(draft: PermDraft, list: ListName, raw: string, scope: FileScope): AddResult {
  const rule = raw.trim();
  const check = validateRule(rule, list, scope);
  if (check.errors.length) return { ok: false, error: check.errors[0] };
  if (draft[list].includes(rule)) return { ok: false, error: `${rule} is already in ${list}` };
  return { ok: true, draft: { ...draft, [list]: [...draft[list], rule] }, warnings: check.warnings };
}

export function removeRule(draft: PermDraft, list: ListName, rule: string): PermDraft {
  return { ...draft, [list]: draft[list].filter((r) => r !== rule) };
}

/** Move a rule to another list. When the target already has it, the source copy is just dropped. */
export function moveRule(draft: PermDraft, from: ListName, to: ListName, rule: string): PermDraft {
  if (from === to || !draft[from].includes(rule)) return draft;
  const next = removeRule(draft, from, rule);
  return next[to].includes(rule) ? next : { ...next, [to]: [...next[to], rule] };
}

/** Rules that appear in more than one list of the same file, with the list that wins. */
export function crossListDuplicates(draft: PermDraft): Map<string, { lists: ListName[]; winner: ListName }> {
  const out = new Map<string, { lists: ListName[]; winner: ListName }>();
  for (const l of EVAL_ORDER) {
    for (const r of draft[l]) {
      const e = out.get(r);
      if (e) {
        if (!e.lists.includes(l)) e.lists.push(l);
      } else out.set(r, { lists: [l], winner: l });
    }
  }
  for (const [k, v] of out) if (v.lists.length < 2) out.delete(k);
  return out;
}

/** Rules in one list that appear more than once (hand edits can leave these). */
export function inListDuplicates(list: string[]): Set<string> {
  const seen = new Set<string>();
  const dup = new Set<string>();
  for (const r of list) (seen.has(r) ? dup : seen).add(r);
  return dup;
}

// Effective view --------------------------------------------------------------

export type Source = { scope: FileScope; path: string; draft: PermDraft };

export type EffectiveRule = {
  rule: string;
  list: ListName;
  scope: FileScope;
  path: string;
  /** A rule in an earlier-evaluated list (from any scope) that matches everything this one does. */
  shadowedBy?: { rule: string; list: ListName; scope: FileScope };
  /** Project allow rules apply only after the folder is trusted. */
  needsTrust?: boolean;
};

const globRe = (g: string) => new RegExp("^" + g.split("*").map((s) => s.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*") + "$");

/**
 * Whether rule `a` (bare or `Tool(*)`) covers every call rule `b` matches.
 * Only the cases that can be decided from the text: the same rule, a bare tool
 * name (or `Tool(*)`) over any rule for that tool, a tool-name glob over the
 * tools it names, and `mcp__server` over that server's tools.
 */
export function covers(a: string, b: string): boolean {
  if (a.trim() === b.trim()) return true;
  const pa = parseRule(a);
  const pb = parseRule(b);
  if (!pa || !pb) return false;
  const bare = pa.specifier === null || pa.specifier.trim() === "*";
  if (!bare) return false;
  if (pa.tool === pb.tool) return true;
  if (hasGlob(pa.tool)) return globRe(pa.tool).test(pb.tool);
  if (pa.tool.startsWith("mcp__") && pb.tool.startsWith(pa.tool + "__")) return true;
  return false;
}

/**
 * Every rule from every scope, in the order Claude Code evaluates them: deny,
 * then ask, then allow; within a list, the higher scope first. A rule that an
 * earlier rule always beats is marked `shadowedBy`.
 */
export function mergeEffective(sources: Source[]): EffectiveRule[] {
  const ordered = [...sources].sort((x, y) => SCOPE_ORDER.indexOf(x.scope) - SCOPE_ORDER.indexOf(y.scope));
  const out: EffectiveRule[] = [];
  for (const list of EVAL_ORDER) {
    const before = out.slice();
    for (const s of ordered) {
      for (const rule of s.draft[list]) {
        const e: EffectiveRule = { rule, list, scope: s.scope, path: s.path };
        const by = before.find((x) => covers(x.rule, rule));
        if (by) e.shadowedBy = { rule: by.rule, list: by.list, scope: by.scope };
        if (list === "allow" && s.scope === "project") e.needsTrust = true;
        out.push(e);
      }
    }
  }
  return out;
}

export type EffectiveMode = {
  mode: string;
  /** null when no file sets it and Claude Code's built-in default applies. */
  scope: FileScope | null;
  /** Values set in project or local files that Claude Code ignores. */
  ignored: { scope: FileScope; mode: string }[];
};

export function effectiveMode(sources: Source[]): EffectiveMode {
  const ordered = [...sources].sort((x, y) => SCOPE_ORDER.indexOf(x.scope) - SCOPE_ORDER.indexOf(y.scope));
  const ignored: EffectiveMode["ignored"] = [];
  for (const s of ordered) {
    const m = s.draft.defaultMode;
    if (!m) continue;
    if (s.scope !== "user" && USER_ONLY_MODES.includes(m)) {
      ignored.push({ scope: s.scope, mode: m });
      continue;
    }
    return { mode: m, scope: s.scope, ignored };
  }
  return { mode: "default", scope: null, ignored };
}

/** Case-insensitive filter on the rule text, the list name and the scope label. */
export function filterEffective(rules: EffectiveRule[], query: string): EffectiveRule[] {
  const q = query.trim().toLowerCase();
  if (!q) return rules;
  return rules.filter((r) => r.rule.toLowerCase().includes(q) || r.list === q || SCOPE_LABEL[r.scope].toLowerCase() === q);
}
