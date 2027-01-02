// Typed wrappers over Tauri invoke/listen. Shared contract, see CONTRACT.md.
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { emit, listen, type UnlistenFn } from "@tauri-apps/api/event";
import { cardUrl, type CanvasCard } from "../canvas/model";
import type { ActiveTheme } from "../app/theme/dom";

export type Paths = {
  home: string;
  claudeDir: string;
  claudeJson: string;
  settings: string;
  settingsLocal: string;
  agentsDir: string;
  skillsDir: string;
  workflowsDir: string;
  projectsDir: string;
  appData: string;
  /** appData comes from KANSEI_DATA_DIR: no default workspace root. */
  appDataOverride: boolean;
};

export type Entry = {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
  modifiedMs: number;
};

export type MemoryProject = {
  encoded: string;
  dir: string; // .../projects/<encoded>/memory
  guessedPath: string | null;
  fileCount: number;
  hasIndex: boolean; // MEMORY.md present
};

export type MemoryNoteType = "user" | "feedback" | "project" | "reference";

/** The [[links]] between memory notes (CONTRACT.md "Memory graph"). */
export type MemoryGraph = {
  nodes: {
    id: string; // absolute path of the note
    name: string; // frontmatter `name:` when present, else the file stem ("MEMORY.md" for an index node)
    title: string; // first H1 or the name
    description: string | null;
    type: MemoryNoteType | null; // frontmatter metadata.type (null for any other value)
    project: string | null; // decoded project path of the memory dir (null for the home dir)
    bytes: number;
    links: number; // outgoing resolved
    backlinks: number; // incoming
  }[];
  edges: { from: string; to: string }[]; // node ids, deduplicated
  unresolved: { from: string; target: string }[]; // [[target]] with no note of that name
};
export type MemoryGraphNode = MemoryGraph["nodes"][number];

/** "project" = projects.<path>.mcpServers in ~/.claude.json; "projectFile" = <root>/.mcp.json. */
export type McpScope = "user" | "project" | "projectFile";
export type McpServer = {
  scope: McpScope;
  project?: string;
  name: string;
  config: Record<string, unknown>;
};

/** mcp_extras result (CONTRACT.md "MCPs"): read-only servers Claude Code also loads. */
export type McpPluginServer = {
  plugin: string;
  marketplace: string | null;
  version: string | null;
  scope: string | null;
  projectPath: string | null;
  /** enabledPlugins["<plugin>@<marketplace>"] in ~/.claude/settings.json; null when not set. */
  enabled: boolean | null;
  name: string;
  config: Record<string, unknown>;
  /** The plugin's .mcp.json (always under ~/.claude/plugins). */
  file: string;
  needsAuth: boolean;
};
export type McpConnector = { name: string; needsAuth: boolean };
export type McpBuiltin = { name: string; note: string };
export type McpExtras = { plugins: McpPluginServer[]; connectors: McpConnector[]; builtins: McpBuiltin[] };

/** project_root result (CONTRACT.md "Project scope"). `root` is canonical. */
export type ProjectInfo = {
  root: string;
  exists: {
    agents: boolean;
    skills: boolean;
    rules: boolean;
    settings: boolean;
    settingsLocal: boolean;
    mcpJson: boolean;
    claudeMd: boolean;
    claudeLocalMd: boolean;
  };
};

/** pid is the pty child's pid (null if the platform did not report one). */
export type PtyInfo = { id: string; cwd: string; command: string; alive: boolean; pid?: number | null };

/** One Claude Code session (CONTRACT.md "Sessions"). Timestamps are epoch ms. */
export type Session = {
  id: string;
  /** Real project path from history, the live cwd, or decoded from the transcript dir. */
  project: string | null;
  /** First prompt (trimmed to 120 chars) or "(no prompt recorded)". */
  title: string;
  firstTs: number | null;
  lastTs: number;
  prompts: number;
  transcriptPath: string | null;
  transcriptBytes: number;
  live: { pid: number; status: string | null; name: string | null; cwd: string | null } | null;
};

