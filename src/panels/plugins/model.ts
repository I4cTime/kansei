// Pure helpers for the Plugins panel (CONTRACT.md "Plugins"): grouping,
// search, labels, the enabled switch per settings scope, the settings edit and
// the CLI commands shown for install, update and uninstall. Tested in model.test.ts.
import type { Plugin, PluginContents, PluginMarketplace, PluginSettingScope, PluginStates } from "../../lib/ipc";
import { tildify } from "../shared/paths";

/** Where the switch writes: ~/.claude/settings.json, <project>/.claude/settings.json or settings.local.json. */
export type WriteScope = "user" | "project" | "local";

/** Lowest precedence first (code.claude.com/docs/en/plugins/loading, "Find where a plugin is enabled"). */
export const PRECEDENCE: PluginSettingScope[] = ["user", "project", "local", "managed"];

export const SCOPE_TITLE: Record<PluginSettingScope, string> = {
  user: "User",
  project: "Project",
  local: "Local",
  managed: "Managed",
};

/** The settings file each scope means, for labels. */
export const SCOPE_FILE: Record<PluginSettingScope, string> = {
  user: "~/.claude/settings.json",
  project: ".claude/settings.json",
  local: ".claude/settings.local.json",
  managed: "managed settings",
};

export const NO_MARKETPLACE = "(no marketplace)";

export function pluginLabel(p: Pick<Plugin, "displayName" | "name">): string {
  return p.displayName?.trim() || p.name;
}

/** Plugins grouped by marketplace (groups and plugins sorted by name, the no-marketplace group last). */
export function groupByMarketplace<P extends Pick<Plugin, "marketplace" | "displayName" | "name">>(list: P[]): { marketplace: string; plugins: P[] }[] {
  const groups = new Map<string, P[]>();
  for (const p of list) {
    const k = p.marketplace ?? NO_MARKETPLACE;
    const g = groups.get(k);
    if (g) g.push(p);
    else groups.set(k, [p]);
  }
  return [...groups.entries()]
    .sort(([a], [b]) => (a === NO_MARKETPLACE ? 1 : b === NO_MARKETPLACE ? -1 : a.localeCompare(b)))
    .map(([marketplace, plugins]) => ({
      marketplace,
      plugins: [...plugins].sort((a, b) => pluginLabel(a).localeCompare(pluginLabel(b))),
    }));
}

const ITEM_KINDS = ["skills", "commands", "agents", "outputStyles", "workflows", "themes"] as const;
const NAME_KINDS = ["hooks", "mcpServers", "lspServers", "monitors", "bin"] as const;

/** Every text a query can hit: id, names, description, author and the names of what the plugin adds. */
function haystack(p: Plugin): string {
  const parts: (string | null)[] = [p.id, p.name, p.displayName, p.namespace, p.description, p.author, p.marketplace];
  for (const k of ITEM_KINDS) for (const i of p.contents[k]) parts.push(i.name);
  for (const k of NAME_KINDS) parts.push(...p.contents[k]);
  return parts.filter(Boolean).join("\n").toLowerCase();
}

/** Plugins matching every whitespace-separated word of `q` (case-insensitive). */
export function searchPlugins(list: Plugin[], q: string): Plugin[] {
  const words = q.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return list;
  return list.filter((p) => {
    const h = haystack(p);
    return words.every((w) => h.includes(w));
  });
}

export type SwitchState = {
  /** The value as seen from `scope`: the highest source at or below it that sets the id, else the default. */
  on: boolean;
  /** That source, or "default" when none sets it. */
  from: PluginSettingScope | "default";
  /** A higher-precedence source that sets a different value (it wins in sessions). */
  overriddenBy: PluginSettingScope | null;
  /** What a session in this project gets. */
  effective: boolean;
  /** `scope` itself has an explicit value (it can be cleared). */
  explicit: boolean;
};