/** projects_info result (CONTRACT.md "Projects"): stat-only facts about one folder. */
export type ProjectsInfo = {
  path: string;
  /** Symlinks resolved; null when the folder does not exist. */
  canonical: string | null;
  /** True when the path is a directory. */
  exists: boolean;
  /** worktree: `.git` is a file starting with `gitdir:` (a git worktree). */
  flags: { claudeMd: boolean; claudeDir: boolean; mcpJson: boolean; git: boolean; worktree: boolean };
};

/** workspace_scan node (CONTRACT.md "Workspaces"). Paths are absolute, joined from the root as given. */
export type WorkspaceKind = "root" | "group" | "project" | "subproject";
export type WorkspaceNode = {
  path: string;
  name: string;
  kind: WorkspaceKind;
  flags: ProjectsInfo["flags"];
  children: WorkspaceNode[];
};

/** Board lanes (the Status field), in order. */
export type BoardStatus = "Backlog" | "Ready" | "In progress" | "In review" | "Done";
export type BoardKind = "Epic" | "Task";
/** One item of the connected GitHub Project (CONTRACT.md "Board and Calendar"). Dates are YYYY-MM-DD. */
export type BoardItem = {
  itemId: string;
  number: number;
  /** "owner/name" */
  repo: string;
  title: string;
  url: string;
  state: "open" | "closed";
  closedAt: string | null;
  isPr: boolean;
  status: BoardStatus | null;
  kind: BoardKind | null;
  area: string | null;
  scheduled: string | null;
  started: string | null;
  target: string | null;
  order: number | null;
  doneWhen: string | null;
  outcome: string | null;
  /** The epic, for tasks. */
  parent: { repo: string; number: number } | null;
  subIssues: { total: number; completed: number };
};
/** fetchedAt is ISO UTC ("" when never fetched); areas are the Area field's options in board order. */
export type BoardSnapshot = { fetchedAt: string; items: BoardItem[]; error: string | null; areas: string[] };
export type BoardField = "status" | "kind" | "area" | "scheduled" | "order" | "started" | "target" | "doneWhen" | "outcome";
/** The connected GitHub Project (prefs.json `board`, CONTRACT.md "Board configuration"). */
export type BoardConfig = {
  /** GitHub user or organisation login. */
  owner: string;
  /** The N in github.com/users/<owner>/projects/N. */
  projectNumber: number;
  /** "owner/name": where epics are created (Kind = Epic). */
  hubRepo: string;
  /** Resolved node id, PVT_... */
  projectId: string;
  /** Resolved project URL. */
  url: string;
  /** Resolved project title. */
  title: string;
};
/** board_configure: the resolved config and what the project lacks of the conventions. */
export type BoardSetup = {
  config: BoardConfig;
  /** Required fields the project lacks (or has with another type). */
  missingFields: string[];
  /** Field -> required option names it lacks. */
  missingOptions: Record<string, string[]>;
};
export type GhStatus = { available: boolean; login: string | null; scopes: string[]; error: string | null };
export type WeekdayKey = "mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun";
export type DayPlan = { area: string | null; note: string };
export type Schedule = {
  rhythm: Record<WeekdayKey, DayPlan>;
  /** "YYYY-MM-DD" -> plan; an override wins over the rhythm. */
  overrides: Record<string, DayPlan>;
};
/** Prompt counts per project path for one local day. */
export type ActivityDay = { date: string; projects: Record<string, number> };

export const pty = {
  /**
   * tabKey sets KANSEI_TAB in the child's env; hookEvents (with a tabKey) adds KANSEI_EVENTS, for a spawn whose args
   * carry Kansei's hook settings (CONTRACT.md "Tab status and context gauge"); canvasId sets KANSEI_CANVAS to that
   * canvas's dir, which it creates (CONTRACT.md "Canvas").
   */
  spawn: (a: { cwd: string; command: string; args: string[]; cols: number; rows: number; tabKey?: string; hookEvents?: boolean; canvasId?: string }) =>
    invoke<{ id: string; pid?: number | null }>("pty_spawn", a),
  write: (id: string, data: string) => invoke<null>("pty_write", { id, data }),
  resize: (id: string, cols: number, rows: number) => invoke<null>("pty_resize", { id, cols, rows }),
  kill: (id: string) => invoke<null>("pty_kill", { id }),
  list: () => invoke<PtyInfo[]>("pty_list"),
  onData: (cb: (e: { id: string; data: string }) => void): Promise<UnlistenFn> =>
    listen<{ id: string; data: string }>("pty:data", (ev) => cb(ev.payload)),
  onExit: (cb: (e: { id: string; code: number | null }) => void): Promise<UnlistenFn> =>
    listen<{ id: string; code: number | null }>("pty:exit", (ev) => cb(ev.payload)),
};

/**
 * fs_link_check result. `mode`: "edit" / "view" opens the editor sheet (view = read only), "project" opens it read
 * only with the text from project_file_read, null shows the file manager. `exists` is a stat of any absolute path; `reason` says why `mode` is null (driver only).
 */
export type LinkCheck = { exists: boolean; mode: "edit" | "view" | "project" | null; reason: string | null };

export const files = {
  paths: () => invoke<Paths>("claude_paths"),
  readText: (path: string) => invoke<string>("fs_read_text", { path }),
  writeText: (path: string, content: string) => invoke<null>("fs_write_text", { path, content }),
  remove: (path: string) => invoke<null>("fs_delete", { path }),
  list: (path: string) => invoke<Entry[]>("fs_list", { path }),
  exists: (path: string) => invoke<boolean>("fs_exists", { path }),
  mkdir: (path: string) => invoke<null>("fs_mkdir", { path }),
  /** How a `file://` link in a tab that runs in `cwd` opens (CONTRACT.md "Terminal links"). Never fails for a disallowed path. */
  linkCheck: (path: string, cwd?: string) => invoke<LinkCheck>("fs_link_check", { path, cwd }),
  /** The text of a visible text file inside the tab folder `cwd`, at most 2 MiB. There is no write for it. */
  readProject: (cwd: string, path: string) => invoke<string>("project_file_read", { cwd, path }),
  /** Absolute path to a regular file (symlinks followed) with an execute bit. Stat only, no allowlist. */
  executable: (path: string) => invoke<boolean>("file_executable", { path }),
};

export const memory = {
  projects: () => invoke<MemoryProject[]>("memory_projects"),
  /** Every note in every memory dir and the [[links]] between them. Read only. */
  graph: () => invoke<MemoryGraph>("memory_graph"),
};

/** One instruction file a session loads at launch (CONTRACT.md "Session context"). */
export type ContextKind = "managed" | "user" | "rule" | "ancestor" | "project" | "local" | "import" | "memory";
export type ContextItem = {
  path: string; // absolute, as Claude Code reaches it
  kind: ContextKind;
  parent: string | null; // the file whose @path named it (imports)
  depth: number; // import hops below the launch file
  bytes: number; // the file on disk (0 when missing)
  chars: number;
  lines: number;
  loadedBytes: number; // what reaches the context (frontmatter and block HTML comments removed, MEMORY.md capped)
  loadedChars: number;
  loadedLines: number;
  capped: boolean; // MEMORY.md over 200 lines or 25 KB
  onDemand: boolean; // a rule with paths: frontmatter
  counted: boolean; // part of the total before the first message
  note: string | null;
  editable: boolean; // inside Kansei's allowlist; otherwise view only
};

export const context = {
  /** The instruction files a session started in `cwd` loads, in load order. Read only. */
  stack: (cwd: string) => invoke<ContextItem[]>("context_stack", { cwd }),
  /** The text of a file from that list (for files outside the allowlist). */
  read: (cwd: string, path: string) => invoke<string>("context_read", { cwd, path }),
};

/** A prompt scratchpad draft, `<appData>/scratch/<key>.md` (CONTRACT.md "Prompt scratchpad"). */
export type ScratchDraft = {
  key: string; // the encoded project path (the file stem)
  project: string | null; // the path the key decodes to on this filesystem, null when nothing resolves
  bytes: number;
  modifiedMs: number;
};

export const scratch = {
  /** Every draft, newest first. Reads and writes go through `files`. */
  list: () => invoke<ScratchDraft[]>("scratch_list"),
};