export function switchState(p: { states: PluginStates; defaultEnabled: boolean }, scope: WriteScope): SwitchState {
  const at = PRECEDENCE.indexOf(scope);
  let on = p.defaultEnabled;
  let from: SwitchState["from"] = "default";
  for (let i = at; i >= 0; i--) {
    const v = p.states[PRECEDENCE[i]];
    if (v !== null && v !== undefined) {
      on = v;
      from = PRECEDENCE[i];
      break;
    }
  }
  let overriddenBy: PluginSettingScope | null = null;
  let effective = on;
  for (let i = PRECEDENCE.length - 1; i > at; i--) {
    const v = p.states[PRECEDENCE[i]];
    if (v !== null && v !== undefined) {
      effective = v;
      if (v !== on) overriddenBy = PRECEDENCE[i];
      break;
    }
  }
  const own = p.states[scope];
  return { on, from, overriddenBy, effective, explicit: own !== null && own !== undefined };
}

/**
 * `settings` with `enabledPlugins[id]` set to `value`, or removed with null.
 * Every other key is kept in order. Throws when enabledPlugins is not an object.
 */
export function applyEnabled(settings: Record<string, unknown>, id: string, value: boolean | null): Record<string, unknown> {
  const cur = settings.enabledPlugins;
  if (cur !== undefined && (cur === null || typeof cur !== "object" || Array.isArray(cur))) {
    throw new Error("enabledPlugins in this settings file is not an object; fix it in the Settings panel");
  }
  const map = { ...((cur as Record<string, unknown> | undefined) ?? {}) };
  if (value === null) {
    if (!(id in map)) return settings;
    delete map[id];
  } else {
    map[id] = value;
  }
  // Keeps the key's position when it exists, appends it otherwise.
  return { ...settings, enabledPlugins: map };
}

const KIND_LABEL: Record<keyof PluginContents, [string, string]> = {
  skills: ["skill", "skills"],
  commands: ["command", "commands"],
  agents: ["agent", "agents"],
  hooks: ["hook event", "hook events"],
  mcpServers: ["MCP server", "MCP servers"],
  lspServers: ["LSP server", "LSP servers"],
  outputStyles: ["output style", "output styles"],
  workflows: ["workflow", "workflows"],
  themes: ["theme", "themes"],
  monitors: ["monitor", "monitors"],
  bin: ["executable", "executables"],
};

export const KIND_ORDER = Object.keys(KIND_LABEL) as (keyof PluginContents)[];

export function kindLabel(kind: keyof PluginContents, n: number): string {
  const [one, many] = KIND_LABEL[kind];
  return `${n} ${n === 1 ? one : many}`;
}

/** Non-empty kinds in display order with their count label ("3 skills"). */
export function contentSummary(c: PluginContents): { kind: keyof PluginContents; count: number; label: string }[] {
  return KIND_ORDER.filter((k) => c[k].length > 0).map((kind) => ({ kind, count: c[kind].length, label: kindLabel(kind, c[kind].length) }));
}

/** How the item is invoked in a session: /ns:skill, /ns:command, ns:agent; null for the rest. */
export function invocation(namespace: string, kind: keyof PluginContents, name: string): string | null {
  if (kind === "skills" || kind === "commands") return `/${namespace}:${name}`;
  if (kind === "agents") return `${namespace}:${name.replace(/\//g, ":")}`;
  return null;
}

/** Single-quote `s` for a POSIX shell unless it is plainly safe. */
export function shellQuote(s: string): string {
  if (/^[A-Za-z0-9_@%+=:,./-]+$/.test(s)) return s;
  return `'${s.replace(/'/g, `'\\''`)}'`;
}

/**
 * The `claude plugin` command for `action` on `id` at an install scope. User
 * scope is the CLI default and needs no flag; project and local scope run
 * from the project, so the command starts with `cd <project> &&`.
 */
export function cliCommand(action: "install" | "update" | "uninstall", id: string, scope?: string | null, projectPath?: string | null): string {
  const s = scope && scope !== "user" ? scope : null;
  const cmd = `claude plugin ${action} ${shellQuote(id)}${s ? ` --scope ${shellQuote(s)}` : ""}`;
  return s && s !== "managed" && projectPath ? `cd ${shellQuote(projectPath)} && ${cmd}` : cmd;
}

/** "github anthropics/claude-plugins-official", "directory ~/src/mk", or the type alone. */
export function sourceLabel(m: Pick<PluginMarketplace, "sourceType" | "source">, home?: string): string {
  const where = m.source ? (m.source.startsWith("/") ? tildify(m.source, home) : m.source) : "";
  return [m.sourceType, where].filter(Boolean).join(" ") || "unknown source";
}

export { shortVersion } from "../mcps/model";