/** The main thread or one subagent run of a session (CONTRACT.md "Model breakdown"). */
export type SessionThread = {
  kind: "main" | "subagent";
  /** The run's id; null for the main thread and older runs without one. */
  agentId: string | null;
  /** subagent_type, e.g. "general-purpose" or a custom agent's name; null when unknown. */
  agentType: string | null;
  description: string | null;
  /** The run that started this one (a nested run). */
  parentAgentId: string | null;
  /** 0 main, 1 a run the main thread started, 2 a run started by a run. */
  depth: number;
  /** Full model id -> tokens. */
  models: Record<string, UsageBucket>;
  total: UsageBucket;
  toolUses: number;
  /** Epoch ms of the thread's first line; null when none has a timestamp. */
  startTs: number | null;
};

export type SessionBreakdown = {
  sessionId: string;
  main: SessionThread;
  /** In start order. */
  subagents: SessionThread[];
  total: UsageBucket;
  /** Transcript files read and their size in bytes. */
  files: number;
  bytes: number;
};

export const sessions = {
  list: () => invoke<Session[]>("sessions_list"),
  /** True when `<projects>/<encoded cwd>/<sessionId>.jsonl` exists and is not empty (CONTRACT.md "Resume on restart"). */
  /** `worktree`: the tab's `--worktree <name>`, so a worktree session's transcript counts too (CONTRACT.md "Launch options"). */
  resumable: (a: { sessionId: string; cwd: string; worktree?: string | null }) => invoke<boolean>("session_resumable", a),
  /** One session's main thread and subagent runs with their models and tokens; read on demand, off the main thread. */
  breakdown: (sessionId: string) => invoke<SessionBreakdown>("session_breakdown", { sessionId }),
};

/** search_index_refresh and usage_refresh result (CONTRACT.md "Session search", "Usage"). `bytes` is the index size on disk. */
export type IndexStatus = { files: number; indexed: number; skipped: number; bytes: number; tookMs: number; sessions: number };

/** One session's latest matching record. The snippet marks matches with \u0001 ... \u0002. */
export type SearchHit = {
  sessionId: string;
  project: string | null;
  title: string;
  ts: number;
  role: "user" | "assistant";
  snippet: string;
  hits: number;
  transcriptPath: string;
};

export const search = {
  /** Bring the transcript text index (app data dir) up to date; incremental after the first run. */
  refresh: () => invoke<IndexStatus>("search_index_refresh"),
  /** Words AND-ed, "quoted phrases" literal, case-insensitive; one hit per session, latest first (limit default 50). */
  query: (a: { query: string; limit?: number }) => invoke<SearchHit[]>("search_sessions", a),
};

/** Tokens of a set of assistant turns (CONTRACT.md "Usage"). */
export type UsageBucket = { turns: number; input: number; cacheCreate: number; cacheRead: number; output: number };

/** One local day with at least one turn. */
export type UsageDay = {
  date: string;
  total: UsageBucket;
  /** Project path ("" when unknown) as sessions_list resolves it. */
  projects: Record<string, UsageBucket>;
  models: Record<string, UsageBucket>;
  /** The part of `total` that subagents did. */
  subagents: UsageBucket;
  /** The part of `models` that subagents did; models without subagent turns are absent. */
  subagentModels: Record<string, UsageBucket>;
};

export const usage = {
  /** Bring the usage index (app data dir) up to date; incremental after the first run. */
  refresh: () => invoke<IndexStatus>("usage_refresh"),
  /** Inclusive local-date range, at most 400 days; only days with turns, ascending. */
  days: (from: string, to: string) => invoke<UsageDay[]>("usage_days", { from, to }),
};

export const projects = {
  /** Stat each absolute path (max 500 per call; relative paths are skipped). Registers nothing. */
  info: (paths: string[]) => invoke<ProjectsInfo[]>("projects_info", { paths }),
};

export const workspace = {
  /** Scan workspace roots into trees; registers every root, project and subproject as a project root. */
  scan: (roots: string[]) => invoke<WorkspaceNode[]>("workspace_scan", { roots }),
  /** Create <root>/CLAUDE.md importing @PROJECTS.md, or append the import once. Scanned roots only. */
  claudeMd: (root: string) => invoke<"created" | "amended" | "unchanged">("workspace_claude_md", { root }),
  /**
   * Set the workspace entries of permissions.additionalDirectories in <project>/.claude/settings.json:
   * `dirs` present, `managed` entries not in `dirs` removed, everything else kept. Returns the array.
   */
  additionalDirs: (project: string, dirs: string[], managed: string[]) =>
    invoke<string[]>("project_additional_dirs", { project, dirs, managed }),
};

export const project = {
  /** Walk up from cwd to the project root; also opens that root in the files allowlist. */
  root: (cwd: string) => invoke<ProjectInfo>("project_root", { cwd }),
};

export const mcp = {
  /** With `project` (a root from project.root) the list also has that root's .mcp.json servers. */
  list: (project?: string) => invoke<McpServer[]>("mcp_list", project ? { project } : {}),
  upsert: (s: McpServer) => invoke<null>("mcp_upsert", s),
  remove: (s: { scope: McpScope; project?: string; name: string }) => invoke<null>("mcp_remove", s),
  /** Plugin servers, claude.ai connectors and built-ins. Read only. */
  extras: () => invoke<McpExtras>("mcp_extras"),
};

/** A settings source of `enabledPlugins`, lowest precedence first: user < project < local < managed. */
export type PluginSettingScope = "user" | "project" | "local" | "managed";
/** `enabledPlugins[id]` per source; null when that source does not mention the id. */
export type PluginStates = Record<PluginSettingScope, boolean | null>;
export type PluginInstall = {
  scope: string | null;
  projectPath: string | null;
  version: string | null;
  installPath: string | null;
  installedAt: string | null;
  lastUpdated: string | null;
};
/** One contributed item; `path` is null for an inline definition. */
export type PluginItem = { name: string; description: string | null; path: string | null };
export type PluginContents = {
  skills: PluginItem[];
  commands: PluginItem[];
  agents: PluginItem[];
  /** Hook event names. */
  hooks: string[];
  mcpServers: string[];
  lspServers: string[];
  outputStyles: PluginItem[];
  workflows: PluginItem[];
  themes: PluginItem[];
  monitors: string[];
  bin: string[];
};
/** One installed plugin (CONTRACT.md "Plugins"). */
export type Plugin = {
  /** "<name>@<marketplace>", the key in installed_plugins.json and enabledPlugins. */
  id: string;
  name: string;
  marketplace: string | null;
  /** Components run as /<namespace>:<item>. */
  namespace: string;
  displayName: string | null;
  version: string | null;
  installPath: string | null;
  /** Install scope of the install shown ("user", "project", "local"). */
  scope: string | null;
  projectPath: string | null;
  installs: PluginInstall[];
  description: string | null;
  author: string | null;
  homepage: string | null;
  license: string | null;
  manifestPath: string | null;
  manifestSource: "plugin" | "marketplace" | "none";
  defaultEnabled: boolean;
  enabled: boolean;
  /** The source that decides `enabled`; null when the default applies. */
  enabledBy: PluginSettingScope | null;
  states: PluginStates;
  contents: PluginContents;
  notes: string[];
};
export type MissingPlugin = { id: string; name: string; marketplace: string | null; states: PluginStates };
export type PluginMarketplace = {
  name: string;
  sourceType: string | null;
  source: string | null;
  installLocation: string | null;
  lastUpdated: string | null;
  autoUpdate: boolean | null;
  declaredIn: PluginSettingScope[];
  /** False when only declared in settings (not fetched yet). */
  known: boolean;
  installed: number;
};
export type PluginsReport = {
  plugins: Plugin[];
  missing: MissingPlugin[];
  marketplaces: PluginMarketplace[];
  installedFile: string;
  settings: { user: string; project: string | null; local: string | null; managed: string };
  notes: string[];
};

export const plugins = {
  /** Installed plugins, what they add and their enabled state. `project` adds its settings files. Read only. */
  list: (project?: string) => invoke<PluginsReport>("plugins_list", project ? { project } : {}),
};

/** One probe result (CONTRACT.md "MCP health"). */
export type McpHealthStatus = "ok" | "auth" | "failed" | "timeout" | "skipped";
export type McpHealth = {
  /** "<scope>|<project or ''>|<name>". */
  key: string;
  status: McpHealthStatus;
  /** stderr tail (last 2 KB), HTTP status, spawn error, or why it was skipped. */
  detail: string | null;
  /** Handshake latency; null when nothing ran. */
  ms: number | null;
  /** From the initialize result (stdio servers). */
  serverInfo: { name: string; version: string | null } | null;
  /** Epoch ms. */
  checkedAt: number;
};
/**
 * What to probe: an McpServer, a plugin server (scope "plugin", project "<plugin>@<marketplace>") or a claude.ai
 * connector (scope "connector", always skipped).
 */
export type McpHealthTarget = { scope: string; project?: string; name: string; config: Record<string, unknown> };

export const mcpHealth = {
  /** Probes three at a time (8 s timeout each); every result also fires mcp:health. Merged into mcp-health.json. */
  check: (servers: McpHealthTarget[]) => invoke<McpHealth[]>("mcp_health_check", { servers }),
  /** <appData>/mcp-health.json, every key ever checked. */
  cached: () => invoke<McpHealth[]>("mcp_health_cached"),
  onResult: (cb: (h: McpHealth) => void): Promise<UnlistenFn> => listen<McpHealth>("mcp:health", (ev) => cb(ev.payload)),
};

export const board = {
  /** `gh auth status` (gh runs without GITHUB_TOKEN). */
  ghStatus: () => invoke<GhStatus>("gh_status"),
  /**
   * Fetch and cache the board; without force a snapshot younger than 60 s comes back as is. Errors are in `error`
   * ("Board not configured" without a config, with no items).
   */
  fetch: (force = false) => invoke<BoardSnapshot>("board_fetch", { force }),
  /** board.json, or the "Board not configured" snapshot without a config. */
  cached: () => invoke<BoardSnapshot | null>("board_cached"),
  /** Single-select values are option names; null clears. Writes to GitHub. */
  setField: (itemId: string, field: BoardField, value: string | number | null) => invoke<BoardItem>("board_set_field", { itemId, field, value }),
  /** gh issue create, sub-issue of `epic`, added to the board as a Task. Writes to GitHub. */
  createTask: (a: { repo: string; title: string; body: string; epic: { repo: string; number: number } | null; scheduled: string | null }) =>
    invoke<BoardItem>("board_create_task", a),
  /** An epic in the configured hub repo. Writes to GitHub. */
  createEpic: (a: { title: string; body: string; area: string | null; doneWhen: string | null }) => invoke<BoardItem>("board_create_epic", a),
  /**
   * Resolve a user's or organisation's Project v2 and check its fields. Saves
   * nothing: the caller puts `config` into prefs. Rejects when the project
   * cannot be resolved.
   */
  configure: (a: { owner: string; projectNumber: number; hubRepo: string }) => invoke<BoardSetup>("board_configure", a),
};

export const schedule = {
  read: () => invoke<Schedule>("schedule_read"),
  /** Writes schedule.json, then SCHEDULE.md; returns the schedule as saved. */
  write: (s: Schedule) => invoke<Schedule>("schedule_write", { schedule: s }),
  /** Renders SCHEDULE.md into the first workspace root; returns its path. */
  render: () => invoke<string>("schedule_render"),
  /** Inclusive local-date range, at most 400 days. */
  activity: (from: string, to: string) => invoke<ActivityDay[]>("activity_days", { from, to }),
};

/** Raw `colors.toml` strings of the live Omarchy theme. */
export type OmarchyTheme = { name: string; palette: Record<string, string> };

export const theme = {
  /** The live Omarchy theme, null when Omarchy or its files are missing. */
  omarchy: () => invoke<OmarchyTheme | null>("theme_omarchy"),
  /** Fires when theme.name or colors.toml changes, appears or vanishes (polled every 2 s). */
  onOmarchy: (cb: (t: OmarchyTheme | null) => void): Promise<UnlistenFn> =>
    listen<OmarchyTheme | null>("theme:omarchy", (ev) => cb(ev.payload)),
  /** The main window tells the pop-out windows the theme it applied; one that opens asks for it. Window to window, no command. */
  sendApplied: (t: ActiveTheme) => emit("theme:applied", t),
  onApplied: (cb: (t: ActiveTheme) => void): Promise<UnlistenFn> => listen<ActiveTheme>("theme:applied", (ev) => cb(ev.payload)),
  askApplied: () => emit("theme:ask"),
  onAsked: (cb: () => void): Promise<UnlistenFn> => listen("theme:ask", () => cb()),
  /** Writes ~/.config/omarchy/themes/<slug>/; with apply runs `omarchy theme set <slug>` detached. Returns the theme dir. */
  exportOmarchy: (a: { slug: string; name: string; palette: Record<string, string>; apply: boolean }) =>
    invoke<string>("theme_export_omarchy", a),
};

/** What a tab's Claude session is doing (CONTRACT.md "Tab status and context gauge"). */
export type TabActivity = {
  /** The tab's pty child pid (Tab.pid). */
  pid: number;
  sessionId: string;
  status: "busy" | "waiting" | "idle";
  /**
   * Why it waits, when known. Hook-driven tabs: "permission to use <tool>", or the message of Claude Code's
   * notification ("Claude needs your permission to use Bash"). Polled tabs: "permission prompt", "input needed",
   * "sandbox request", "worker request", "dialog open". Both: "turn finished" for the idle-after-busy rule.
   */
  waitingFor: string | null;
  /** Epoch ms. */
  statusUpdatedAt: number;
  /** null until the first assistant turn. tokens = input + cache creation + cache read. */
  context: { tokens: number; model: string | null } | null;
};

/** Which source drives a live pty's tab status (hook_events_status, dev driver). */
export type HookTabSource = {
  tabKey: string | null;
  pid: number;
  /** "hooks" once the tab's Claude delivered a hook event, else "poll". */
  source: "hooks" | "poll";
  events: number;
  lastEvent: string | null;
  /** Epoch ms the last event was drained; 0 when none. */
  lastEventAt: number;
  sessionId: string | null;
  status: "busy" | "waiting" | "idle" | null;
  waitingFor: string | null;
};

/** A file-watching area (CONTRACT.md "File watching"). */
export type WatchArea = "user" | "mcp" | "sessions" | "memory" | "project" | "projects";
export const WATCH_AREAS: readonly WatchArea[] = ["user", "mcp", "sessions", "memory", "project", "projects"];

export type WatchFailure = { path: string; reason: string; areas: WatchArea[] };
export type WatchStatus = { running: boolean; watched: number; failures: WatchFailure[] };

export const watch = {
  /** Apply the watch set (enabled false switches watching off); resolves to the status after it. */
  configure: (a: { enabled: boolean; project: string | null; roots: string[] }) => invoke<WatchStatus>("watch_configure", a),
  status: () => invoke<WatchStatus>("watch_status"),
  /** `watch:changed`: the areas whose files changed (names only, at most one report per area per 500 ms, sessions and mcp 2 s). */
  onChanged: (cb: (areas: string[]) => void): Promise<UnlistenFn> =>
    listen<{ areas: string[] }>("watch:changed", (ev) => cb(Array.isArray(ev.payload?.areas) ? ev.payload.areas : [])),
  /** `watch:status`: the status whenever it changes (a failure at runtime, a resync clearing one). */
  onStatus: (cb: (s: WatchStatus) => void): Promise<UnlistenFn> => listen<WatchStatus>("watch:status", (ev) => ev.payload && cb(ev.payload)),
};

export const hookEvents = {
  /** The `--settings` file Claude tabs get, and the spool; null when the hook files could not be written. */
  info: () => invoke<{ settingsPath: string | null; spool: string | null }>("hook_events_info"),
  /** Per live pty: hooks or poll, and its last event. */
  status: () => invoke<HookTabSource[]>("hook_events_status"),
};

export const activity = {
  /** Fires with every Claude tab whenever status, waitingFor, tokens or membership changed (hook events, else polled every second). */
  onChange: (cb: (list: TabActivity[]) => void): Promise<UnlistenFn> =>
    listen<TabActivity[]>("tabs:activity", (ev) => cb(ev.payload)),
  /** Desktop notification (omarchy-notification-send, else notify-send); false when neither exists. */
  notify: (a: { title: string; body: string }) => invoke<boolean>("notify", a),
};

/** A media card's file now. */
export type MediaInfo = { exists: boolean; bytes: number };

/** `reason`: why the window ended, when it was not simply closed. */
export type CanvasPageEvent = { canvasId: string; cardId: string; open: boolean; reason?: string | null };

/** The canvas (CONTRACT.md "Canvas"); a canvas id is a tab's `Tab.canvas`. */
export const canvas = {
  /** The canvases of the open tabs; a change in one of them fires canvas:changed. */
  watch: (ids: string[]) => invoke<null>("canvas_watch", { ids }),
  /** Newest first. */
  list: (canvasId: string) => invoke<CanvasCard[]>("canvas_list", { canvasId }),
  /** One card; rejects with "This card was deleted" when it is gone. */
  card: (canvasId: string, cardId: string) => invoke<CanvasCard>("canvas_card", { canvasId, cardId }),
  /** The stored text of a card (an SVG image's source, a page's HTML). */
  text: (canvasId: string, cardId: string) => invoke<string>("canvas_text", { canvasId, cardId }),
  remove: (canvasId: string, cardId: string) => invoke<null>("canvas_delete", { canvasId, cardId }),
  clear: (canvasId: string) => invoke<null>("canvas_clear", { canvasId }),
  /** The file a card came from while it still exists, else the stored copy. */
  path: (canvasId: string, cardId: string) => invoke<string>("canvas_path", { canvasId, cardId }),
  /** Remove canvases not in `keep` that are older than 14 days. */
  gc: (keep: string[]) => invoke<null>("canvas_gc", { keep }),
  /** Put the stored image on the clipboard under its own MIME type. */
  copyImage: (canvasId: string, cardId: string) => invoke<null>("canvas_copy_image", { canvasId, cardId }),
  /** Put a chart card's drawing (base64 PNG, no data URL prefix) on the clipboard. */
  copyPng: (canvasId: string, cardId: string, pngBase64: string) => invoke<null>("canvas_copy_png", { canvasId, cardId, pngBase64 }),
  /** The card's content URL on the kcanvas protocol. */
  url: (canvasId: string, cardId: string) => cardUrl(convertFileSrc("", "kcanvas"), canvasId, cardId),
  /** Show a card in a window of its own, or focus the one it has; rejects when too many are open. Main window only. */
  popout: (canvasId: string, cardId: string) => invoke<null>("canvas_popout", { canvasId, cardId }),
  mediaInfo: (canvasId: string, cardId: string) => invoke<MediaInfo>("canvas_media_info", { canvasId, cardId }),
  /** Where a media card's file plays from: Rust's listener on 127.0.0.1, as WebKitGTK plays no custom scheme. Rejects when the file is gone. */
  mediaUrl: (canvasId: string, cardId: string) => invoke<string>("canvas_media_url", { canvasId, cardId }),
  /** Open a document's http or https link in the browser. */
  openLink: (url: string) => invoke<null>("canvas_open_link", { url }),
  /** Open a page card in a window of its own, outside the app; rejects with the reason when it cannot. */
  openPage: (canvasId: string, cardId: string) => invoke<null>("canvas_open_page", { canvasId, cardId }),
  closePage: (canvasId: string, cardId: string) => invoke<null>("canvas_close_page", { canvasId, cardId }),
  /** A page's window opened or ended. */
  onPage: (cb: (e: CanvasPageEvent) => void): Promise<UnlistenFn> => listen<CanvasPageEvent>("canvas:page", (ev) => cb(ev.payload)),
  onChanged: (cb: (canvasId: string) => void): Promise<UnlistenFn> => listen<{ canvasId: string }>("canvas:changed", (ev) => cb(ev.payload.canvasId)),
};

/** Decode a base64 pty chunk to bytes for term.write(). */
export function b64ToBytes(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}
