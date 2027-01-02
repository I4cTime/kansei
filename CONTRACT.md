# Kansei contract (v1)

Kansei (管制, "control", as in a control tower) is a personal Claude Code cockpit for
Omarchy/Hyprland, built with Tauri 2 + React 19 + Tailwind v4 + xterm.js. Called
Tsukue ("desk") until 2026-11-03; the binary, package, data dir and env vars changed
name with it, and the app moves `~/.local/share/tsukue` to `kansei` on first start.

## Layout

```
+-------------+----------------------------------------------------+
| SIDEBAR     | [ q-ring ] [ aibou ] [ niwa ] [+]        <- tab rail|
| (Claude     |----------------------------------------------------|
|  items)     |                                                    |
|  Today strip|                xterm terminal                      |
|  Projects   |                                                    |
|  Board      |                (one per tab, pty runs `claude`     |
|  Calendar   |                 in the tab's folder)               |
|  Sessions   |                                                    |
|  Memory     |                                                    |
|  Rules      |                                                    |
|  MCPs       |                                                    |
|  Agents     |                                                    |
|  Skills     |                                                    |
|  Plugins    |                                                    |
|  Workflows  |                                                    |
|  Hooks      |                                                    |
|  Settings   |                                                    |
+-------------+----------------------------------------------------+
```

- Sidebar: left, resizable (default 300 px, min 220, collapsible to a 44 px icon
  rail). Top = section nav (icon + label). Below = the active section's panel.
- Tab rail: horizontal, above the terminal. One tab per pty. `+` opens a folder
  picker (tauri-plugin-dialog) and spawns a new tab there. The caret next to it
  opens "New tab with options" (see "Launch options"). Middle click or the
  x closes (kills the pty). Double click renames.
- Terminal: fills the rest. All tabs stay mounted (display:none when inactive)
  so their scrollback survives. Fit addon on resize. Links in it open on click
  and show their target while hovered (see "Terminal links").
- Editor sheet: editing an item (memory file, agent, skill, workflow, settings
  JSON) opens a large sheet over the terminal area via the overlay host
  (`src/lib/overlay.ts`). Esc closes, Ctrl+S saves. Terminals keep running
  underneath.
  Save conflicts (since 2026-12-15): the sheet keeps a disk baseline, the text
  it last read from or wrote to disk (absent for a file it opened as new).
  Before writing, Save reads the file again (`files.exists` + `files.readText`)
  and compares (`checkSave` in `src/panels/shared/saveConflict.ts`, exact
  strings, no line ending normalisation). Disk equal to the text being saved:
  treated as saved, nothing written. Disk equal to the baseline: written, and
  the written text becomes the baseline. Otherwise (content changed, the file
  appeared where it was absent, or it was deleted) nothing is written and a bar
  in the sheet says "This file changed on disk since you opened it." (deleted:
  "This file was deleted on disk since you opened it.") with Cancel (close the
  bar, keep editing), Reload from disk (editor text and baseline become the disk
  content, edits dropped without a second confirmation; for a deleted file
  Keep editing instead, which keeps the text and treats the file as new) and
  Overwrite (write anyway). While the bar is open Ctrl+S and Save write
  nothing, and Esc closes the bar before the unsaved-changes logic. "Save
  anyway" on the invalid JSON bar skips only the JSON check; only Overwrite
  skips the conflict check. Something can still write the file between the
  check and the write: that race is accepted (no lock, no new IPC). Read-only
  sheets and sheets with a custom `load` never write, so they are unaffected.
  Live check hooks: `data-save-conflict="changed" | "gone"` on the bar,
  `data-conflict-action="cancel" | "reload" | "keep" | "overwrite"` on its
  buttons.

## Keyboard (handled at window level, xterm must not swallow them)

- Ctrl+Shift+T new tab, Ctrl+Shift+W close tab
- Ctrl+Shift+N new tab with options (see "Launch options")
- Ctrl+PageUp / Ctrl+PageDown previous / next tab
- Ctrl+Shift+B toggle sidebar collapse
- Ctrl+Shift+1..9 and 0 open Projects, Board, Calendar, Sessions, Memory, Rules, MCPs, Agents, Skills, Workflows (0 is Workflows). Since 2026-12-14 the digits are bound to these ids (`DIGIT_PANELS`), not to nav positions, so Plugins (between Skills and Workflows in the nav) did not renumber them
- Ctrl+Shift+H opens Hooks, Ctrl+Shift+, (comma) opens Settings (`PANEL_KEYS` in `src/app/shortcuts.ts`; the nav tooltips come from `panelShortcut(id)`). Plugins has no key (P is the palette); the palette's "Open Plugins" reaches it
- Ctrl+Shift+P opens the command palette (see "Command palette")
- Ctrl+Shift+\ toggles the split terminal (see "Split terminal")
- Ctrl+Shift+Space toggles the prompt scratchpad (see "Prompt scratchpad")
- Ctrl+Shift+F finds in the focused terminal's scrollback (see "Find in terminal"); Ctrl+F stays with the terminal
- Ctrl+Shift+G toggles the canvas pane (see "Canvas")
- Esc closes the editor sheet, Ctrl+S saves inside it

## Rust commands (all `#[tauri::command]`, args are camelCase JSON objects)

Errors are returned as `Err(String)`; the front end shows them in a toast.

### PTY (`src-tauri/src/pty.rs`)

| command | args | returns |
|---|---|---|
| `pty_spawn` | `{ cwd: string, command: string, args: string[], cols: number, rows: number, tabKey?: string, hookEvents?: boolean, canvasId?: string }` (`canvasId` sets `KANSEI_CANVAS`, see "Canvas") | `{ id: string, pid: number \| null }` |
| `pty_write` | `{ id, data: string }` | `null` |
| `pty_resize` | `{ id, cols, rows }` | `null` |
| `pty_kill` | `{ id }` | `null` |
| `pty_list` | `{}` | `{ id, cwd, command, alive: boolean, pid: number \| null }[]` |

Events emitted on the main window:

- `pty:data` payload `{ id: string, data: string }` where `data` is **base64 of raw
  bytes** (the front end decodes to Uint8Array and hands it to `term.write`, so
  xterm does the UTF-8 decoding across chunk boundaries).
- `pty:exit` payload `{ id: string, code: number | null }`.

Spawn details: portable-pty native system, size cols x rows, cwd as given, env
inherits the process env plus `TERM=xterm-256color`, `COLORTERM=truecolor`,
`KANSEI=1`, and for the hook events (see "Tab status and context gauge")
`KANSEI_TAB=<tabKey>` when `tabKey` is given (1 to 128 of `[A-Za-z0-9_-]`,
anything else is an error) and `KANSEI_EVENTS=<data>/hooks/events` when
`hookEvents` is also true and the hook files are installed. `pty_write` hands
the input of a pty with a tab key to the hook state (answer keys). A reader thread per pty forwards output; chunks are coalesced for
up to ~4 ms before emitting to keep event volume sane. `pty_kill` sends the
child a kill and drops the pair. Dropping the app kills every child.

### Files inside the allowlist (`src-tauri/src/files.rs`)

Allowed roots: `~/.claude/` (recursive), the file `~/.claude.json`, and the app
data dir (`~/.local/share/kansei/`). Anything else -> `Err("path not allowed")`.
Paths are canonicalised after resolving the parent for not-yet-existing files.

| command | args | returns |
|---|---|---|
| `claude_paths` | `{}` | `Paths` (see ipc.ts) |
| `fs_read_text` | `{ path }` | `string` |
| `fs_write_text` | `{ path, content }` | `null` (creates parent dirs, atomic write via temp + rename) |
| `fs_delete` | `{ path }` | `null` (files only) |
| `fs_list` | `{ path }` | `Entry[]` sorted dirs first then name |
| `fs_exists` | `{ path }` | `boolean` |
| `fs_mkdir` | `{ path }` | `null` |
| `fs_link_check` | `{ path, cwd? }` | `{ exists, mode: "edit" \| "view" \| "project" \| null, reason }`: how a `file://` link in a terminal that runs in `cwd` opens (see "Terminal links"). Never fails for a disallowed path. |
| `project_file_read` | `{ cwd, path }` | `string`: a visible text file inside the tab folder `cwd`, at most 2 MiB, by a rule of its own and not the allowlist (`project_files.rs`, see "Terminal links"). Read only: no command writes such a file. |
| `file_executable` | `{ path }` | `boolean`: absolute path to a regular file (symlinks followed) with an execute bit. Stat only, no allowlist (`projects.rs`). |

### Memory (`src-tauri/src/memory.rs`)

| command | args | returns |
|---|---|---|
| `memory_projects` | `{}` | `MemoryProject[]` |

`~/.claude/projects/<encoded>/memory/` where `<encoded>` is the project path with
every `/` replaced by `-` (so `-home-i4ctime-Develop-sites-i4c-sites`). Decoding is
ambiguous because names contain hyphens; resolve greedily against the
filesystem: walk the segments, at each step prefer the longest join of
remaining segments that exists as a directory. Return `guessedPath` (string or
null when nothing resolves) and `encoded`. Unit test the decoder with a temp
dir tree.

### MCP servers (`src-tauri/src/mcp.rs`)

Reads and read-modify-writes `~/.claude.json` with `serde_json::Value`, touching
only `mcpServers` and `projects.<path>.mcpServers`, preserving everything else
and key order (enable serde_json `preserve_order`). Before the first write of
a run copy the file to `~/.claude.json.kansei-bak`.

| command | args | returns |
|---|---|---|
| `mcp_list` | `{}` | `McpServer[]` |
| `mcp_upsert` | `{ scope: "user" \| "project", project?: string, name, config: object }` | `null` |
| `mcp_remove` | `{ scope, project?, name }` | `null` |
| `mcp_extras` | `{}` | `{ plugins: PluginServer[], connectors: Connector[], builtins: Builtin[] }` (read only) |

`mcp_extras` lists what Claude Code loads besides the editable `mcpServers`
blocks, the way its own `/mcp` screen does. It never writes.
- `plugins`: `~/.claude/plugins/installed_plugins.json`
  (`{ version, plugins: { "<name>@<marketplace>": [ { scope, installPath, version, projectPath?, ... } ] } }`),
  then per install the first of `<installPath>/.mcp.json`,
  `<installPath>/.claude-plugin/plugin.json` or `<installPath>/mcp.json`
  (`{ mcpServers: { name: config } }`),
  in file order (`preserve_order`). `PluginServer { plugin, marketplace, version,
  scope, projectPath, enabled, name, config, file, needsAuth }`: `enabled` is
  `enabledPlugins["<name>@<marketplace>"]` in `~/.claude/settings.json` (null
  when unset), `file` the `.mcp.json` path, `needsAuth` when `mcpNeedsAuthNoticed`
  in `~/.claude.json` lists `plugin:<plugin>:<name>`. Installs without a
  `.mcp.json` are skipped, and so is any install whose `.mcp.json` is not inside
  `~/.claude/plugins` both as written (absolute, no `..`) and with symlinks
  resolved: reads never leave `~/.claude/plugins`. A repeated installPath is read once.
- `connectors`: `claudeAiMcpEverConnected` in `~/.claude.json` (an array of
  names such as `"claude.ai Claude Docs"`; objects contribute their `name`),
  deduplicated, `Connector { name, needsAuth }` (`needsAuth` from `mcpNeedsAuthNoticed`).
- `builtins`: `{ name: "claude-in-chrome", note: "Chrome extension, built into Claude Code" }`
  when `~/.claude.json` has `claudeInChromeDefaultEnabled: true`.
- Missing or malformed files give empty lists, not errors.

Panel (`src/panels/mcps/McpPanel.tsx`): below the editable groups (in both the
User and Project scope views) three collapsible, read-only groups with their
own counts: "Plugins" (row = server name, transport badge, chip
`<plugin> <version>` (hex versions cut to 7 characters), the config's `note`
as subtitle or else the url host / command line, chips "disabled" and "needs
auth" when they apply, an Open file action that shows the `.mcp.json` in the
editor sheet read-only), "claude.ai connectors" (subtitle "Managed at
claude.ai, not editable here"; "None recorded" when the list is empty) and
"Built-in". The count next to each editable group's header still counts only
editable servers. The editor sheet gained `readOnly` (no Save, Ctrl+S ignored).
The files allowlist needed no change: `~/.claude/**` was already readable.
Since 2026-12-14 a plugin row whose plugin has a marketplace also has a "Show
in Plugins" action (puzzle icon) that opens the Plugins panel on that plugin
(see "Plugins").

## Front-end module ownership

- `src/lib/ipc.ts` - typed wrappers over invoke/listen. **Shared, already written.**
- `src/lib/overlay.ts` - overlay atom + host. **Shared, already written.**
- `src/panels/types.ts` - `PanelDef`. **Shared, already written.**
- `src/index.css` - design tokens. **Shared, already written.** Add to it, do not
  rename tokens.
- `src/app/**` - shell: layout, sidebar frame + nav, tab rail, terminal, tab
  store, persistence, shortcuts, toasts. (Agent B)
- `src/panels/plugins/**` - the Plugins panel (see "Plugins"); `src-tauri/src/plugins.rs` its command.
- `src/app/watch.ts` and `src-tauri/src/watch.rs` - file watching (see "File watching").
- `src/canvas/**` and `src-tauri/src/canvas/**` - the canvas pane, its cards and the `kansei show` command (see "Canvas"; its commands are listed there).
- `src/panels/**` - the seven panels and the editor sheet. Export
  `PANELS: PanelDef[]` from `src/panels/index.ts`. (Agent C)
- `src-tauri/**` - Rust. (Agent A)

## Persistence (app data dir, `~/.local/share/kansei/`)

- `tabs.json`: `{ version: 1, active: number, tabs: { title, cwd, command, args, sessionId?, canvas?, canvasOpen? }[], split: { right: number | null, ratio } }`
  (`split.right` is an index into `tabs`, see "Split terminal"; files without
  `split` restore unsplit; `sessionId` is the tab's newest Claude session,
  absent until one is seen and in older files, see "Resume on restart") saved on every change, restored at launch (each restored tab re-spawns its
  pty; a Claude tab with a resumable `sessionId` resumes it). Dead tabs (pty exited) show a "restart" affordance in the terminal area.
  A Claude tab stores `command: "claude"` (the logical command, never the
  resolved path); `spawnTab` maps it through the resolved Claude command at
  every spawn and restart, so a pref change applies to restored tabs too.
- `prefs.json`: `{ newTabCommand: "claude" | "shell", claudeCommand: string, fontSize: number, fontFamily: string, theme: "system" | "dark" | "light",
  sidebarWidth, sidebarCollapsed, sidebarSection, pinnedProjects: string[], hiddenProjects: string[],
  workspaceRoots: string[], collapsedPaths: string[], expandedPaths: string[], scratchOpen: boolean, scratchHeight: number,
  resumeOnRestart: boolean, hookEvents: boolean, launchMemory: { folder, form }[], watchFiles: boolean, canvasWidth: number, canvasAutoOpen: boolean }` (see `src/app/prefs.ts`;
  `canvasWidth` and `canvasAutoOpen` see "Canvas"; `canvas` is a tab's canvas id and `canvasOpen` its pane state in `tabs.json`;
  `scratchOpen` and `scratchHeight` are the prompt scratchpad's drawer, see "Prompt scratchpad";
  `resumeOnRestart` see "Resume on restart"; `hookEvents` see "Tab status and context gauge";
  `launchMemory` see "Launch options"; `watchFiles` see "File watching").
- `claudeCommand` (default `""`, trimmed): the executable a Claude tab runs.
  `claudeCommand(prefs, local, home)` in `src/app/prefs.ts` returns the pref
  when non-empty (a leading `~/` expanded), else `<home>/.local/bin/claude`
  when `file_executable` says it is executable (the user's launcher, which
  loads MCP credentials from q-ring before running claude), else `claude` from
  PATH. The result is cached in `claudeCommandAtom` (`{ command, source:
  "pref" | "local" | "path", local }`), resolved after prefs load and again
  whenever `claudeCommand` changes; `spawnCommand(tab.command)` waits for the
  first resolution. Every Claude spawn (new tab, restored tabs, Sessions
  Resume, Projects Open, Resume last, Open with) passes the logical `CLAUDE`
  command and goes through it; other commands (the shell) are passed through.
  Settings, This app, Tabs: a "Claude command" field under "New tab runs",
  placeholder = the resolved default (`~/.local/bin/claude (found)` or
  `claude (PATH)`), saved through `savePrefs` on blur or Enter. Dev driver:
  `t.claude.{claudeCommandAtom, refreshClaudeCommand, spawnCommand}`.
- `workspaces.json`: the workspace registry (see "Workspaces").
- `search/`: the transcript text index, `<sessionId>.txt` record files and
  `index.json` (see "Session search"). A cache: deleting it only costs a rebuild.
- `usage/`: the token usage index, `<sessionId>.json` per-day and per-model
  buckets (with the subagents' part since version 2) and `index.json` (see
  "Usage" and "Model breakdown"). A cache like `search/`.
- `mcp-health.json`: `{ results: Record<key, McpHealth> }`, the last probe
  result per MCP server key, merged on every check (see "MCP health").
- `hooks/`: `relay.sh` (0700), `settings.json` (0600) and the spool
  `events/` (0700) of the hook events, rewritten and emptied at every start
  (see "Tab status and context gauge").
- `scratch/`: prompt scratchpad drafts, `<key>.md` per project (the project
  path encoded like Claude's project dirs); an empty draft has no file (see
  "Prompt scratchpad").
- `canvas/`: `mcp.json`, `settings.json` and `settings-hooks.json` (0600,
  rewritten at every start) and one dir per tab canvas,
  `<canvasId>/cards/<cardId>/{card.json, asset}` (see "Canvas"). Not a cache:
  the cards are the user's until the canvas is 14 days orphaned.

## Visual language

Dark by default, light via `prefers-color-scheme` or the `theme` pref
(`data-theme="light|dark"` on `<html>`). Tokens live in `src/index.css`; the
terminal theme is derived from them in `src/app/terminalTheme.ts`. Palette
themes (follow Omarchy, bundled presets) override the same tokens inline, see
"Themes". No em dashes
anywhere in copy. Font: system UI for chrome, `JetBrainsMono Nerd Font, monospace`
for the terminal (Omarchy ships it).

## Backend behaviour notes (as implemented, 2026-10-31)

- `~/.claude/.credentials.json` is always refused (read, write, delete, also via symlink).
- Reads, lists and exists under `~/.claude/` follow symlinks out of the tree (Omarchy
  links some skills into /usr/share/omarchy). Writes, mkdir and delete must still
  canonicalise inside the allowlist. Delete removes a link itself, not its target.
- Paths must be absolute (`~` is expanded); any `..` component is refused.
  `fs_delete` refuses directories and `~/.claude.json`. `fs_read_text` refuses
  files over 32 MiB or non-UTF-8 content.
- Error strings: `path not allowed: <path>`, `pty not found: <id>`,
  `pty has exited: <id>`, `cwd does not exist or is not a directory: ...`,
  `could not start <cmd>: ...`, `MCP server not found: <name>`,
  `project scope needs a project path`, `server config must be a JSON object`.
- `mcp_upsert` with project scope creates `projects.<path>` when missing. Key
  order is preserved (serde_json preserve_order + float_roundtrip, verified
  byte-identical against the live file).
- `fs_write_text` to `~/.claude.json` shares the MCP lock and the one-time
  `~/.claude.json.kansei-bak` backup.
- `memory_projects` lists only `projects/*` with a `memory/` dir; the decoder
  treats every non-alphanumeric character as `-` (Claude Code's encoding) and
  backtracks; `guessedPath` is null unless the whole path resolves.
- PTY: output can arrive before `pty_spawn` returns, so the front end keeps one
  global listener and buffers unknown ids. `pty:exit` also fires after
  `pty_kill`. A signal-killed child reports code 1. `pty_kill` sends SIGHUP then
  SIGKILL after 3 s. Env drops `CLAUDECODE` and `CLAUDE_CODE_ENTRYPOINT` so a
  tab's `claude` does not think it is nested; AppImage library variables are
  stripped.
- NVIDIA driver variables (`src-tauri/src/main.rs`, before GTK starts, forced
  whenever /proc/driver/nvidia exists, overriding the session's values unless
  `KANSEI_NVIDIA_ENV=keep`; the startup log line records both): `__NV_DISABLE_EXPLICIT_SYNC=1`
  (explicit sync kills WebKitGTK's DMA-BUF renderer, Gdk Error 71) and
  `__GL_SYNC_TO_VBLANK=0` (swap interval 1 makes eglSwapBuffers wait for a
  frame callback that a window on a hidden Hyprland workspace never gets, which
  blocked the main thread for the whole time the workspace was hidden).
- Watchdog (`src-tauri/src/watchdog.rs`): a thread posts a ping to the main
  thread every 500 ms (`run_on_main_thread`, one in flight at most). No pong for
  over 3 s logs `stall start after <ms> ms without pong` and runs
  `eu-stack -p <own pid>` once (10 s timeout, `PR_SET_PTRACER_ANY` only while it
  runs, at most 5 per process) into `<appData>/stalls/<unix ts>.txt`; the next
  pong logs `stall end, lasted <ms> ms`. `watchdog::note` appends UTC-stamped
  lines to `<appData>/kansei.log` (rotated to `.1` past 1 MB): startup env, pty
  spawn/exit/spawn failure, exit. Debug builds register `debug_block_main(ms)`,
  which sleeps on the main thread to test it.
- Known gaps: CSP set in tauri.conf.json (2026-10-31); MCP `env` values reach the webview (masked in
  the UI behind an eye toggle); a running `claude` can rewrite `~/.claude.json`
  over an MCP edit, so restart sessions after editing MCPs.

## Sessions (added 2026-10-31)

Sidebar section "Sessions", fourth in the nav since Board and Calendar arrived (Ctrl+Shift+4; it was first until Projects arrived).

Sources, all read-only:
- `~/.claude/history.jsonl`: one JSON line per prompt `{ display, timestamp (ms), project (real path), sessionId }`.
  Grouped by sessionId it gives the title (first `display`, trimmed to 120 chars),
  first/last timestamp, prompt count and the project path.
- `~/.claude/sessions/<pid>.json`: live sessions `{ pid, sessionId, cwd, startedAt, status, name, kind, version }`.
  A session is live only if the pid is still running (check `/proc/<pid>`).
- `~/.claude/projects/<encoded>/<sessionId>.jsonl`: the transcript; its presence
  makes the session resumable; size and mtime come from the file.

Rust command `sessions_list` `{}` -> `Session[]`:
```
{ id, project: string | null, title: string, firstTs: number | null, lastTs: number,
  prompts: number, transcriptPath: string | null, transcriptBytes: number,
  live: { pid, status, name, cwd } | null }
```
Union of history sessions and transcript files (transcript-only sessions get the
title "(no prompt recorded)" and the project decoded from the encoded dir via the
memory decoder). Sorted by lastTs desc. Sessions with neither a transcript nor a
live process are dropped.

`pty_spawn` also returns `pid` (the child's pid) and `pty_list` includes it, so
the panel can mark a live session as "open in tab <title>" by matching pids
(the live pid is `claude` itself, which is the pty child when the tab command is
`claude`).

Panel: search box, project filter (all / one project, labels = basename, grouped
by project when "all"), rows = title, relative time, prompt count, size, LIVE
badge when running (plus "in tab X" when it is one of ours). Actions: Resume
(opens a tab in `project` running `claude --resume <id>`; disabled while live),
Delete transcript (inline confirm, `fs_delete` of the jsonl; refused while live).
Tabs opened by Resume are titled "<basename> (resumed)".

A row with a transcript can be expanded to show which models did the work in
that session: the main thread and each subagent run (see "Model breakdown").

## Project scope (added 2026-10-31)

Claude Code also reads per-project files. Kansei surfaces them for the **active
tab's cwd** ("the project"), walking up from cwd to the nearest ancestor that
contains `.claude/`, `.mcp.json`, `CLAUDE.md` or `.git` (fall back to cwd).

Project files: `<p>/.claude/agents/*.md`, `<p>/.claude/skills/*/SKILL.md`, `<p>/.claude/rules/**/*.md`,
`<p>/.claude/settings.json`, `<p>/.claude/settings.local.json`, `<p>/.mcp.json`
(`{ "mcpServers": { name: config } }`), `<p>/CLAUDE.md`, `<p>/CLAUDE.local.md`.

Rust:
- Allowlist extension: a path is allowed when it is under the cwd of a pty that
  is alive (or was spawned this run) AND its relative part is `.claude/**`
  without `.claude/worktrees/**`, `.mcp.json`, `CLAUDE.md` or `CLAUDE.local.md`.
  `..` is refused as for `~/.claude`. Worktrees are whole checkouts, not
  configuration (out since 2027-01-01): a terminal link opens their files by the
  rule of `project_file_read`, and a tab or project that runs in a worktree
  makes it a root of its own. Walk-up roots count as well: `project_root { cwd }`
  returns the resolved root and the allowlist accepts that root for the same
  relative set.
- Symlinks in that set: a write has to land in the set again. A read may also
  land on another path inside the root (`CLAUDE.md` -> `AGENTS.md`) when no part
  of it below the root starts with a dot and its name is not `secret_like`
  (`project_files::link_target_ok`, since 2027-01-01), so a repository cannot
  ship `.claude/agents/notes.md` -> `../../.env`. `.agents/skills/` is the one
  hidden folder that counts as visible: skill installers put the files there and
  link them into `.claude/skills/`. What is below it follows the rule.
- `project_root` `{ cwd }` -> `{ root: string, exists: { agents, skills, rules, settings, settingsLocal, mcpJson, claudeMd, claudeLocalMd }: boolean map }`; `rules` = `<root>/.claude/rules` is a directory.
- `mcp_*` gain scope `"projectFile"` with `project` = root: reads/writes
  `<root>/.mcp.json` (create with `{ "mcpServers": {} }` when missing, atomic,
  key order preserved). `mcp_list` only includes the projectFile scope when the
  front end passes `{ project }`.

Front end:
- A `projectAtom` derived from the active tab (`activeTabAtom`): `{ root, exists }`
  refreshed when the active tab changes; null when there is no tab.
- Rules, Agents, Skills, MCPs, Hooks and Settings panels get a scope switch at the top:
  `User | Project` (Project label = basename of root, disabled with a tooltip
  when no tab). Project scope lists the project files, "New ..." creates under
  `<root>/.claude/...`, Settings-Project shows CLAUDE.md / CLAUDE.local.md /
  settings.json / settings.local.json open buttons (create on first save).
  Hooks-Project edits `<root>/.claude/settings.json` hooks.
- Memory panel: the project selector defaults to the entry whose guessedPath
  equals the active tab's root (falling back to home), and follows tab changes
  until the user picks manually.

- Skills panel (`loadSkills` in `src/panels/skills/model.ts`): a folder in the
  skills dir with a `SKILL.md` is a skill. One whose file the allowlist refuses
  (a link that leads somewhere else, see above) or that cannot be read is left
  out and named in a note under the list, "<folder>: not shown (its file is
  outside what Kansei reads)" or "(its file could not be read)"; the others load
  (since 2027-01-01). Only a skills dir that cannot be listed is an error. Agents
  and Workflows list a file they cannot read by its name, Rules with the chip
  "unreadable".

## Rules (added 2026-10-31)

Sidebar section "Rules", sixth in the nav (Ctrl+Shift+6). Claude Code rules are
Markdown files under `~/.claude/rules/` (User scope) and `<root>/.claude/rules/`
(Project scope), subfolders and symlinked files allowed. Optional frontmatter
`paths:` (a YAML list of globs, or one string, split on commas outside braces)
limits a rule to matching files; a rule without `paths` always loads. No new Rust
command: the panel walks the folder with `fs_list` (dot entries skipped, depth
limit 8, unlistable subfolders skipped) and reads each `*.md` with `fs_read_text`
(`src/panels/rules/model.ts`).

Row: name = path relative to the rules dir without `.md` (`frontend/react`),
summary = first non-empty, non-heading body line (100 chars), chips = one per
glob (3 shown, then "+N") or "always" when there are none; "no frontmatter"
(muted) when a leading `---` block never closes (treated as no paths),
"unreadable" when the read fails. Search matches name, summary and globs.
Actions: open in the editor sheet, delete (inline confirm), New rule (name is
slugified per segment, a slash makes a subfolder) writes a template with a
`paths` example and opens it. Same scope switch as Agents.

## Projects (added 2026-10-31)

Sidebar section "Projects", first in the nav (Ctrl+Shift+1; Board and Calendar
follow, then Sessions on 4; see the Keyboard section for the full map). A project is a folder a Claude Code
session ran in, plus folders the user adds.

Sources, unioned by canonical folder (symlinked spellings of one folder merge
into one row; a row remembers every spelling as `aliases`):
- `sessions_list`: every distinct non-null `project`. Gives the session count,
  live count (sessions with `live`), last activity (max `lastTs`) and "Resume
  last" (the newest session that has a transcript and is not running).
- `memory_projects`: entries with a resolved `guessedPath` add their memory
  file count (`fileCount`, minus MEMORY.md). Unresolved ones are left out.
- prefs `pinnedProjects`: folders pinned from the list or added with the folder
  picker (Add folder). They show even without sessions or memory.
- prefs `hiddenProjects`: folders hidden from the Pinned and Recent views.
  Pinning removes a folder from hidden and hiding unpins it; if prefs.json
  lists a folder in both, pinned wins.

Both prefs are arrays of absolute paths (trimmed, deduplicated, non-strings
dropped by `sanitizePrefs`), written through `savePrefs`.

Rust command `projects_info` `{ paths: string[] }` -> `ProjectsInfo[]`
(`src-tauri/src/projects.rs`):
```
{ path, canonical: string | null, exists: boolean /* is a directory */,
  flags: { claudeMd, claudeDir, mcpJson, git, worktree }: boolean }
```
Stat-only (apart from the first 7 bytes of a `.git` file for `worktree`, see
"Workspaces"), so it needs no allowlist and never registers a
project root. Relative paths are skipped, duplicates dropped, at most 500 paths
per call (the panel chunks). `claudeMd` = `CLAUDE.md` is a file, `claudeDir` =
`.claude/` is a directory (not counted for home, whose `.claude` is the user
config), `mcpJson` = `.mcp.json` is a file, `git` = `.git` exists (file or dir).

Panel:
- Same loading as Sessions: manual load with the spinner, silent refresh every
  15 s while the document is visible, toast only on a new failure. (Since
  2026-12-15 file events drive the silent refresh and the timer is 60 s while
  watching, see "File watching".) Folders
  pinned between loads get their facts fetched right away.
- Search box (all words, case-insensitive, over label and path) and a filter:
  Pinned, Recent (default: pinned group first, then the rest by last activity;
  hidden rows left out) and All (adds a Hidden group, rows dimmed with Unhide).
  Missing folders sort last in each group. Add folder opens the folder picker
  and pins the choice. (Superseded by the view select in "Workspaces": Tree,
  Recent, All; the Pinned filter became the Pinned section.)
- Row: label (Sessions' rule: basename, `~` for home, parent appended when
  basenames collide), pin icon, LIVE badge when a session is running, path with
  `~`, relative last activity, badges "N sessions", "N memory" (when > 0) and
  chips CLAUDE.md / .claude / mcp. Missing folders get "(missing folder)" and
  their Open, Shell and Resume actions are disabled. The row whose path equals
  the active tab's project root shows "in tab <title>" in the ok colour.
- Actions (on hover or focus): Open (new tab running prefs.newTabCommand),
  Shell (`/bin/bash -l`), Resume last (`claude --resume <id>`, tab titled
  "<label> (resumed)"), Sessions (sets `sessionsProjectFilterAtom` in
  `src/panels/sessions/model.ts` and switches the sidebar to Sessions, which
  applies it as its project filter and clears it), Pin / Unpin, Hide / Unhide.
- Dev driver: `t.projects.{pinProject, unpinProject, hideProject, unhideProject}`
  and `t.sessionsProjectFilterAtom`.

## Workspaces (added 2026-10-31)

Projects live in groups under workspace roots (`~/Develop/{products,sites,lab,...}`),
some one level deeper in a wrapper folder (`products/mineui`), some as apps
of a monorepo (`sites/i4c-sites/apps/sparkle`). The Projects panel shows this as
a tree, every node opens as its own Claude project, and each root gets a
generated `PROJECTS.md` that a root `CLAUDE.md` imports, so every session under
the root knows the other projects.

### Prefs

- `workspaceRoots: string[]`: absolute folders (trimmed, trailing slashes
  dropped, relative entries and duplicates dropped). When prefs.json has no
  `workspaceRoots` key, it defaults at load to `[<home>/Develop]` if that is a
  folder, else `[]`; an explicit `[]` stays empty. When the data dir comes
  from `KANSEI_DATA_DIR` there is no default: a missing key means `[]`, so a
  scratch instance never writes `PROJECTS.md`, `SCHEDULE.md` or a `CLAUDE.md`
  import into the real workspace. `claude_paths` reports this as
  `appDataOverride: boolean`; the front end (`defaultWorkspaceRoot` in
  `src/app/prefs.ts`) and Rust (`board::workspace_roots`) apply the same rule.
- `collapsedPaths: string[]`: roots and groups the user collapsed (default expanded).
- `expandedPaths: string[]`: projects whose subprojects the user expanded
  (default collapsed). Two lists because the defaults differ by kind.
- Settings, This app, "Projects": the list of roots with Remove, and Add root
  (folder picker). Changing the list rescans right away.

### Rust (`src-tauri/src/workspace.rs`)

| command | args | returns |
|---|---|---|
| `workspace_scan` | `{ roots: string[] }` | `WorkspaceNode[]` (one per existing root) |
| `workspace_claude_md` | `{ root }` | `"created" \| "amended" \| "unchanged"` |
| `project_additional_dirs` | `{ project, dirs: string[], managed: string[] }` | `string[]` (the resulting array) |

`WorkspaceNode { path, name, kind: "root" | "group" | "project" | "subproject", flags: ProjectFlags, children }`
(`flags` as in `projects_info`, which also gained `worktree`). Paths are joined
from the root as given (not canonicalised).

`flags.worktree` (here and in `projects_info`): `.git` is a regular file whose
content starts with `gitdir:` (a git worktree). Reading its first 7 bytes is
the only file read; everything else is stat only.

Scan rules:
- Markers that make a folder a project: `.git` (dir or file), `CLAUDE.md` (file),
  `.claude/` (dir; never for home).
- Depth 1 under a root: a directory with markers is a `project` (through the
  same project rule, so monorepo and worktree rules apply; e.g. `marketing`,
  a repo of its own); every other directory is a `group`. Files are ignored.
- Depth 2: a directory with markers is a `project`. One without markers whose
  direct subdirectories include marker folders is a wrapper `group` of those
  (as `project`s); its other subdirectories are ignored. One with neither is a
  plain `project` (`lab/feature-specs`, `marketing/aibou`).
- A worktree stays a `project` but gets no subprojects (it repeats its main
  checkout's apps, e.g. `sites/i4c-sites-asteria`).
- Monorepos: a project with `pnpm-workspace.yaml`, `apps/` or `packages/` lists
  each `apps/*` and `packages/*` directory with `package.json`, `CLAUDE.md` or
  `.claude/` as a `subproject` (one level; apps and packages sorted together).
  Inner repos of a project that are not under apps/packages are not listed.
- Hidden directories, `node_modules`, `target`, `dist`, `build` and `out` are
  skipped (`vendor` is not). Symlinked directories are never followed (the
  root itself may be a link). Children sort by name, case-insensitive. The whole
  result stops at 3000 nodes (pre-order). Roots: absolute, `..` refused,
  trailing slash dropped, missing and duplicate roots skipped.
- Every root, project and subproject is registered as a project root in the
  files allowlist (groups are not), and roots are remembered for
  `workspace_claude_md`, which refuses anything else.

Allowlist: the project relative set is now `.claude/**`, `.mcp.json`,
`CLAUDE.md`, `CLAUDE.local.md` and `PROJECTS.md` (read/write, top level only).

`workspace_claude_md`: when `<root>/CLAUDE.md` is missing, create
```
# <basename of root> workspace

Every project under this folder is listed in @PROJECTS.md with its path, a one-line description, its status and the projects it is related to. Read it before assuming a sibling project does not exist.
```
plus a blank line and `Current focus: @FOCUS.md` when `<root>/FOCUS.md` exists.
When it exists without the text `@PROJECTS.md`, append a blank line and the
paragraph. Nothing else in an existing file is touched.

`project_additional_dirs`: read-modify-write of `<project>/.claude/settings.json`
through the allowlist (atomic, `preserve_order`, the file's trailing newline
kept, same lock as `.mcp.json`). Every `dirs` entry ends up in
`permissions.additionalDirectories` (appended when new); entries in `managed`
but not in `dirs` are removed; every other entry, key and key order stays.
Paths compare with trailing slashes trimmed; `dirs` must be absolute. A missing
file is created (`{ "permissions": { "additionalDirectories": [...] } }`) only
when there is something to add; nothing is written when nothing changes. A
non-object `permissions` or non-array `additionalDirectories` is an error and
the file is left alone.

### Registry (front end, `src/panels/projects/workspaceStore.ts` + `workspace.ts`)

- `<appData>/workspaces.json`:
  `{ "<root>": { "<absolute project path>": { "description": string, "status": "idea"|"active"|"live"|"parked"|"archived"|null, "related": string[], "accent": "red"|"yellow"|"green"|"cyan"|"blue"|"magenta"|null } } }`
  (`accent` added 2026-11-04, see "Project accents"; null or missing = automatic, an unknown name reads as null),
  read and written with `fs_read_text` / `fs_write_text`. Entries that become
  empty are removed. If the file cannot be parsed, nothing is written over it
  (edits fail with an error until it is fixed).
- A root's first registry write is adding its key (`{}`) the first time it is
  scanned; right after it, `workspace_claude_md` runs once for that root and a
  toast says when CLAUDE.md was created or amended. Later scans never touch
  CLAUDE.md again (so a removed import line stays removed).
- `<root>/PROJECTS.md` is rendered after every scan and every registry change
  and written when the text differs from the file (last written text cached per
  root; the file is read once per run). Format:
  ```
  # Projects in ~/Develop
  Generated by Kansei from the folder tree and the descriptions kept in its Projects panel. Edit descriptions there; this file is overwritten.

  ## products
  - aibou - `products/aibou` - live - Pet care app (Next + Capacitor). Related: niwa, i4c-sites
  - mineui - `products/mineui`
  ...

  ## sites
  - i4c-sites - `sites/i4c-sites`
    - sparkle - `sites/i4c-sites/apps/sparkle`
  ```
  A worktree's line gets ` - git worktree` right after the path (before status
  and description). Projects hidden in the Projects panel (prefs
  `hiddenProjects`, matched by path or canonical path, so an alias spelling
  counts; pinned wins over hidden as in the panel) are left out together with
  all their subprojects, and a hidden subproject is left out on its own; their
  registry entries stay in workspaces.json. Hiding, unhiding, pinning and
  unpinning re-render and write only when the text changed, like an edit.
  Projects directly under the root come first, as one block right after the
  intro paragraph (blank line before it, no heading, same line format).
  One `##` per group that has projects (blank line before each), wrapper
  projects listed in their group in tree order, subprojects indented two spaces
  under their project. Status and description parts are omitted when empty;
  descriptions are collapsed to one line. "Related:" lists basenames, with the
  path in parentheses when another project in the trees has the same basename
  (relative to this root, `~`-style for other roots); it follows the
  description after a full stop, or is its own ` - Related: ...` part when there
  is no description.
- Scans run at boot (after prefs load), when `workspaceRoots` changes, and on
  every Projects panel load (manual and the 15 s refresh). Operations are
  serialised.

### Panel

1. Search box, view select (Tree default, Recent, All) and Add folder. Search
   applies to every view; it also matches descriptions, status and the
   relative path.
2. Pinned section (when any).
3. Tree (Tree view): per root a sticky header (`~/Develop`, project count,
   collapse), then projects directly under the root as rows, then groups as collapsible headers with a count, wrapper groups nested
   one level deeper, projects as rows (name, path relative to the root,
   description line, status chip, flag chips, sessions / memory / LIVE badges,
   related chips), subprojects indented under their project behind a toggle
   (`+N` when closed), a "worktree" chip for git worktrees. While searching everything matching is expanded, a
   project shows when it or a subproject matches and only matching subprojects
   show. Hidden rows (and their subprojects) are not in the tree.
4. Home section: the home folder row labelled "home" (path `~`), after the trees.
5. Recent: the flat list of folders from sessions, memory, pinned (by last
   activity). All: every row, tree projects included, plus the Hidden group.

Tree projects and home are row sources in `mergeProjects` (`tree` input) but
rows only from the tree are not `known`, so they stay out of Recent. Session
and memory counts merge by canonical folder as before.

Row actions (hover or focus): Open, Shell, Open with..., Resume last, Sessions,
Related..., Edit, Pin / Unpin, Hide / Unhide. Related and Edit are disabled for
folders outside every workspace root.

- Edit: sheet with a description textarea (Ctrl+Enter saves), a status
  select and an Accent row (see "Project accents"); saving updates the
  registry and PROJECTS.md.
- Related...: sheet listing every project and subproject of the trees except
  this one (search, checkboxes, current relations checked). Save calls
  `project_additional_dirs` with `managed` = every workspace project path plus
  the previous relations, then saves `related` (in tree order) in the registry.
- Open with...: the same picker with the related projects pre-checked; Open
  starts a tab in the project running `claude` with `--add-dir <path>` per
  checked project as separate argv entries (whatever prefs.newTabCommand says),
  titled with the project name. `TabSpec` already carried `args`, so it did not
  change.

Sheets render through the overlay host (`src/panels/shared/Sheet.tsx`,
`openSheet`); opening one while another overlay is open is refused with a toast
so an editor with unsaved changes is never replaced.

Dev driver: `t.workspaces` (`treeAtom`, `registryAtom`, `scanWorkspaces`,
`saveEntry`, `saveRelated`, `workspacePaths`), `t.workspaceModel` (pure helpers),
`t.ipc.workspace`, and `t.projects.{addWorkspaceRoot, removeWorkspaceRoot}`.

## Board and Calendar (added 2026-11-01)

The focus system moved from Now/Next/Later to project / epic / task. The source
of truth is the GitHub Project **"I4C"** (user `I4cTime`, number 3, node id
`PVT_kwHOAW7RTs4BfzfL`, https://github.com/users/I4cTime/projects/3). Kansei
is a view and a light editor of that board plus the owner of the calendar
layer (`SCHEDULE.md`). Nothing about the board is stored in Kansei except a
cache.

Model:
- **Epic** = a goal. An issue in the private hub repo `I4cTime/focus`
  (`Kind: Epic`); `Area` names the project it belongs to.
- **Task** = a unit of work. An issue in the repo where the code lives, a
  sub-issue of its epic (`Kind: Task`). The board's sub-issue workflow adds it.
- **Lanes** (`Status`): `Backlog`, `Ready`, `In progress`, `In review`, `Done`.
  Built-in workflows: item added -> Backlog; PR linked to an issue -> In
  progress; PR merged / item closed -> Done; Status Done -> issue closed.
- **Scheduled** (date) is the calendar: the day a task is meant to happen.

Field ids (resolve fresh with `gh project field-list 3 --owner @me --format json`
when a write fails; these are the values on 2026-11-01):

| field | id | options |
|---|---|---|
| Status | `PVTSSF_lAHOAW7RTs4BfzfLzhaDvNA` | Backlog `f75ad846`, Ready `7b601cd6`, In progress `47fc9ee4`, In review `46f9a2af`, Done `98236657` |
| Kind | `PVTSSF_lAHOAW7RTs4BfzfLzhoIXaw` | Epic `b600f446`, Task `2292daba` |
| Area | `PVTSSF_lAHOAW7RTs4BfzfLzhhPn2s` | one option per project (q-ring, tanko, groundrules, lookout, cryo, mineui, protonshift, sites, atelier, deathbell, desktop, infra, marketing, aibou, niwa, shiori, kansei, synthesist, blazedtravel, job-hunt) |
| Scheduled | `PVTF_lAHOAW7RTs4BfzfLzhoIXaI` | date |
| Order | `PVTF_lAHOAW7RTs4BfzfLzhhPn3o` | number (rank inside Ready) |
| Started / Target | `PVTF_lAHOAW7RTs4BfzfLzhhPn3s` / `...zhhPn3w` | date |
| Done when / Outcome | `PVTF_lAHOAW7RTs4BfzfLzhhPn30` / `...zhhPn34` | text |

### Access

All GitHub traffic goes through the `gh` CLI (keyring auth carries the
`project` scope). Every `gh` child is spawned with `GITHUB_TOKEN` **removed
from its environment**: the token a Claude session exports is read-only and
would make writes fail. `gh_status` -> `{ available, login, scopes, error }`
from `gh auth status` (parse the text; `available` is false when `gh` is
missing or not logged in). Panels render the cached board with an "as of"
stamp and a notice when `gh` is unavailable.

### Rust (`src-tauri/src/board/`)

The commands are in `mod.rs`; the rest is one file per concern: `dates.rs`,
`gh.rs` (the gh runner), `gh_status.rs`, `items.rs`, `fields.rs`, `cache.rs`
(board.json, the fetch and field writes), `create.rs` (tasks and epics),
`schedule.rs` (schedule.json), `schedule_md.rs` (SCHEDULE.md, workspace roots,
the CLAUDE.md import), `activity.rs` and `config.rs` (prefs.json `board`).

| command | args | returns |
|---|---|---|
| `gh_status` | | see above |
| `board_fetch` | `{ force?: bool }` | `BoardSnapshot` (one GraphQL query through `gh api graphql`, paginated at 100, mapped and written to `<appData>/board.json`; without `force` a snapshot younger than 60 s is returned as is) |
| `board_cached` | | the last `BoardSnapshot` from disk or `null` |
| `board_set_field` | `{ itemId, field, value }` | updated `BoardItem`; `field` one of `status kind area scheduled order started target doneWhen outcome`; single-select values are option **names** resolved to ids (field list cached per run, refetched on a miss); `value: null` clears |
| `board_create_task` | `{ repo, title, body, epic: { repo, number } \| null, scheduled: string \| null }` | the new `BoardItem`: `gh issue create`, then `addSubIssue` (GraphQL, node ids looked up) when `epic` is given, `gh project item-add` (idempotent), Kind = Task, Scheduled when given |
| `board_create_epic` | `{ title, body, area: string \| null, doneWhen: string \| null }` | the new `BoardItem` in `I4cTime/focus` with Kind = Epic |
| `schedule_read` | | `Schedule` (`<appData>/schedule.json`, defaults when missing) |
| `schedule_write` | `{ schedule }` | writes atomically, then renders `SCHEDULE.md` |
| `schedule_render` | | renders `SCHEDULE.md` from the cached board + schedule; returns the path |
| `activity_days` | `{ from, to }` (`YYYY-MM-DD`, inclusive, local time) | `ActivityDay[]`: per day the prompt count per project path from `~/.claude/history.jsonl` (the `project` field is the cwd; group by the workspace project that contains it when one does, else the cwd itself) |

```ts
type BoardItem = {
  itemId: string; number: number; repo: string;        // "I4cTime/aibou"
  title: string; url: string; state: "open" | "closed"; closedAt: string | null;
  isPr: boolean;
  status: "Backlog" | "Ready" | "In progress" | "In review" | "Done" | null;
  kind: "Epic" | "Task" | null; area: string | null;
  scheduled: string | null; started: string | null; target: string | null;
  order: number | null; doneWhen: string | null; outcome: string | null;
  parent: { repo: string; number: number } | null;     // the epic, for tasks
  subIssues: { total: number; completed: number };
};
type BoardSnapshot = { fetchedAt: string; items: BoardItem[]; error: string | null };
type DayPlan = { area: string | null; note: string };
type Schedule = {
  rhythm: Record<"mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun", DayPlan>;
  overrides: Record<string, DayPlan>;                   // "YYYY-MM-DD"
};
type ActivityDay = { date: string; projects: Record<string, number> };
```

Epics are matched to tasks by `parent`; a task whose epic is not on the board
still lists under "No epic".

### SCHEDULE.md (calendar layer, owned by Kansei)

Written to the first workspace root (`~/Develop/SCHEDULE.md`) after every
schedule write, every successful board fetch and at startup. The root
`CLAUDE.md` gets a `Schedule: @SCHEDULE.md` paragraph appended the same way
`PROJECTS.md` is imported (only when it does not already mention
`@SCHEDULE.md`). Content, in this order:

1. Title and a one-line note that the file is generated (Kansei, Calendar panel), with the board URL.
2. **Today**: date, the day's area (override wins over rhythm), the override
   note when there is one, then the tasks scheduled today as
   `- <repo>#<n> <title> (<status>; epic <hub>#<n> <title>)`.
3. **This week** (Monday to Sunday): one subsection per day in the same shape,
   days without anything get a single `nothing scheduled` line.
4. **Coming up**: dated tasks after this week, next 30 days, grouped by date.
5. **Weekly rhythm**: a table weekday / area / note.
6. **Unscheduled**: open tasks in Ready or In progress without a date (so a
   session can propose one).

No em dashes anywhere in the file. Dates are `YYYY-MM-DD` plus the weekday name.

### Front end

- Two new panels in `src/panels/index.ts`: `board` ("Board", icon
  `KanbanSquare`) second and `calendar` ("Calendar", icon `CalendarDays`) third,
  so the nav is Projects, Board, Calendar, Sessions, Memory, Rules, MCPs,
  Agents, Skills, Workflows, Hooks, Settings. `Ctrl+Shift+1..9,0` cover the
  first ten in nav order; Hooks and Settings get `Ctrl+Shift+H` and
  `Ctrl+Shift+,` (update the Keyboard section and README).
- `src/panels/board/`: `model.ts` (snapshot atom, lanes, epic grouping,
  `areaProject(area)` = the workspace project whose basename equals the area
  name case-insensitively, else a registry entry with that name, else null),
  `BoardPanel.tsx`, `sheets.tsx` (New task, New epic, Move/Schedule).
  Layout is vertical (the sidebar is narrow): one collapsible section per lane
  in order, Done collapsed by default and limited to the last 10 by `closedAt`.
  Filter chips `Tasks | Epics | All` (default Tasks) and a search box (title,
  repo, area, number). Inside a lane, tasks group under their epic's title.
  Row: title; chips `<repo short name>` or area, `#n`, the scheduled date (red
  when past and not Done), epic progress `3/7` for epics. Row actions: move to
  lane (menu of the four other lanes), schedule (date input, clear), open on
  GitHub (`shell.open`), open project (when `areaProject` or the repo maps to
  a workspace project: open a tab there). Header: refresh (force), as-of
  stamp, New task, New epic. Writes are optimistic and roll back with a toast
  on failure.
- `src/panels/calendar/`: `model.ts` (week/month grids, today's plan,
  `dayTasks(date)`, activity merge), `CalendarPanel.tsx`, `sheets.tsx` (Day,
  Rhythm). Week view default, Month view toggle; prev / Today / next. A day
  cell shows: weekday + date, the area (override wins, muted when from the
  rhythm), the override note (one line), scheduled tasks (status dot + title,
  max 4 then "+N"), and an activity strip: one dot per project with prompts
  that day, tooltip with counts. Clicking a day opens the Day sheet: area
  picker (the Area options, plus "none"), note, the day's tasks with
  unschedule, and "Schedule a task" (picker over open tasks not Done, sorted
  by lane then title). A task row can also be dragged onto a day cell to set
  its date (pointer events, same as the sidebar resize handle). Rhythm sheet:
  seven rows of area + note. Every change goes through `schedule_write`.
- Sidebar: a one-line **Today** strip above the nav (hidden when the sidebar is
  collapsed): `Today · <area or "no plan"> · <n> task(s)`; click opens Calendar.
  Projects panel: the project that matches today's area gets a `today` chip
  and sorts first inside its group.
- Prefs: none new. State lives in `<appData>/board.json` and
  `<appData>/schedule.json`.

### Tests

- Rust: GraphQL response -> `BoardItem` mapping on a fixture; option-name
  resolution; `SCHEDULE.md` rendering on a fixed date; `activity_days`
  bucketing in local time; the `gh` runner is a function the tests replace, so
  no test calls GitHub.
- Front end: week/month grid maths across month and year boundaries; today's
  plan precedence (override > rhythm); `areaProject` matching.
- Driver: open Board and Calendar with the cached snapshot in a scratch
  `KANSEI_DATA_DIR`, screenshot both.

### As implemented (2026-11-01)

- `BoardSnapshot` also carries `areas: string[]`, the Area field's options in
  board order, read in the same GraphQL query as the items (the first page
  also fills the per-run field cache). The Day, Rhythm and New epic sheets
  offer them (a fixed copy of the 2026-11-01 list until the first fetch).
- Draft issues and items whose content is not visible are skipped (a
  `BoardItem` needs a repo and a number). A merged PR is `state: "closed"`.
  An item without a Status shows in Backlog when open and Done when closed.
- `board_fetch` failures do not throw: the result is the cached snapshot (or
  an empty one with `fetchedAt: ""`) with `error` set, and board.json is kept.
  Concurrent fetches are serialised, so a second caller finds the fresh cache.
- `board_set_field` takes `value: string | number | null`; an empty string
  clears too. Field and option names match case-insensitively. When a write
  with cached ids fails, the field list is fetched again and the write retried
  once if the ids moved. Issue creation passes values as `--title=<t>` so a
  title starting with `-` is not read as a flag. A failure after the issue
  exists says `created <url>, but <step> failed: ...`.
- gh is looked up on PATH, then `~/.local/bin/gh`, mise shims, /usr/local/bin,
  /usr/bin; children also get `GH_PROMPT_DISABLED=1` and are killed after 60 s.
- `schedule_write` returns the schedule as saved (areas trimmed, notes on one
  line, non-date override keys dropped). An override with `area: null` is a
  deliberate "no area" day; the Day sheet removes an override that repeats the
  rhythm (same area, no note) instead of saving it.
- SCHEDULE.md is also rendered after `board_set_field` and the create commands,
  and the front end asks for a render when the local date changes. The first
  workspace root is read from `<appData>/prefs.json` (`workspaceRoots`, same
  default as the front end: `~/Develop` when the key is missing, none under
  `KANSEI_DATA_DIR`); the file is
  only written when its text changes. The `Schedule: @SCHEDULE.md` paragraph
  is appended once per root, remembered in `<appData>/schedule-imports.json`
  (a removed line stays removed); a root without CLAUDE.md is skipped and
  retried later. Titles and notes have em and en dashes replaced by `-`.
- `activity_days` returns every day of the range (`projects: {}` when none),
  at most 400 days. Projects come from the last `workspace_scan` (a fresh scan
  of the prefs roots when there was none); the deepest project containing the
  cwd wins, matching either its scanned or its canonical path.
- Calendar extras: an "Unscheduled" list under the grid (Ready and In
  progress tasks without a date) whose rows drag onto days, a "Use weekly
  rhythm" button in the Day sheet, and the Board's "as of" stamp and gh notice.
  Month cells show tasks as lane-coloured dots (title in the tooltip).
- Dev driver: `t.board` (model atoms and helpers plus `refreshBoard`,
  `setItemField`, `createTask`, `createEpic`; these write to GitHub),
  `t.calendar` (model plus `loadSchedule`, `saveSchedule`), `t.ipc.board`,
  `t.ipc.schedule`. Replacing `t.ipc.board.setField` stubs board writes for UI
  checks.
- Front-end tests run with vitest (`pnpm test`): `src/panels/calendar/model.test.ts`,
  `src/panels/board/model.test.ts`, `src/app/shortcuts.test.ts`.

## Themes (added 2026-11-03)

A theme is a palette in the shape of an Omarchy `colors.toml`. It can come from
three sources: the built-in CSS (system, dark, light), the live Omarchy theme, or
a bundled preset. Palette themes set the tokens of `src/index.css` inline on
`<html>`, so the chrome and every open terminal retint live through
`themeTickAtom`; the built-in sources clear those inline values and behave as
before.

### Palette

```ts
// src/app/theme/palette.ts
export type Mode = "dark" | "light";
export type Palette = {
  mode: Mode;
  accent: string; selection: string; muted: string;
  background: string; dark_background: string; darker_background: string; lighter_background: string;
  foreground: string; dark_foreground: string; light_foreground: string; bright_foreground: string;
  red: string; yellow: string; orange: string; green: string; cyan: string; blue: string; magenta: string; brown: string;
  bright_red: string; bright_yellow: string; bright_green: string; bright_cyan: string; bright_blue: string; bright_magenta: string;
};
```

Every colour is `#rrggbb`. `parsePalette(raw: Record<string, string>): Palette | null`
accepts an Omarchy palette with the optional keys (`orange`, `brown`, the four
`bright_*`, `dark_background`, `darker_background`, `lighter_background`,
`dark_foreground`, `light_foreground`, `bright_foreground`, `selection`, `muted`)
missing and derives them: brights from the base colour mixed 25% towards the
foreground, backgrounds mixed 6%/12% towards black or 8% towards the foreground,
foregrounds mixed towards the background, `selection` = `mix(background, accent, 25%)`,
`muted` = `mix(background, foreground, 30%)`, `orange` = `mix(red, yellow, 50%)`,
`brown` = `mix(orange, background, 45%)`. `mode` defaults to `"dark"`. A palette
without `accent`, `background`, `foreground` or any of the six base colours is
rejected (null).

`paletteToTokens(p: Palette): Record<string, string>` maps the palette onto the
CSS tokens exactly as Omarchy's own Alacritty template does, so a terminal in
Kansei matches the user's Alacritty for the same theme:

| Token | Source |
| --- | --- |
| `--bg` | `background` |
| `--bg-raised` | `lighter_background` |
| `--bg-sunken` | `dark_background` |
| `--bg-hover` | `mix(lighter_background, foreground, 8%)` |
| `--fg` | `foreground` |
| `--fg-muted` | `dark_foreground` |
| `--border` | `muted` |
| `--accent` | `accent` |
| `--accent-fg` | `darker_background` |
| `--danger` / `--ok` / `--warn` | `red` / `green` / `yellow` |
| `--t-black` | `background` |
| `--t-red` .. `--t-magenta` | the base colours |
| `--t-cyan` | `cyan` |
| `--t-white` | `foreground` |
| `--t-bblack` | `muted` |
| `--t-bred` .. `--t-bmagenta` | the `bright_*` colours |
| `--t-bwhite` | `bright_foreground` |
| `--t-cursor` | `bright_foreground` |
| `--t-selection` | `selection` |

`mix(a, b, pct)` mixes two `#rrggbb` colours in sRGB (pct of `b`), rounded to
integers, and is the single helper every derivation uses.

### Prefs

`theme` stays a string: `"system" | "dark" | "light" | "omarchy" | "preset:<id>"`.
`sanitizePrefs` keeps `preset:<id>` only when `<id>` is a bundled preset,
otherwise falls back to `"system"`. New keys:

- `effects: boolean` (default `true`): apply a preset's effects (below).
- `claudeTheme: boolean` (default `true`): keep Claude Code in the tabs on the
  same palette (see "Claude Code theme").
- `claudeThemeRestore: string | null` (default `null`): the `theme` value
  `~/.claude/settings.json` had before Kansei set `custom:kansei`, restored when
  the user returns to a built-in source.

### Sources

- **system / dark / light**: unchanged behaviour; the inline tokens and effect
  attributes are removed from `<html>`.
- **omarchy**: the Rust command `theme_omarchy` returns the live theme or null:

  ```ts
  type OmarchyTheme = { name: string; palette: Record<string, string> }; // raw colors.toml strings
  theme.omarchy(): Promise<OmarchyTheme | null>
  theme.onOmarchy(cb: (t: OmarchyTheme | null) => void): Promise<UnlistenFn>   // event "theme:omarchy"
  ```

  `~/.local/state/omarchy/current/theme.name` is the name, `current/theme/colors.toml`
  the palette. `src-tauri/src/theme.rs` parses the flat TOML by hand (`key = "value"`
  lines, `#` comments, quoted strings only; other value types ignored) and a
  background thread stats both files every 2 s, emitting `theme:omarchy` whenever
  either mtime changes or the files appear or vanish. `omarchy theme set` swaps the
  directory atomically (`mv next-theme theme`), so a read never sees a half file.
  When Omarchy is not installed or the files are missing, the front end falls back
  to the built-in dark tokens and shows one toast ("Omarchy theme not found").
  No `theme-set` hook is installed; polling two stats is enough.

- **preset:<id>**: `src/app/theme/presets.ts` exports `PRESETS: Preset[]`:

  ```ts
  type Effects = { glow?: boolean; scanlines?: boolean; square?: boolean };
  type Preset = { id: string; name: string; tagline: string; palette: Palette; effects?: Effects };
  ```

  Seven ship: `night-city` (cyberpunk: hot pink accent, cyan and acid green on
  near-black violet; glow + scanlines), `grid` (Tron: cyan on black, square
  corners; glow + square), `phosphor` (Matrix green monochrome; scanlines),
  `replicant` (Blade Runner amber CRT; glow + scanlines), `mother` (Alien,
  Nostromo green-blue monochrome; square), `nerv` (Evangelion: orange accent,
  purple grounds, acid green ok; glow), `outrun` (synthwave: magenta accent,
  violet grounds, cyan; glow). All seven palettes are complete (no derivation)
  and the test `presets.test.ts` asserts, for every preset: all keys present and
  valid hex, WCAG contrast `foreground` on `background` of at least 7, `accent`
  on `background` at least 3, `dark_foreground` on `background` at least 3, and
  unique ids. Exact values live in the module; the contract fixes the names and
  moods.

### Effects

Static CSS only, no animation, nothing that touches the terminal canvas's
compositing (this machine's WebKitGTK + NVIDIA history). `src/app/theme/apply.ts`
sets `data-fx-glow`, `data-fx-scanlines`, `data-fx-square` on `<html>` when the
active preset asks for them and `prefs.effects` is on; `src/index.css` implements
them:

- glow: a soft `box-shadow` in the accent colour on the active tab indicator and
  the focused input ring, plus a `text-shadow` on the sidebar brand label.
- scanlines: a `pointer-events: none` `::after` overlay on the terminal area
  with a 3 px `repeating-linear-gradient`, 4% opacity, never on the sidebar.
- square: `--radius: 0`.

### Claude Code theme

Claude Code's TUI takes its accents from its own theme file, not from the
terminal palette, so a Kansei palette theme would otherwise leave the TUI on
Claude's default colours. When `prefs.claudeTheme` is on and the source is
omarchy or a preset, `apply.ts` renders `claudeThemeFromPalette(p)` (the same
keys and mixes as Omarchy's `claude.json.tpl`: `claude` = accent, `text` =
foreground, `inverseText` = background, `inactive` = `mix(foreground, background, 40%)`,
`subtle` = muted, `suggestion`/`planMode` = cyan, `permission` = blue,
`remember`/`warning`/`autoAccept` = yellow, `success` = green, `error` = red,
`merged` = magenta, `promptBorder` = accent, `bashBorder` = bright_yellow, `ide`
= bright_cyan, the `diff*` mixes 15/8/32% of green or red into the background,
the message backgrounds 6/10% of foreground into the background, `selectionBg` =
selection, `rate_limit_fill` = accent, `rate_limit_empty` = `mix(background, foreground, 20%)`,
`briefLabelYou` = yellow, `briefLabelClaude` = accent, the `*Shimmer` keys 35%
mixes with the foreground, `base` = mode) to `~/.claude/themes/kansei.json`
through `files.writeText`, and sets `theme: "custom:kansei"` in
`~/.claude/settings.json` (read, merge, write; other keys untouched). The
previous `theme` value is kept in `prefs.claudeThemeRestore` unless it already
was `custom:kansei`. Switching to a built-in source restores it when
settings.json still says `custom:kansei`, then clears the pref. Claude Code
watches `~/.claude/themes` and hot-reloads. The write happens at most once per
distinct rendered JSON (compare before writing). An instance only undoes what it
set: with `claudeTheme` off and no `claudeThemeRestore` of its own, it leaves
`settings.json` alone, so a dev build beside the packaged app cannot take down the
theme the packaged app installed (seen 2026-11-03).

### Export to Omarchy

A preset can become a desktop theme. Rust command:

```ts
theme.exportOmarchy(a: { slug: string; name: string; palette: Palette; apply: boolean }): Promise<string>  // the theme dir
```

Writes `~/.config/omarchy/themes/<slug>/colors.toml` (a `# <name>, exported from
Kansei <date>` comment, `mode`, then every palette key as `key = "#rrggbb"`, plus
`hyprland_active_border = "rgba(<accent>ee) rgba(<cyan>ee) 45deg"` and
`hyprland_inactive_border = "rgba(<muted>aa)"`), creates `backgrounds/` and, when
it is empty, copies the file `~/.local/state/omarchy/current/background` points
to into it, so the theme is complete. The slug is `kansei-<preset id>` and is
validated (`[a-z0-9-]+`). With `apply`, runs `omarchy theme set <slug>`
detached after writing. Returns the directory. Overwrites an earlier export of
the same slug (the user's own themes under `~/.config/omarchy/themes` are
unrestricted).

### Settings panel

The Appearance section becomes:

- Theme select: Match system, Dark, Light, Follow Omarchy (with the live theme
  name when known, "Omarchy theme not found" otherwise), then an "Presets"
  optgroup with the seven names.
- Under the select, a swatch strip for the active palette (background, raised,
  accent, foreground, then the eight base colours as 10 px squares) so the
  choice can be read without looking away from the panel.
- When a preset is active: its tagline, a "Visual effects" checkbox
  (`prefs.effects`), and two buttons "Export as Omarchy theme" and "Export and
  apply" that call `theme.exportOmarchy`, toasting the directory and, for a plain
  export, the `omarchy theme set kansei-<id>` command.
- "Theme Claude Code too" checkbox (`prefs.claudeTheme`), shown for omarchy and
  presets, with the hint that it writes `~/.claude/themes/kansei.json` and the
  `theme` setting.

### Module ownership

- `src-tauri/src/theme.rs`: `theme_omarchy`, `theme_export_omarchy`, the watcher
  (`theme::start(app)` from the setup hook), the flat TOML parser (`parse_flat_toml`)
  and `render_colors_toml`, all unit-tested on temp dirs.
- `src/app/theme/palette.ts`: types, `mix`, `parsePalette`, `paletteToTokens`,
  `claudeThemeFromPalette`, `contrast`. Pure, tested in `palette.test.ts`.
- `src/app/theme/presets.ts`: the seven presets, tested in `presets.test.ts`.
- `src/app/theme/apply.ts`: `startTheme()` called from `boot()` in `App.tsx`
  (replaces the `data-theme` effect there): subscribes to `prefsAtom` and the
  Omarchy event, applies tokens and effects, bumps `themeTickAtom`, syncs the
  Claude theme. `activeThemeAtom: { source, name, palette: Palette | null, effects: Effects }`
  for the Settings swatches. Dev driver: `t.theme.{activeThemeAtom, applyNow}`.
- `src/lib/ipc.ts`: `theme` namespace as above.

## Board configuration (added 2026-11-03)

The Board and Calendar panels work against any GitHub Project v2 the user
owns, not only the author's. Nothing about the project is compiled in: the
constants `OWNER`, `PROJECT_NUMBER`, `PROJECT_ID`, `HUB_REPO` and `BOARD_URL`
in `src-tauri/src/board.rs` and `HUB_REPO`, `BOARD_URL` in
`src/panels/board/model.ts` are removed.

### Prefs

```ts
board: {
  owner: string;          // GitHub user or organisation login
  projectNumber: number;  // the N in github.com/users/<owner>/projects/N
  hubRepo: string;        // "owner/name": where epics are created (Kind = Epic)
  projectId: string;      // resolved node id, PVT_...
  url: string;            // resolved project URL
  title: string;          // resolved project title
} | null                  // default null = not configured
```

`sanitizePrefs` keeps the object only when every field is a non-empty string
(`projectNumber` a positive integer) and `hubRepo` matches `^[\w.-]+/[\w.-]+$`;
otherwise `null`. The front end owns prefs.json; Rust reads the `board` key
per call like it reads `workspaceRoots`.

### Rust

- `BoardConfig { owner, project_number, hub_repo, project_id, url, title }`,
  `read_config(dir: &Path) -> Option<BoardConfig>` from `<appData>/prefs.json`.
- New command `board_configure { owner, projectNumber, hubRepo } -> BoardSetup`:

  ```ts
  type BoardSetup = {
    config: BoardConfig;                       // camelCase, same shape as the pref
    missingFields: string[];                   // required fields the project lacks
    missingOptions: Record<string, string[]>;  // field -> option names it lacks
  };
  ```

  It resolves the project through `gh api graphql`
  (`user(login: $o) { projectV2(number: $n) { id title url } }`, and when that
  returns null, `organization(login: $o)` the same way), then fetches the field
  list with the resolved id and checks the conventions the panels rely on:
  Status (single select; options Backlog, Ready, In progress, In review, Done),
  Kind (single select; Epic, Task), Area (single select, any options),
  Scheduled (date), Order (number). Started, Target, Done when and Outcome are
  optional and reported nowhere. A project that cannot be resolved is an `Err`
  with the gh message; missing fields are not an error, the front end shows
  them as a warning and still saves. The per-run field cache is cleared.
- Every board command reads the config first. `board_fetch` and `board_cached`
  without one return `{ fetchedAt: "", items: [], error: "Board not configured" }`;
  `board_set_field`, `board_create_task`, `board_create_epic` return
  `Err("Board not configured")`. `schedule_render` and the startup render still
  write `SCHEDULE.md` from the rhythm and overrides alone, with no task lines
  and no "Board:" link in the header line when there is no config.
- `board_create_epic` creates in `config.hub_repo`; `SCHEDULE.md`'s header uses
  `config.url`; the task lookups that used `OWNER`/`PROJECT_NUMBER` use the
  config. Tests build a `BoardConfig` fixture; no test depends on the author's
  ids.

### Front end

- `boardConfigAtom` (derived from `prefsAtom.board`) in `src/panels/board/model.ts`.
  Helpers that compared against `HUB_REPO` take `hubRepo: string | null` as a
  parameter (`areaOrRepo`, `itemProject`, the repo list in the task sheet, the
  epic sheet subtitle).
- `configureBoard(a: { owner; projectNumber; hubRepo })` in `actions.ts`: calls
  `board.configure`, saves the returned config into prefs, clears the snapshot,
  refreshes the board, returns the `BoardSetup` so the caller can toast missing
  fields ("The project has no Order field; ordering is disabled" style, one
  toast listing them all).
- Unconfigured state: BoardPanel shows a setup card instead of lanes: three
  inputs (owner, project number, hub repo), a Connect button, and one sentence
  on the required fields with a link to README "Board". CalendarPanel keeps
  working (rhythm, notes, activity dots) and shows one line "No board
  connected" where the scheduled tasks would be, linking to the Board panel.
  The sidebar Today strip drops the task count when there is no config. The
  10-minute auto refresh and the boot fetch are skipped without a config.
- Settings, This app: a Board section with the same three fields prefilled
  from the config, the resolved title as a link to `url`, Connect (or
  Reconnect) and Disconnect (sets `board: null`, clears the snapshot).
- Dev driver: `t.board.configureBoard`, `t.board.boardConfigAtom`.
- `src/lib/ipc.ts`: `board.configure(a) -> BoardSetup`, `BoardConfig` type.

### Docs

README: the Status bullet about the author's board becomes "connect your own
GitHub Project in Settings or the Board panel", and the Board section lists the
required fields and options above. CHANGELOG under Unreleased.

### As implemented (2026-11-03)

- `board_configure` validates before any gh call (owner: letters, digits,
  `-`, `_`, `.`; project number from 1; hub repo owner/name) and, besides
  clearing the field cache, removes `<appData>/board.json`: it may hold the
  previous project's items, which a failed first fetch would otherwise show.
  A field with the required name but another type counts as missing. When
  both lookups fail the error is their GitHub messages joined with `; `.
- The fixed copy of the 2026-11-01 Area options is gone (it was the author's
  list). Before the first fetch, and without a board, the Area pickers (Day,
  Rhythm, New epic) offer the names of the workspace projects instead.
- `refreshBoard` is a no-op without a config. The Calendar's "No board
  connected" line sits where the Unscheduled tray would be; the Day sheet
  shows the same line instead of its tasks and "Schedule a task". Both link
  to the Board panel. The Board panel, Calendar and Today strip ignore a
  cached snapshot while there is no config.
- SCHEDULE.md's header reads "from the <title> board and the weekly rhythm
  ... Board: <url>" with a config and "from the weekly rhythm ..." without.
- The form is `src/panels/board/BoardConnect.tsx`, shared by the setup card
  and Settings; its README link is the repository's README, "Board".
  Connecting toasts "Connected to <title>", then the `setupWarning` line
  ("The project has no Order field; ordering is disabled. Status lacks the
  option In review.") when something is missing.

## Tab status and context gauge (added 2026-11-04)

Every tab whose pty runs Claude Code shows what that session is doing and how
full its context window is, and a hidden tab that starts waiting for the user
raises a desktop notification. Task kansei#7.

### States

```ts
type TabActivity = {
  pid: number;                 // the tab's pty child pid (Tab.pid)
  sessionId: string;
  status: "busy" | "waiting" | "idle";
  /** Why it waits, when known. Hook events: "permission to use <tool>" or the
   *  notification's message. Poll: "permission prompt", "input needed", "sandbox
   *  request", "worker request", "dialog open". Both: "turn finished" for the
   *  idle-after-busy rule. */
  waitingFor: string | null;
  statusUpdatedAt: number;     // epoch ms
  context: { tokens: number; model: string | null } | null;   // null until the first assistant turn
};
```

Two sources drive a tab (changed 2026-12-14): Claude Code hook events for
the Claude tabs Kansei spawns, and the old poll for every tab that has not
delivered an event (an older Claude Code, the pref off, a tab with its own
`--settings`, `--bare`). The `tabs:activity` payload is the same for both.

**1. Hook events** (`src-tauri/src/hook_events.rs`, docs:
code.claude.com/docs/en/hooks). Kansei never edits `~/.claude/settings.json`.
At startup it writes into `<data>/hooks/` (so a dev instance with its own
`KANSEI_DATA_DIR` has its own):

- `relay.sh` (0700), a POSIX sh script. Without `KANSEI_EVENTS` naming a
  directory it exits at once. Otherwise it writes, with `umask 077`, the file
  `$KANSEI_EVENTS/.<ts>.<pid>.tmp` holding a line with `$KANSEI_TAB`, a line
  with `<ts>` (`date +%s%N`, whole seconds plus nine zeros where `%N` is not
  supported) and the hook's stdin JSON, then renames it to `<ts>.<pid>.ev`.
  Prints nothing (stdout and stderr to /dev/null), always exits 0, no network.
- `settings.json` (0600): only a `hooks` block. Each of `SessionStart`,
  `UserPromptSubmit`, `PermissionRequest`, `Notification`, `PostToolUse`,
  `PostToolUseFailure`, `Stop`, `StopFailure`, `Interrupt`, `SessionEnd`,
  `SubagentStop` gets one matcher-less entry `{ type: "command", command:
  "'<data>/hooks/relay.sh'", async: true, timeout: 10 }`. `async` means Claude
  Code starts the relay and goes on without waiting (stdin is still the
  payload). Hooks from several settings sources add up (user, project, local,
  plugins, `--settings`; the same handler in two files runs once), so the
  user's own hooks keep running.
- `events/` (0700), the spool, emptied at startup.

At spawn (`src/app/hooks.ts`, `hookArgs`, pure): when `prefs.hookEvents` is
on, the tab's command is the logical `claude`, `hook_events_info` returned a
settings path and the spawn args (after the resume rules) have no
`--settings <x>` or `--settings=<x>` of their own (before a `--`), the args
become `["--settings", <settings.json>, ...args]`, in front so a `--` or a
prompt never swallows it, and `pty_spawn` gets `hookEvents: true`. Every
spawn passes `tabKey` (the tab's key). Never written to `tabs.json`. Turning
the pref off applies to tabs spawned after the change.

The activity thread drains the spool every 250 ms: one `read_dir` of a
normally empty directory; each `*.ev` file is read (over 16 MB: dropped),
deleted, and parsed tolerantly (unknown events and fields ignored; a missing
tab key, timestamp or `hook_event_name`, or bad JSON, drops the file and is
logged once per run); `.tmp` files older than 60 s are removed. Events apply
in timestamp order per tab; an event older than the newest one applied is
skipped (the relays run in parallel). Fields read: `hook_event_name`,
`session_id`, `transcript_path`, `cwd`, `source`, `notification_type`,
`message`, `tool_name`, `agent_id`. The state machine (`step`, pure):

| event | state |
|---|---|
| `SessionStart` (`source` not `compact`) | idle |
| `UserPromptSubmit` | busy |
| `PermissionRequest` | waiting, `waitingFor` "permission to use <tool_name>" |
| `Notification` `permission_prompt` | waiting, `waitingFor` = `message` |
| `Notification` `elicitation_dialog`, `elicitation_url_dialog`, `agent_needs_input` | waiting, `waitingFor` = `message` |
| `Notification` `idle_prompt` | idle, only when busy (a missed Stop) |
| `PostToolUse`, `PostToolUseFailure`, `SubagentStop` | busy, only when waiting on a prompt from the same agent (`agent_id`, none = the main thread) |
| `Stop`, `StopFailure`, `Interrupt`, `SessionEnd` | idle |
| answer key while waiting (`pty_write`) | busy |

Every event sets the tab's session id from `session_id` (the resume feature
takes it from `tabs:activity`). No hook fires when a permission dialog is
answered (Claude Code runs PreToolUse, then the permission check, then the
tool, then PostToolUse), so the way back from waiting is the answer key:
`pty_write` to a pty with a tab key passes input of at most two bytes to the
state, and Enter (`\r`) at any prompt, or a single digit 1 to 9 at a
permission prompt (its options are numbered), makes it busy at once; the
tool result (PostToolUse) confirms it. Escape (deny) is left to the
`Interrupt` event. A long approved tool therefore shows busy, not waiting.

A tab is driven by events once it delivered one since its pty started (a
restart, a new pid for the same key, starts over on the poll) and knows its
session id; `hook_events_status` says which source drives each live pty.
Event-driven tabs are left out of the session-file match and of `claude
agents`. Their context: on each event the transcript (`transcript_path` when
it is `<~/.claude/projects>/*/<session>.jsonl`, else the guess and search
below) is re-read when its size changed, on every tick for the next 2 s.
`statusUpdatedAt` is the event's timestamp.

**2. The poll**, for the other tabs, in order of precedence:

- `~/.claude/sessions/<pid>.json` (internal format, read already by
  `sessions.rs`): `status` is `busy` or `idle`, with `statusUpdatedAt`
  (Claude Code 2.1.305 also writes `waiting` with `waitingFor` there, taken
  as is). The session pid is a descendant of the tab's pty child (the
  launcher execs `claude`, which forks workers), so the match walks
  `/proc/<pid>/stat` parents from the session pid upwards, at most 12 levels,
  until it reaches a tab pid. Polled every second: one `read_dir` plus one
  `metadata` per file, parsed only when the mtime changed. Event-driven tab
  pids are left out of the match.
- `claude agents --json --all` (the supported interface, see
  code.claude.com/docs/en/agent-view): `status` adds `waiting` and
  `waitingFor`. It costs a Node start, so it runs only while at least one
  matched session is `busy` and then every 4 s, with a 3 s timeout, `claude`
  from PATH (the `~/.local/bin/claude` launcher only when PATH has none: it
  fetches credentials on every start, which this call does not need). A
  `waiting` entry overrides the file's `busy` for that session. Any failure
  is logged once per minute through `watchdog::note` and ignored. Only polled
  tabs count as busy for it, so it never runs while every busy tab is
  event-driven.
- The idle-after-busy rule, front end (both sources): a session that goes
  from `busy` to `idle` becomes `waiting` with `waitingFor: "turn finished"`
  until the tab receives keyboard input or becomes the active tab while the
  window has focus; then it is `idle`. A tab that was never busy in this
  process is `idle`. For a hook-driven tab this is what `Stop` turns into.

Context: the transcript is `~/.claude/projects/<encoded cwd>/<sessionId>.jsonl`;
when the encoded dir guess misses, the file is found by name under
`~/.claude/projects/*/` once and cached per session. On each poll (a polled
tab) or event (a hook-driven tab, see above) where the transcript's size changed, the last 64 KB are read (growing to 256 KB and
1 MB when they hold no usage line, stopping once the window reaches back past
the previous size: one attachment or tool-result line can exceed 64 KB) and
the last non-sidechain, non-`<synthetic>` line with
`"type":"assistant"` and a `message.usage` gives
`tokens = input_tokens + cache_creation_input_tokens + cache_read_input_tokens`
(the statusline's documented `used_percentage` basis; output tokens excluded)
and `model = message.model`. No usage line in the tail: keep the previous value.

Window size is not recorded anywhere, so the front end uses
`prefs.contextWindow` (default 200000) and switches to 1000000 for a session
whose tokens ever exceed 200000 (proof of the extended window); the gauge
tooltip says which. The gauge is hidden while `context` is null.

### Rust (`src-tauri/src/activity.rs`)

- `activity::start(app)` from the setup hook: one thread that drains the hook
  spool every 250 ms and polls every second (only the tabs no event drives),
  merges both lists by pid and emits `tabs:activity` with `TabActivity[]`
  (camelCase) only when the array changed (status, waitingFor, tokens or
  membership). The tabs come from `pty::PtyState::live_tabs()` (pid and tab
  key of every live pty; no front-end registration).
- `hook_events.rs`: `HookEvents` (managed state, `setup()` installs the files
  and disables the hooks with a log line when that fails), `parse_event`,
  `drain_dir`, `step`, `step_input`, `answers`, `settings_json`, `pty_env`,
  `RELAY_SH`. Commands `hook_events_info` -> `{ settingsPath: string | null,
  spool: string | null }` and `hook_events_status` -> `{ tabKey, pid, source:
  "hooks" | "poll", events, lastEvent, lastEventAt, sessionId, status,
  waitingFor }[]` per live pty.
- `claude agents --json --all` parsing: `sessionId`, `pid`, `status`,
  `waitingFor` from each entry; `pid` matched the same way. Pure parse fn,
  tested on a fixture with interactive and background entries.
- `notify { title, body }` command: runs `omarchy-notification-send -u normal
  <title> <body>` when that binary exists, else `notify-send <title> <body>`,
  argv only, detached and reaped; `Ok(false)` when neither exists.
- Tests: parent-walk matching on a fake `/proc` layout (a `proc_root` parameter),
  usage extraction from a transcript tail (last assistant line wins, non-usage
  lines ignored, truncated first line tolerated), change detection, the
  agents JSON parse, and the merge of both lists. `hook_events.rs`: the parser
  and the state machine on payloads captured from Claude Code 2.1.347
  (SessionStart startup and resume, UserPromptSubmit, PermissionRequest,
  PostToolUse, Stop, SessionEnd; Notification in its documented shape),
  answer keys, the spool drain on a temp dir, the install (modes, emptied
  spool), the live state (sync, drain, restart, closed tab), and `relay.sh` run
  through `sh` with a fake payload: a no-op without `KANSEI_EVENTS` or with a
  missing directory, one private `.ev` file with it.

### Front end

- `Tab.pid: number | null` set from `pty_spawn` and `pty_list`.
- `src/app/activity.ts`: `activityAtom: Record<number /* pid */, TabActivity>`
  fed by `tabs:activity`, the idle-after-busy rule and the "seen" transitions
  (input from `terminals.ts`, activation from `activateTab` while
  `document.hasFocus()`). `tabActivity(tab)` selector. Notification: on a
  transition into `waiting` for a tab that is not active, or when the window is
  not focused, call `notify` with the tab title and the reason, when
  `prefs.notifyWaiting` is on. At most one notification per tab per transition.
- Tab rail: the status dot replaces the current dead and spawning dots as one
  element with four looks: busy = accent, filled; waiting = warn with a 1 px
  ring; idle = fg-muted; dead = danger; spawning = warn hollow. Title attribute
  carries the state and `waitingFor`. Below the title a 2 px context bar, width =
  tokens / window, colour ok below 70 %, warn to 90 %, danger above; tooltip
  "123k of 200k tokens (61 %), <model>". No animation (hidden workspaces get no
  frames on this machine).
- Settings, This app, Terminal: "Context window" number input (prefs.contextWindow,
  50k to 2M), a "Notify when a hidden tab needs you" switch (prefs.notifyWaiting,
  default on) and a "Tab status from Claude Code hooks" switch (prefs.hookEvents,
  default on, non-booleans read as the default).
- Sessions panel: the LIVE badge shows the status word too.
- Dev driver: `t.activity.{activityAtom, tabActivity}`; `t.hooks.sources()`
  lists each tab's `key, title, pid, source` ("hooks", "poll", or null without
  a live pty), `events, lastEvent, lastEventAt, status, waitingFor` and
  `hooked` (its last spawn's args carry `--settings`); `t.hooks.{status, info,
  hookArgs, hasSettingsFlag}`.
- `src/lib/ipc.ts`: `activity.onChange(cb)`, `activity.notify(a)`, `TabActivity`.

### Docs

README: a "Tab status" paragraph under Run (or a short new section before
Themes) and CHANGELOG under Unreleased. Prefs doc comment in prefs.ts.

## Release pipeline (added 2026-11-04)

Task kansei#8. A `v*` tag produces a GitHub release with Linux artifacts; a
manual run produces the same artifacts without a release, so the workflow can
be verified without tagging.

### Workflow `.github/workflows/release.yml`

Triggers: `push.tags: ["v*"]`, `workflow_dispatch` (input `dry_run`,
boolean, default true: build and attach the files to the run as artifacts, no
release), and `pull_request` filtered to `paths: [.github/workflows/release.yml, packaging/**, src-tauri/tauri.conf.json]`, always a dry run, so a change to the pipeline proves itself on its own PR. Actions pinned to the same SHAs as `ci.yml`.

Jobs:

1. `check-version`: the tag `vX.Y.Z` must equal `version` in
   `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and `package.json`;
   fails with a message naming the mismatch. Skipped on a dry run.
2. `create-release` (tag runs only): a draft release named `Kansei vX.Y.Z` with
   generated notes, as in MineUI's workflow, output `release_id`.
3. `bundles` (ubuntu-latest): pnpm, Rust stable, the Tauri Linux deps
   (`libwebkit2gtk-4.1-dev build-essential libssl-dev librsvg2-dev libxdo-dev
   libayatana-appindicator3-dev patchelf`), then `tauri-apps/tauri-action`
   with `releaseId` on a tag (uploads the `.deb`, `.rpm` and `.AppImage`), or
   `pnpm tauri build` plus `actions/upload-artifact` on a dry run.
4. `arch` (container `archlinux:latest`): `pacman -Syu --noconfirm base-devel
   git nodejs pnpm rust webkit2gtk-4.1 gtk3 libsoup3` (and whatever the
   PKGBUILD lists), a non-root `builder` user (makepkg refuses root), then in
   `packaging/arch`: `KANSEI_SOURCE=file://$GITHUB_WORKSPACE makepkg -f` and
   `--nodeps` is not used (deps are installed). `git config --global
   --add safe.directory '*'` first. The `.pkg.tar.zst` is uploaded to the
   release with `gh release upload` (tag) or as an artifact (dry run).
   `pkgver()` already derives the version from `git describe --tags`, so the
   checkout needs `fetch-depth: 0`.
5. `publish` (tag runs, needs the two builds): flips the draft to published.
   Pre-release when the tag contains a hyphen (`v0.2.0-rc1`).

`permissions: contents: write` only on the jobs that upload.

### Repo conventions

- Version lives in `src-tauri/tauri.conf.json`, mirrored in `Cargo.toml` and
  `package.json`; bump all three in one commit "Version X.Y.Z" through a PR,
  then tag the merge commit `vX.Y.Z` (annotated) and push the tag. The
  CHANGELOG moves `[Unreleased]` to `[X.Y.Z] - date` in the same PR.
- The PKGBUILD stays the local-build file; the release job only runs it.

### Docs

README: a "Releases" paragraph under Install (AppImage, deb, rpm and the Arch
package on the Releases page; the AppImage needs `chmod +x`), and a "Cutting a
release" paragraph under Development. CHANGELOG under Unreleased.

### As implemented

- Dry run means `github.event_name != 'push'`: a pushed `v*` tag is the only
  release run. The `workflow_dispatch` input `dry_run` exists as specified,
  but a manual run is always a dry run whatever it is set to (there is no
  tag to release); a release is re-cut by pushing the tag again.
- Pins: checkout, pnpm, setup-node, rust-toolchain and rust-cache use the
  `ci.yml` SHAs. `ci.yml` has no github-script, tauri-action or
  upload-artifact, so github-script (v9.0.0) and tauri-action (v1) use
  MineUI's release pins, and upload-artifact is pinned to v7.0.2.
- `bundles` installs the `ci.yml` apt list plus `patchelf` and `file` for the
  AppImage. Dry runs upload three artifacts: `kansei-appimage`, `kansei-deb`,
  `kansei-rpm`.
- `arch` installs the PKGBUILD's depends and makedepends (`rust` provides
  `cargo`) plus `base-devel git sudo`, and `github-cli` for `gh release
  upload`. pacman runs before checkout, because `actions/checkout` without
  git in the container fetches a tarball with no `.git`.
  `safe.directory '*'` is set with `--system` (not `--global`) so it covers
  both root and the `builder` user. The PR or tag checkout is a detached
  HEAD, which makepkg's mirror clone of `file://$GITHUB_WORKSPACE` cannot
  follow, so the job runs `git checkout -B release-build` first. makepkg runs
  as `sudo -u builder -H` with `--noconfirm`. The dry-run artifact is
  `kansei-arch`.
- `bundles` and `arch` need `create-release` and run when it succeeded or
  was skipped (dry run). Concurrency cancels in-progress PR runs only.

## Command palette (added 2026-11-04)

Ctrl+Shift+P opens a fuzzy command palette over the terminal column through the
overlay host (Esc and a backdrop click close it as for any overlay; the same
shortcut toggles it). Ctrl+K stays with the shell. Task kansei#9.

### Commands

```ts
type Command = {
  id: string;                       // stable: "tab:<key>", "panel:<id>", "project:<path>", ...
  group: "Tabs" | "Panels" | "Projects" | "Sessions" | "Board" | "Themes";
  title: string;                    // what is matched and shown
  hint?: string;                    // muted, right of the title: path, time, lane
  keywords?: string[];              // extra match terms, not shown
  disabled?: string;                // shown greyed with this reason, not runnable
  run: () => void | Promise<void>;
};
```

Builders in `src/app/palette/commands.ts`, one pure function per group taking
the atoms' values as arguments (so tests feed fixtures):

- Tabs: "Switch to <title>" per tab (hint: cwd tildified; the active tab is
  listed last), then New tab, New shell tab, Close tab, Restart tab, Rename tab
  (rename puts the rail item into edit mode via the existing `renameTab` flow).
- Panels: "Open <label>" per `PANELS` entry (hint: its shortcut from
  `panelShortcut`), Toggle sidebar.
- Projects: every project and subproject in `treeAtom` (not roots or groups):
  "Open <name>" runs `claude` in that folder in a new tab (hint: path relative to
  its root); "Open <name> with related" when the registry lists related paths
  (uses the existing Open with... action).
- Sessions: the 40 most recent from `sessions.list()` (fetched when the palette
  opens if the Sessions panel has not loaded them; cached for the open palette):
  "Resume <title>" (hint: project basename and relative time); `disabled:
  "Already running"` when live.
- Board (only with a board connected and a snapshot): for tasks in Ready,
  "Start <title>" (Status -> In progress); for tasks In progress, "Review
  <title>" (-> In review) and "Finish <title>" (-> Done); for In review,
  "Finish <title>". Hint: repo#number. Plus "Refresh board".
- Themes: "Theme: <name>" for Match system, Dark, Light, Follow Omarchy and
  every preset (the active one gets `hint: "active"`), "Toggle visual effects",
  "Toggle Claude Code theme".

### Matching and order

`src/app/palette/fuzzy.ts`: `score(query, text): number | null` is a
case-insensitive subsequence match over `title` then each keyword, taking the
best. Score = 100 for an exact prefix, otherwise per matched character: +3 at a
word start, +2 adjacent to the previous match, +1 elsewhere, minus the length of each gap (a
run of skipped characters) capped at 2;
null when a query character is missing. Results sort by score desc, then group
order (Tabs, Panels, Projects, Sessions, Board, Themes), then title. At most 40
rows. The empty query lists recent commands first (ids in `prefs.paletteRecent`,
newest first, at most 8, saved when a command runs), then the groups in order
with Tabs and Panels complete and the other groups cut to 6 each.

### UI

`src/app/palette/Palette.tsx`: a 560 px wide sheet, top aligned 10 % down, max
height 60 %. One text input (autofocus, placeholder "Type a command"), the
result list with the group label on the right in muted text and the hint after
the title, the selected row highlighted with the accent. Up/Down move, Enter
runs the selected row and closes, click runs, Esc closes. Disabled rows are
skipped by the keys and show their reason. `openPalette()` / `closePalette()`
in `src/app/palette/index.ts` set the overlay; the shortcut action `palette`
(Ctrl+Shift+P, code KeyP) is added to `src/app/shortcuts.ts` and `keyboard.ts`.
Dev driver: `t.palette.{openPalette, closePalette, buildCommands, score}`.

### Tests

`fuzzy.test.ts`: prefix beats scattered, word starts beat mid-word, missing
character is null, ordering of a known set. `commands.test.ts`: each builder
against fixtures (tabs, panels, a small tree with a related entry, sessions
with one live, a board snapshot with items in each lane, theme prefs), ids
stable, disabled reasons, recent ordering and the 8-item cap.

### Docs

README Keyboard section and a "Command palette" line under Panels or Run;
CONTRACT "Keyboard" gets the shortcut; CHANGELOG under Unreleased; prefs.ts doc
comment for `paletteRecent`.

### As implemented (2026-11-04)

- A gap is a run of skipped characters between two matched characters and
  costs its length capped at 2 (changed 2026-11-04 from the uncapped length,
  which let long session titles outscore short commands). The best placement is found by a small DP, so a later word start
  can beat an earlier mid-word hit. Word starts include camelCase humps.
- The 40-row cap applies to a typed query; the empty query lists recent (at
  most 8), Tabs and Panels complete and the other groups at 6 each, uncapped,
  and a recent command is not repeated in its group.
- Keywords: tabs carry their title, panels their label, projects their name
  and relative path, sessions their project label, board tasks their title and
  `owner/repo#n`, themes their name; so typing the start of a name is a prefix
  match (100) even after "Open " or "Theme: ".
- Tabs: New tab is the folder picker (Ctrl+Shift+T); New shell tab opens a
  login shell in the active tab's folder (home without one). Close, Restart
  and Rename act on the active tab and are disabled ("No tab open"); Restart
  only for a dead tab ("Still running"). Rename sets `renameRequestAtom`
  (`requestRename` in `src/app/tabs.ts`) and the rail item enters the same
  edit mode as a double click.
- Projects: Open runs `claude` (not `newTabCommand`) titled with the project
  name; Open with related calls `openWithSheet` (`src/panels/projects/openWith.tsx`,
  shared with the panel's Open with...).
- Sessions: the Sessions panel publishes its list in `sessionsListAtom`
  (`src/panels/sessions/model.ts`) while mounted and clears it on unmount; the
  palette uses it, else fetches `sessions.list()` once per open.
- Board hints use the short repo (`aibou#4`); lane moves call
  `setItemField(itemId, "status", ...)`; Refresh board forces a fetch.
- Themes: the toggles hint "on" / "off"; theme changes go through `savePrefs`.
- Ctrl+Shift+P while another overlay is open toasts "Close the open sheet
  first" (as `openSheet`). Closing without running a command (Esc, backdrop)
  focuses the active terminal again.
- Dev driver: `t.palette.buildCommands()` returns the live commands (no
  arguments), plus `rank(commands, query, recent)`.

## Session search (added 2026-11-04)

Full text search across every transcript, with jump to resume. Task kansei#10.
The corpus is large (4.8 GB over 477 files on the author's machine, 129 of them
over 5 MB) and most of it is noise for search (thinking blocks, tool payloads,
`api-request-blob`, `attachment` lines), so the search runs over an extracted
text index, not the raw files.

### Index (`src-tauri/src/search.rs`)

- Location: `<appData>/search/<sessionId>.txt`, one record per line:
  `<ts ms>\t<role u|a>\t<text>` with tabs and newlines in the text replaced by
  spaces and the text cut at 4000 characters. Plus `<appData>/search/index.json`:
  `{ version: 1, files: { "<transcript path>": { size, mtimeMs, sessionId, project } } }`.
- What is extracted, per transcript line: `type == "user"` with
  `message.content` a string, or its `text` parts; `type == "assistant"` with
  the `text` parts of `message.content` only (no `thinking`, no `tool_use`).
  Lines of any other type are skipped without parsing beyond the type prefix
  (check the raw line starts with `{"type":"user"` or `{"type":"assistant"`
  before `serde_json`). `isMeta` or `isSidechain` lines are skipped. Subagent
  transcripts in subdirectories are indexed too and attributed to the session
  dir they live under.
- `search_index_refresh() -> IndexStatus { files, indexed, skipped, bytes, tookMs }`:
  walks `~/.claude/projects/*/` (and one level of subdirs) for `*.jsonl`,
  re-extracts a file when its size or mtime differs from index.json, removes
  index entries whose transcript is gone, writes index.json atomically. Runs on
  a blocking thread; the first run over the author's corpus must stay under a
  minute (measure and report). Started automatically when the Sessions panel
  search field receives a query longer than 2 characters and the index is
  older than 60 s, and by the Refresh button.
- `search_sessions(query, limit) -> SearchHit[]`:

  ```ts
  type SearchHit = {
    sessionId: string; project: string | null; title: string;   // title from sessions_list data
    ts: number; role: "user" | "assistant";
    snippet: string;            // 160 chars around the first match, match marked with \u0001 and \u0002
    hits: number;               // matches in this session
    transcriptPath: string;
  };
  ```

  Case-insensitive substring search over the record text; terms separated by
  spaces must all occur in the record (AND); a term in double quotes is matched
  literally with its spaces. Files are scanned on `std::thread::available_parallelism`
  threads. One hit per session (the latest matching record), sessions ordered
  by latest hit; `limit` default 50. Returns within 300 ms on the author's index.
- Tests: extraction from fixture lines (user string, user parts, assistant
  text vs thinking vs tool_use, attachment skipped, isSidechain skipped),
  incremental refresh (unchanged file untouched, grown file re-extracted,
  deleted file dropped), snippet marking, AND and quoted terms, ordering.

### Front end

- Sessions panel: the existing search box searches titles as today for one or
  two characters; from three characters on it also queries `search_sessions`
  (debounced 250 ms) and shows a "Transcripts" section under the title matches:
  one row per session with the title, project label, relative time of the hit,
  the snippet with the match highlighted in the accent colour, and the hit
  count. Enter or click on a row resumes that session into a tab (same action
  as Resume; "Already running, open in tab X" when live). A small status line
  shows "Index: N sessions, as of <relative time>" with a Refresh button, and
  "Indexing..." while a refresh runs.
- Command palette: when the query has three characters or more and the palette
  shows fewer than 5 rows, a last group "Transcripts" with up to 5
  `search_sessions` hits ("Resume <title>", hint = snippet start) appears after
  the others (debounced, cancelled when the query changes).
- `src/lib/ipc.ts`: `search.refresh()`, `search.query(a)`, `SearchHit`, `IndexStatus`.
- Dev driver: `t.search.{query, refresh}`.

### Docs

README Sessions/Panels line, CHANGELOG under Unreleased.

### As implemented (2026-11-04)

- Prefix check: in real transcripts only the noise lines start with
  `{"type":"`; user, assistant, attachment and system lines start with
  `{"parentUuid":` and an assistant line's `type` comes after its `message`.
  So a line starting with `{"type":"` that is not user or assistant is
  dropped unparsed, and every other line goes through a serde field visitor
  that aborts as soon as the line cannot yield text (another `type`,
  `isMeta`, a sidechain line, a `message` without `text` parts, which also
  skips the large `toolUseResult` after it). Whitespace runs are collapsed to
  one space, not just tabs and newlines replaced.
- Subagent transcripts live at `<project>/<sessionId>/subagents/agent-*.jsonl`
  (two levels down), so `<project>/<uuid>/` is walked two levels deep, and
  only when `<project>/<uuid>.jsonl` exists (a deleted session's subagent
  files drop out of the index). Every line of a subagent transcript has
  `isSidechain: true`, so the sidechain skip applies to main transcripts
  only; `isMeta` lines are skipped everywhere.
- A session's records (main and subagent transcripts) share
  `<sessionId>.txt`, sorted by time, so a change to any of its transcripts
  re-extracts all of them. Records without a timestamp take the previous
  record's. The index dir is 0700, its files 0600; stray `.txt` files of
  sessions no longer indexed are removed. One refresh runs at a time.
- `IndexStatus` also carries `sessions` (record files) and `bytes` is the
  index size on disk; `indexed` counts transcripts read by this run. The
  panel keeps the last status and its time in `indexStatusAtom`
  (`src/panels/sessions/search.ts`), so "as of" and the 60 s age are per app
  run (the first 3+ character query after a start refreshes).
- Snippet: every term match inside the 160 characters is marked, not only
  the first; the window is centred on the first match. A hit's title and
  project come from `sessions_list` data, falling back to "(no prompt
  recorded)" and the decoded project dir; `transcriptPath` is the main
  transcript.
- The panel filters hits by its project filter. Enter or a click on a hit
  of a running session toasts "Already running, open in tab X" and switches
  to that tab when it is ours. No spinner on the index Refresh button (no CSS
  animation); the line reads "Indexing..." instead.
- Palette: transcript rows are not ranked (appended after the ranked rows),
  disabled "Already running" for live sessions, hint = the snippet start
  (60 characters) without marks, and running one does not enter
  `paletteRecent`.
- Measured on the author's corpus (478 transcripts, 4.8 GB): first refresh
  1.3 s in a release build (7.2 s debug), index 4.4 MB; an incremental
  refresh 0.1 s; queries 2 ms in the release build, about 30 ms through IPC
  in the debug app (sessions_list data included).

## Usage (added 2026-11-04)

Tokens per day, project and model from the transcripts, shown in the Calendar
beside the activity dots. Tokens only, no prices. Task kansei#11.

### Index (`src-tauri/src/usage.rs`)

- Same walk and change detection as the search index (share the transcript
  walker and the `{ size, mtimeMs }` manifest logic with `search.rs`; one
  helper module, no duplicated walking code). Location `<appData>/usage/`:
  `index.json` manifest plus `<sessionId>.json` holding that session's turns
  aggregated per local day and model:

  ```ts
  type UsageBucket = { turns: number; input: number; cacheCreate: number; cacheRead: number; output: number };
  // <sessionId>.json
  { project: string | null; days: Record<Ymd, Record<model, UsageBucket>> }
  ```

- Extraction: `type == "assistant"` lines with `message.usage`; one turn per
  `message.id` (streamed duplicates of the same id: the last line wins, so
  collect per id while reading, then aggregate). `input_tokens`,
  `cache_creation_input_tokens`, `cache_read_input_tokens`, `output_tokens`;
  missing fields count 0. Day = local date of `timestamp` (reuse the local date
  helpers in `board/dates.rs`). Subagent transcripts count towards their parent session.
  Lines without `message.model` go under model `"unknown"`.
- `usage_refresh() -> IndexStatus` (same shape as the search one) and
  `usage_days(from, to) -> UsageDay[]`:

  ```ts
  type UsageDay = {
    date: Ymd;
    total: UsageBucket;
    projects: Record<string, UsageBucket>;   // project path (or "" when unknown)
    models: Record<string, UsageBucket>;
  };
  ```

  Only days with at least one turn are returned, ascending. The project is the
  session's project as `sessions_list` resolves it.
- Derived, front end: context share `cacheRead / (input + cacheCreate + cacheRead)`
  as a percentage ("cache hit share"), and `k`/`M` formatting (1.2M, 86k).
- Tests: extraction and id dedupe from fixture lines, day bucketing across a
  local midnight, aggregation per project and model, manifest skip of an
  unchanged file.

### Front end

- `src/panels/calendar/usage.ts`: `usageDaysAtom`, `loadUsage(from, to)`
  (debounced with the activity load: same range, refreshed together and on the
  same interval), pure helpers `sumBuckets`, `cacheShare`, `formatTokens`,
  `topProjects(day, n)`. Tested.
- Calendar panel: under the selected day's plan a "Usage" block: one line
  "1.2M in · 86k out · 94 % cache · 41 turns", then up to five project rows
  (basename, tokens in, share bar as a thin accent bar scaled to the day's max)
  and a "models" line (model names with their turn counts). The visible week or
  month gets a 14-day strip of bars (total input per day, scaled to the range
  max, today marked) next to the activity dots, with a title per bar. Nothing
  renders for a day with no usage. A Refresh action in the block header runs
  `usage_refresh` and reloads.
- Today strip: appends the day's input total ("· 1.2M tok") when it is above 0.
- Dev driver: `t.usage.{usageDaysAtom, loadUsage, formatTokens}`.
- `src/lib/ipc.ts`: `usage.refresh()`, `usage.days(from, to)`, the types above.

### Docs

README Calendar section (a Usage paragraph), CHANGELOG under Unreleased, the
Persistence list in CONTRACT gets `<appData>/usage/`.

### As implemented (2026-11-04)

- `src-tauri/src/transcripts.rs` holds what both indexes share: discovery
  (`discover`, the two-level subagent walk), `parse_iso_ms`, a streaming
  `for_each_line`, the `index.json` manifest, `IndexStatus`, `par_map` and
  `refresh_index(kind, ...)`, which runs the change detection, the parallel
  per-session rebuild, the atomic manifest write and the stray-file sweep;
  each index supplies only how a session's file is built (`IndexKind`: version,
  extension, name, its own refresh lock). Search behaviour is unchanged.
  Symlinked transcripts are not followed (as before for search), so a forked
  session whose `subagents/` links into another session's counts each turn
  once, under the session that owns the file.
- A turn is the last line of its `message.id` across all of a session's
  transcripts; lines without an id are each a turn. A turn without a
  timestamp takes the previous line's; one before any timestamp is dropped.
  Turns of model `<synthetic>` (Claude Code's placeholder messages, all
  zeros, no API call) are not counted. The same session id under two project
  dirs (a renamed project) is one session. Lines starting with `{"type":"`
  that are not assistant lines are dropped unparsed; otherwise a field
  visitor stops at a non-assistant `type` or a `message` without `usage`.
- The session's project is resolved at refresh time from `sessions_list`
  data (falling back to the decoded project dir) and stored in its file, so it
  changes when the session's transcripts do. Days are local days at refresh
  time (`board::local_day_of_ms`). `usage_days` takes at most 400 days
  (`MAX_ACTIVITY_DAYS`, same rule as `activity_days`) and reads every session
  file (about 160 KB in all on the author's machine).
- "Tokens in" everywhere in the UI (the day line, project rows and their
  bars, the strip, the Today strip) is `input + cacheCreate + cacheRead`,
  so the cache share is a share of it. `formatTokens` uses one decimal under
  10 and whole numbers above ("1.2k", "86k", "1.2M", "86M", "1.2B").
- `loadUsage(from, to, debounceMs = 250)` runs `usage_refresh` then
  `usage_days`, one load at a time; calls inside the debounce collapse into
  the last and all callers get its `{ status, days }`. Results merge into
  `usageDaysAtom` (a `Map` by date; the loaded range is replaced, other days
  kept), so the Today strip keeps today while the Calendar shows another
  month. The Calendar loads `usageRange(from, to, today)`: its visible range
  widened to the strip's first day. `usageStatusAtom` keeps the last
  `IndexStatus`.
- The 14-day strip ends today when the visible range contains today, else on
  the range's last day; it sits under the grid and is hidden when its 14 days
  have no usage. Clicking a bar picks that day. The "selected day" is the last
  day opened (a click on a cell, which still opens the Day sheet) or picked on
  the strip, else today; the Today button resets it. The Usage block sits
  under the strip, above Unscheduled, titled `Usage · today` or
  `Usage · <Mon 3 Nov>`; its Refresh button runs an undebounced load (no
  spinner). Usage errors toast once ("Could not read Claude usage") and never
  block the activity dots.
- The Today strip has its own source: three seconds after boot, then on the
  Calendar's one-minute clock, today's usage is loaded when no load covering
  today finished in the last five minutes (`usageIsStale`), so it stays
  current with the Calendar closed.
- Dev driver: `t.usage.{usageDaysAtom, usageStatusAtom, loadUsage, formatTokens}`.
- Measured on the author's corpus (479 transcripts, 4.8 GB, 63 sessions with
  turns): first refresh 0.87 s in a release build, 2.4 s in a debug test
  build and 1.6 s in the debug app (warm page cache); index 164 KB; an
  incremental refresh 1 to 75 ms; `usage_days` over 14 days 3 ms.
- Since 2026-12-14 the index also keeps the subagents' part of every day and
  model and the Models block replaces the day's "models:" line; see "Model
  breakdown".

## Split terminal (added 2026-11-04)

Two tabs side by side: watch one agent while prompting another. Task kansei#12.

### Model (`src/app/split.ts`, pure helpers tested in `split.test.ts`)

```ts
type Split = { right: string | null; ratio: number };   // right = tab key on the right pane, ratio = left width share 0.3..0.7
export const splitAtom = atom<Split>({ right: null, ratio: 0.5 });
```

- The left pane always shows the active tab (`activeKeyAtom`), as the whole area
  does today. The right pane shows `split.right` when set; the two are never the
  same tab: activating the right tab makes it the active (left) tab and the
  previous active tab moves to the right (`swapIntoLeft`), so the user sees the
  same two terminals with focus on the one they picked. Activating a third tab
  replaces the left pane only.
- Closing or losing the right tab (`closeTab`, pty death does not unsplit)
  clears `right`. Closing the left tab activates another as today and keeps the
  right pane.
- Persistence: tabs.json gains `split: { right: <index into tabs> | null, ratio }`
  written with the tabs and restored with them (index, because keys are new
  after a restart; out of range or equal to the active index = no split).
- Commands: `splitWith(key)`, `unsplit()`, `toggleSplit()` (split with the next
  tab in rail order when unsplit, else unsplit), `setRatio(r)` clamped.

### UI

- `TerminalArea`: when `right` is set, two pane containers in a row with a 6 px
  divider (`cursor: col-resize`, pointer events, `setRatio` while dragging,
  double click resets 0.5). Each `TerminalView` mounts into the pane that shows
  it; `attachTerminal` already moves a terminal's host between containers, and
  the per-container `ResizeObserver` fits it. Tabs in neither pane stay
  `display: none`. A thin accent top border on the focused pane (the one that
  last received a mouse down or keyboard focus); clicking a pane focuses its
  terminal and, for the right pane, does not change the active tab.
- Tab rail: the right pane's tab shows a small Columns icon (lucide
  `Columns2`) before its title; right click on any tab opens a small menu with
  "Open on the right" (or "Close the right pane" when it is the right tab),
  "Rename", "Close". Dragging a tab (HTML5 drag from the rail item) over the
  terminal area shows a right-half drop zone; dropping there splits with it.
- Keyboard: Ctrl+Shift+\ toggles the split (shortcut action `toggleSplit`,
  code Backslash). Ctrl+PageUp/PageDown keep cycling the active (left) tab.
- Palette: "Split with <tab>" per tab except the active one, "Close the right
  pane" when split.
- Dev driver: `t.split.{splitAtom, splitWith, unsplit, toggleSplit, setRatio}`.

### Tests

`split.test.ts`: swapIntoLeft, replace-left on a third tab, unsplit on closing
the right tab, keep on closing the left, ratio clamp, tabs.json round trip of
the index form (restore with a missing or equal index yields no split).

### Docs

README Run section (a Split paragraph) and Keyboard; CONTRACT "Keyboard" and
"Persistence" lines; CHANGELOG under Unreleased.

### As implemented (2026-11-04)

- Panes: no separate pane containers. Every `TerminalView` stays where it is
  (one absolutely positioned box per tab, as unsplit) and the split only
  changes its inline box: the left pane `left: 0; width: calc(ratio - 3px)`,
  the right `left: calc(ratio + 3px); right: 0`, the divider between them,
  everything else `display: none`. Same result as two containers, but a swap
  or a split never remounts a view or moves an xterm host (no WebGL canvas
  re-parenting), and the per-view `ResizeObserver` refits on every ratio
  change. Unsplit, the view's style is exactly `{ display: block }` as before.
- Activation: every change of the active tab in `tabs.ts` (`activateTab`,
  `openTab`, `cycleTab`) goes through `setActiveKey` in `split.ts`, which
  applies `swapIntoLeft`. `closeTab` on the active tab picks the next tab with
  `nextActiveAfterClose` (as before, but skipping the right tab; when only the
  right tab is left it becomes active and the split ends). `effectiveRight`
  (an existing tab that is not active) is what the UI, the palette and
  tabs.json use, so a stale `right` never shows.
- `splitWith(activeKey)` ("Open on the right" on the active tab) moves the
  active tab to the right and activates the current right tab or else the next
  tab in rail order; with one tab it does nothing (the menu item is disabled).
  `toggleSplit()` with one tab toasts "Open a second tab to split".
- Focus: `focusedPaneAtom` ("left" | "right") is set by a capture-phase mouse
  down or focus inside a pane; the focused pane gets a 2 px accent top border
  (the other a transparent one, so both panes keep the same height). Activity
  (`activity.ts`) treats the right tab as in view while its pane has focus and
  the window has focus, and focusing it marks it seen. When the right pane
  closes while focused, focus returns to the active terminal.
- Divider: pointer down attaches window `pointermove` / `pointerup` listeners
  (pointer capture is tried too), each move calls `setRatio`; drawn as a 1 px
  line (accent on hover) in a 6 px hit area.
- Drag: the rail item is `draggable` (not while renaming) and sets
  `draggedTabAtom`; the terminal area shows the half-width drop zone while a
  rail tab is over it (highlighted and accepting over the right half only).
  On Linux wry's file-drop handler only claims drops with file URIs, so these
  in-page drags reach the webview.
- Rename from the context menu sets `renameRequestAtom` without activating the
  tab (the palette's Rename tab still activates first).
- `fitTerminal` now returns early when the xterm host has no size: WebKitGTK's
  FitAddon proposed 11x5 inside a `display: none` container, which resized
  every hidden tab's pty to 11x5 (pre-existing; more visible with the split
  hiding and showing panes).
- Dev driver: also `t.split.rightKey()` and `t.split.focusedPaneAtom`.

## Project accents (added 2026-11-04)

A stable colour per workspace project that tints the tab, the terminal column
and the sidebar header, so the window always says which repo the active tab is
in. Task kansei#13.

### Model (`src/app/accents.ts`, tested in `accents.test.ts`)

```ts
type AccentName = "red" | "yellow" | "green" | "cyan" | "blue" | "magenta";
export const ACCENT_NAMES: AccentName[];                 // in that order
export function accentFor(path: string, registry: Registry): AccentName;   // override or hash
export function accentVar(name: AccentName): string;    // "var(--t-<name>)"
export function tabProject(cwd: string, tree: WorkspaceNode[] | null): { path: string; name: string } | null;
```

- `accentFor`: the registry entry's `accent` when set, else the hash the
  Calendar uses today (move `projectColour` from `src/panels/calendar/model.ts`
  here and make the Calendar call `accentFor`, so dots, tabs and header agree).
  The hash maps onto `ACCENT_NAMES`, so existing dot colours do not change.
- `tabProject`: the deepest project or subproject in the workspace tree whose
  path is the cwd or a parent of it; null when the cwd is under no root (then
  the tab is tinted by `accentFor(cwd)` and shows the cwd basename).
- Registry: `RegistryEntry` gains `accent: AccentName | null` (default null =
  automatic), read and written with workspaces.json like the other fields.
- Pref `projectAccents: boolean` (default true) turns the tinting off; the
  Calendar dots keep their colours regardless.

### UI

- Tab rail: every tab gets a 3 px inner left edge in its project colour (a
  `box-shadow: inset 3px 0 0 <colour>`, no layout change). The active tab's
  indicator bar stays the theme accent.
- Terminal column: a 2 px top border on the terminal area in the active tab's
  colour (the tab rail's bottom border takes the colour; no extra height).
  With a split, the right pane's top focus border uses that pane's project
  colour when the pane is not focused and the theme accent when it is.
- Sidebar header: right of the brand label, a chip with a 7 px dot in the
  colour and the active tab's project name (basename, max 18 characters with
  an ellipsis, title = full path). Hidden when the sidebar is collapsed or
  there is no active tab.
- Projects panel: tree rows show a 6 px dot in their colour before the name;
  the Edit sheet gets an "Accent" row: Auto plus the six names, each with a
  swatch, saved through `saveEntry`.
- Dev driver: `t.accents.{accentFor, tabProject, ACCENT_NAMES}`.
- Settings, This app, Appearance: "Project accents" switch (`prefs.projectAccents`).

### Tests

`accents.test.ts`: hash stability and distribution over the six names,
override wins, `tabProject` deepest match (project vs subproject, trailing
slash, a cwd outside every root), Calendar colours unchanged for a fixed path
set (snapshot of three known paths).

### Docs

README Run or Panels (one paragraph), CHANGELOG under Unreleased, prefs.ts
doc comment, CONTRACT Workspaces registry shape gets `accent`.

### As implemented (2026-11-04)

- Modules: `accents.ts` is pure (type imports only, so `workspace.ts` can
  sanitise `accent` with it); it also exports `hashAccent`, `isAccentName`,
  `tabAccent(cwd, tree, registry)` (project path, name, accent) and
  `chipName`. The live atoms are in `src/app/accentState.ts`: `accentOfAtom`
  (cwd -> `TabAccent` from `treeAtom` and `registryAtom`), `accentsOnAtom`
  (the pref) and `activeAccentAtom` (the active tab's, null with no active
  tab or the pref off). The old `projectColour` is gone; the Calendar calls
  `accentVar(accentFor(path, registry))`, so an Accent set in the Edit sheet
  colours its dots too, and the hash runs on the path exactly as given (the
  registry lookup ignores a trailing slash).
- Terminal column: the tab rail lost its 1 px bottom border and is 32 px
  high; the terminal area always has a 2 px top border, so rail plus line
  stay 34 px and meet the sidebar header's bottom border. The line is the
  active tab's accent, or `var(--border)` with no tab or the pref off, so
  turning accents on or off never moves anything.
- Pref off: no tab edges, the neutral line, no header chip, no Projects tree
  dots, an unfocused right pane's top border transparent as before. The Edit
  sheet's Accent row and the Calendar dots stay.
- Projects dots: on every row backed by a workspace tree project (Tree,
  Pinned, Recent and All views alike).
- Chip: names longer than 18 characters are cut to 15 plus "..." (the
  ellipsis style used elsewhere in the app).
- Edit sheet: the Accent row is a radio group of seven buttons; Auto's
  swatch shows the hashed colour (dimmed).
- Dev driver: `t.accents` also has `accentVar`, `tabAccent`, `accentOfAtom`
  and `activeAccentAtom`.

## MCP health (added 2026-11-04)

Each configured MCP server is probed with a real `initialize` handshake, so the
MCPs panel shows which ones start and which fail, with the failure text. Task
kansei#14 (it would have caught the q-ring hang, focus#26, earlier).

### Rust (`src-tauri/src/mcp_health.rs`)

```ts
type McpHealthStatus = "ok" | "auth" | "failed" | "timeout" | "skipped";
type McpHealth = {
  key: string;                 // "<scope>|<project or ''>|<name>"
  status: McpHealthStatus;
  detail: string | null;       // stderr tail (last 2 KB, trimmed), HTTP status line, spawn error, or why skipped
  ms: number | null;           // handshake latency
  serverInfo: { name: string; version: string | null } | null;   // from the initialize result
  checkedAt: number;           // epoch ms
};
```

- `mcp_health_check { servers: McpServer[] } -> McpHealth[]`: probes with a
  concurrency of 3 and emits `mcp:health` with each `McpHealth` as it finishes,
  so the panel updates progressively; returns the full list at the end and
  writes `<appData>/mcp-health.json` (`{ results: Record<key, McpHealth> }`,
  merged with earlier keys). `mcp_health_cached() -> McpHealth[]` reads it.
- stdio servers (`command`, `args`, `env`, `cwd` when present): spawn argv-only
  with the configured env merged over the current environment (never logged),
  stdin piped, write one JSON-RPC line
  `{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"kansei","version":"<app version>"}}}`
  and read stdout line by line until a line parses as JSON with `"id":1`
  (result -> `ok` with `serverInfo`, error -> `failed` with the error message),
  8 s timeout -> `timeout`; the child is killed and reaped in every case
  (SIGTERM, then SIGKILL after 1 s). The spawn itself failing (missing binary)
  -> `failed` with the OS error. stderr is drained on its own thread into a
  2 KB ring and becomes `detail` for failed and timeout.
- http servers (`url`, optional `headers`): `curl` argv-only with
  `-s -o /dev/null -w %{http_code} -m 8 -X POST -H Content-Type: application/json -H Accept: application/json, text/event-stream --data <the same initialize body>`
  plus configured headers. 2xx -> `ok` (no serverInfo), 401 or 403 -> `auth`
  ("reachable, needs sign-in"), other codes -> `failed` with the code, exit 28
  -> `timeout`, other curl failures -> `failed` with curl's stderr. `curl`
  missing -> `skipped`.
- Unknown transport -> `skipped` with the reason. Servers whose `command` is
  empty -> `skipped`.
- Tests: the stdio probe against a tiny fake server written to a temp file
  (a shell script that echoes a valid initialize result; one that writes to
  stderr and exits 1; one that sleeps past the timeout, asserting the child is
  gone afterwards), the key format, the cache merge, and the http status
  mapping as a pure function.

### Front end

- `src/panels/mcps/health.ts`: `healthAtom: Record<key, McpHealth>`, fed by
  `mcp_health_cached()` at boot and the `mcp:health` events; `checkServers(servers)`,
  `checkAll()` (user servers plus plugin servers plus the active project's
  servers), `healthKey(server)`; `failedCount` selector.
- Startup: `prefs.mcpHealthAtStartup` (default true) runs `checkAll()` 5 s after
  boot. Results older than 24 h are shown as stale (muted dot, title says
  when).
- MCPs panel: a 7 px dot before each server name (ok = `--ok`, auth = `--warn`,
  failed and timeout = `--danger`, skipped or unknown = `--fg-muted`), title =
  status, latency and `serverInfo`; for failed and timeout an expandable line
  under the row with the detail in monospace (max 6 lines, scroll). A "Check"
  icon button per row and a "Check all" header action; rows show "checking" while
  in flight. Plugin and connector lists get the dot too (connectors are
  skipped: no transport Kansei can probe).
- Sidebar nav: the MCPs icon gets a small `--danger` dot when `failedCount > 0`.
- Settings, This app: "Check MCP servers at startup" switch.
- Dev driver: `t.mcpHealth.{healthAtom, checkAll, checkServers}`.
- `src/lib/ipc.ts`: `mcpHealth.check(servers)`, `mcpHealth.cached()`, `mcpHealth.onResult(cb)`.

### Docs

README MCPs line under Panels, CHANGELOG under Unreleased, Persistence list
gets `<appData>/mcp-health.json`, prefs.ts doc comment.

### As implemented (2026-11-04)

- `mcp_health.rs`: `transport_of` reads a config the way the panel's
  `transportOf` does (`type` first, else `command` = stdio, `url` = http).
  `type: "sse"` is skipped ("not probed": a GET stream has no single
  answer), `streamable-http` counts as http, any other type is skipped as
  unknown. A non-object `env` (the q-ring plugin writes `[]`) is ignored.
- stdio children run in their own process group (`process_group(0)`); the
  stop is SIGTERM to the group, a 1 s wait that checks the leader with
  `waitid(WNOWAIT)` (so the group id stays reserved), SIGKILL to the group,
  then `wait`. A server that exits without answering gives `failed` with its
  stderr tail, or "exited (<status>) before answering initialize" when stderr
  was empty; an `"id":1` error gives "initialize error: <message>". stdout
  lines that are not JSON or carry another id (logs, notifications) are
  skipped; at most 4 MB of stdout is read.
- http: curl runs `-sS` (so failures still reach stderr) and the URL goes
  through `--url`. Configured headers are passed on curl's stdin (`-H @-`),
  not as `-H` arguments, so tokens never show in the process list. curl is
  stopped by our own backstop 2 s after its `-m 8`. `ok` and `failed` carry
  `HTTP <code>` as detail, `auth` "HTTP 401: reachable, needs sign-in".
- `${VAR}` and `${VAR:-default}` in command, args, env values, cwd, url and
  header values are expanded from Kansei's own environment before the probe,
  as Claude Code does (the live config has `Authorization: Bearer
  ${GITHUB_TOKEN}`; sent literally, GitHub answers 400). A server that needs a
  variable Kansei's environment does not have (the launcher loads such tokens
  from q-ring only for claude) is `skipped` with "uses ${NAME}, not set in
  Kansei's environment ..."; values never reach `detail`.
- Plugin keys are `plugin|<plugin>@<marketplace>|<name>`, connector keys
  `connector||<name>`: connectors go through `mcp_health_check` too and come
  back `skipped` ("claude.ai connector: no transport Kansei can probe"), so
  they get a checked time like every other row.
- `failedCount` counts fresh results only: a failure older than 24 h shows a
  muted dot and does not light the nav dot. `checkAll` drops results for
  user, plugin and connector servers that are no longer configured from the
  atom (the cache keeps them); project results of other projects stay.
- Results merge by `checkedAt` (a cached read never replaces a newer event).
  Row keys in flight are skipped by `checkServers`; "Check all" is disabled
  while anything is checking.
- `Row` (shared/list.tsx) gained a `lead` slot for the dot. Dev driver also
  exposes `checkingAtom` and `failedCountAtom`, and `t.ipc.mcpHealth`.

## Memory graph (added 2026-11-04)

A node graph of the `[[links]]` between memory notes, in the Memory panel. Task
kansei#15. On the author's machine: 34 memory dirs, 249 notes, 124 distinct
link targets.

### Rust (`src-tauri/src/memory.rs`, new command)

```ts
type MemoryGraph = {
  nodes: {
    id: string;              // absolute path of the note
    name: string;            // frontmatter `name:` when present, else the file stem
    title: string;           // first H1 or the name
    description: string | null;   // frontmatter `description:`
    type: "user" | "feedback" | "project" | "reference" | null;   // frontmatter metadata.type
    project: string | null;  // decoded project path of the memory dir (null for the home dir)
    bytes: number;
    links: number;           // outgoing resolved
    backlinks: number;       // incoming
  }[];
  edges: { from: string; to: string }[];          // node ids, deduplicated
  unresolved: { from: string; target: string }[]; // [[target]] with no note of that name
};
memory_graph(): Promise<MemoryGraph>
```

- Walks every `~/.claude/projects/*/memory/*.md` and the home memory dir
  (whatever `memory_projects` lists), skipping `MEMORY.md` index files as nodes
  (their links still count as edges from an index node named `MEMORY.md` of
  that project when they point at notes outside it; inside their own dir they
  are ignored, since the index links every note by design).
- `[[target]]` matches `name:` slugs first, then file stems, across all dirs
  (first match by name, ties resolved towards the same dir). Targets with `|`
  aliases (`[[name|label]]`) use the part before `|`. Case-insensitive.
- Frontmatter: the simple `---` block; `name`, `description`, `metadata.type`.
- Tests: resolution across two dirs, alias syntax, unresolved reporting,
  MEMORY.md handling, counts.

### Layout (`src/panels/memory/graph.ts`, pure, tested)

- `layout(graph, seed, iterations = 300)`: a small force layout, deterministic
  from the seed (a tiny xorshift PRNG for initial positions): repulsion between
  all nodes (Barnes-Hut not needed below 500 nodes), spring attraction along
  edges, a weak pull to the centre, per-project clustering (nodes of the same
  project attract their project centroid lightly), cooling over iterations.
  Returns `{ x, y }` per node id in a 0..1 box. Runs once per graph (synchronous,
  under 100 ms for 300 nodes) and is cached by the graph's content hash.
- Node radius: 4 px + 1.5 px per backlink, capped at 14. Colour: the project's
  accent (`accentFor` from `src/app/accents.ts`), home-dir notes in `--fg-muted`.
  Unresolved links: a short dashed stub (12 px) from the source in `--warn`.

### Panel

- Memory panel header gets a List / Graph toggle (pref `memoryView: "list" | "graph"`,
  default list). The graph view fills the panel below the header: an SVG with
  pan (drag on empty space) and zoom (wheel, 0.5x to 4x, around the cursor),
  nodes as circles with the name as a label when zoom is above 1.2x or the node
  has 3 or more backlinks; hovering a node highlights its edges and shows a
  tooltip (title, description, project basename, "n links, m backlinks");
  clicking opens the note in the editor sheet (the existing `openEditor`);
  the selected node stays highlighted. The panel's search box filters: matching
  nodes stay full colour, others fade to 25 % opacity (no animation). A legend
  line at the bottom: node count, edge count, unresolved count, and a "Fit"
  button that resets pan and zoom.
- Right click on a node: "Open", "Reveal in list" (switches to the list view
  with the note selected), "Copy [[name]]".
- Dev driver: `t.memoryGraph.{graphAtom, layout, reload}`.
- `src/lib/ipc.ts`: `memory.graph()`, `MemoryGraph`.

### Docs

README Memory line under Panels, CHANGELOG under Unreleased, prefs.ts doc
comment for `memoryView`.

### As implemented (2026-11-04)

- Rust: `build_graph(dirs)` is pure over `(memory dir, project)` pairs and
  `graph_dirs(projects_dir, home)` turns `list_projects` into them; a dir
  whose decoded path is the home dir gets `project: null`, and so does a dir
  whose project folder no longer exists (its `guessedPath` is null too). Notes
  are read in dir order (encoded name) and file name order, which is also the
  "first match" order. `type` is null for any value other than the four
  memory types. `bytes` is the file size. Self links are dropped, and
  unresolved links are deduplicated per source case-insensitively (the first
  spelling is kept). A `[[` inside the brackets starts a new link.
- MEMORY.md: an index is a node (`name: "MEMORY.md"`, title its H1) only when
  it has something to draw: a link to a note in another dir (an edge) or an
  unresolved link. An index is never a link target. On the author's machine
  no index uses `[[links]]`, so there are no index nodes; the 249 files are
  217 notes plus 32 indexes, with 322 edges and 5 unresolved links.
- Layout: forces as in Fruchterman-Reingold (repulsion k^2/d, springs d^2/k
  with k = sqrt(1/n)), gravity 4 and project pull 0.6 per unit distance,
  steps capped by a temperature cooling linearly from 0.08; then scaled
  uniformly into the box with a 2 % margin and centred. Nodes are placed in
  id order, so the result does not depend on the input order. 22 to 27 ms
  for the real graph in the dev webview; for 300 nodes under Node about 23 ms
  once the JIT is warm (47 ms cold). The timing test warms up with a 20
  iteration run and takes the best of two full runs (a shared CI runner is
  about three times slower than the author's machine).
  `layoutCached(graph, seed = 1)` keeps the last four results by
  `graphHash` (FNV-1a over sorted node ids with their projects, and sorted
  edges) and records `ms`, shown as the legend's title.
- View (`MemoryGraphView.tsx`): zoom 1 fits the 0..1 box as a square into
  the drawing area with 20 px padding. Edges are one `<path>` (plus one for
  faded edges), stubs one dashed `<path>`, all with non-scaling strokes;
  circles are one memoised layer, so hover and selection only redraw a small
  overlay (the focused nodes' edges in `--accent` and a ring) and pan and
  zoom only rewrite the group's `transform` (labels keep a 10 px screen size
  by rewriting the label group's `font-size`). Zoom is around the cursor by
  `exp(-deltaY * 0.0015)`. With a filter, edges with an unmatched end and
  stubs from unmatched notes fade too, and the legend adds "n match".
- Panel: the switch is a two-button radio group (List, Graph) in the header
  actions, left of Refresh; in the graph view the header has no "+", and the
  project selector and MEMORY.md button are hidden (the graph spans every
  dir). The search box always shows in the graph view and shares its query
  with the list (the list also shows the box while a query is set). Refresh
  reloads the graph too, and saving a note opened from the graph reloads it.
  "Reveal in list" selects the note's project (as a manual pick), clears a
  query that would hide the note, switches `memoryView` to "list", and the
  row stays highlighted and scrolled into view until another row is clicked
  or the project changes; it is disabled for an index node. The right click
  menu is the new `src/panels/shared/ContextMenu.tsx` in the tab menu's style.
- Dev driver: `t.memoryGraph` also has `layoutCached`, `graphHash` and
  `loadingAtom`. DOM hooks: `[data-memory-graph]`, `circle[data-node-id]`
  (`data-faded` when filtered out), `[data-graph-tooltip]`,
  `[data-graph-legend]`, `[data-context-menu]`, `[data-memory-path]` on list
  rows.

## Prompt scratchpad (added 2026-11-04)

A drawer above the active terminal to compose long prompts in CodeMirror and
send them to the tab's pty on a keystroke. Drafts persist per project. Task
kansei#16.

### Model

- The drawer lives in the terminal column, between the tab rail and the
  terminal area, full width, height from `prefs.scratchHeight` (px, 120 to 60 %
  of the column, default 220), with a 6 px drag handle on its bottom edge
  (pointer events, same style as the split divider). Open state is
  `prefs.scratchOpen` (default false). Opening or resizing refits the terminals
  below through the existing ResizeObserver.
- Drafts: `<appData>/scratch/<key>.md` where `key` is the active tab's project
  path (`tabProject` from accents.ts, else the cwd) encoded like Claude's
  project dirs (`/` -> `-`). Switching the active tab switches the draft; the
  text is saved 400 ms after the last edit and on close, through `files.writeText`
  (atomic on the Rust side). An empty draft deletes its file. `scratch_list()`
  lists `{ key, project, bytes, modifiedMs }` for the drafts menu.
- Sending (`sendDraft(mode)`): the text, with a trailing newline removed, goes to
  the active tab's pty wrapped in bracketed paste (`\x1b[200~` ... `\x1b[201~`)
  so multi-line text does not submit line by line; mode `"submit"` appends `\r`
  after the paste, mode `"paste"` does not. The active tab must be alive and
  running (a shell or claude); otherwise a toast says why. After `"submit"` the
  draft is kept until the user clears it (Ctrl+L in the editor or the Clear
  button): a sent prompt is often reused.
- References: dropping a Projects tree row (the rows become draggable with
  `text/plain` = the path) or a file from the OS (Tauri `onDragDropEvent`
  paths) into the editor inserts `@<path>` at the cursor, one per line when
  several; a path inside the active tab's project is made relative to it. The
  "@" button in the drawer header opens the native file picker for the same
  insertion.

### UI

- Header row of the drawer: "Scratchpad" label, the project basename of the
  draft (title = path), a Drafts menu (recent drafts from `scratch_list` by
  modified time; picking one switches the key explicitly until the next tab
  change), "@" (file picker), Clear, and the send buttons "Paste" and "Send"
  (Send is primary; both disabled with a title when the tab cannot receive).
- Editor: `CodeEditor` from `src/panels/shared/CodeEditor.tsx` with the markdown
  language, line wrapping, the theme's mono font, placeholder "Compose a prompt.
  Ctrl+Enter sends, Ctrl+Shift+Enter pastes without submitting, drop files for
  @references." Keymap inside the editor: Ctrl+Enter = submit, Ctrl+Shift+Enter
  = paste, Ctrl+L = clear (with the Clear confirm when over 200 characters), Esc
  = focus the terminal (the drawer stays open).
- Toggle: Ctrl+Shift+Space (shortcut action `toggleScratch`, code Space with
  shift and ctrl), the palette commands "Open scratchpad" / "Close scratchpad",
  and a Pencil icon button at the right end of the tab rail. Opening focuses
  the editor.
- Dev driver: `t.scratch.{openAtom, textAtom, keyAtom, sendDraft, setText, toggle}`.
- `src/lib/ipc.ts`: `scratch.list()`.

### Rust

`scratch_list() -> ScratchDraft[]` over `<appData>/scratch/*.md` (name, size,
mtime); reads and writes go through the existing `fs_*` commands, which already
allow the app data dir. Test: list on a temp dir.

### Tests

`scratch.test.ts`: key encoding, relative path rule for references, the
bracketed-paste framing for both modes, the save debounce (fake timers),
height clamp.

### Docs

README Run section (a Scratchpad paragraph) and Keyboard; CONTRACT Keyboard
and Persistence lines; CHANGELOG under Unreleased; prefs.ts doc comment.

### As implemented (2026-11-04)

- Modules: `src/app/scratch.ts` is pure (key encoding, `draftPath`,
  `draftProject`, `refFor`, `refsText`, `spliceRefs`, `droppedPaths`,
  `frameDraft`, `clampScratchHeight`, `sendBlocker`, `createSaver`) and tested
  in `scratch.test.ts`; the live atoms and actions are in
  `src/app/scratchState.ts`; the drawer is `src/app/Scratchpad.tsx`, rendered
  between `TabRail` and `TerminalArea` and not at all while closed (the
  terminal area is then at the same place and size as before).
- Key: the same encoding as `memory.rs` (`encode`): every character that is not
  an ASCII letter or digit becomes `-`, which for ordinary paths is the
  `/` -> `-` rule (`/home/me/Develop/lab/kansei` ->
  `-home-me-Develop-lab-kansei`) and also makes dots and spaces file-name safe,
  as Claude's own project dirs do. `scratch_list` (`src-tauri/src/scratch.rs`)
  decodes `project` with `memory::decode_project_path` (null when nothing
  resolves), newest first. The draft follows the active tab only while the
  drawer is open (opening re-syncs it); with no tab the last draft stays. A
  tree scan that moves a tab into a deeper or shallower project switches the
  draft too.
- Saving: one pending write at a time (`createSaver`): a write for another key
  goes out first, switching drafts and closing the drawer flush, Clear deletes
  the file right away. A failed write toasts "Could not save the draft".
- Sending: through `writeToTab` in terminals.ts (the keyboard's pty path, which
  also marks the tab seen); exactly one trailing newline (`\n` or `\r\n`) is
  removed, and paste markers inside the text are dropped so it cannot end the
  bracketed paste early. An empty draft toasts "The draft is empty" (and the
  buttons are disabled with that title). The blocked reasons are "No tab
  open", "The tab is still starting", "The tab has exited" and "The tab is not
  running". After a send the active terminal gets the focus; the drawer stays
  open and the text stays.
- References: a drop inserts at the drop point (CodeMirror moves the cursor
  there for any drop); the "@" picker and `insertRefs` without a position at
  the cursor. A space is added before or after when the reference would touch
  a word. The path equal to the active tab's project is `@.`. Projects rows
  set `text/plain` to their path; an editor drop is taken as references only
  when every line of `text/plain` is an absolute path (other text drops as
  CodeMirror inserts it), and a rail tab dropped on the editor is ignored. OS
  file drops come from `getCurrentWebview().onDragDropEvent` (no new
  permission: `core:event:default` covers its listeners); the drop position
  (physical px) is divided by `devicePixelRatio` and must be inside the
  editor, which shows a 2 px accent outline while files hover over it.
  `dragDropEnabled` stays on: on Linux wry claims only drops that carry file
  URIs, so the in-page Projects row drag reaches the webview, as the rail
  tab drag for the split does.
- Height: the handle sets `scratchHeight` to the pointer's distance from the
  drawer's top, clamped to 120 px .. 60 % of the terminal column (measured at
  pointer down); double click resets 220. prefs.json keeps 120..4000 and the
  drawer applies the column share when drawing. The drawer takes the rail's
  2 px bottom edge in the active tab's accent; the terminal area keeps its own
  top border below the handle.
- Keymap: Mod-Enter, Mod-Shift-Enter, Mod-l and Escape at `Prec.highest`;
  Escape first lets an open search panel close, then cancels the Clear
  confirm, then focuses the terminal. `CodeEditor` gained `keys`,
  `placeholder`, `extensions` and `onView` (all read at mount).
- Focus: opening focuses the editor (after StrictMode's second mount); a
  drawer that is open at startup does not take the focus from the terminal.
  Closing focuses the active terminal.
- Palette: one command, id `scratch:toggle`, in the Panels group after Toggle
  sidebar, titled "Open scratchpad" or "Close scratchpad" (hint
  Ctrl+Shift+Space).
- Header: a NotebookPen icon before the "Scratchpad" label; the Drafts menu
  shows each draft's project basename, its path and age, the current one
  highlighted.
- Dev driver: `t.scratch` also has `open`, `close`, `flush`, `clear`,
  `requestClear`, `insertRefs`, `pickDraft`, `activeProject`, `list` and the
  pure `encodeKey`, `draftPath`, `refFor`, `frameDraft`, `clampHeight`.

## Terminal links (added 2026-12-14)

What a click on a link in a terminal does, and a strip that shows a hovered
link's real target before the click. An OSC 8 hyperlink (what claude prints
for links and file paths) can hide any target behind any text, and web links
open with no confirmation, so the target is shown first.

### Opening (`openLink` in `src/app/terminalLinks.ts`)

Both kinds of link reach it: OSC 8 hyperlinks through the xterm
`linkHandler` (`allowNonHttpProtocols: true`, so non-http targets are not
dropped before the check) and plain URLs through the WebLinksAddon. The
scheme rules: `http`, `https` and `mailto` go to the system handler
(`openUrl`); `file` is a file link (below); anything else, or a target that
does not parse, is refused with the toast "Not a link Kansei can open".

File links: the path is the URI's decoded pathname; a `#L<n>` fragment
(`#L12-L20` and `#L3C4` read as their first line) or a trailing `:<n>` /
`:<n>:<col>` is a line, stripped from the path. `fs_link_check(path, cwd)`, with
the `cwd` of the tab the link is in, decides:

- `exists: false`: toast "File not found: <~ path>", nothing opens.
- `mode: "edit" | "view"`: the editor sheet opens the path (`openEditorIn`,
  the non-hook form of `useOpenEditor`), read only for `"view"`, with the
  cursor on the line and the line scrolled to the middle when there is one
  (`OpenEditorOptions.line`, clamped). An editor with unsaved changes refuses
  as it does from a panel.
- `mode: "project"`: a text file of the tab's project. The text is read with
  `project_file_read` and then shown in the same sheet, read only (the "read
  only" badge, a note, no Save button, Ctrl+S does nothing), at the link's line.
  Markdown with a line of over 10,000 characters is not wrapped.
  When that read fails after all, the file manager.
- `mode: null`: shown in the file manager (`revealItemInDir`), as before.
- Ctrl+click (Cmd on macOS) shows any existing file link in the file manager.
- When the check itself fails, the file manager, as before.

### `fs_link_check` (`src-tauri/src/files.rs`)

Existence is a stat of any absolute path (like `file_executable`); nothing
else is looked at outside the read allowlist. Inside it, the editor opens a
regular file (symlinks followed) of at most the `fs_read_text` limit (32 MiB)
whose first 8 KiB have no NUL byte and are valid UTF-8 (a character cut at
the end of the sample is fine). `mode` is `"edit"` when the write allowlist
passes too and the path is not below `~/.claude/plugins/` (Claude Code
manages those; the MCPs panel shows them read only), `"view"` otherwise (for
example an Omarchy skill symlinked into `~/.claude/skills`). `reason` names
why `mode` is null, for the driver.

A file that exists and gets no mode from the allowlist is then held against the
rule below for the given `cwd`: `mode` is `"project"` when it passes. The check
runs the whole rule, the read included, so the strip never promises a sheet that
the click cannot open. Without `cwd` (the tab is gone) the step is skipped.

### `project_file_read` (`src-tauri/src/project_files.rs`, added 2027-01-01)

A second, read-only rule beside the allowlist, which left worktrees to it
("Project scope"). Only this command and `fs_link_check` use it. A file is shown when all of this holds:

- `cwd` is a registered project root (`is_project_root`: the cwd of a pty
  spawned this run, and the roots "Project scope" and "Workspaces" add) and not
  `/`. It is the folder the tab was started in: a `cd` in the shell does not
  move it, and there is no walk up to the project's root.
- `path` is absolute and, with every symlink resolved, inside the resolved `cwd`.
- No part of the resolved path below `cwd` starts with a dot
  (`canvas::has_hidden_part`, the rule of the canvas `document` tool), nor does
  the file name in the link. So no `.env`, `.git/` or `.ssh/`. One exception
  (`in_worktree`): in `<cwd>/.claude/worktrees/<name>/`, where `<name>` has no
  leading dot, those three parts are not counted. What is below `<name>/`
  follows the whole rule, and nothing else under `.claude/` opens this way, a
  file right in `worktrees/` included. The allowlist leaves worktrees out
  ("Project scope"), so their files open read only and a `.env` in one goes to
  the file manager. A tab in home is different: `~/.claude/` is allowed whole.
- Neither the resolved file name nor the one in the link says that it holds
  secrets (`secret_like`; case and a tail of `~`, dots and spaces are ignored).
  Refused are:
  - `netrc`, `pgpass` and `htpasswd` with any ending, and `id_rsa`, `id_dsa`,
    `id_ecdsa` and `id_ed25519`, also with more behind a `-` or `_`;
  - `env`, `secret`, `secrets`, `token`, `credential`, `credentials`,
    `client_secret`, `service-account`, `service_account`, `kubeconfig` and
    `deploy_key`, also with more behind a `-` or `_` (`credentials-prod.json`),
    unless the last ending is one of source code (`secrets.rs` and
    `token_utils.rs` open);
  - `env`, `htpasswd`, `jks`, `kdbx`, `key`, `keystore`, `ovpn`, `p12`, `p8`,
    `pem`, `pfx`, `pk8`, `ppk`, `tfstate` or `tfvars` anywhere after the first
    dot;
  - `key.properties`, `keystore.properties` and any name with
    `firebase-adminsdk` in it.

  The content is not searched for secrets.
- It is a regular file of at most 2 MiB, opened with `O_NONBLOCK` and checked
  once open, so a FIFO or a device cannot block, and with `O_NOFOLLOW`, so a link
  that took the place of the resolved file is refused (`canvas::read_plain_file`).
- All of it is UTF-8 without NUL bytes (`canvas::plain_text`; a byte order mark
  is dropped).

### Strip

- Per pane: the hovered link's tab key is in `linkHoverAtom`; each visible
  `TerminalView` renders `LinkStrip` when it holds its key, so in a split the
  strip shows in the pane under the pointer.
- One line, `pointer-events: none`, `aria-hidden`, never focusable, absolutely
  positioned over the terminal (the terminal keeps its size): bottom left, or
  top left when the link is within 48 px of the pane's bottom edge, and above
  the "Exited" bar of a dead tab. `bg-raised`, `border`, `fg`, `fg-muted` and
  `warn` tokens, 11 px mono.
- Content (`describeLink` in `src/app/links.ts`): a web or mail link shows the
  URL; a file link shows the path with `~` for home and `:<line>`, then "opens
  in editor, Ctrl+click shows in file manager", "opens read-only, Ctrl+click
  shows in file manager" (a project file) or "shows in file manager"
  ("checking" until `fs_link_check` answers); a refused scheme adds "cannot
  be opened". Long targets are middle-truncated to the pane's width: a URL
  keeps `scheme://host[:port]` whole and splits the rest evenly, a path keeps
  two thirds of the room for its end. Control characters, line breaks and
  direction marks show as U+FFFD here and in the sheet's header (`printable` in
  `src/panels/shared/paths.ts`); the real path is the one that is read.
- The check: `fs_link_check` runs 150 ms after the pointer came to a file link,
  one at a time; when one ends, the link hovered by then is asked about, and an
  answer for another link is dropped. xterm leaves and enters a link under a
  resting pointer each time its row is drawn: that does not restart the delay,
  and the strip keeps the last answer of the same link meanwhile.
- Mismatch: when an OSC 8 link's visible text (read from the buffer range)
  looks like a URL (`scheme://...`, `www.x.y`, `x.y/...`, surrounding
  brackets and trailing punctuation ignored) and its host, lower-cased and
  without `www.`, differs from the target's, a warning triangle and
  "different from the text" follow. Text that is not URL-like never warns.
- Hidden on the link's `leave`, on the terminal's `onScroll` (new output that
  scrolls counts), on typed input (`onData` minus mouse and focus reports),
  on a change of the active tab or the split, when an overlay opens, and on a
  click.

### Tests and driver

`links.test.ts`: line suffixes, `fileTarget`, `~` paths, truncation (host
kept, path end kept), `textHost` and `hostMismatch`, `linkKind` against the
scheme rules, `describeLink`, `isTypedInput`. Rust: `fs_link_check` for edit,
view (plugins, a symlink out of `~/.claude`), outside the allowlist, the
credentials file, a directory, binary and non-UTF-8 files, a missing path, and
for a project file with and without `cwd`; `project_files.rs` has the tables for
its rule. `terminalLinks.test.ts`: what a click does for each mode, with the
real editor sheet, and when a hover asks the backend.
Dev driver `t.links`: `strip(pane?)`, `hover(uri, visible?, pane?)`,
`leave()`, `print(uri, text, pane?)` (an OSC 8 link into the xterm display,
not the pty), `open(uri, { ctrl, pane })` (resolves to what happened: "browser",
"editor", "manager", "missing", "refused", "busy" or "error"), `check(path, cwd?)`,
`describe`, `fileTarget`, `hoverAtom`.

## Resume on restart (added 2026-12-14)

Restarting Kansei brings each Claude tab back in its conversation instead of a
fresh `claude`. Before this, `tabs.json` kept only `{ title, cwd, command, args }`,
so every restored tab started a new session in the right folder.

### Model (`src/app/resume.ts`, pure, tested in `resume.test.ts`)

- `Tab.sessionId: string | null`: the newest Claude session id seen on the
  tab's pty. `activity.ts` takes it from every `tabs:activity` list
  (`sessionUpdates(tabs, list)`: the entry whose `pid` is the tab's pid, when
  its `sessionId` differs). The newest wins: after `/clear` or a resume inside
  Claude the pid reports the new id. A tab whose pid is gone keeps the last id.
  Only ids shaped 8-4-4-4-12 hex are taken (`sessionIdOf`).
- Persistence: `tabs.json` entries gain an optional `sessionId`, written only
  when the tab has one (`tabEntry`); `version` stays 1. `parseTabEntry` reads
  files without it and drops a malformed value. The persisted `args` never
  change.
- `Tab.resumeSession: string | null` (not persisted): set from the restored
  `sessionId` for tabs built by `restoreTabs`, null for every other tab.
- At spawn (`terminals.ts`, `argsForSpawn`): when `resumeSession` is set it is
  cleared first; then, when `prefs.resumeOnRestart` is on and the tab's command
  is the logical `claude` (`resumeCandidate`), `session_resumable` is asked.
  `true`: the pty runs `withResume(tab.args, id)`, which puts `--resume <id>`
  first and removes any `--resume <old>`, `-r <old>`, `--resume=<old>`, bare
  `--resume` / `-r`, `--continue`, `-c` and `--fork-session` (a tab opened from
  Sessions gets the new id, not a second flag). `false` or an error: the tab's
  own args, silently (a tab that never got a prompt has an id but nothing to
  resume, and `claude --resume <missing>` exits at once, leaving a dead tab).
  Shell tabs and other commands are never touched.
- Restart (the dead tab's "restart" affordance, `restartTab`): unchanged, it
  re-spawns with the tab's own args and does not resume. `resumeSession` is
  already cleared by the first spawn. Restart means "run this tab's command
  again" (after `/exit`, a fresh Claude is what the user asked for); resuming
  stays the Sessions panel's job.

### Rust (`src-tauri/src/sessions.rs`)

`session_resumable { sessionId, cwd, worktree? }` -> `bool`: true when
`~/.claude/projects/<encode(cwd)>/<sessionId>.jsonl` (or the same for the
canonical cwd, when it differs) is a file with at least one byte. A session id
that is not 8-4-4-4-12 hex or a relative cwd is `false`. Only the tab folder's
project dir counts, not a search of every project dir as `sessions_list` does:
`claude --resume <id>` run in that folder looks there, so a hit elsewhere would
still leave a dead tab. Pure `transcript_resumable(projects, cwd, id)` tested
on a temp tree (present, empty, missing, other project dir, malformed id,
relative cwd, symlinked cwd). Runs on the blocking pool. With `worktree` (a
tab started with `--worktree <name>`, see "Launch options") the worktree's
project dir counts too.

### Prefs and UI

`prefs.resumeOnRestart: boolean` (default true, non-booleans read as the
default). Settings, This app, Tabs: a "Resume conversations on restart" switch
under "Claude command", with the hint "When Kansei starts, each Claude tab
picks up its last conversation with claude --resume. A tab whose conversation
has no transcript yet starts fresh." Read at spawn time, so turning it off
applies at the next start.

### Dev driver

`t.resume.{tabSessions, resumable, spawnedArgs, withResume, spawnArgs,
parseTabEntry, tabEntry, sessionUpdates}`: `tabSessions()` lists each tab's
`key, title, command, args, sessionId, resumeSession, pid`; `spawnedArgs(key)`
is the args the tab's last pty spawn used (from `terminals.ts`).

### Docs

README (Tabs paragraph and prefs), CHANGELOG under Unreleased, prefs.ts doc
comment.

## Launch options (added 2026-12-14)

A new Claude tab ran plain `claude` (only `--resume` and `--add-dir` were ever
passed); another model, plan mode or a worktree meant typing flags or slash
commands. "New tab with options" is a small sheet that starts a Claude tab with
them. The plain `+`, the Projects row's open action, Open with... and the
Sessions panel's resume keep their behaviour.

### Flags (verified 2026-12-14 against `claude --help`, Claude Code 2.1.347, and code.claude.com/docs/en/cli-reference, model-config, worktrees)

- `--model <model>`: "an alias for the latest model (e.g. 'fable', 'opus', or
  'sonnet') or a model's full name". The docs' alias table: `default`, `best`
  (same as opus), `fable`, `sonnet`, `opus`, `haiku`, `sonnet[1m]`,
  `opus[1m]`, `opusplan`.
- `--permission-mode <mode>`: help choices `acceptEdits`, `auto`,
  `bypassPermissions`, `manual`, `dontAsk`, `plan`; the docs add `default`, of
  which `manual` is an alias. Without the flag the session starts in the
  settings' `defaultMode`.
- `--effort <level>`: `low`, `medium`, `high`, `xhigh`, `max` (the docs also
  list `ultracode`, a setting more than a level; not offered).
- `-w, --worktree [name]`: a git worktree at `<repo>/.claude/worktrees/<name>`
  on branch `worktree-<name>`; without a name Claude generates one. An existing
  name is reopened, not recreated. The documented way back into a kept worktree
  session is `claude --worktree <name> --resume <session-id>` from the main
  checkout, and the transcript is recorded under the worktree's own folder.
  Outside a git repository Claude exits with "Can only use --worktree in a git
  repository" (the tab shows it and dies).

### Model (`src/app/launch.ts`, pure, tested in `launch.test.ts`)

- `MODEL_ALIASES` = fable, opus, sonnet, haiku, opusplan, opus[1m], sonnet[1m]
  (one constant, commented with its source and the date; `default` is the
  Default choice and `best` duplicates opus). `PERMISSION_MODES` = plan,
  acceptEdits, auto, dontAsk, bypassPermissions, manual. `EFFORT_LEVELS` = low,
  medium, high, xhigh, max.
- `LaunchForm = { model: "" | alias | "other", modelId, permissionMode: "" |
  mode, effort: "" | level, worktree: boolean, worktreeName, extra }`; ""
  means Default (no flag).
- `argsFromForm(form, fallbackName)` -> `{ args }` or `{ error, field }`: in
  this order `--model <alias or id>`, `--permission-mode <m>`, `--effort <l>`,
  `--worktree <name>`, then the extra arguments; each flag only when not
  Default. A model id is one word not starting with `-`. The worktree name is
  the field, else `fallbackName` (the sheet's generated `kansei-<4 hex>`), and
  must match `^[A-Za-z0-9_][A-Za-z0-9._-]{0,63}$` (a plain folder name; no
  `/`, `#<pr>` or URL).
- `splitArgs(s)`: shell-style words without expansion (whitespace separates,
  '...' literal, "..." with `\"`, `\\`, `\$`, `` \` `` escapes, a backslash
  outside quotes escapes the next character, adjacent pieces join); an unclosed
  quote or a trailing backslash is an error. `joinArgs` quotes back so that
  `splitArgs(joinArgs(x))` is `x`.
- `parseExtra(extra)` rejects `--resume`, `-r`, `--continue`, `-c`,
  `--fork-session` and `--settings` (also as `--x=y`) with a short message:
  Kansei manages those (resume.ts, hooks.ts). Flags that have a field
  (`--model`, `--permission-mode`, `--effort`, `--worktree`, `-w`) are sent to
  their field. A quoted value that only looks like a flag passes.
- `formFromArgs(args)` reads args back into a form (first `--model`,
  `--permission-mode`, `--effort`, `--worktree` / `-w`, `=` spellings too; a
  model that is not an alias is Other; an unknown mode or level stays extra).
- `launchChips(args)`: model (a full id without its `claude-` prefix), mode
  (plan, accept edits, auto, dont ask, bypass, manual; `--dangerously-skip-permissions`
  is bypass), `<level> effort`, `worktree <name>`, `+N dirs` for `--add-dir`,
  `+N args` for the rest. `--resume`, `--continue` and `--settings` give none.
- Per-folder memory: `prefs.launchMemory: { folder, form }[]`, newest first, at
  most 30 folders (`LAUNCH_MEMORY_MAX`), oldest dropped. `rememberLaunch` moves
  the folder to the front with the form, or removes it when the form is all
  Default; the worktree name is never kept (the next tab gets its own
  worktree; the checkbox is kept). `recallLaunch` gives a copy or the default
  form. `sanitizeLaunchMemory` (in `sanitizePrefs`) drops relative folders,
  duplicates and unknown values.

### Persistence and spawn

The chosen flags are the tab's ordinary `args`: tabs.json keeps them and a
restored tab starts the same way. Nothing else is stored; the chips are
derived from the args every render. At spawn, `argsForSpawn` (resume) and
`hookArgs` (hooks) work as before on those args: a restored tab started with
`--model haiku --permission-mode plan` spawns
`--settings <hooks file> --resume <id> --model haiku --permission-mode plan`.

Worktree on restart: the name is always explicit in the args (Kansei generates
one when the field is empty), so a restart re-passes the same `--worktree
<name>` and Claude reopens that worktree instead of creating a new one. The
tab's `cwd` stays the folder it was started in (the main checkout), while the
session's transcript lives under the worktree's project dir, so
`session_resumable` takes an optional `worktree` (from `worktreeOf(tab.args)`)
and also checks `<root>/.claude/worktrees/<name>`, root being the nearest
folder at or above `cwd` with a `.git` entry (`sessions.rs`
`worktree_dir`, `valid_worktree_name`, `transcript_resumable_in`, tested on a
temp tree). Found: the tab spawns `--resume <id> ... --worktree <name>`, the
documented form. Not found: a fresh conversation in the same worktree. A
worktree Claude removed on `/exit` (clean, unnamed session) is created again
on the next start under the same name.

### UI (`src/app/LaunchSheet.tsx`)

- Opened by the caret next to `+` in the tab rail (`data-new-tab-options`),
  Ctrl+Shift+N (`newTabWithOptions` in `shortcuts.ts`; Ctrl+N stays with the
  terminal), the palette's "New tab with options" (`tab:new-options`, Tabs
  group, after New tab) and the Projects row's "Open with options..."
  (sliders icon, after Open; that folder, and its label as the tab title).
- Starting folder: the given one (Projects), else the active tab's folder,
  else home. The plain `+` has no starting folder (it always asks with a
  picker defaulting to home), so the sheet takes the folder you most likely
  mean and offers "Change..." (the same tauri-plugin-dialog picker, starting
  at the current folder). Changing the folder reloads its remembered form
  while no field was touched.
- Fields: Model (Default, the aliases, Other... with a model id field), Permission
  mode (Default and the six modes), Effort (Default and the five levels),
  Worktree (a checkbox and a name, placeholder the generated name), Extra
  arguments (one line). A preview line shows `claude <args>` or the error;
  Start is disabled while there is one. "Reset to defaults" returns every field
  to Default. Enter starts from any field but a button, Esc closes (overlay
  host). The tab always runs claude, also when new tabs default to a shell.
- Rail: a Claude tab with chips shows them joined in one small bordered chip
  after the title (`data-tab-chips`, at most 90 px, truncated); the tab's
  tooltip adds them as a line. Shell tabs never show chips.

### Dev driver

`t.launch.{open, state, set, setFolder, reset, start, tabs, chips, memory,
argsFromForm, formFromArgs, launchChips, splitArgs, recallLaunch, worktreeOf}`:
`open({ cwd?, title?, ...fields })` opens the sheet and applies the fields;
`start()` returns the new tab key; `tabs()` lists `key, title, cwd, args,
chips, railChips, spawnedArgs` per tab.

### Docs

README (Tabs paragraph, Keyboard), CHANGELOG under Unreleased, prefs.ts doc
comment.

## Permissions editor (added 2026-12-14)

The Settings panel gets a third tab, **Permissions** (Claude | Permissions |
This app), that shows and edits the `allow`, `ask` and `deny` rule lists and
`defaultMode` of Claude Code's settings files, plus an Effective view of every
scope merged. It answers "why did it ask me" without opening JSON.

### Source of truth

Checked against https://code.claude.com/docs/en/permissions and
https://code.claude.com/docs/en/settings on 2026-12-14:

- A rule is `Tool` or `Tool(specifier)` and must end at the closing `)`;
  parentheses inside the specifier are literal. MCP rules are
  `mcp__<server>`, `mcp__<server>__*` or `mcp__<server>__<tool>`, never with
  parentheses (Claude Code skips those). Deny and ask accept a glob in the tool
  name (`*`, `mcp__*`); allow accepts one only after a literal, glob-free
  `mcp__<server>__`. `Tool(param:value)` parameter rules match in deny and ask;
  a parameter rule on a tool's primary content field (`Bash(command:...)`,
  `Read(file_path:...)`, `WebFetch(url:...)`...) is ignored.
- Rules are evaluated deny, then ask, then allow; the first match decides and
  specificity does not change the order. Lists merge across the user, project
  and project local files, so a deny in any scope beats an allow in any other.
- `defaultMode` values: `default` (Manual; `manual` is an alias), `acceptEdits`,
  `plan`, `auto`, `dontAsk`, `bypassPermissions`. It is an ordinary key: the
  highest file that sets it wins (local, project, user), but `auto` and
  `bypassPermissions` do not take effect from project or local files.
- Allow rules (and `additionalDirectories`) in the shared project file apply
  only after the folder is trusted; deny and ask apply at once.

### Model (`src/panels/settings/permissions.ts`, pure, tested in `permissions.test.ts`)

- `PermDraft = { allow, ask, deny: string[]; defaultMode: string | null }`: the
  part of `permissions` the editor owns.
- `parseRule(rule) -> { tool, specifier } | null`; `validateRule(rule, list,
  scope) -> { errors, warnings }`. Errors (refused on add): empty, malformed,
  spaces or dots in the tool name, empty specifier, an `mcp__` rule with
  parentheses, an unanchored tool-name glob in allow, a parameter rule on the
  primary content field. Warnings (accepted, shown): a parameter rule in allow,
  `:*` not at the end, a `*` in the middle of an allowed Bash or PowerShell
  command, WebFetch without `domain:`, `Write`/`NotebookEdit`/`Glob`/`Grep`
  path rules (Claude Code matches only Read and Edit paths), a single leading
  `/` in a Read, Edit or Cd rule in user settings (it anchors at `~/.claude`),
  and a tool name that is not in the tools reference (names with `_` or `*`
  are exempt, as in Claude Code's own startup check).
- `readPermissions(settings)` (throws on a shape it cannot edit: permissions
  not an object, a list that is not an array of strings, a non-string
  defaultMode); `applyPermissions(settings, draft)` returns a new object with
  only allow, ask, deny and defaultMode changed: every other key inside and
  outside `permissions` keeps its value and position, `additionalDirectories`
  is never touched, an emptied list stays as `[]` only when the file had that
  key, a cleared defaultMode is removed, and `permissions` is added (at the
  end) only when there is something to put in it.
- `addRule` (trims, validates, refuses a duplicate in the same list),
  `removeRule`, `moveRule` (into a list that already has the rule just drops
  the source copy), `crossListDuplicates` (a rule in several lists of one file,
  with the winner by evaluation order), `inListDuplicates`, `sameDraft`.
- Effective: `mergeEffective(sources)` lists every rule in evaluation order
  (deny, ask, allow; within a list local, project, user), marks `shadowedBy`
  when an earlier-evaluated rule always matches first (`covers`: the same text,
  a bare tool name or `Tool(*)` over any rule for that tool, a tool-name glob
  over the tools it names, `mcp__server` over that server's tools; pattern
  overlap such as `Bash(git *)` over `Bash(git push *)` is not decided) and
  `needsTrust` on project allow rules. `effectiveMode(sources)` returns the
  winning mode, its scope (null when nothing sets it) and the ignored project
  or local values. `filterEffective(rules, q)` matches the rule text, a list
  name or a scope label, case-insensitive.

### Files (`src/panels/settings/permissionsFiles.ts`)

- User scope edits `~/.claude/settings.json` (`claude_paths().settings`);
  Project scope edits `<root>/.claude/settings.json` or
  `<root>/.claude/settings.local.json` (a second switch under the scope
  switch). `root` is the active tab's project (CONTRACT "Project scope"), whose
  `.claude/**` the fs allowlist already accepts.
- Reads and writes go through `readJsonObject` / `writeJson` (`fs_read_text`,
  `fs_write_text`: atomic, creates parent dirs). No new Rust command.
- Save re-reads the file and compares the managed slice (allow, ask, deny,
  defaultMode) with what was loaded; when it changed on disk the panel shows an
  "Overwrite?" bar (as the Hooks panel does) and writes nothing until confirmed.
  A missing file is created with just the permissions.
- `~/.claude/settings.local.json` (read by Claude Code only in sessions started
  in the home directory), managed settings, `--settings` and session rules are
  not read.

### UI (`src/panels/settings/PermissionsEditor.tsx`)

- Scope switch (User | project), then for a project `settings.json |
  settings.local.json`, then `Edit | Effective`. Changing any of them, or
  leaving the view, is refused with a toast while there are unsaved changes.
- Edit: the file path with an "Open this file raw" button; a sticky "Unsaved
  changes" bar with Revert and Save; a Default mode select with "(not set)",
  the six documented values (in project files `auto` and `bypassPermissions`
  read "(user settings only)" and a set one shows a warning) and an unknown
  value kept as "(unknown)"; a filter over the rules; then Allow, Ask and Deny,
  each with its count, one line on what it does, the rules (mono, a warning
  icon whose tooltip lists the errors and warnings of a rule already in the
  file, "twice" for an in-list duplicate, "wins" or "<list> wins" with a
  strike-through for a rule in several lists), a move menu (Move to the other
  two lists) and Remove per rule, and an add input (Enter or +) that shows the
  first error or warning as you type and refuses errors and duplicates.
- Effective: the default mode and the file it comes from, ignored project or
  local modes in the warn colour, a filter, and every rule in evaluation
  order with its list badge (deny danger, ask warn, allow ok), its scope badge
  (title = file path), "Never decides: ..." under a shadowed rule (struck
  through) and "Applies once the folder is trusted." under project allow
  rules. Without a project only user rules are shown. A file that cannot be
  read is named in a red line and left out.
- The Claude tab's note now says permission rules have their own tab.
- Dev driver: `t.permissions` = the pure model plus `fileFor(scope, root)`,
  `loadFile(scope, root)`, `loadSources(root)`, `saveFile(path, draft,
  snapshot, force?)` and `effective(root)` -> `{ rules, mode, errors }`. DOM
  hooks: `[data-permissions]`, `[data-permissions-file=user|project|local]`,
  `[data-permissions-mode]`, `[data-permissions-list=allow|ask|deny]`,
  `[data-rule]`, `[data-permissions-add=<list>]`, `[data-permissions-save]`,
  `[data-permissions-effective]`, `[data-effective-rule]` with `data-list` and
  `data-scope`, `[data-effective-mode]`.

### Module ownership

- `src/panels/settings/permissions.ts`: rules, validation, merge and precedence.
- `src/panels/settings/permissionsFiles.ts`: file paths, load and save.
- `src/panels/settings/PermissionsEditor.tsx`: the tab.
- The Projects panel keeps owning `permissions.additionalDirectories`
  (`project_additional_dirs`); this editor only preserves it.

### Out of scope

Suggesting rules from transcripts; matching a concrete tool call against the
rules (the Effective view lists and orders, it does not evaluate patterns).

## Session context (added 2026-12-14)

What every session pays: the instruction files a Claude Code session started
in a folder has loaded before the user types anything, with their size, so the
stack can be trimmed. On the author's machine a session in
`~/Develop/lab/kansei` loads about 5k tokens of files: `~/.claude/CLAUDE.md`,
two of the three rules under `~/.claude/rules/qring/` (the third has
`paths:`), `~/Develop/CLAUDE.md` with its imports `PROJECTS.md`, `FOCUS.md`
and `SCHEDULE.md`, the project's `CLAUDE.md` and the project's `MEMORY.md`.
Read only: nothing here writes.

### Load rules (from https://code.claude.com/docs/en/memory, read 2026-12-14)

- Order: the managed policy `CLAUDE.md` (Linux `/etc/claude-code/CLAUDE.md`,
  macOS `/Library/Application Support/ClaudeCode/CLAUDE.md`, Windows
  `C:\Program Files\ClaudeCode\CLAUDE.md`), the user `~/.claude/CLAUDE.md`,
  the user rules `~/.claude/rules/**/*.md` (before project rules), then each
  directory from the highest down to the cwd (the filesystem root is skipped):
  `CLAUDE.md`, `.claude/CLAUDE.md`, the directory's `.claude/rules/**/*.md`,
  `CLAUDE.local.md` (appended after `CLAUDE.md` at that level). Subdirectory
  `CLAUDE.md` files load on demand and are not listed.
- Rules: `.md` files found recursively, symlinks followed. A `paths:`
  frontmatter makes a rule load only when Claude touches a matching file; the
  frontmatter is removed before loading. Unparseable YAML loads the rule as
  if it had no `paths`.
- Imports: `@path` anywhere in the text, relative to the file that contains
  it, absolute or `~/`, at most four hops; a backslash escapes a space; a
  quoted path is not imported; Markdown code spans and fenced code blocks are
  skipped. Imports load together with the file that names them.
- Block-level HTML comments are stripped before the content is injected
  (comments inside code blocks are kept).
- Auto memory: `~/.claude/projects/<project>/memory/MEMORY.md`, `<project>`
  derived from the git repository (all worktrees share one dir; outside git,
  the project root), the first 200 lines or 25 KB, whichever comes first.
  Topic files load on demand. `autoMemoryEnabled` turns it off,
  `autoMemoryDirectory` moves it.
- Claude Code skips a `CLAUDE.md` over 4 MiB.
- AGENTS.md: by default read only when no `CLAUDE.md`, `.claude/CLAUDE.md`
  or `CLAUDE.local.md` is in the cwd or above (the user and managed files do
  not count); the "Project instructions" setting
  (`pluginConfigs["cc-plugin-agents-md@builtin"].options.instructionFiles`,
  user settings only) can read both, `CLAUDE.md` only, or `managed-only`
  (managed file and auto memory).

Where the docs are silent, Kansei assumes (and says so here):
- every directory on the path contributes its `.claude/rules` (not only the
  cwd); rules are ordered after `.claude/CLAUDE.md` in their directory;
- imports are expanded in rules and imported files too, and parsed after
  HTML comments are removed; an on-demand rule's imports are not listed;
- HTML comments are stripped from every file except `MEMORY.md` (the
  author's rules have them stripped in a live session, which matches);
- an `@` starts an import only at the start of a line or after whitespace,
  and the path starts with a letter, digit, `.`, `/`, `~`, `_` or `-`; a path
  that does not exist is retried without trailing punctuation (`@README.md.`);
- 25 KB is 25,000 bytes and the memory cut falls at the last line break within
  it;
- the same file reached twice loads once (a repeat import is "already loaded
  above"); binary files (invalid UTF-8 or a NUL byte) are skipped;
- external imports (outside the cwd) are counted as loaded: Kansei cannot see
  whether the approval dialog was accepted;
- not modelled: `claudeMdExcludes`, `--add-dir` with
  `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD`, the managed `claudeMd`
  settings key, `CLAUDE_CODE_DISABLE_AUTO_MEMORY` (a session's environment is
  not Kansei's), and the external-symlink approval for project rules.

### Rust (`src-tauri/src/context.rs`)

```ts
type ContextKind = "managed" | "user" | "rule" | "ancestor" | "project" | "local" | "import" | "memory";
type ContextItem = {
  path: string;          // absolute, as Claude Code reaches it (lexical)
  kind: ContextKind;     // ancestor = a folder above the cwd, project = the cwd itself
  parent: string | null; // imports: the file whose @path named it
  depth: number;         // import hops (0 for launch files)
  bytes: number; chars: number; lines: number;                  // the file on disk (0 when missing)
  loadedBytes: number; loadedChars: number; loadedLines: number; // what reaches the context
  capped: boolean;       // MEMORY.md over its cap
  onDemand: boolean;     // a rule with paths:
  counted: boolean;      // in the total before the first message
  note: string | null;
  editable: boolean;     // files::allowed(path, Write) is ok
};
context_stack(cwd: string): Promise<ContextItem[]>   // load order
context_read(cwd: string, path: string): Promise<string>
```

- `context_stack` canonicalises `cwd` (an absolute existing folder, else an
  error) and walks the rules above. Everything else is an item, never an
  error for the whole call: a missing import ("Not found: Claude Code skips
  it"), a directory ("A directory: not imported"), a cycle ("Import cycle:
  this file is already being loaded"), a repeat ("Already loaded above:
  counted once"), a fifth hop ("More than four import hops deep: not
  loaded"), a file over 4 MiB, a binary import, MEMORY.md with auto memory
  off ("Auto memory is off in settings: not loaded"). Those have
  `counted: false` and `loaded*` 0. An on-demand rule has `counted: false`
  with `loaded*` set to what it would load. A launch file reached again under
  another role (home's `.claude/CLAUDE.md` is the user file, home's
  `.claude/rules` the user rules) is not repeated.
- `loaded*`: the text after the rule frontmatter and block HTML comments are
  removed; MEMORY.md cut to 200 lines then 25,000 bytes. `chars` are Unicode
  scalar values; `lines` is the number of lines (a final newline does not
  add one).
- Memory dir: `autoMemoryDirectory` (absolute or `~/`) and
  `autoMemoryEnabled` from `~/.claude/settings.json`, then the cwd's
  `.claude/settings.json` and `.claude/settings.local.json` (later wins);
  otherwise `~/.claude/projects/<encode(repo root)>/memory`, where the repo
  root is the folder holding `.git` (a worktree's `.git` file is followed to
  the main repository through `commondir`) and `encode` is `memory::encode`.
- `context_read` recomputes the stack for `cwd` and returns the text of the
  listed item with that exact `path` and `bytes > 0` (lossy UTF-8, at most
  32 MiB); anything else, and `~/.claude/.credentials.json` always, is
  refused. It lets the editor show files outside the allowlist (ancestors'
  imports, the managed file) without widening the allowlist: only files a
  session in that folder would load anyway can be read.
- The walk is pure over an `Env` (home, claude dir, managed path, mode, memory
  dir) and an `editable` predicate, so the tests run on temp dirs: chain
  order, AGENTS.md modes, nested and `~/` imports, cycle and repeat, missing,
  directory and too-deep imports, path-scoped rules (list and inline forms,
  frontmatter not loaded), the memory caps (lines and bytes), memory off,
  HTML comments hiding an import, oversized and binary files, home's
  `.claude` counted once, the import parser, frontmatter, worktree memory
  root, settings, `context_read` refusals, the JSON shape.

### Front end

- `src/panels/context/model.ts` (pure, `model.test.ts`): `estimateTokens`
  (characters / 4, rounded), `compactNumber`, `aboutTokens` ("about 1.2k
  tokens"), `sectionOf` (counted, onDemand, skipped), `sortItems` (counted
  largest first by `loadedChars`, then on-demand largest first, then the
  not-loaded ones in load order; ties keep load order), `totals`,
  `maxLoaded`, `barPercent` (relative to the largest counted item, at least
  1 % for a non-empty file, capped at 100), `kindLabel` ("user rule" under
  `~/.claude/rules`), `linesLabel` ("200 of 250 lines" when capped),
  `importedBy`, `headline`, `canOpen` (`bytes > 0`).
- `src/panels/context/ContextSheet.tsx`: `openContextSheet(cwd)` (false while
  another overlay is open) shows a wide `Sheet` titled "Session context" with
  the folder as subtitle. Top: "about N tokens before your first message",
  then "N files, M lines" (plus the on-demand rules' estimate), then the muted
  line "Not counted: tool and MCP server definitions, the skills list and the
  system prompt, which Kansei cannot measure from files. Tokens are estimated
  as characters / 4." Sections "Loaded at launch", "On demand (not in the
  total)", "Not loaded", each row a button: tildified path, kind chip
  (memory in the accent), about N tokens, lines, a 4 px bar (accent for
  counted, muted for on demand), "imported by <file>" and the note. A click
  opens the file in the editor sheet; for `editable: false` read only through
  `context_read` with the note "Outside the files Kansei edits: view only.";
  closing the editor (Esc, backdrop, X) reopens the context sheet.
- `EditorSheet` options: `load?: () => Promise<string>` (read through it
  instead of `fs_read_text`) and `onClosed?: () => void` (called after the
  overlay is cleared).
- Entry points: a Projects row action (ScrollText icon, disabled for a
  missing folder) and the palette command "Show session context" (id
  `tab:context`, Tabs group after Rename tab, hint the active tab's folder,
  disabled "No tab open"), through `PaletteActions.showContext(cwd)`.
- `src/lib/ipc.ts`: `context.stack(cwd)`, `context.read(cwd, path)`,
  `ContextItem`, `ContextKind`.
- Dev driver: `t.context.{stack, read, open}` and the pure helpers of
  `model.ts`. DOM hooks: `[data-context-sheet]`, `[data-context-total]`,
  `[data-context-not-counted]`, `[data-context-section]`,
  `[data-context-path]` (with `data-counted` on counted rows).

### Docs

README (Projects line, the Session context paragraph under Projects and
workspaces, the palette paragraph), CHANGELOG under Unreleased.

## Find in terminal (added 2026-12-14)

Search a terminal's scrollback with a small find bar, as in an editor. Uses
`@xterm/addon-search` 0.16 (released with `@xterm/xterm` 6.0.0, as the fit,
web-links and webgl addons in use).

### Model (`src/app/find.ts`, pure, tested in `find.test.ts`)

```ts
type FindState = { open: boolean; query: string; caseSensitive: boolean; regex: boolean;
                   results: { index: number; count: number } | null };   // index -1: none selected
```

- One `FindState` per tab key in `findAtom` (`src/app/findState.ts`); a tab
  without one has `EMPTY_FIND`. Closing the bar keeps the query and the
  toggles, so reopening on the same tab restores them; closing the tab drops
  its state.
- `queryError(query, regex)`: "Invalid pattern" when the regex does not
  compile with the addon's flags, "Matches empty text" when it matches ""
  (the addon skips empty matches, so such a pattern finds nothing useful);
  null for plain text. An erroring query is not searched.
- `counterText(state)`: "" without a query or before a search, the pattern
  error, "No results" (danger tone), "3 of 17", "17 matches" / "1 match"
  while none is selected, and "1000+" as the total from the highlight limit
  (`HIGHLIGHT_LIMIT`, the addon's default).
- `matchColors({ bg, accent, warn })` from the CSS tokens: every match is the
  accent mixed 30 % into the background with an accent outline, the selected
  match the warn colour at 45 % with a warn outline. All `#rrggbb` (the addon
  requires it for backgrounds; `toHex6` reads `#rgb`, `#rrggbb`,
  `#rrggbbaa` and `rgb()`, else the default dark tokens), so every theme and
  preset works without a hard-coded colour. `searchOptions(flags, colors,
  incremental)` builds the addon options with decorations on, which the
  results event needs.

### Terminal

`ensureEntry` in `src/app/terminals.ts` loads one `SearchAddon` per terminal
when it is created (`Entry.search`). The addon re-runs the search 200 ms after
new output while a query is active, so the counter follows a streaming tab.

### Behaviour (`src/app/findState.ts`, `src/app/FindBar.tsx`)

- Ctrl+Shift+F (shortcut action `find`, code KeyF; not swallowed by xterm, as
  every shortcut) or the palette's "Find in terminal" (Tabs group, id
  `find:open`, hint Ctrl+Shift+F, disabled "No tab open") opens the bar on the
  focused pane's tab: the right pane's tab while split and the right pane has
  focus, else the active tab. With a sheet open it toasts "Close the open sheet
  first"; without a tab "No tab open". When the bar is already open the
  shortcut focuses its input again with the query selected.
- The bar sits in the tab's pane (`TerminalView`), top right, above the
  terminal; each pane of the split has its own. Input (label "Find in
  terminal", placeholder "Find"), the counter, "Match case" and "Use regular
  expression" toggles (`aria-pressed`), Previous (Shift+Enter) and Next
  (Enter) buttons (disabled without matches) and Close (Esc).
- Typing searches as you type (`findNext` with `incremental`, which keeps the
  current match while it still matches); Enter = next, Shift+Enter =
  previous, both wrap. Toggling a flag searches again with the same query.
  Esc in the input closes the bar, clears the highlights and the selection and
  focuses the terminal.
- Window shortcuts keep working while the input has focus (they are handled
  in the window's capture phase, as for the scratchpad editor).
- Accessibility: a visually hidden `<label>` for the input, `aria-label` and
  `title` on every button, the counter in a `role="status"` `aria-live="polite"`
  region, `aria-invalid` on the input for a pattern error.
- A theme change (`themeTickAtom`) re-highlights open searches in the new
  colours.
- Dev driver: `t.find.{open, close, query, flag, next, prev, state, counter,
  run, targetKey, findAtom, counterText, queryError, matchColors}`;
  `t.find.run(q, flags?)` opens the bar, sets flags and query, waits 250 ms and
  returns `state()` (with the counter text); `t.find.counter()` reads the
  rendered counter.

### Module ownership

`src/app/find.ts` (pure rules), `src/app/findState.ts` (atoms and actions),
`src/app/FindBar.tsx` (the bar), the addon in `src/app/terminals.ts`, the
shortcut in `shortcuts.ts` / `keyboard.ts`, the command in
`src/app/palette/commands.ts`. No Rust.

### Tests

`find.test.ts`: pattern errors, counter texts and tones, colour normalising
and mixing with fallbacks, option mapping. `shortcuts.test.ts`: Ctrl+Shift+F
maps to `find`, Ctrl+F does not. `commands.test.ts`: the command, its hint and
its disabled reason.

### As implemented (2026-12-14)

- Addon 0.16 stores the new options before comparing them with the last
  ones, so a flag change with the same query never re-highlighted (the counter
  kept the old total). `setFindFlag` clears the decorations first, which drops
  the addon's cached term and forces a fresh highlight.
- The match nearest the top right corner can sit under the bar; Enter moves
  on as usual.

## Model breakdown (added 2026-12-14)

See which model did the work. The routing rule is that the main session runs
on the top model and plans while subagents on cheaper models do the legwork;
this shows whether that is what happens: per model and as one number, the
share of output tokens written by the main thread and by subagents. Tokens
only, no prices.

### Transcript layouts (both are read)

- Current Claude Code: each subagent run is its own file,
  `<project>/<sessionId>/subagents/agent-<agentId>.jsonl`. Every line has
  `isSidechain: true` and `agentId`; assistant lines carry `message.model`
  and `message.usage` like the main thread's, one line per content block with
  the same `message.id`. Beside it, `agent-<agentId>.meta.json`:
  `{ agentType, description, toolUseId, spawnDepth, parentAgentId?, model?,
  ... }` (`model` is what was asked for, often an alias such as `sonnet`, so
  models always come from the messages). Other files in `subagents/` (a
  `model-calls/` folder of `.record` files) are not transcripts.
- Older Claude Code: the runs' lines sit inside the main transcript with
  `isSidechain: true`, chained by `parentUuid` from a root user line whose
  `parentUuid` is null and whose content is the run's prompt, with or without
  `agentId`. None on the author's machine any more; covered by fixtures.
- The main thread starts a run with a `tool_use` block named `Agent` (`Task`
  in older versions), input `{ subagent_type, description, prompt, model?,
  ... }`.

### Usage index (`src-tauri/src/usage.rs`, index version 2)

- `<sessionId>.json` gains `subagents`, the same `Ymd -> model -> UsageBucket`
  shape as `days` holding the part of it that subagents did: turns read from a
  subagent transcript or from a sidechain line (`isSidechain: true`) of the
  main transcript. Absent when empty. Turn counting is unchanged.
- `INDEX_VERSION` is 2: a version 1 manifest loads as empty, so the first
  refresh after the upgrade rebuilds every session file instead of reading
  one without the split. A version 1 session file still parses (`subagents`
  defaults to empty) if it is read before that refresh.
- `UsageDay` gains:

  ```ts
  subagents: UsageBucket;                       // the part of total that subagents did
  subagentModels: Record<string, UsageBucket>;  // the part of models; models without subagent turns are absent
  ```

### Session breakdown (`src-tauri/src/breakdown.rs`)

- `session_breakdown(sessionId) -> SessionBreakdown`, on a blocking thread;
  `sessionId` must look like a UUID ("not a session id" otherwise), "this
  session has no transcript" when no `<projects>/*/<sessionId>.jsonl` exists.

  ```ts
  type SessionThread = {
    kind: "main" | "subagent";
    agentId: string | null;        // agent-<id>.jsonl or the lines' agentId; null for main and older runs without one
    agentType: string | null;      // subagent_type
    description: string | null;
    parentAgentId: string | null;  // the run that started a nested run
    depth: number;                 // 0 main, 1 started by main, 2 started by a run
    models: Record<string, UsageBucket>;  // full model id -> tokens
    total: UsageBucket;
    toolUses: number;
    startTs: number | null;        // epoch ms of the thread's first timestamp
  };
  type SessionBreakdown = {
    sessionId: string;
    main: SessionThread;
    subagents: SessionThread[];    // start order, runs without a timestamp last
    total: UsageBucket;            // main plus every run
    files: number;                 // transcripts read
    bytes: number;                 // their size
  };
  ```

- Files: every `<projects>/<encoded>/<sessionId>.jsonl` (a renamed project's
  second dir is the same session) and the `*.jsonl` up to two levels below
  `<projects>/<encoded>/<sessionId>/`, symlinks not followed (as in the
  indexes). Main transcripts first, then run files in path order.
- Turns as in the usage index: one per `message.id`, the last streamed line
  of an id wins, `<synthetic>` is not counted, no `message.model` counts as
  `unknown`; a line without `message.usage` is no turn but its tool uses
  count. A message id belongs to the first thread that has it (main first).
  Tool uses: `tool_use` blocks of the thread's assistant lines, one per block
  id.
- A run file's type, description, depth (`spawnDepth`, default 1) and parent
  come from its `meta.json`; a missing type or description is taken from the
  main thread's Agent call named by `toolUseId`. Older sidechain runs inside
  the main transcript: a sidechain line joins the run of its `agentId`, else
  the run of its `parentUuid`, else starts a run; such a run takes the type
  and description of the main thread's Agent / Task call whose `prompt`
  equals its first user prompt, else of the next unused call in order.
- No cap on size, as for search and usage: transcripts are streamed line by
  line (`transcripts::for_each_line`), lines starting with `{"type":"` that
  are not user or assistant are dropped unparsed, and serde skips every field
  it does not need (text, thinking, tool results, tool inputs other than an
  Agent call's) without keeping it. Malformed lines and content of unknown
  shape are skipped. Measured on the author's largest session (134
  transcripts, 2.9 GB, 133 runs): 2.6 s in a release build; a 15 MB session
  with 7 runs 16 ms.
- Tests (fixture JSONL in temp dirs): main only, separate-file runs with
  meta (start order, nested run, type from the call, a `model-calls` file
  ignored), sidechain runs inside the main transcript (parentUuid chains,
  prompt matching, agentId grouping), a message without usage, an unknown
  model, malformed lines and odd content, id ownership and a session found
  under two project dirs. usage.rs: the subagent split per day and model, a
  sidechain line in the main transcript, the version 1 rebuild.

### Front end

- `src/panels/shared/models.ts` (pure, `models.test.ts`): `shortModel(id)`
  strips a `claude-` prefix and a `-YYYYMMDD` or `@YYYYMMDD` suffix by rule,
  never from a list of names (`claude-sonnet-4-5-20250929` -> `sonnet-4-5`,
  `claude-fable-5-2` -> `fable-5-2`, `unknown` unchanged); `allTokens(b)`
  (input + cache write + cache read + output); `percent(part, whole)` (whole
  percent, `"<1"` for a tiny part, null without a whole); `outputSplit(total,
  subagents)` -> `{ main, subagents }` whole percentages of output tokens that
  add up to 100 (null without output); `splitLine` -> "main 78 % / subagents
  22 %"; `modelRows(models, subagentModels)` (rows with turns, most tokens
  first, ties by id, each with its subagent part and share of all tokens);
  `sumModels(days)`; `subagentTotal`, `sessionSplit`, `threadModels`,
  `threadLabel` for a breakdown.
- Calendar: a Models block under the Usage block, with a Today (or the picked
  day) / Week or Month / 14 days switch (local state, default the day; Month
  counts the month's own days, not the grid's padding). It shows the split
  line "main N % / subagents M % of output" (title: the output tokens of
  each), then one row per model: short id, share of all tokens with a thin
  accent bar, and "in · write · read · out" plus "sub N %" (the subagents'
  share of that model's output) when subagents used it; the title has the
  full id, exact numbers and turns. It replaces the day's "models:" line; the
  day line, project rows and strip are unchanged. `daysIn(usage, dates)` in
  `calendar/usage.ts` picks the loaded days (tested). Nothing renders when the
  scope has no usage.
- Sessions panel: rows with a transcript get a chevron before the time;
  expanding a row reads `session_breakdown` (on expand only) and shows, in an
  indented block: the split line (or "Reading 14 MB..." while it runs, or the
  error), a refresh button that reads again, the main thread, then each run in
  start order indented by depth: label (agent type, "subagent" when unknown,
  "main"), the short models in the accent colour, the description, and "in ·
  out · turns · tools"; the title has the full ids, exact numbers, agent id
  and start time. "N subagent runs" closes the block; a session without runs
  shows only the main line (and "main 100 % / subagents 0 %").
- `src/panels/sessions/breakdown.ts` (`breakdown.test.ts`): `breakdownsAtom`
  (id -> `{ bytes, at, data }`), `breakdownLoadingAtom`, `loadBreakdown(id,
  transcriptBytes, force?)` (concurrent calls share one read) and
  `isFresh`: a result is reused while the main transcript keeps its size, and
  for at least 60 s while it grows, so an expanded live row does not reread a
  large session on every 15 s list refresh. Collapsing keeps the cache.
- `src/lib/ipc.ts`: `sessions.breakdown(sessionId)`, `SessionThread`,
  `SessionBreakdown`, and the two new `UsageDay` fields.
- Dev driver: `t.breakdown.{load, breakdownsAtom, loadingAtom, shortModel,
  modelRows, sumModels, outputSplit, sessionSplit}`.

### Docs

README Sessions and Calendar usage paragraphs, CHANGELOG under Unreleased.

## Plugins (added 2026-12-14)

A sidebar panel, after Skills, listing the installed Claude Code plugins: what
each adds to a session, whether it is enabled and which settings file decides
it, with a switch that writes `enabledPlugins`. Until now plugins showed only as
read-only MCP servers in the MCPs panel.

### What the docs and the files say (checked 2026-12-14)

- Docs: https://code.claude.com/docs/en/plugins (overview, scopes),
  https://code.claude.com/docs/en/plugins/manifest-reference (plugin.json,
  standard layout, which keys replace, add to or merge with a default),
  https://code.claude.com/docs/en/plugins/loading (ids, enabledPlugins sources
  and precedence, files on disk), https://code.claude.com/docs/en/plugins/cli-reference
  (`claude plugin install|uninstall|enable|disable|update`, `/reload-plugins`).
- Id: `<name>@<marketplace>`, the key in `installed_plugins.json` and in
  `enabledPlugins`. `@inline`, `@skills-dir` and `@synced` are reserved origins
  (session plugins, `~/.claude/skills` plugins, claude.ai sync); they have no
  install record and are not listed.
- Enabled state: `enabledPlugins: { "<id>": true | false }` in a settings file.
  Sources, lowest precedence first: user `~/.claude/settings.json`, project
  `<project>/.claude/settings.json` (shared, committed), local
  `<project>/.claude/settings.local.json` (you, this repo), the `--settings`
  flag, managed (`/etc/claude-code/managed-settings.json` on Linux). They merge
  key by key: the highest source that mentions the id wins. With no entry,
  `defaultEnabled` applies (marketplace entry over plugin.json, default true).
- On disk: `~/.claude/plugins/installed_plugins.json` (`{ version: 2, plugins:
  { id: [ { scope, installPath, version, projectPath?, installedAt,
  lastUpdated } ] } }`), `known_marketplaces.json` (`{ name: { source,
  installLocation, lastUpdated, autoUpdate? } }`),
  `cache/<marketplace>/<plugin>/<version>/` (the install path),
  `marketplaces/<name>/` (clones), `data/<id>/`.
- Plugin folder (standard layout): `.claude-plugin/plugin.json` (optional),
  `skills/<name>/SKILL.md`, `commands/*.md`, `agents/**/*.md`,
  `hooks/hooks.json` (`{ "hooks": { Event: [...] } }`), `.mcp.json`, `.lsp.json`,
  `output-styles/`, `workflows/*.js`, `themes/*.json`,
  `monitors/monitors.json`, `bin/`. Manifest keys `commands`, `agents`,
  `outputStyles`, `workflows`, `experimental.themes`, `experimental.monitors`
  replace the default folder; `skills` adds to `skills/`; `hooks`,
  `mcpServers`, `lspServers` merge with the default file. Paths start with
  `./` and must stay inside the plugin. Without plugin.json a marketplace
  entry can be the manifest (the official `rust-analyzer-lsp` has no
  plugin.json; its LSP server is in the entry).
- A running session picks up an enable or disable done outside `/plugin`
  after `/reload-plugins` in it, or at its next start.

### Rust (`src-tauri/src/plugins.rs`)

| command | args | returns |
|---|---|---|
| `plugins_list` | `{ project?: string }` | `PluginsReport` (see ipc.ts) |

- `project` is the active project's root; `<project>/.claude/settings.json`
  must pass the files allowlist (read). Without it only user and managed
  settings are read.
- `PluginsReport { plugins, missing, marketplaces, installedFile, settings: { user, project, local, managed }, notes }`.
- `Plugin { id, name, marketplace, namespace, displayName, version,
  installPath, scope, projectPath, installs, description, author, homepage,
  license, manifestPath, manifestSource: "plugin" | "marketplace" | "none",
  defaultEnabled, enabled, enabledBy, states: { user, project, local, managed },
  contents, notes }`, in installed_plugins.json order. `contents` has
  `skills`, `commands`, `agents`, `outputStyles`, `workflows`, `themes` as
  `{ name, description, path }` items (`path` null for an inline command;
  names and descriptions from the Markdown frontmatter, commands named after
  their file) and `hooks` (event names), `mcpServers`, `lspServers`,
  `monitors`, `bin` as names. `namespace` is the manifest `name` (what
  `/namespace:item` uses), else the id's name. `enabledBy` is null when the
  default applies.
- An id with several installs is shown from the install for this project
  (project or local scope with this `projectPath`), else the user install,
  else the first; `installs` lists them all.
- `missing`: ids set `true` in some settings file with no install record
  (the docs' "enabled in project settings but not installed").
- `marketplaces`: `known_marketplaces.json` (source type and repo, url, path
  or package), plus names only declared in some `extraKnownMarketplaces`
  (`known: false`); `declaredIn` lists the settings files that declare each,
  `installed` counts its installed plugins.
- Tolerance: a missing or invalid installed_plugins.json, settings file or
  known_marketplaces.json is a report note, never an error; a missing or
  malformed plugin.json is a plugin note and the plugin is still listed from
  its folder (or its marketplace entry). Paths that escape the plugin or do
  not exist are noted with the docs' wording (`<key> path escapes plugin
  directory: <path>`, `<key> path not found: <path>`), as is a manifest key
  that hides an existing default folder.
- Reads stay below `~/.claude/plugins` (as written and with symlinks resolved;
  an install path elsewhere is listed with a note and its files are not read),
  and inside each plugin's root. The one exception is the marketplace's own
  `.claude-plugin/marketplace.json` at the `installLocation` recorded in
  `known_marketplaces.json`, read for the plugin's entry. JSON over 8 MiB is
  skipped, Markdown is read for 16 KiB of frontmatter, at most 500 items per
  kind. When the marketplace is a local directory and the entry's source a
  relative path, a note says Claude Code loads the plugin in place from there
  (the docs' in-place rule) and that the files listed are the install copy.
- Never writes, never runs `claude`.
- Tests (temp homes): every default folder; manifest replace, add and merge
  rules with inline commands, hooks, MCP and LSP servers, bundles and
  monitors; escape and missing paths; malformed plugin.json; marketplace
  entry as the manifest; an install outside the plugins dir; precedence over
  user, project, local and managed; missing ids; marketplaces; the primary
  install per project; in-place loading; unreadable files; frontmatter forms;
  a symlink out of a plugin.

### Panel (`src/panels/plugins/`)

- Registry: `{ id: "plugins", label: "Plugins", icon: Puzzle }` after Skills.
  No shortcut (see Keyboard); the palette lists "Open Plugins" in the Panels
  group like every panel.
- `PluginsPanel.tsx`: the User / project scope switch; in the project scope a
  second switch picks the file, `settings.json` (shared, the default) or
  `settings.local.json` (you only; wins over settings.json). A search box
  (every word must match the id, names, description, author or the name of
  any contributed item). A muted line names the file the switch writes and
  says a running session picks the change up after `/reload-plugins` or at its
  next start. Plugins are grouped by marketplace (sorted, plugins by display
  name). A row: chevron, display name, version chip (hex cut to 7), install
  scope chip when not user, description (2 lines), one chip per non-empty
  kind ("40 skills", "3 hook events"), "from User" / "default" when the value
  is inherited, a warn chip when a higher source overrides the value shown
  ("Local: off"), a notes chip; the enabled switch on the right, always
  visible. The name is muted when sessions here get the plugin off.
- Detail (click the row or chevron): id, author, license and homepage, the
  effective state and its deciding file (and each source that sets it),
  installs with scope, project, version and last update, the folder with an
  "Open plugin.json" action (read only), then one group per kind: skills,
  commands and agents (and output styles, workflows, themes) with their
  invocation (`/ns:skill`, `/ns:command`, `ns:agent`) and description, each
  opening its file in the editor sheet read only with the note "Installed by
  a plugin. Claude Code manages this file; Kansei only shows it." (groups
  over 10 fold to 8 with "Show all n"); hook events, MCP servers ("Show in
  MCPs"), LSP servers, monitors and executables as chips; the notes; the
  update and uninstall commands for the install shown, with copy buttons
  (`--scope` and a `cd <project> &&` prefix for project and local installs);
  "Clear the <scope> setting" when the selected file has an entry.
- The switch: `setEnabled(path, id, value)` in `state.ts` re-reads the
  settings file, applies `applyEnabled` (sets or, with null, removes
  `enabledPlugins[id]`, every other key kept in order; a non-object
  `enabledPlugins` is refused) and writes it with the shared `writeJson`
  (`fs_write_text`, so the files allowlist applies). It shows the value seen
  from the selected scope: the highest source at or below it, else the
  default (`switchState`). Then `plugins_list` runs again. Kansei never
  installs, updates or removes a plugin and never runs `claude plugin`.
- "Enabled, not installed": each missing id with its install command (project
  scope with a `cd` when only a project file enables it). "Marketplaces"
  (collapsible, read only): name, source, installed count, auto-update,
  "not fetched", the settings files that declare it, last fetch. A footer
  shows `claude plugin install <name>@<marketplace>` to copy.
- `model.ts` (pure, `model.test.ts`): `groupByMarketplace`, `searchPlugins`,
  `switchState`, `applyEnabled`, `contentSummary`, `kindLabel`, `invocation`,
  `cliCommand`, `shellQuote`, `sourceLabel`. `state.ts`: `reportAtom`,
  `focusAtom`, `loadPlugins(project)`, `showPlugin(id)`, `setEnabled`.
- MCPs panel: plugin server rows gain "Show in Plugins" (`showPlugin`).
- Dev driver: `t.plugins.{load, show, setEnabled, reportAtom, focusAtom,
  model}` and `t.ipc.plugins`. DOM hooks: `[data-plugin-id]` (with
  `data-enabled="on|off"`), `[data-plugin-detail]`, `[data-plugin-kind]`,
  `[data-plugin-missing]`, `[data-plugin-marketplaces]`, `[data-copy-command]`.
- `src/app/shortcuts.ts`: `DIGIT_PANELS` (ids for Ctrl+Shift+1..9,0);
  `panelShortcut(id)` no longer takes the nav index; the "section" shortcut
  action is gone (digits are "panel" actions).

### Docs

README Panels list and Keyboard, CHANGELOG under Unreleased.

## File watching (added 2026-12-15)

Panels used to learn about changes on disk from timers (Projects and Sessions
every 15 s, Calendar activity and usage every 5 min, the Today strip's usage
check every minute) or from their Refresh button; the other panels went stale
while open. Now one inotify watcher in the Rust core reports which **area**
changed, and every mounted panel reloads the data of its areas. The watcher
never reports paths or contents, and Kansei works fully with it off.

### Areas

An area is a set of paths. A path belongs to the first matching row; one event
can belong to two areas only when the selected project is home or a workspace
root (then both rules apply). `<p>` is the selected project's root (the active
tab's `projectAtom.root`), `<r>` each workspace root the last `workspace_scan`
found (`prefs.workspaceRoots` that exist). Every configured folder is
canonicalised before planning (see Commands), so `<p>` and `<r>` are real
paths.

| area | paths (what is reported) | inotify watches | panels |
|---|---|---|---|
| `user` | `~/.claude/{settings.json, settings.local.json, CLAUDE.md}`; `~/.claude/agents/*`, `~/.claude/workflows/*`, `~/.claude/rules/**`, `~/.claude/skills/<name>` and `~/.claude/skills/<name>/*`; `~/.claude/plugins/{installed_plugins.json, known_marketplaces.json}`; each of those folders appearing or going | `~/.claude` (non-recursive), `agents`, `workflows`, `plugins` (non-recursive), `rules` (recursive; a symlinked `rules` folder itself is followed, links below it are not), `skills` and each real (non-link) skill folder (non-recursive) | Agents, Skills, Rules, Workflows, Hooks, Settings (Claude, Permissions), Plugins (user scope), MCPs (the read-only plugin servers) |
| `mcp` | `~/.claude.json` only (`.claude.json.kansei-bak` and every other home entry are ignored) | home (non-recursive: the file is replaced by rename, so a watch on its inode would go deaf) | MCPs |
| `sessions` | `~/.claude/projects/**` except `<encoded>/memory` and below (a `<encoded>` folder itself added, removed or renamed is `sessions` and `memory`); `~/.claude/sessions/*`; `~/.claude/history.jsonl` | `~/.claude/projects` (recursive), `~/.claude/sessions` (non-recursive), `~/.claude` (shared) | Sessions, Projects (sessions, LIVE badges, last activity), Calendar (activity and usage, at most every 5 min), Today strip usage |
| `memory` | `~/.claude/projects/<encoded>/memory` and everything below it (classified by path before `sessions`) | shared with `sessions` | Memory (list and graph), Projects (memory counts) |
| `project` | `<p>/{CLAUDE.md, CLAUDE.local.md, .mcp.json}`, `<p>/.claude` itself, `<p>/.claude/{settings.json, settings.local.json}`, `<p>/.claude/agents/*`, `<p>/.claude/rules/**`, `<p>/.claude/skills/<name>[/*]` | `<p>` and `<p>/.claude` (non-recursive), `agents` (non-recursive), `rules` (recursive; the folder itself followed when it is a link, links below it not), `skills` and each real skill folder (non-recursive) | project scope of Agents, Skills, Rules, Hooks, Settings, Permissions, Plugins, MCPs; `projectAtom` (`exists` flags, refreshed app-wide); Projects |
| `projects` | in `<r>`: a folder entry added, removed or renamed, except dot names and `*.md` files; in a direct subfolder `<r>/<d>`: a folder added, removed or renamed, or one of the markers (any kind of change that adds, removes or renames it) `.git`, `.claude`, `CLAUDE.md`, `.mcp.json`, `pnpm-workspace.yaml`, `apps`, `packages` | `<r>` and each direct real subfolder that the scan does not skip (dot names, `node_modules`, `target`, `dist`, `build`, `out`), non-recursive | Projects |

Not watched: `~/.claude/commands` (no panel lists it), the plugin cache trees
under `~/.claude/plugins` (thousands of folders; only the two metadata files
are read for areas), anything deeper in a project tree than the table says
(`node_modules`, `target`, `.git` and a project's own files are never watched),
and the files a symlinked skill or a link inside `rules` points at (links
are not followed; the link itself appearing or going is seen). The `rules`
folder itself and the configured folders are the exception: a watch on a
link watches its target.

Renames: inotify gives each side of a rename on its own. The new name is
looked at (`symlink_metadata`): a folder counts as a folder, anything else
(an editor's atomic save, a lockfile) as a file, so it is a `projects` event
only for a marker name. The old name waits up to 100 ms for its new name
(same notify tracker) and is then classified as the new name was; an old
name whose new name never comes (moved out of every watched folder) cannot
be looked at and counts as a folder.

What `projects` does not see, so the Projects panel keeps a 60 s timer for it
(15 s, as before, while the watcher is off or failing for its areas): markers
two or more levels below a root (wrapper groups such as `products/mineui`,
monorepo `apps/*` and `packages/*`), the `CLAUDE.md` / `.claude` / `.mcp.json`
/ `.git` facts of pinned or session-only folders outside every root, a Claude
process that died without removing its `~/.claude/sessions/<pid>.json` (the
LIVE badge is a pid check), and the relative times ("5 min ago"). Sessions
keeps a 60 s timer (15 s while off) for the same pid check, the pty list
("in tab X") and relative times.

Missing folders: a folder in the table that does not exist yet is not
watched; its parent always is (`~` for `~/.claude`, `~/.claude` for its
subfolders, `<p>` for `<p>/.claude`, `<p>/.claude` for its subfolders, a
skills folder for its skill folders, `<r>` for its subfolders). A missing
workspace root or project root is covered by a non-recursive watch on its
nearest existing ancestor. When a planned folder (or an ancestor of one)
appears, goes or is renamed, the watch set is recomputed (at most once per
500 ms) and the area of that folder is reported. A watched folder that is
removed or renamed leaves the watch set at once (`unwatch`, its entry
dropped): inotify dropped its watch (or kept it on the moved folder), so a
folder recreated under the same name is watched again by the next resync, as
one that never existed would be. A watch a resync adds for a folder that
(re)appeared reports that folder's areas once more, so a file written into
it before the watch existed is not missed.

### Rust (`src-tauri/src/watch.rs`)

- `notify` 9.0.0 (`default-features = false`; Linux uses inotify), one
  `RecommendedWatcher` configured with `with_follow_symlinks(false)` and
  `EventKindMask::CORE` (create, remove, modify; no access events). The plain
  watcher with Kansei's own coalescing, not `notify-debouncer-full`: the
  debouncer coalesces per path with one timeout and keeps a file-id cache
  of every file under a recursive watch (a walk of all transcripts at start
  and on every new folder), while Kansei needs neither paths nor rename
  stitching, only per-area rate limits with two different windows.
- One thread `file-watch` owns the watcher, the classifier and the coalescer.
  The notify handler and the commands send it messages over one channel; it
  waits with `recv_timeout` until the next coalescer deadline. It never
  blocks the async runtime; the commands run in `blocking`.
- Classification (`classify(cfg, kind, path) -> { areas, resync }`, pure):
  paths are compared as configured (canonical, see Commands), first against
  the data dir (as given and canonical: dropped), then `~/.claude.json`, then
  `~/.claude/...` by first component, then `<p>`, then each `<r>`. Only
  create, remove and rename count for `projects` (data and metadata changes
  of entries in a root never change the tree). A notify `Rescan` flag (inotify
  queue overflow) reports every area.
- Coalescing (`Coalescer`, pure, `now: Instant` passed in): trailing edge per
  area. The first event of an idle area arms a deadline at `event + window`;
  later events before it are folded in; at the deadline the area is reported
  and its next deadline is at least `last report + window`. Windows:
  `sessions` and `mcp` 2 s (both churn while a session is busy:
  `~/.claude.json` is rewritten by every running claude), every other area
  500 ms. Areas due at the same moment go out in one event.
- Plan (`plan(cfg) -> Vec<Watch { path, recursive, areas }>`): the table
  above, deduplicated (a recursive entry wins over a non-recursive one for the
  same path), skipping missing folders (their nearest existing ancestor is
  added once, non-recursive) and any folder that is or is inside the data
  dir (by spelling, and by what the path resolves to, so a link into the data
  dir is not planned either). `resync` diffs the plan against the current
  watches (`unwatch` the gone, `watch` the new). `watched` counts the inotify watches the plan asks
  for: one per non-recursive entry, and per recursive entry one per real
  folder below it (counted at resync, links not followed).
- Event `watch:changed` payload `{ areas: string[] }` (area names, sorted,
  nothing else). Event `watch:status` payload `WatchStatus`, sent whenever
  the status differs from the last one sent (a failure at runtime, a resync
  that found or cleared one, the count moving, a configure), so the fallback
  timers and the toast react at once.
- Commands:

| command | args | returns |
|---|---|---|
| `watch_configure` | `{ enabled: boolean, project: string \| null, roots: string[] }` | `WatchStatus` after the watch set was applied |
| `watch_status` | `{}` | `WatchStatus` |

  `WatchStatus { running: boolean, watched: number, failures: { path, reason, areas: string[] }[] }`.
  `areas` on a failure is an addition to the shape asked for: it says which
  panels must fall back to their timers, so one refused folder does not turn
  watching off everywhere. `running` is false while disabled or when the
  watcher could not start (that start failure is a failure entry with the
  home path and every area). Validation, by the rules the other commands
  apply to the same paths: `project` and every root must be absolute with no
  `..`, the project must be a registered project root (the `files.rs`
  allowlist set: terminal cwds, `project_root` results, scanned projects;
  `files::is_project_root`), and each root a workspace root registered by
  `workspace_scan` this run (`workspace::is_workspace_root`, the rule
  `workspace_claude_md` uses); anything else is
  `Err("watch path not allowed: <path>")`. At most 64 roots. The front end
  therefore sends the roots of the last scan (`treeAtom`), not the prefs
  list: a configured root that does not exist is not scanned and not watched
  (its appearance is seen at the next scan: a roots change or the Projects
  timer). Accepted paths are canonicalised (`files::canonical_nearest`: the
  existing part resolved, a missing tail kept), as are home and the data dir,
  so a root given through a link cannot bring the data dir into a watch. Home and the data dir come from the `files.rs` helpers
  `claude_paths` uses (`home_dir`, `app_data_dir`), so a scratch instance
  (`KANSEI_DATA_DIR`) never watches its own data dir and watches only the
  roots its own prefs list (none by default).
- Failures: a refused watch (`ENOSPC` reads as "inotify watch limit reached
  (fs.inotify.max_user_watches)", `EMFILE` for `max_user_instances`, a
  permission error as its OS text) is recorded with the plan entry's path and
  areas, and that entry is retried at the next resync. A recursive watch
  refused partway keeps the folders notify already added; the entry is
  unwatched as a whole, so no watch exists that the status does not count. Errors the handler
  receives later (a new folder under a recursive watch refused) are recorded
  the same way, with the areas of the plan entry that contains the path. A
  resync that succeeds for an entry clears its failure.
- Self-writes (why no write Kansei makes can cause a reload that makes the
  same write again):
  1. Everything Kansei writes on its own lives in the data dir
     (`prefs.json`, `tabs.json`, `workspaces.json`, `schedule.json`,
     `hooks/` and its spool, `search/`, `usage/`, `scratch/`,
     `mcp-health.json`, `kansei.log`, `stalls/`). The data dir is never in the
     plan and its paths are dropped by the classifier before any rule.
  2. Outside it Kansei writes on its own only `<r>/PROJECTS.md`,
     `<r>/SCHEDULE.md` and (once per root, the first scan ever)
     `<r>/CLAUDE.md`, each through a dot-named temp file and a rename. Dot
     names and `*.md` files in a root are not `projects` events. When a root
     is also the selected project its `CLAUDE.md` is a `project` event, and
     every `project` reload is read-only.
  3. Reloads are read-only except the Projects load: its scan writes
     `PROJECTS.md` only when the text differs, so even a reported write would
     render the same text and stop, and `workspaces.json` (data dir) and a
     root's `CLAUDE.md` only for a root it has not seen before.
  4. Every other write (editor saves, MCP edits, hooks, permissions, Claude
     settings, plugin switches, Related dirs in `.claude/settings.json`, a
     transcript delete, the Claude theme in `~/.claude/settings.json` and
     `~/.claude/themes/`) happens on a user action or a theme change, never in
     a reload path. It produces one reload of the affected panels, which reads.
  Test `self_writes_report_no_area` classifies each of these paths (temp file
  and final name) for a config whose root contains the data dir.
- Tests: classification (each area, memory before sessions,
  `~/.claude.json` vs its backup and other home entries, the data dir, dot and
  `*.md` names in a root, markers in a subfolder, a project that is home),
  the plan on a temp tree (a missing folder adds its ancestor, appears on the
  next plan; a symlinked skill folder is not planned; skipped names; the data
  dir inside a root; a symlinked root whose target holds the data dir), the
  coalescer (windows, folding, trailing edge, sessions at 2 s, several areas
  in one report, `next_deadline`), `dropped` (a removed or renamed folder and
  everything below it leaves the watch set), renames (file versus folder, an
  encoded project folder reporting `memory`), `checked` (the registered-path
  rules), and two real watcher tests on a temp dir with generous timeouts (a
  file created in a watched agents folder reports `user`; a folder created
  where one was missing is picked up; agents removed and recreated three
  times, and renamed away and recreated, still reports a file written into
  the new folder, and not one written into the renamed one).

### Front end (`src/app/watch.ts`; pure parts in `src/app/watchGate.ts`, tested in `watchGate.test.ts`)

- `startWatch()` at boot (after prefs load): listens to `watch:changed` and
  `watch:status`, and calls `watch_configure` with `{ enabled:
  prefs.watchFiles, project: projectAtom.root, roots: <paths of the last
  workspace scan (treeAtom)> }` at start and whenever one of those changes
  (compared by value, so a `projectAtom` refresh with the same root does not
  reconfigure). Status lands in `watchStatusAtom` from every configure, every
  `watch:status` and a re-read when the document becomes visible.
- Per-area bookkeeping: `areaVersionsAtom` (a counter per area, bumped per
  event), `onAreaChanged(area, cb)` (unsubscribe function) and
  `lastAreaChange(area)` (epoch ms). A `project` event also runs
  `refreshProject()` once (the `exists` flags).
- `ReloadGate` (pure, injected `hidden()`, `now()` and timer functions):
  `bump(area)` reloads now when the document is visible, the gate is not
  paused and the area's minimum interval has passed since the gate's last
  reload; otherwise it marks the area pending (one reload, however many
  bumps). `minIntervalMs` is one number for every area or a per-area map
  (missing areas: 0). Any reload serves every pending area, so a slow area
  never reloads more often than its interval while a fast one reloads at
  once. The pending reload runs when the document becomes visible, when the
  gate is unpaused, or when the smallest pending interval has passed
  (trailing edge). `useAreaReload(areas, reload, { paused?, minIntervalMs?,
  name? })` wires a gate to `onAreaChanged` and `visibilitychange` and counts
  each reload it runs (by area, and by `name:area` when named).
  An unmounted panel holds no gate: it loads once when it mounts again, as
  before.
- `useLoad(fn, deps, { watch?: Area[] })` (`src/panels/shared/hooks.ts`)
  gains `refresh()`: a silent reload (no spinner; the old data stays until
  the new data is in; a failure keeps the old data and toasts once per
  failure streak, a success ends the streak). With `watch`, area changes call
  `refresh()`. The manual Refresh button keeps calling `reload()` (spinner,
  every error toasted). `useLoad` also returns `error` (the newest manual
  load's failure, cleared by any success); with `{ showsErrors: true }` the
  panel shows it and a manual load does not toast it. The load function only
  returns data: it never sets component state, so a result that lost the
  race (an older load, another scope's load) reaches nothing.
- Form drafts (`src/panels/shared/draft.ts`, tested in `draft.test.ts`):
  `useDraft(data, currentKey, { keyOf, draftOf, same, shapeOf? })` seeds the draft in
  one place, from the result `useLoad` accepted. The decision is the pure
  `seedDecision(seededKey, nextKey, touched)`: another file (scope or
  project switch) or no draft yet: seed; same file and the draft untouched:
  seed; same file and the draft touched: keep the edit, keep its `base` (the
  result it started from, which the save-time conflict check compares with)
  and remember that the disk moved (`diskMoved`; Revert goes to the newest
  result). Touched is stricter than dirty: dirty (the Unsaved bar, the paused
  gate) uses the panel's `same`, which may ignore input that is not worth
  saving yet (an empty hook row); touched is `sameShape`, structural equality
  with the draft of the base (drafts are plain JSON data: keys sorted, object
  entries holding an empty array dropped), after the panel's optional
  `shapeOf` dropped what holds no input. Hooks passes `dropEmptyGroups`
  (`hooks/model.ts`, the last step of `cleanHooks`, which a save uses too):
  a group without rows, whatever its matcher, and an empty matcher count as
  absent. So an empty row the user just added survives a reload without a
  bar, and a group whose added row was removed again does not hold the form
  back. When an edit brings a touched draft
  back to the shape of its base while `diskMoved` is set, the form goes to
  the newest result at once (`edited`), so it never sits on stale data
  without a bar. A result of the same shape as the edit counts as untouched,
  and a panel's own save calls `reseedNext()` before reloading. Refreshes are
  paused only while dirty: a touched-but-clean draft keeps them running, as
  each result is kept or adopted by the rules above. Until a result for
  `currentKey` is in, `draft` and `base` are null: another scope's data
  never reaches the form or a save. Used by Hooks, Settings > Claude and
  Permissions (file view). The MCPs inline editor seeds its form once from
  the row when it opens and never from a load, so it needs no helper.
- `watchingAreas(status, enabled, areas)` (pure) / `useWatching(areas)`: true
  when the pref is on, the watcher runs and no failure names one of `areas`.
  Panels with a timer use it to pick the slow interval (watching) or the old
  one (not watching).
- Failure toast: one per failure streak (`streaks` key `watch`): "File
  watching is partly off: <first reason> (<path>). Affected panels refresh on
  a timer." A status with no failures ends the streak.

### Reload rules

- Unsaved edits are never touched. The editor sheet is not part of any area:
  a watch event never reloads, replaces or closes it. (It has no conflict
  check on save: a file changed on disk while open is overwritten by Save, as
  before this change.) The form panels pause their gate while dirty
  (`paused: dirty`): Hooks, Settings > Claude, Permissions (file view). A
  change that arrives while dirty reloads once when the form is clean again
  (saved, which reloads anyway, or reverted). A reload already in flight when
  the user starts typing cannot overwrite the edit (useDraft keeps it), and
  Hooks and Permissions still raise their conflict bar on save when the file
  moved since the edit began. The MCPs server list is held the same way while a
  server's inline editor is open (a reload could drop the row being edited).
- Lists keep their state: a silent reload only replaces the loaded data; the
  search text, selection (`openPath`, Memory's selected project, Sessions'
  project filter), expanded rows (Sessions breakdowns, Hooks events, Plugins
  details, Projects tree) and scroll position are component state that is not
  reset, and no `key` changes.
- No flicker: the old data stays on screen until the new data is set; nothing
  is cleared to null first and the spinner shows only for manual loads.
- A failed reload keeps the old data (and a form's draft) and reports through
  the panel's existing error path once per failure streak. A failed first
  load keeps the panel's error view (Permissions shows the error in place of
  the rules).

| panel | areas | gate options | timer |
|---|---|---|---|
| Projects | `projects`, `sessions`, `memory`, `project` | `minIntervalMs: { sessions: 15000 }` (a load scans every root; the other areas at once) | 60 s while watching, 15 s otherwise |
| Sessions | `sessions` | `minIntervalMs: 5000` | 60 s while watching, 15 s otherwise |
| Calendar | `sessions` (activity and usage) | `minIntervalMs: 300000` (`USAGE_REFRESH_MS`) | none while watching, 5 min otherwise |
| Today strip (`startCalendar`) | `sessions` | - | the 60 s clock stays (midnight); its usage refresh runs when watching only if `sessions` changed since the last usage load and that load is over 5 min old, otherwise every 5 min as before |
| Memory | `memory` (list, projects and graph; the graph through `reload(true)`, silent, in `graphState.ts`) | - | none |
| Agents, Skills, Rules | `user` (User scope) or `project` (Project scope) | - | none |
| Workflows | `user` | - | none |
| Hooks | `user` or `project` by scope | `paused: dirty` | none |
| Settings > Claude | `user` | `paused: dirty` | none |
| Settings > Project | `project` (via `projectAtom`) | - | none |
| Permissions | file view: `user` or `project` by file; Effective: `user`, `project` | file view `paused: dirty` | none |
| Plugins | `user`, `project` (`loadPlugins`, one toast per failure streak) | - | none |
| MCPs | servers: `mcp`, `project`; read-only groups: `mcp`, `user` | servers `paused` while an editor is open | none |
| Board | none (GitHub; its 60 s poll and the clock stay) | - | unchanged |

Resulting rates while a claude is busy (it appends to its transcript all the
time, so `sessions` is reported every 2 s), against the timers before file
watching:

| work | before | now (watching) |
|---|---|---|
| Sessions list reload | every 15 s | at most every 5 s (trailing), plus the 60 s timer |
| Projects scan from `sessions` | every 15 s (timer) | at most every 15 s, plus the 60 s timer; `projects`, `memory`, `project` changes reload at once (500 ms Rust window) |
| Expanded session breakdown | reread when the transcript grew and the cached read is 60 s old (`breakdown.ts` `BREAKDOWN_MIN_AGE_MS`), checked at each list reload | the same rule: at most one reread per 60 s while the row is open, however often the list reloads |
| Calendar activity and usage | every 5 min | at most every 5 min, only while `sessions` changes |
| Today strip usage | every 5 min | at most every 5 min, only while `sessions` changes |

So a busy session costs the Sessions list up to three times the reloads it
did before (5 s against 15 s, the one exception, chosen for a list that
reads only the sessions folder and the pty list, not transcripts). Projects,
the breakdown, Calendar and the Today strip do no more `sessions`-driven work
than before. An idle machine
does less work everywhere: no timer fires faster than before and the 15 s
timers became 60 s.

### Prefs and UI

- `watchFiles: boolean` (default true, non-booleans read as the default).
  Off sends `watch_configure { enabled: false }` (the watcher and its thread's
  watches are dropped) and every panel behaves exactly as before this change.
- Settings, This app: "Watch files for changes" switch right after "Tab
  status from Claude Code hooks", same style, with the line "Panels reload
  when Claude Code or an editor changes the files they show. Off, Projects
  and Sessions refresh every 15 s and the rest on Refresh, as before." When
  on and failing, the line below it says how many paths could not be watched.

### Dev driver

`t.watch.status()` (`watch_status`), `t.watch.statusAtom`, `t.watch.counts()`
(events per area since the app started), `t.watch.next(area,
timeoutMs = 5000)` (resolves `{ area, at }` with the next event for the area,
or null after the timeout), `t.watch.last(area)` (epoch ms of its last event),
`t.watch.versionsAtom`, `t.watch.reconfigure()` (sends `watch_configure`
again and resolves to the status), `t.watch.reloads()` (reloads actually run,
not events received: by area, and by panel for the named gates
`sessions:sessions`, `projects:<area>`, `calendar:sessions`). `src/panels/calendar/usage.ts` gained
`usageLoadedAt()` for the Today strip rule.

### Module ownership

`src-tauri/src/watch.rs` (watcher, classifier, coalescer, commands);
`src/app/watch.ts` (subscription, gates, status, toast); the per-panel wiring
in each panel; `src/panels/shared/draft.ts` (form drafts). `files.rs` gained
`is_project_root` and `workspace.rs` exports `is_workspace_root` for the
`watch_configure` checks; `board.rs` is not touched.

### Docs

README (Panels: a paragraph on live reload; Settings toggle), CHANGELOG under
Unreleased, the prefs list in Persistence.

## Canvas (added 2026-12-31)

A pane to the right of the terminal where Claude shows what a terminal cannot
draw: images, charts, rendered documents, HTML pages, audio and video. Claude
(or any program in the tab) pushes a card; the user looks, copies and pops a
card out into its own window. One-way in this version: nothing in the pane
goes back to the session.

### Model

- A tab owns one canvas. `Tab.canvas` is the canvas id, made with `uuid()` in
  `makeTab`, saved in `tabs.json` (`canvas?: string`) and restored with the
  tab, so cards survive a restart (the tab key does not). A restored entry
  without one gets a new id. The id follows the tab key rule
  (`[A-Za-z0-9_-]{1,128}`, `valid_tab_key`).
- Disk layout under `<appData>/canvas/` (0700):
  `<canvasId>/cards/<cardId>/card.json` plus at most one content file named
  `asset` next to it. A card is added by writing `cards/.tmp-<cardId>/`, then
  renaming it to `cards/<cardId>/`, so a reader never sees half a card.
- `cardId` is `<13 digit epoch ms>-<8 hex>` (`^[0-9]{13}-[0-9a-f]{8}$`):
  sorting the names sorts by time.
- `card.json`:
  `{ v: 1, id, kind: "image" | "chart" | "document" | "page" | "media",
  title: string, createdMs: number, source: "cli" | "mcp" | "hook",
  mime: string, bytes: number, sha256: string | null, origin: string | null,
  media: "audio" | "video" | null, render?: "auto" | "ask" }`.
  `render` is set for image cards when they are added: `auto` for raster
  images and for an SVG made of plain shapes, `ask` for any other SVG (see
  "SVG render rule" below). `origin` is the absolute path the content was read from (null for inline
  content). `sha256` is set for images only (the hook's duplicate check).
- Content per kind:
  - `image`: the file is copied into `asset`. The type comes from the bytes,
    not the name: PNG, JPEG, GIF, WebP, AVIF by magic number; SVG when the
    text starts, after an optional BOM, XML declaration, comments and doctype,
    with `<svg`. Cap 32 MiB.
  - `chart`: `asset` is the validated chart spec as JSON (see "Chart spec").
    Cap 2 MiB.
  - `document`: `asset` is markdown text (UTF-8). Cap 2 MiB.
  - `page`: `asset` is an HTML document (UTF-8). Cap 4 MiB. An SVG file is an
    image, not a page.
  - `media`: no `asset`; the card points at `origin`, which must be an
    existing regular file with an audio extension (`mp3 wav ogg oga opus flac
    m4a aac`) or a video extension (`mp4 m4v webm mkv mov`). Video files are
    large and live in project folders, so they are not copied; a card whose
    file is gone says so.
- `title` is trimmed and cut to 200 characters; empty falls back to the file
  name, else to the kind's name.
- A canvas keeps its newest 200 cards and at most 1 GiB of content: adding
  one removes the oldest beyond either limit (the new card always stays).
- An image is also refused above 64 megapixels (width x height read from the
  PNG, JPEG, GIF or WebP header, and from an AVIF `ispe` box when there is
  one): a small file can still decode to gigabytes.
- Nothing already on disk is trusted. A program in the tab knows the canvas
  path, so every reader treats `cards/`, a card dir, `card.json` and `asset`
  as hostile: they must be real directories and regular files (no symlink is
  followed), files are opened without blocking and read under their cap, and
  an image card whose `mime` is not one of the six image types is not a
  card.
- Closing a tab leaves its canvas on disk. `canvas_gc` (once after the tabs
  are restored) marks every canvas that no open tab owns with an empty
  `.orphaned` file the first time it sees it that way, removes a canvas whose
  mark is older than 14 days, clears the mark of a canvas that has a tab
  again, and removes any `.tmp-<card id>` older than 60 s. The 14 days
  therefore count from the first start after the tab was closed, not from
  the age of its cards.

### Producers (the `kansei` binary, no window)

`main()` looks at `argv[1]` before the NVIDIA workarounds and before Tauri
starts. `show`, `canvas-mcp` and `canvas-hook` run headless and exit; anything
else starts the app as before. All three add cards through one function
(`canvas::store::add`), so the rules above hold for every source, and all
three work when the app is not running.

The target canvas is `$KANSEI_CANVAS`, the absolute path of the canvas dir.
It is accepted only when it is a direct child of `<appData>/canvas/` with a
valid id.

- `kansei show [--kind <kind>] [--title <text>] <path | ->` prints the card id
  and exits 0. The kind comes from the extension (`png jpg jpeg gif webp avif
  svg` image; `html htm` page; `md markdown` document; `json` chart; the media
  extensions above) unless `--kind` is given; `-` reads stdin and needs
  `--kind` (not `media`). Exit 2 with a one-line message for a usage error or
  when there is no canvas ("Not inside a Kansei tab: KANSEI_CANVAS is not
  set"); exit 1 for a rejected card, with the reason.
- `kansei canvas-mcp` is an MCP server on stdio (JSON-RPC 2.0, one message
  per line; written by hand on `serde_json`, no new crate). Methods:
  `initialize` (answers the client's protocol version when it is one of
  `2025-06-18`, `2025-03-26`, `2024-11-05`, else the newest of those;
  `capabilities: { tools: {} }`; `serverInfo: { name: "kansei-canvas",
  version }`; `instructions`), `ping`, `tools/list`, `tools/call`; unknown
  requests get `-32601`, unknown notifications are ignored. It starts without
  a canvas too; every tool call then returns an error result ("This session
  is not running inside a Kansei tab, so there is no canvas").
  Tools (Claude sees them as `mcp__kansei_canvas__<name>`; the server key
  is `kansei_canvas`, a name no other server is likely to have, because
  permission rules match by server name), each with an optional
  `title`:
  - `image { path }`
  - `chart { type, x?, y?, series, stacked?, horizontal? }` (the chart spec)
  - `document { markdown }` or `document { path }` (exactly one)
  - `page { html }` or `page { path }` (exactly one)
  - `media { path }`
  Success: one text block "Shown in the canvas (card <id>)." A rejected card
  is an `isError` result with the reason in words the model can act on (which
  field, which limit). The tool descriptions say what each card is for, that
  pages must be self-contained (no network: no CDN scripts, web fonts or
  remote images; inline everything), and that the user can see and copy but
  nothing comes back. `instructions`: "The user has a canvas pane next to
  this terminal. Use these tools to show what a terminal cannot draw. Prefer
  a card over describing a picture in words." It names no card kind, and
  `tools/list` offers only the kinds the store supports in this build, so
  Claude is never told about a tool that is not there."
- `kansei canvas-hook` is a `PostToolUse` hook command. It reads the hook
  JSON on stdin and adds an image card only when `tool_name` is `Read`,
  `tool_input.file_path` is an absolute path to a file that passes the image
  rule and is not an SVG (Read returns SVG as text), `canvasAutoImages` in
  `<appData>/prefs.json` is not `false`, and no card in the canvas has the
  same `sha256`. Title: the file name. It always
  exits 0 and prints nothing (a hook's output can reach the model).

### Session wiring

- `pty_spawn` takes `canvasId` (validated like the tab key), creates
  `<appData>/canvas/<id>/cards` and sets `KANSEI_CANVAS=<that canvas dir>` in
  the pty environment, for every tab (a shell tab can run `kansei show`).
- `canvas::setup()` (at every start, after `HookEvents::setup()`) writes
  three 0600 files in `<appData>/canvas/`, with `<exe>` =
  `std::env::current_exe()`, so a dev instance's tabs use the dev binary
  (inside an AppImage `<exe>` is `$APPIMAGE`, the image file itself: the
  path inside its temporary mount is gone when the app quits and cannot find
  its bundled libraries from a tab. `$APPIMAGE` is used only when `$APPDIR`
  is set, the running program is inside it and `$APPIMAGE` is an executable
  regular file, because AppImage programs pass the variable on to whatever
  they start):
  - `mcp.json`: `{ "mcpServers": { "kansei_canvas": { "command": "<exe>", "args":
    ["canvas-mcp"] } } }`. The server inherits `KANSEI_CANVAS` from claude.
  - `settings.json`: `{ "permissions": { "allow":
    ["mcp__kansei_canvas__image"] },
    "hooks": { "PostToolUse": [{ "matcher": "Read", "hooks": [{ "type":
    "command", "command": "'<exe>' canvas-hook", "async": true, "timeout":
    10 }] }] } }`. The allow list names each tool of the supported kinds,
    never the whole server, so a tool is pre-allowed only from the stage that
    switches it on. Showing a card never asks for permission: it writes only
    into Kansei's own data dir, and the tools read only inside the session's
    folder or the temp dir (below).
  - `settings-hooks.json`: `hooks/settings.json` plus the two additions
    above, for tabs that have hook events and the canvas.
- `sessionArgs` in `src/app/hooks.ts` (replaces `hookArgs`, same conditions:
  the command is `claude`) builds the front of the argument list:
  - `--mcp-config <appData>/canvas/mcp.json` when `prefs.canvas` and the
    tab's args contain neither `--mcp-config` nor `--strict-mcp-config`;
  - `--settings <file>` when the args have no `--settings`: 
    `canvas/settings-hooks.json` with `hookEvents` and `canvas`,
    `canvas/settings.json` with `canvas` only, `hooks/settings.json` with
    `hookEvents` only, nothing with neither.
  `--mcp-config` takes several values, so a bare word after its file would
  be read as another config: `--mcp-config <file>` is always followed by a
  flag, and it must never land between one of the tab's flags and that
  flag's value. It goes at the very front and is added only when the next
  word is Kansei's own `--settings` or a word of the tab's that starts with
  `--`; otherwise (the tab has its own `--settings` and its args begin with
  a bare word, a short flag or a number) the tab gets no canvas server.
  A tab whose args contain `--restricted`, `--safe-mode` or `--bare` gets no
  canvas wiring at all (`hooks/settings.json` when hook events are on).
  Claude Code refuses to start when an `--mcp-config` file is missing, so
  each spawn first checks that the three canvas files exist; if one is
  missing the tab starts without the canvas wiring (hook events as before).
  `~/.claude/settings.json` and `~/.claude.json` are not touched. A pref
  change applies to tabs started after it.

### `kcanvas` protocol and CSP

- Card content reaches the webview through a custom URI scheme, `kcanvas`
  (`register_asynchronous_uri_scheme_protocol` in `lib.rs`):
  `kcanvas://localhost/<canvasId>/<cardId>/asset` and `.../media`. Both ids
  are validated; nothing else is served (404), only GET and HEAD (405).
- `asset` answers with the card's `mime`, `X-Content-Type-Options: nosniff`
  and `Cache-Control: max-age=31536000, immutable` (a card never changes).
  Every asset that is not a page also carries `Content-Security-Policy:
  default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox`, so
  an SVG that a frame navigates to as a document still runs nothing. At most
  four assets are read at a time.
- `media` streams `origin` and honours `Range: bytes=a-b` (206,
  `Content-Range`, `Accept-Ranges: bytes`, at most 4 MiB per response), so a
  long video seeks without being read into memory.
- A `page` asset is served as `text/html; charset=utf-8` with `PAGE_CSP` as a
  `Content-Security-Policy` header and also as a `<meta http-equiv>` placed
  right after `<head ...>` when the document has one, else after
  `<html ...>`, else after the doctype, else at the very start (never before
  a doctype: that would switch the page to quirks mode). `PAGE_CSP`:
  `default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline';
  img-src data: blob:; media-src data: blob:; font-src data:; connect-src
  'none'; frame-src 'none'; object-src 'none'; base-uri 'none'; form-action
  'none'`. A page can run its own inline scripts and nothing else: no
  network, no other card.
- A page is shown in `<iframe sandbox="allow-scripts"
  referrerpolicy="no-referrer">` with no `allow-same-origin`: its origin is
  opaque, so it has no storage and no access to the app's DOM or scripts.
  What keeps it from the app's commands is narrower than an origin check:
  Tauri treats a registered custom scheme as local, on Linux the IPC reports
  the top-level page's URL even for a message from a subframe, and this app
  has no command ACL. The protection is that Tauri's init script and its
  invoke key exist in the top frame only, and `PAGE_CSP` blocks the `ipc:`
  fetch route. So a `kcanvas` URL must never become a top-level document
  (the pop-out window loads the app's own page and frames the card), and no
  init script may ever run in all frames. Stage 4 proves this from inside a
  frame before pages ship.
- `tauri.conf.json`, `csp` and `devCsp`: `img-src` gains `kcanvas:`,
  `media-src 'self' kcanvas:` is added, `frame-src` becomes `kcanvas:`.

### Rust (`src-tauri/src/canvas/`)

`mod.rs` (paths, ids, `setup`, `gc`), `store.rs` (card types, rules, `add`,
`list`, `delete`, `clear`), `cli.rs`, `mcp.rs`, `hook.rs`, `protocol.rs`,
`poll.rs`, `clipboard.rs`. Commands:

- `canvas_watch(ids: string[])`: the canvases of the open tabs. The
  `canvas-poll` thread checks each one's `cards/` modification time every
  250 ms (the data dir is outside `watch.rs` on purpose) and emits
  `canvas:changed { canvasId }` when it moved.
- `canvas_list(canvasId) -> CanvasCard[]` (the `card.json` objects, newest
  first; a card dir that does not parse is skipped and logged once).
- `canvas_text(canvasId, cardId) -> string` (the asset of a chart, document
  or page; also an SVG image, for "Copy source").
- `canvas_delete(canvasId, cardId)`, `canvas_clear(canvasId)`; both emit
  `canvas:changed`.
- `canvas_gc(keep: string[])`.
- `canvas_path(canvasId, cardId) -> string`: `origin` when that file still
  exists, else the stored asset's path (for "Copy path").
- `canvas_copy_image(canvasId, cardId)`: puts the stored image on the
  clipboard under its own MIME type. `canvas_copy_png(canvasId, cardId,
  pngBase64)`: the same for a PNG the webview rasterised from a chart card
  (plain base64, at most 16 MiB decoded, PNG signature required, the card
  must exist and be a chart).
- `canvas_popout(canvasId, cardId)` (see "Pop-out").

### Pane (`src/canvas/`)

- `App.tsx`: `TerminalArea` and `CanvasPane` sit in a flex row
  (`flex min-h-0 flex-1`) inside `main`; the pane is outside
  `[data-terminal-area]` (the split divider and the hidden-terminal fit
  measure that element). Closed, the pane is not rendered and the terminal
  area is where it was. Opening, closing and resizing refit the terminals
  through their ResizeObserver; nothing here may depend on
  `requestAnimationFrame` (hidden Wayland surfaces get no frames).
- The pane shows the active tab's canvas. Open state is per tab:
  `Tab.canvasOpen`, saved in `tabs.json` (`canvasOpen?: boolean`, default
  false). Width is `prefs.canvasWidth` (px, default 480), set by a 6 px
  handle on the pane's left edge (pointer capture, like the split divider),
  clamped to 320 px .. 60 % of the row (measured at pointer down; prefs.json
  keeps 320..4000); double click resets 480.
- Header: a PanelRight icon, "Canvas", the card count, "Clear" (asks "Clear
  N cards?" in place), a close button.
- Cards newest first in one scrolling column. A card has a header (kind
  icon, title, age, then Copy, Expand, Pop out, Delete) and a body. Expand
  shows that card alone, filling the pane; Esc or Back returns to the list.
- A card arriving while the list is scrolled to the top appears at the top;
  otherwise a "New card" pill appears and scrolls there on click. While a
  card is expanded the pill shows over it and returns to the top of the list.
- Page and media bodies mount only while within one viewport of the visible
  part of the list (IntersectionObserver) and are replaced by a placeholder
  of the same height otherwise, so fifty pages are not fifty live frames.
- Empty: "Nothing here yet. Claude can show charts, images, pages and
  documents in this pane. From a shell tab: kansei show <file>".
- Unseen cards: cards that arrive while the pane is closed or the tab is not
  active are counted per canvas (in memory only). The tab in the rail shows a
  small accent dot; the rail's canvas button shows the active tab's count.
  Showing the pane for that tab clears it.
- `prefs.canvasAutoOpen` (default true): a card for the active tab opens the
  pane, and switching to a tab with unseen cards opens it. Off: dot and count
  only. Opening never takes the keyboard focus from the terminal. The pane
  does not open by itself when the row is narrower than 640 px (the pane's
  320 px minimum plus 320 px left for the terminal): the dot and count show
  instead.
- Toggle: Ctrl+Shift+G (shortcut action `toggleCanvas`), the palette command
  `canvas:toggle` ("Open canvas" / "Close canvas") with `canvas:clear`
  ("Clear canvas") next to it, and a PanelRight button at the right end of
  the tab rail after the scratchpad's Pencil.
- Live check hooks: `data-canvas-pane`, `data-canvas-card="<id>"`,
  `data-card-kind`, `data-card-action="copy|expand|popout|delete"`,
  `data-canvas-unseen="<n>"` on the rail button.

### Card bodies

- Image: `<img>` from the `asset` URL, contained, at most 60 % of the pane
  height in the list and the whole pane when expanded, on `--bg-sunken`; a
  footer with the pixel size and the byte size. SVG is shown the same way
  (an `<img>` runs no script and loads nothing).
- Chart: an inline SVG drawn by `src/canvas/chart/` from the spec, 16:10 in
  the list (clamped to 180 to 440 px high; a pie takes the height it and its
  labels need, inside the same limits), following the theme through CSS
  variables with no redraw. Expanded, a chart is as wide as the pane and at
  most 0.75 of that width high (a pie at most as high as it is wide), at the
  top of the pane. Hovering shows the nearest point's values. A legend when
  there is more than one series.
- Document: markdown rendered to React elements with `react-markdown` and
  `remark-gfm` (tables, task lists, strikethrough); raw HTML in the markdown
  is not rendered; links open through the opener only when they are `http`
  or `https`; images are not loaded (the alt text is shown). At most 480 px
  in the list with "Show all" (expands the card).
- Page: the sandboxed frame, 16:10 in the list, the whole pane when
  expanded.
- Media: `<audio controls>` or `<video controls>` with `preload="metadata"`
  from the `media` URL; "File not found: <path>" when `origin` is gone.

### Chart spec

```
{ type: "line" | "area" | "bar" | "scatter" | "pie",
  x?: { label?: string, type?: "category" | "number" | "time" },
  y?: { label?: string, unit?: string, min?: number, max?: number },
  series: { name: string, data: [x: string | number, y: number | null][] }[],
  stacked?: boolean, horizontal?: boolean }
```

- 1 to 12 series, at most 5000 points each. `y` is a finite number, or null
  for a gap. `x.type` defaults to `number` when every x is a number, `time`
  when every x is an ISO 8601 date or date-time string, else `category`.
- `stacked` applies to bar and area, `horizontal` to bar. `pie` takes exactly
  one series with `y >= 0`; beyond 8 slices the smallest are summed as
  "Other".
- Bars start at zero. Line, area and scatter use a rounded extent of the
  data unless `y.min` / `y.max` say otherwise. Four to six ticks on round
  numbers, up to eight when that removes empty room above the data and each
  tick keeps at least 18 px; time ticks chosen from the span; numbers
  through `Intl.NumberFormat` (compact), with `y.unit` on the highest tick
  only.
- Series colours are theme tokens in this order: `--t-blue`, `--t-yellow`,
  `--t-red`, `--t-cyan`, `--t-green`, `--t-magenta`, then their bright
  versions (`--t-bblue` ...). The order was chosen by the smallest CIEDE2000
  distance among the first 2, 3 and 4 series, over both bundled themes, for
  normal vision, deuteranopia and protanopia (Machado 2009): 43.7, 12.8 and
  5.6, against 17.8, 0.9 and 0.3 for the first draft's order. Green and
  yellow, and blue and magenta, look alike to some readers, so each pair's
  second colour comes last; with five or six series the legend and the hover
  readout carry the difference. Blue is first so that a one-series chart
  does not look like a warning (`--t-yellow` is the warn colour in the dark
  theme). Text is `--fg-muted`, grid and axes `--border`.
- The spec is validated in Rust when the card is added (the error names the
  field) and parsed defensively again in `src/canvas/chart/spec.ts`. Scales,
  ticks and layout are pure functions with tests; the component only turns
  the layout into SVG.

### Copy

Copy is a button for one action and a small menu for several; a toast says
"Copied".

| Kind | Actions |
|---|---|
| image | Copy image (`canvas_copy_image`; for SVG "Copy source", the text), Copy path (`canvas_path`: `origin` when it still exists, else the stored asset) |
| chart | Copy as image (the SVG rasterised to PNG at 2x in the webview, then `canvas_copy_png`), Copy data as CSV (one x column, one column per series), Copy spec as JSON |
| document | Copy text (the markdown) |
| page | Copy source |
| media | Copy path |

Text goes through `navigator.clipboard.writeText` as elsewhere. Images go
through Rust (`clipboard.rs`): the clipboard-manager plugin when it works on
this compositor, else `wl-copy --type <mime>` on Wayland; which one is
recorded under "As implemented".

### Pop-out

`canvas_popout` opens a second window (label `canvas-<n>`, 900 x 700, title =
the card title) on `index.html?popout=<canvasId>/<cardId>`. `src/main.tsx`
checks the query before anything else and renders only `PopoutCard` in that
case: no tabs, no ptys, no watchers, and it never writes `tabs.json` or
`prefs.json`. It applies the current theme once at load. A deleted card
shows "This card was deleted". `capabilities/canvas.json` covers
`canvas-*` with `core:default` and `core:event:default` only.

### Prefs, persistence, keyboard

- Prefs: `canvas: boolean` (true; the tool and hook for new Claude tabs),
  `canvasWidth: number` (480), `canvasAutoOpen: boolean` (true),
  `canvasAutoImages: boolean` (true). Settings, This app gets a "Canvas"
  group: "Give Claude the canvas tools" (with "applies to tabs started after
  the change"), "Open the pane when a card arrives", "Show images Claude
  reads".
- `tabs.json` tab entries gain `canvas` and `canvasOpen`.
- `canvas/` joins the Persistence list; Ctrl+Shift+G joins Keyboard.

### Tests

- Rust: id and path rules (no traversal through `KANSEI_CANVAS` or the
  protocol path), the image sniffer, every cap, `add` atomicity and the
  200-card trim, `gc`, chart validation messages, the CSP meta position for
  each document shape, range parsing, the MCP exchange (initialize versions,
  tools/list, each tool, error results, no canvas), hook input cases
  (not Read, not an image, pref off, duplicate), the merged settings file.
- vitest: `src/canvas/model.test.ts` (sorting, unseen counts, width clamp,
  CSV), `chart/*.test.ts` (type inference, extents, ticks, stacking, pie
  grouping), `hooks.test.ts` (`sessionArgs` for the four pref combinations
  and the user-flag exceptions), `prefs.test.ts`, `shortcuts.test.ts`,
  `palette/commands.test.ts`, `resume.test.ts` (the `canvas` fields round
  trip; an old file gets ids).

### Dev driver

`t.canvas.{cardsAtom, openAtom, unseenAtom, toggle, open, close, list,
expand, popout, remove, clear, copy, canvasId, url}` (`canvasId()` of the
active tab; `url(cardId, name)` the `kcanvas` URL).

### Docs

README (a Canvas section with the `kansei show` usage and the tool names;
Keyboard), CHANGELOG under Unreleased, the prefs.ts doc comment, this file's
Keyboard, Rust commands, module ownership and Persistence sections.

### Stages

1. Core (kansei#50): store, `kansei show`, argument dispatch, `kcanvas` (asset), CSP,
   the tab's canvas id and env, polling, the pane, image cards, copy, delete
   and clear, prefs, shortcut, palette, rail button, unseen and auto open,
   gc.
2. Tools for Claude (kansei#51): `canvas-mcp`, the session wiring,
   `canvas-hook`.
3. Chart cards (kansei#52).
4. Document and page cards (kansei#53).
5. Pop-out (kansei#54).
6. Media cards (kansei#55).

Not in this version: diagrams from mermaid fences in documents (Claude can
send a diagram as SVG or as a page meanwhile), a snapshot image of a page,
clicking a card to answer Claude, a setting that lets pages use the network,
save as, a browser view for sessions outside Kansei.

### To verify in the dev instance (record the result under "As implemented")

- A server from `--mcp-config` starts without an approval prompt, inherits
  `KANSEI_CANVAS`, and the `mcp__kansei_canvas__<name>` rules in
  `permissions.allow` cover the tools.
- A page card cannot reach the app or the network: from inside the frame,
  `window.__TAURI_INTERNALS__` calls, `fetch` to any URL, a remote `<img>`
  and a remote `<script>` all fail, with both the header and the meta CSP in
  force.
- WebKitGTK plays and seeks audio and video through `kcanvas` range
  responses. If it does not, media alone may be served from a loopback HTTP
  listener with a per-start token instead; nothing else moves off the
  protocol.
- A copied image pastes into another app (`wl-paste --list-types` shows the
  image type).
- A second window does not bring back the NVIDIA stalls (watchdog log stays
  quiet while a pop-out is open on a hidden workspace).

### As implemented (stage 1, 2026-12-31)

Checked in a scratch dev instance (`KANSEI_DATA_DIR`, shell tabs): `kansei
show` from a tab's environment, the pane opening without taking the focus,
cards and pane state across a restart, an old `tabs.json` gaining ids, copy
(the clipboard image's sha256 equals the file's), unseen dot and count,
expand, delete, clear, the width limits, and the protocol refusing every path
that is not a card's `asset`.

Rust (`src-tauri/src/canvas/`: `mod.rs`, `store.rs`, `image.rs`, `cli.rs`,
`protocol.rs`, `poll.rs`, `clipboard.rs`; dispatch in `lib.rs`
`headless(args) -> Option<i32>`, called first in `main()`):

- Card id time is the later of now and the newest existing id + 1 ms,
  ignoring ids more than a day ahead; `createdMs` equals it. Arrival order
  survives cards in the same millisecond and a clock set back.
- Limits: 200 cards and 1 GiB, counted from the `asset` sizes on disk. Ids
  over a day ahead go first, then the oldest, and only when a limit is
  exceeded. 64 megapixels means 64,000,000 pixels; a PNG, JPEG, GIF or WebP
  whose size cannot be read is refused ("could not read the size of the
  image: the file is damaged"); AVIF uses its largest `ispe` box or passes
  without one; SVG is not checked. The limit applies when the card is added.
- Hostile files: the canvas dir, `cards/` and card dirs must be real
  directories (`real_cards`, `create_cards`); `card.json` (64 KiB) and `asset`
  are opened with `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC` and checked on the
  open handle (`open_regular`, `read_capped`). A symlinked `cards/` makes the
  commands return an error; a bad card is skipped and logged once. The checks
  go by path, so a program swapping a directory between check and use could
  still win; it already runs as the user. The file given to `kansei show` may
  be a symlink but must be a regular file.
- `origin`: the parent dir is resolved and the file's own name kept (a
  symlink keeps its name); null when the path is not UTF-8.
- Delete renames the card to `.tmp-<id>` and then removes it; deleting a
  missing card succeeds. `.tmp-<valid card id>` older than 60 s is removed by
  `gc` in every canvas and by `add` in its own; other `.tmp-*` names are
  never touched.
- `gc`: the orphan mark is a regular 0600 file checked and created without
  following symlinks; anything else at that name leaves the canvas alone for
  that round. Names that are not canvas ids are left alone.
- `KANSEI_CANVAS`: a symlink is refused; a missing dir is accepted and
  created by `add`. `pty_spawn`: an invalid `canvasId` is an error; when the
  canvas dir cannot be used that is logged and the tab starts without
  `KANSEI_CANVAS`; an inherited `KANSEI_CANVAS` is always dropped.
- CLI: `--` ends the options; an unknown option or a kind that cannot be
  inferred is exit 2; messages on stderr start with `kansei: `; there is no
  `--help` or `--kind=x`. Kinds other than `image` answer "<kind> cards are
  not supported yet" (exit 1) until their stage.
- Poll: a changed time is emitted on the next tick, and once more after it
  settles when it was under 20 ms old (file times move in steps of a few
  ms), so one add can fire `canvas:changed` more than once; delete and clear
  fire it from the command and again from the poll. `canvas_watch` replaces
  the whole set and does not announce existing cards; one invalid id rejects
  the call and keeps the old set.
- Protocol: four worker threads read and answer (WebKitGTK calls the handler
  on the GTK main thread; an async semaphore would have needed tokio as a
  direct dependency). 405 carries `Allow: GET, HEAD`. Only `image` cards are
  served until the other stages, so a page cannot be served without its CSP.
  The host part and the query string are ignored. Registration is on the
  `Builder`; the handler sees `kcanvas://localhost/<canvasId>/<cardId>/asset`.
- Clipboard: `wl-copy --type <mime>` when `WAYLAND_DISPLAY` is set and the
  tool is on PATH, else `xclip -selection clipboard -t <mime>`, else "Copying
  an image needs wl-clipboard or xclip"; the stored file is the tool's stdin;
  the foreground process is waited on for up to 10 s, then killed and reaped;
  AppImage variables are stripped from its environment. No clipboard plugin.
- `canvas_path` returns `origin` while it exists and is a plain absolute path
  without control characters (a line break in a pasted path could run a
  command in a shell), else the stored asset's path; "This card was deleted"
  when the card is gone. `canvas_text` and `canvas_copy_image` answer the
  same for a missing card.
- New crate: `sha2` (already in the lock file as a transitive dependency).

Front end (`src/canvas/`: `model.ts` pure, `state.ts` atoms and actions,
`CanvasPane.tsx`, `Card.tsx`, `cards/ImageCard.tsx`):

- Restore: an entry without a canvas id, with a malformed one, or repeating
  an earlier tab's id gets a new one, and the file is then saved at once
  (except when an entry was dropped, so that entry is not erased before the
  user changes anything). `restoreTabs` resolves to true only when
  `tabs.json` was read with no entry dropped or does not exist; otherwise
  `canvas_gc` is skipped for that start. A failed gc only logs to the
  console.
- Arrival: on the first read of a canvas only cards created since Kansei
  began following it count as arrived, so restored cards are never unseen.
  Unseen is tracked by card id, so deletes and trims lower the count.
  Visible means the active tab with its pane open; a split's right tab does
  not count.
- Reads are numbered and a result is dropped only when a newer read has
  worked. A failure keeps the cards already shown, toasts once per failure
  streak and shows an error row with Retry (`data-canvas-error`,
  `data-canvas-retry`) until a later read works. `canvas_watch` calls run one
  at a time, before the new canvases are read; after a failure the next tab
  change sends the set again and every canvas is re-read.
- Auto open needs the pref and a row of at least 640 px, measured at that
  moment (`[data-canvas-row]`); widening the window later does not open the
  pane, the next card or tab switch does.
- Width includes the 6 px handle; the 320 px minimum wins over the 60 % cap.
  The pane continues the terminal area's 2 px accent top border.
- The expanded card overlays the list, which stays mounted but invisible to
  keep its scroll position (from stage 4 the hidden list's page and media
  bodies must unmount). It carries `data-canvas-expanded="<id>"` instead of
  `data-canvas-card`, with `data-canvas-back`.
- Scrolled list: the first visible card is held in place by adjusting
  `scrollTop` (no scroll anchoring in WebKitGTK); the pill shows for an
  arrival at any scroll position above 0. Over an expanded card the pill sits
  under that card's header for any arrival while it was expanded.
- Focus: opening never moves it; buttons that disappear on click (Delete,
  Clear, Keep, a copy menu item, Retry, the pill) hand their focus to the
  pane; Esc acts only while the focus is in the pane (copy menu, then the
  Clear question, then the expanded card), so Claude's Esc is never taken;
  closing the pane focuses the terminal only if the focus was in the pane or
  nowhere.
- Images are never scaled up, except an expanded SVG, which fills the pane.
  List images load lazily (`loading="lazy"`, `decoding="async"`). An SVG's
  footer says "SVG" and the byte size, because its loaded size can be the
  browser's default.
- Copy: image cards always have two actions, so Copy is a menu placed in the
  viewport so the list does not clip it. `navigator.clipboard.writeText`
  after an awaited command works in WebKitGTK.
- Palette: "Clear canvas" opens the pane and asks in its header; disabled
  with no tab or no cards. Rail: the button is disabled without a tab; the
  tab's canvas dot (`data-tab-canvas="<n>"`) sits before the close X, apart
  from the status dot. Pop out is disabled ("Pop-out arrives in a later
  build"); other kinds show "This card type arrives in a later build".
- More hooks: `data-canvas-toggle`, `data-canvas-badge`, `data-canvas-count`,
  `data-canvas-clear`, `data-canvas-confirm`, `data-canvas-keep`,
  `data-canvas-clear-confirm`, `data-canvas-close`, `data-canvas-handle`,
  `data-canvas-list`, `data-canvas-new`, `data-canvas-empty`,
  `data-card-title`, `data-card-copy-menu`,
  `data-card-copy="image|source|path"`, `data-card-unsupported`,
  `data-canvas-image-footer`, `data-canvas-image-error`,
  `data-canvas-settings`. `data-canvas-unseen` is always present (0
  included).
- Dev driver as built: atoms `cardsAtom`, `openAtom`, `unseenAtom`,
  `expandedAtom`, `freshAtom`, `errorsAtom`; `toggle`, `open`, `close`,
  `expand(cardId | null)`, `requestClear`, `list(id?)`, `remove`, `clear`
  (does not ask), `copy(cardId, action?)`, `path`, `url(cardId, name?)`,
  `reload` (same as Retry), `canvasId`, `model`; the raw commands under
  `t.ipc.canvas`.
- Prefs in this stage: `canvasWidth` and `canvasAutoOpen`; `canvas` and
  `canvasAutoImages` arrive with stage 2.

Open after stage 1: an unreadable `tabs.json` is still overwritten by the
next tab change (as before Canvas), after which the lost tabs' canvases are
ordinary orphans; keeping a copy of the bad file would close that. The 404
and 405 answers are covered by Rust tests but could not be observed from
inside the webview (`kcanvas:` is not in `connect-src`, so `fetch` fails for
every URL).

### As implemented (stage 2, 2027-01-01)

Checked in a scratch dev instance with one real Claude tab (Claude Code
2.1.358, `--model haiku`, a new folder): the tab's argv was `claude
--mcp-config <data>/canvas/mcp.json --settings
<data>/canvas/settings-hooks.json --model haiku` with `KANSEI_CANVAS` in its
environment and `kansei canvas-mcp` as its child; no approval prompt for the
server, `/mcp` lists the server (then still named `canvas`) with 1 tool; asked in plain words to show a
picture, Claude found the tool through tool search by itself and the card
appeared with no permission prompt (manual mode) and the focus still in the
terminal; a Read of an image added one `hook` card and a repeat added none;
a missing path came back as a readable tool error; `canvasAutoImages` off
stopped the hook at once; the tab status still followed the turn with the
merged settings file; nothing from the hook showed in the conversation; the
server exited with the session.

Claude Code facts this rests on (docs read 2027-01-01, code.claude.com/docs:
permissions, hooks, mcp, cli-reference): `mcp__<server>` allows every tool of
a server and `mcp__<server>__<tool>` one tool; the PostToolUse input carries `hook_event_name`, `tool_name` and
`tool_input.file_path` (absolute for Read); a hook command without `args`
runs through `sh -c`, hence the quoting; `--mcp-config` takes a list of files
or JSON strings and an entry without `type` is stdio; hooks from any
settings file wait for the folder's trust dialog. Tool search is on by
default, so Claude sees the tool names and the server instructions until it
searches; `"alwaysLoad": true` in `mcp.json` is the documented switch if
Claude turns out to overlook the canvas (not set).

Rust (`canvas/mcp.rs`, `canvas/hook.rs`, `canvas/wiring.rs`;
`store::supported_kinds` is the one place a later stage flips):

- `canvas-mcp` handles one message at a time, checks `KANSEI_CANVAS` once at
  start and exits 0 at end of input. Batches are answered (2025-03-26 asks
  for it), at most 64 messages each. A line may be 8 MiB; a longer one is
  skipped without buffering it, its id found by a bounded scan, and answered
  with `-32600`. An id is a number or a string of at most 256 bytes; any
  other id is answered with `id: null`. One message under 8 MiB made of a
  huge array can still use much more memory than its size once parsed.
- `tools/list` offers exactly the supported kinds (`image` in this stage);
  the schemas and descriptions of all five tools are written. A call to any
  other name is "unknown tool" (`-32602`).
- Wrong arguments (a missing or mistyped `path`, an unknown argument, a
  relative path: "path must be an absolute path") and rejected cards are
  `isError` results, so the model can read the reason; `-32602` is for
  params that are not objects, a missing tool name and an unknown tool;
  `-32700` for a line that is not JSON; `-32601` for an unknown method.
  "Exactly one of" for `document` and `page` is said in the description and
  checked in code (no top-level `oneOf` in the schema).
- Logging goes to stderr; stdout carries protocol messages only.
- `canvas-hook` reads up to 16 MiB of input (it uses the tool name and the
  path only), always exits 0 and prints nothing. The duplicate check is by
  sha256 against every card still in the canvas, whoever added it: a deleted
  card is shown again at the next read, and two parallel reads of one image
  can both add it (no lock). The `image` tool checks the same way and
  answers "Already in the canvas (card <id>)."; `kansei show` does not
  check. `prefs.json` may be a symlink (opened without blocking, 1 MiB
  cap); only a missing file or a missing key counts as on (an unreadable
  file, one over the cap, or JSON that is broken or not an object counts as
  off, since the user may have turned it off), and
  the pref is read at every call, so it also applies to running tabs.
- The three files are rewritten atomically at every start, mode 0600. The
  program path is single-quoted for `sh`; a path that is not UTF-8 is logged
  and no files are written. When the hook events setup failed,
  `settings-hooks.json` holds the canvas part only. The hook events settings
  are built once (`hook_events::settings()`) and reused, not re-read.

Front end (`src/app/hooks.ts`, `terminals.ts`, `prefs.ts`,
`SettingsPanel.tsx`):

- `sessionArgs({ command, args, dataDir, hookEvents, canvas })` returns
  `{ args, hookEvents }`; `sessionFiles(dataDir)` gives the four paths;
  `hasMcpFlag` covers `--mcp-config`, `--strict-mcp-config` and their `=`
  forms; flags after `--` do not count. `wiredArgs(command, args)` in
  `terminals.ts` reads the prefs and the files' existence and is used by
  `spawnTab` after the resume rules; the persisted tab args never change.
- With only hook events on the args are exactly as before Canvas.
- A tab with its own `--settings` still gets the tools but not the permission
  rule or the image hook, so Claude may ask before showing a card there. A
  tab with its own MCP flags gets no canvas server but still Kansei's
  `--settings`, so the image hook runs there.
- When the hook files are not installed (`hook_events_info` is null) and
  both prefs are on, the tab gets `canvas/settings.json` and
  `hookEvents: false`.
- `canvas` off applies to tabs started after the change; tabs already
  running keep the tool and the hook.
- Settings, This app, Canvas: "Give Claude the canvas tools" (note "Applies
  to tabs started after the change"), "Open the pane when a card arrives",
  "Show images Claude reads" (disabled with the title "Needs Give Claude the
  canvas tools" while the first is off);
  `data-canvas-setting="tools|autoOpen|autoImages"`.
- Driver: `await t.hooks.preview(args = [], command = "claude")` returns what
  a tab started now would get, without starting one or adding `--resume`;
  `t.hooks.sources()` reports `hooked` (one of the two files that carry hook
  events) and `tools`.

Known limits: a package upgrade while the app runs makes new tabs use the
new binary with the old app (harmless while the card format is version 1).
A missing canvas file at spawn gives a tab without the wiring and no
message.

### SVG render rule and the fixes from the stage 2 security review (2027-01-01)

A 2 KB SVG with nested `<use>` made a WebKit web process allocate 6 GB, and
the pane draws SVGs in the app's own webview, so a hostile SVG reaching the
pane takes the whole window with it. Since stage 2 a card can arrive with no
step by the user, so:

- An SVG is drawn at once (`render: "auto"`) only when it is plain: at most
  1 MiB, UTF-8 (a UTF-8 BOM is fine, an XML declaration naming another
  encoding is not), no `<!DOCTYPE`, no `<!ENTITY`, no processing instruction
  but a leading `<?xml ?>`, and every element (prefix dropped) one of `svg g
  path rect circle ellipse line polyline polygon text tspan title desc defs
  linearGradient radialGradient stop clipPath`. Also not plain: the word
  `filter` or a `url(` that is not a bare local `#id` anywhere in the file
  (a label that says "filter" included), a quoted `url('#g')`, any `url(`
  inside a `clipPath`, more than 64 nested `g` or `svg`, a backslash, a
  character reference for an ASCII character. The scan reads comments and
  CDATA as markup; it can only err towards `ask`. Decided in
  `store::check` (`image::is_plain_svg`) for every source, `kansei show`
  included.
- `canvas_list` always returns `render`. A stored value is trusted only
  downwards: an SVG is `auto` only when its `card.json` says `auto` (stage 1
  SVG cards have no field and are `ask`); a raster image is always `auto`.
- An `ask` card that has not been approved renders no `<img>` in the list or
  expanded, so nothing fetches the asset: it shows "This SVG uses features
  that can be slow or heavy to draw." and a "Render it" button
  (`data-canvas-render`). Approval (`approvedAtom`, `approveCard`, driver
  `t.canvas.render(cardId)`) is kept in memory by card id, never saved, and
  dropped when the card is deleted or its tab closes, so a restart cannot
  bring a heavy SVG back on its own. Copy works without rendering (the
  clipboard tool reads the file, the webview does not).
- The hook never adds an SVG.
- Where the tools read: a path argument is accepted only when its canonical
  form (symlinks resolved) is inside the server's working directory at start
  (the session's folder; `/` gives no root; inside an AppImage mount `$OWD`
  is used instead, unverified on a real AppImage) or the system temp dir.
  Anything else, existing or not, gets one answer that says nothing about the
  file: "This tool only shows files inside the session's folder or the temp
  folder. For any other file, ask the user to run: kansei show <path>".
  Claude Code's Read deny rules do not cover files an MCP server opens, so
  inside those roots a deny rule does not stop the tool; that is why confined
  sessions get no wiring. One function (`mcp::file_input`) holds the rule for
  `document`, `page` and `media` too. The hook (it runs after a Read that
  Claude Code allowed) and `kansei show` (the user's own command) are not
  limited. A file swapped between the check and the read is not caught.
- In a title, white space of any kind (a line break, U+2028 and U+2029
  too) becomes one space, and control characters and bidi controls are
  removed before it is stored; an empty result falls back to the
  default title. A title could otherwise fake the origin line of a card's
  tooltip.
- When the three session files cannot be written (or the program path cannot
  be found) all three are removed, so a tab never starts with an old program
  path; the failure is logged.
- `isConfined` also looks past a `--`, so a word that is exactly `--bare` in
  a prompt turns the canvas off for that tab. A tab whose own `--settings`
  sits after a `--` gets Kansei's `--settings` too; which one Claude Code
  then uses was not tested (without hook events the poll fallback applies).

Accepted limits: 200 cards and 1 GiB per canvas but no total across canvases;
tool and hook cards are not removed before the user's own when a limit is
hit; for stage 4, a page card runs scripts in the same web process, so a
page can still stall the window: decide there whether pages need a step by
the user or a recovery path after a crash.

Checked live after the fixes (scratch dev instance, one Claude tab): the
files name `kansei_canvas` and allow only `mcp__kansei_canvas__image`; a
plain SVG draws at once; an SVG with a `<style>` and one `<marker>` shows the
placeholder with no `<img>` (the asset file was not read), draws after
"Render it" in both views, and is a placeholder again after a restart;
Claude found and called the renamed tool with no permission prompt; the same
image again answered "Already in the canvas"; a file outside the session's
folder and the temp dir got the generic answer and no card; reading an SVG
added no card; the tab status still followed the turn; logs clean.

### As implemented (stage 3, 2027-01-01)

Rust (`canvas/chart.rs`, and `store.rs`, `clipboard.rs`, `mod.rs`, `mcp.rs`):

- `chart::validate` follows `parseChartSpec` rule for rule and message for
  message. Both sides run `src/canvas/chart/fixtures/validation.json` (89
  cases: 20 valid, 69 errors, every message at least once), and 60,000
  generated specs gave the same stored spec and the same message on both
  sides (a temporary test). Differences that remain are in the JSON text
  itself: serde_json refuses a number out of range (`1e999`), a lone
  surrogate and nesting past about 128 levels with "not valid JSON: ...",
  where `JSON.parse` takes them.
- `chart` is a supported kind: `kansei show file.json`, `kansei show --kind
  chart -`, and the tool `mcp__kansei_canvas__chart`, allowed by its exact
  name in both settings files. The tool rejects unknown top-level arguments;
  `kansei show` drops unknown keys as `parseChartSpec` does, and a `title`
  key in the file is not the card's title (`--title` or the file name is).
- `asset` is the canonical spec: known keys only, in the order type, x, y,
  series, stacked, horizontal; whole numbers without `.0`, `-0` as `0`; mime
  `application/json`; 2 MiB for the input and for the stored text. A chart's
  `card.json` has `sha256: null` and no `render`; there is no duplicate
  check for charts.
- The `kcanvas` protocol does not serve charts; the pane reads the spec
  through `canvas_text`.
- `canvas_copy_png` hands the PNG to the clipboard tool as a 0600 file in the
  canvas dir whose name is removed before any data is written.

Front end (`src/canvas/cards/ChartCard.tsx`, `src/canvas/chart/`):

- `loadChart(canvasId, cardId)` reads `canvas_text` and parses it again; the
  card does this when it mounts, and the CSV and JSON copies do it again.
  States: "Loading...", "This chart could not be read: <reason>"
  (`data-canvas-chart-error`), "The chart could not be shown"
  (`data-canvas-chart-failed`, the cause in the tooltip).
- The width comes from a ResizeObserver on the card body; changes of 12 px
  or less are ignored so a scrollbar coming and going cannot start a resize
  loop.
- "Copy as image" copies the expanded drawing when there is one, else the one
  in the list: the SVG is cloned, every `var(--x)` replaced by its computed
  value, the hover marker dropped, the background filled with `--bg-raised`,
  and drawn at 2x. The card title is not in the picture. Control characters
  in a name are removed first (they are not valid XML).
- Every chart in the list is loaded and drawn, not only the visible ones.
- Driver: `t.canvas.chart(cardId)` returns the spec or `{ error }`;
  `t.canvas.copy(cardId, "png" | "csv" | "json")`.

Layout rules added after the first live look (2027-01-01):

- Value axis: the unit is on the highest tick only (the rightmost one on
  horizontal bars); a unit too long for the label column stands just above
  the top gridline. The x labels sit 4 px lower so the lowest y label and
  the first x label never meet.
- Category names stay horizontal when they fit, or fit shortened (at least
  four characters plus "...", and no two names may end up reading the same);
  otherwise they slant. The label band is at most 30 % of the height, not
  counting the axis title; a very low drawing shows every k-th name. The
  hover readout always has the full name. Text widths are estimates by
  character class (thin, average, capital, wide, full-width), each a little
  over what the UI font draws; nothing is measured in the DOM, so the layout
  stays a pure function.
- Pie: labels at the side with leaders in `--fg-muted` at 0.6 opacity and a
  swatch in the slice colour per label; when side labels would leave the pie
  less than half the width, the labels become a legend under it.
- Hover readout: beside the pointer on the side with more room, clear of the
  hovered mark, above or below when neither side is wide enough; for a pie,
  a corner clear of the circle. Known limits: in a narrow pane it can cover
  part of a legend, and with about ten or more series it can be taller than
  a 180 px drawing.

### Stage 4: document cards (2027-01-01)

Stage 4 was planned as documents and pages. It ships documents; pages are
held back (next section). Where the design above speaks of pages, frames,
`PAGE_CSP` or a `page` tool, it is not built.

Rust (`canvas/store.rs`, `mcp.rs`, `cli.rs`):

- A document is UTF-8 text (a BOM is dropped; invalid UTF-8 and any NUL byte
  are refused: "not text: a document has to be UTF-8 without NUL bytes"), at
  most 2 MiB, stored as given with mime `text/markdown; charset=utf-8`. No
  `render`, `sha256: null`, no duplicate check. An empty file is a valid
  document. The pane reads it through `canvas_text`; `kcanvas` does not
  serve it.
- `kansei show notes.md`, `.markdown` and `.txt`; `--kind document` with any
  path or `-`.
- Tool `document { markdown | path, title? }`: exactly one of the two ("give
  either markdown or path, not both", "markdown or path is missing"),
  unknown arguments refused, the size checked before anything is written.
  `path` goes through `mcp::file_input` (the session's folder and the temp
  dir) and then must name a `.md`, `.markdown` or `.txt` file, in any letter
  case, with no part of its path below the root starting with a dot, after
  links are followed: a tool must not be a way to put a `.env` on screen and
  into the data dir. `kansei show` has no such rule (the user runs it).
- Settings allow exactly three tools by name: image, chart, document
  (four with `page` since the page window stage, below).
- In this stage `page` was not a supported kind: `store::add` refused it
  before reading anything ("pages are not supported in this build", exit
  1) and `tools/list` did not offer it. Replaced by "Page cards in a window
  of their own" below.
- The `kcanvas` protocol serves image cards only and never answers with
  `text/html`; a card of any other kind is 404, a hand-written one included.

Front end (`src/canvas/cards/DocumentCard.tsx`, `src/canvas/document/`):

- Markdown is parsed in a worker of its own per document (`format.ts`,
  `markdown.worker.ts`), ended after 5 s: the parser is quadratic on some
  input, and a stored document would stall the window at every start.
- Limits are checked in the worker on the markdown tree, by the last remark
  plugin (`parse.ts`), before anything turns it into elements: that later
  step is where short table rows are padded to the header's width and where
  each reference gets its own copy of a URL. Counted: nodes plus columns
  times rows for every table, at most 5,000 for the list and 50,000
  expanded; a link or image whose URL or title is over 2,000 characters
  becomes its text; all URLs and titles together, counted once per
  reference, at most 2,000,000 characters.
- The document shows as plain text with the reason (`data-canvas-doc-plain`)
  when a limit is passed, the worker times out or cannot start, or the tree
  is nested over 100 levels. A document refused only for the list says so
  and offers "Show all".
- `react-markdown` draws from the worker's tree with `remark-gfm`: headings,
  lists, task lists (read-only boxes), tables, strikethrough, block quotes,
  rules, inline and fenced code (monospace, no syntax colours). Raw HTML is
  not rendered; it shows as text. Images are never loaded: "[image: alt]",
  or "[image]" without alt text.
- Links: only `http:` and `https:` without a user name or password are
  live. They are `<span role="link">`, not `<a>` (a middle click or the
  context menu cannot take the app's window anywhere), opened with the
  opener's `openUrl`. Any other link is plain text.
- Tables are as wide as their content and scroll sideways in the card; a
  cell grows to 320 px and then wraps between words, so a date or a version
  never breaks.
- In the list a document is at most 480 px high with a fade and "Show all"
  (`data-canvas-show-all`), which expands the card; over 200,000 characters
  the list shows the text cut there. Expanded it scrolls. Text can be
  selected.
- A document in the list is formatted and mounted only within one viewport
  of the visible part (`useNear`); away from it the card is an empty box of
  its last height or 480 px (`data-canvas-doc-far`).
- `document/cache.ts` keeps the text and the result, a refusal or a time-out
  included, for the 24 most recently used cards of the run, so a remount or
  expanding does not parse again; expanding parses again only after the
  list's limit or cut.
- Copy: "Copy text" (the stored markdown). States: "Loading...", "This
  document is empty", `data-canvas-doc-error`.
- Driver (dev only): `t.canvas.text(cardId)`.
- New dependencies: `react-markdown` 10.1.0, `remark-gfm` 4.0.1.

Checked live (scratch dev instance): see the stage 4 pull request.

### Pages: not drawn in the app's webview (2027-01-01)

Page cards were built twice in stage 4 and taken out before anything was
merged. The attempts are on the local branch `canvas-pages-attempt`.

What was found:

- With scripts. The first design framed a page in `<iframe
  sandbox="allow-scripts">` from `kcanvas` under a strict CSP. The live
  proof showed network, storage, the parent's DOM, pop-ups and navigation of
  the app all blocked, but `window.webkit.messageHandlers.ipc` present in
  the frame: wry registers that handler on the webview and WebKitGTK offers
  it to every frame; neither the sandbox nor a CSP covers it. A message from
  the page reached Tauri's dispatcher, which on Linux cannot tell a frame
  from the window, so the per-start invoke key was the only thing between a
  page and every command (writing to a terminal included), and Tauri prints
  the expected key to stderr when a wrong one arrives.
- Without scripts. The second design showed only "static" pages at once,
  chosen by a scan (no script, handler, frame, form, heavy SVG, or `data:`
  URL other than a small raster image) and served with `script-src 'none'`
  in `sandbox=""`. A deny list does not hold: the review found SVG end tags
  that the scan and the HTML parser read differently, clip paths applied
  from a stylesheet, thousands of compositing layers, nested grids, dashed
  strokes, and GIF and AVIF files that hide their size. Such a page stalls
  the window with no click and again at the next start.
- Any `kcanvas` HTML document is one top-level navigation (a link's context
  menu, a drag) away from holding every app command, because Tauri treats a
  registered scheme as local and this app has no command ACL.

Rules that hold from now on:

- No content from a tool or a file is parsed as HTML by the app's webview,
  and the app creates no `<iframe>`. `frame-src` stays as before stage 4.
- The `kcanvas` protocol never answers with `text/html`.

Decided for the page stage (kansei#63, designed together with the pop-out,
kansei#54): pages get a window of their own inside Kansei, a bare
WebKitWebView in a separate process with a memory limit, no wry message
handler and no Tauri init script, where scripts may run. Before it ships:
the probe list of the first design plus `window.webkit.messageHandlers` and
the frame navigating itself, run from inside a page; a page that loops or
eats memory must not stall or end the Kansei window; and a guard that
refuses every invoke whose webview is not the main one.

### Image size and SVG dash hardening (2027-01-01)

A file can state a small size and decode to a large one, and a short SVG can
ask for millions of dashes. These rules add to the 64 megapixel limit and the
SVG render rule above, and replace what those say about GIF and AVIF. They
hold for every source and are checked when a card is added; cards stored
before keep what was decided then. All of it is in `canvas/image.rs`.

- GIF: the size is the box around the logical screen and every frame (offset
  plus size), found by walking the blocks. A file with more than 10,000 frames
  is refused ("GIF has more than 10000 frames"). Malformed or cut off blocks
  and a missing trailer are refused ("could not read the size of the image:
  the file is damaged"), and so is a graphic control block under 4 bytes or a
  loop block under 3, after which a decoder could see other frames than the
  check did.
- AVIF: the size is the largest `ispe` box inside the `meta` box. Refused:
  - no `ispe` there ("AVIF that does not state its image size is not
    supported");
  - any `ispe` there that is not the plain 20-byte box ("AVIF states its image
    size in a form that is not supported");
  - a 64-bit size on `meta`, `iprp` or `ipco` ("AVIF with 64-bit box sizes
    around its image size is not supported");
  - the `avis` brand, major or compatible ("AVIF image sequences are not
    supported, only still images");
  - boxes that cannot be followed up to `meta` (the "damaged" message). A
    picture cut off after `meta` passes.
- SVG: also not plain, so `render` is `ask`, when a `stroke-dasharray` has a
  value below 0.5 or one the scan cannot read (`%`, `em`, `var()`), when
  `pathLength` is used with dashes, or when more than 200 elements are dashed.
  Every element inside a dashed `g` or `svg` counts. `none`, an empty value and
  an array of only zeros are a solid line and do not count.

Accepted limits: the sizes are what the file states, so picture data that is
larger than its header says is left to the decoder; there is no limit on
frames times pixels (GIF, animated WebP, APNG); one very long path with an
ordinary dash is still plain.

### Page cards in a window of their own (design, 2027-01-01; kansei#63)

A page card is HTML that Kansei stores but never draws in its own webview.
The card in the pane has a title, the size, "Open page" (while its window
is open: "Open in its own window" and "Close page", command
`canvas_close_page`), the copy action "Copy source", and under them the
reason when a page was stopped or could not be opened. "Open page" starts a helper process, `kansei page-view`, that
owns one window with one bare WebKitWebView. Nothing of the app is in that
process: no wry, no Tauri, no message handler, no app URI scheme.

Why a helper and not a view inside the app's process (read in the sources
of tauri 2.13.1, wry 0.58.2, webkit2gtk 3.1.0 and WebKitGTK 2.54.3): a view
in the app's process shares the app's network process even with a fresh
ephemeral context; several WebKit failures end in `g_error`, which would end
Kansei and its terminals; WebKit's own memory limit is a timer in the page's
process that a loop which never yields does not reach, and a kernel limit
cannot be put on a child that WebKit starts itself; and the page's window
would share the GTK main thread with the terminals.

What a page can and cannot do: scripts run; nothing is loaded from
anywhere (styles, scripts, images and fonts must be inline or `data:`
URLs); there is no network, no name lookup, no storage, no sound, no
clipboard access from script, and a page cannot read files. Nothing comes back from a page to
Kansei or to Claude except how its helper ended.

Store, producers:

- `page` is a supported kind: UTF-8 text by the document's text check, at
  most 4 MiB, stored as given, mime `text/html; charset=utf-8`, no `render`,
  `sha256: null`. `kansei show report.html` (`html`, `htm`), `--kind page`
  with a path or `-`.
- Tool `page { html | path, title? }`, allowed by its exact name: the page
  does nothing until the user opens it, and then runs outside the app. A
  `path` must name a `.html` or `.htm` file, not hidden, inside the roots,
  by the rule of the `document` tool. The description says what the
  paragraph above says.
- The `kcanvas` protocol still serves images only and never `text/html`.

Opening:

- Command `canvas_open_page(canvasId, cardId)` (main window only) checks the
  card, then starts
  `systemd-run --user --scope --quiet --collect --expand-environment=no
  --unit=kansei-page-<app pid>-<n>.scope --description="Kansei page window"
  -p MemoryMax=768M -p MemorySwapMax=0 -p OOMPolicy=kill -p TasksMax=256
  -p CPUQuota=150% -- <kansei> page-view <card dir>/asset --title <title>`
  with stdin a pipe that Kansei keeps open and stdout and stderr discarded,
  and records the child per (canvas, card); the card is checked again after
  the record is made. `--expand-environment=no` keeps `${VAR}` in a title
  literal (systemd 254 or newer; on older systems `systemd-run` fails and
  the page is refused with "Could not open the page: the page window could
  not be started").
- The child's environment is cleared and rebuilt from a fixed list: `PATH`,
  `HOME`, `USER`, `LANG`, `LC_*`, `XDG_RUNTIME_DIR`, `XDG_CONFIG_HOME`,
  `XDG_DATA_HOME`, `XDG_DATA_DIRS`, `WAYLAND_DISPLAY`,
  `DBUS_SESSION_BUS_ADDRESS` (`systemd-run` needs it; the helper drops it),
  `LANGUAGE`, `TZ`, `GTK_THEME`, `XCURSOR_*`, `GDK_SCALE`, `GDK_DPI_SCALE`,
  `KANSEI_NVIDIA_ENV`, and in debug
  builds `KANSEI_PAGE_PROBE`. No token or key in Kansei's environment
  reaches a page's processes, and no variable that turns WebKit's sandbox
  off (`SNAP*`, `WEBKIT_*`) or loads code (`LD_PRELOAD`, `GTK_MODULES`,
  `GST_*`) gets through.
- Pages need a Wayland session: without `WAYLAND_DISPLAY` the page is not
  opened ("Could not open the page: page windows need a Wayland session").
  On X11 WebKit would hand the page's process the X socket, which separates
  nothing.
- Pages are refused inside the AppImage ("Could not open the page: page
  windows are not available in the AppImage yet"): WebKit's programs live
  under a mount in `/tmp` there, which the helper hides, and no bundle has
  been tried.
- Without `systemd-run`, or when the helper cannot isolate itself or start
  WebKit's sandbox, the page is not opened and the card says why. No
  protection is dropped silently.
- A card that is already open is not opened twice ("This page is already
  open"). At most 4 page windows at a time ("Close a page window first: 4
  are open").
- Events: `canvas:page { canvasId, cardId, open: bool, reason?: string }`
  when a helper starts and when it ends. A normal close carries no reason.
  Reasons, from how the helper ended: exit 6 or a SIGKILL Kansei did not
  send, "This page was stopped: it used too much memory"; exit 7 or another
  signal, "This page stopped working"; exit 8, "This page was stopped: it
  kept changing the selection"; any other non-zero exit, "Could not
  open the page: <why>" with a fixed text per code (3 "it could not be
  isolated on this system", 4 "the page view could not start", 5 "the page
  file could not be read", else "the page window could not be started"). The closing event is held until 300 ms after the
  start so that it follows the command's answer.
- Helpers are ended (stdin closed, SIGKILL after 2 s, then `systemctl
  --user kill` of the unit) when their card is deleted or trimmed away, the
  canvas is cleared or removed, the tab closes, and when the app exits.

The helper, `kansei page-view <file> --title <text>` (dispatched in `main()`
with the other headless commands, before Tauri):

1. Reads the file (`O_NOFOLLOW`, a regular file, at most 4 MiB) and closes
   it. `setsid()`, so the helper has no controlling terminal. Connects to
   the Wayland socket and keeps that one descriptor, close-on-exec.
2. While still single-threaded: `unshare(CLONE_NEWUSER | CLONE_NEWNET |
   CLONE_NEWNS | CLONE_NEWIPC)`, `setgroups` deny, the uid and gid maps to itself. Then,
   in its own mount namespace:
   - mounts made private, the working directory moved to `/`;
   - an empty tmpfs over all of `/run`, over `/tmp` and over `/var/tmp`
     (64 MB each, charged to the scope), and over the old runtime directory
     if it was elsewhere. A network namespace does not hide sockets that
     are files: the session and system buses, PulseAudio and PipeWire, the
     keyring and gpg agents, the accessibility bus, the Wayland socket's
     name, and the name services (systemd-resolved, avahi, nscd) all live
     there, and a name lookup through systemd-resolved would carry data out
     in a host name. Hidden by default, not by a list;
   - a new `/run/user/<uid>` (0700) as `XDG_RUNTIME_DIR`, with a private
     cache directory in it as `XDG_CACHE_HOME`;
   - a small `/dev` in place of the host's (a tmpfs moved over it): `null`,
     `zero`, `full`, `random`, `urandom`, a `tty` that is `null`, empty
     `shm` and `pts`, and the `fd` links. No `uinput` (writable by the user
     on many desktops: a keyboard at kernel level), no terminals, no sound
     or video devices, no GPU nodes (GTK then draws in software;
     `LP_NUM_THREADS=0` keeps Mesa from starting a thread per core);
   - the home directory read-only, with everything mounted below it
     (`mount_setattr`, Linux 5.12 or newer), and `~/.ssh` and `~/.gnupg`
     empty; `/var/lib/sss/pipes` empty where it exists.
   Then the environment: `WAYLAND_DISPLAY` set to a name that does not
   exist and, just before GTK starts, `WAYLAND_SOCKET=<fd>` (libwayland
   takes the descriptor, keeps it from child processes and removes the
   variable; WebKit then has no Wayland socket to give
   the page's process, which could otherwise type into other windows
   through the compositor's virtual keyboard), `GDK_BACKEND=wayland`,
   `DBUS_SESSION_BUS_ADDRESS` and `GST_REGISTRY` removed, `NO_AT_BRIDGE=1`.
   Then all capabilities are dropped. Last, a self-test: `/run`
   holds only what the helper made, the old bus and name service sockets do
   not connect, a lookup of `_localdnsstub` (which systemd-resolved
   answers itself) fails, `/dev/uinput` and `/dev/snd` do not open, and a
   file cannot be made in the home directory. Any failure in this step ends the helper with exit 3 and a
   one-line message.
3. Applies the NVIDIA workarounds of `main()`. Refuses to start (exit 4)
   inside a container, without `bwrap` or `xdg-dbus-proxy`, or when a trial
   `bwrap` run fails: WebKit would go on without its sandbox.
4. `glib::set_prgname("kansei-page")` (the window's class on Wayland),
   `gtk::init`, a plain `gtk::Window` (900 x 700, title "<card title> -
   page"). In it, top to bottom: a fixed bar that the page cannot draw
   over, "Page made by a tool. Do not type passwords here, and check
   anything you copy from it." (fixed colours that do not follow the theme
   or dim when the window is not focused: #f2f2f2 on #2b2b2b with an amber
   line below); the "not responding" bar (hidden until
   needed); the view. The view is a `webkit2gtk::WebView` on a fresh
   `WebContext` with an ephemeral `WebsiteDataManager`,
   `set_sandbox_enabled(true)`, memory pressure settings (limit 512 MB,
   kill threshold 1.0, poll 1 s), a proxy that leads nowhere
   (`http://127.0.0.1:9`), a new `UserContentManager` with nothing
   registered, and `HardwareAccelerationPolicy::Never`.
5. One policy through `default_content_security_policy` (it replaces every
   policy the page brings): `sandbox allow-scripts; default-src 'none';
   script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:
   blob:; font-src data:; media-src data: blob:; base-uri 'none';
   form-action 'none'`.
6. Settings off: WebGL, WebRTC, media stream, encrypted media, web audio,
   media source, developer extras, local storage and databases, page
   cache, clipboard access from script, file access from file URLs (both
   switches), top navigation to data URLs, fullscreen, modal dialogs,
   windows opened by script, console output.
7. Refused by handlers: every navigation and new-window decision except
   the first load of `about:blank`, `create`, permission requests,
   downloads, the context menu, printing, file and colour choosers, script
   dialogs (`alert` and the rest return at once), notifications,
   fullscreen, HTTP authentication; drops into the view are off and a drag
   out of it is cancelled when it begins.
8. `load_bytes(html, "text/html", "utf-8", base None)`.
9. Unresponsive (`is-web-process-responsive` false, which WebKit notices
   only at the next interaction): the bar "This page is not responding"
   with "Stop page". "Stop page" ends the page's process and the helper
   exits 0. When the page's process ends by itself the helper exits at
   once: 6 when WebKit stopped it for memory, 7 otherwise. The window
   closes and the card says why; there is no message in the window and
   nothing is reloaded.
10. The primary selection: WebKit gives a page's selection to the desktop
    whenever a script makes one, with no click and no focus. A page window
    never keeps the primary selection: before every round of its main loop
    the helper asks whether one of its windows owns it, and if so gives it
    up at once, also when the user made the selection (GDK cannot tell a
    later take by a script from the user's, and a script that keeps taking
    can win the selection back from another program). Takes with no
    button, key or touch input in the view in the second before are
    counted, and after 10 the page is ended with exit 8.
11. Closing the window: `terminate_web_process()`, then quit. The helper
    also quits when its stdin reaches end of file (Kansei asked, or Kansei
    is gone), and ends itself 3 s later if its main loop hangs. Exit
    codes: 0 closed, 3 could not isolate, 4 could not start the view, 5 bad
    arguments or file, 6, 7 and 8 as above.

Debug builds only: with `KANSEI_PAGE_PROBE` set, the helper prints every
change of the page's `document.title` to stderr, one line each, so a probe
page can report what it found. The window's title never follows the page.
A release build has no such channel.

App guard, independent of pages: the invoke handler refuses every command
whose webview label is not `main` ("not allowed from this window").
Plugin commands are limited to `main` by the capability file.

Known limits:

- A page window has no sound and is not in the accessibility tree. Its
  theme comes from `GTK_THEME` and the GTK settings file, not from the
  desktop's live setting.
- The home directory stays readable (not writable) for the helper and
  WebKit's network process, and socket files under it can still be
  connected to; the page's own process sees neither. Those two processes
  can also send signals to the user's other processes, and where
  `ptrace_scope` is 0 the network process could attach to the helper.
  Reaching any of this takes a working exploit of the page's process and
  then of the network process, and nothing read can be sent anywhere.
- Needs Linux 5.12 or newer; on older kernels pages are refused (exit 3).
- Systems that keep their programs under `/run` (NixOS) cannot open pages:
  the helper refuses with exit 4.
- A page controls its whole content area below the fixed bar and can
  imitate any other program there. Nothing typed into it can leave, but it
  can show it or try to get the user to carry it elsewhere.
- A copy made in a page (Ctrl+C, or a click the page turns into a copy)
  can put other text on the clipboard than what was shown, as on any web
  page. The bar says to check what is copied.
- Middle-click paste out of a page window does not work, because the
  window never keeps the primary selection. A take by a page, though given
  up at once, still empties what the user had selected elsewhere (up to
  ten times without input before the page is ended).
- Limits are per window: four windows can hold about 3 GB and six cores.
- WebKit's process for its own network code is not sandboxed by WebKit; it
  runs with the helper's view of the system (no network device, no name
  service, an empty runtime directory, the user's files readable). It
  refuses `file:` loads the helper did not grant.
- Not available in the AppImage; untested on systems older than systemd
  254.
- The invoke guard is tested on Tauri's mock runtime only; the app has no
  second webview to try it with.

Proved live on the first build (2027-01-01, 77 probes through a debug
console shim): no message handler, no Tauri objects, origin "null",
`about:blank`; nothing reached a listener on loopback or the LAN by fetch,
XHR, WebSocket, EventSource, beacon, img, script, media, object, embed,
stylesheet, CSS url, ping, form, frame, worker, `window.open` or
navigation; no `file:` access; no storage; no clipboard, media devices,
notifications or geolocation; dialogs return at once. A yielding allocator
was stopped by WebKit's limit in 3 s, a non-yielding one by the kernel
limit in 2 s, and a `while(true){}` page closed in 0.05 s; Kansei stayed
responsive throughout. `<link rel=preconnect>` is not stopped by the
policy (the proxy and the namespace stopped it), which is why the layers
below the policy are required.

Proved live on the hardened build (2027-01-01, through `KANSEI_PAGE_PROBE`):
the probe list again with the same results; 0 of 14 unique host names
looked up through `dns-prefetch`, `preconnect` and images (read from
systemd-resolved's cache with `resolvectl query --network=no`, with a
control; `resolvectl monitor` needs authentication and was not used), and
`getent ahosts` fails inside the helper's namespaces; no socket file under
`/run`, `/tmp` or `/var/tmp` for any of the helper's processes, and only the
helper itself holds the Wayland connection; no web audio, `play()` refused;
the yielding allocator ends with exit 6 and the card shows the memory
reason, the non-yielding one is ended by the kernel at 768 MB; a window
opens in about 0.5 s and rests at about 150 MB.

Left for the user, because they need a real pointer or keyboard: a real
copy from a page and what lands on the clipboard; middle-click paste of a
selection made in a page (expected: nothing of the page is pasted); a
`<select>` opened near the top against the
fixed bar; dragging a link out of the page; the "not responding" bar and
"Stop page".

### Pop-out and media cards (design, 2027-01-01; kansei#54, kansei#55)

The last two canvas stages, built together. Where this section and the
stage 1 design above disagree ("Pop-out", the `media` kind, the protocol's
`media` route), this section holds.

Pop-out:

- `canvas_popout(canvasId, cardId)` (main window only) opens a second Tauri
  window, label `canvas-<n>`, 900 x 700, title "<card title> - Kansei", on
  `index.html?popout=<canvasId>/<cardId>`. A card that is already popped out
  gets its window focused, not a second one. At most 6 pop-out windows
  ("Close a pop-out window first: 6 are open").
- `src/main.tsx` checks the query before anything else and renders only
  `PopoutCard`: the card's body as in the expanded view, its title and its
  copy actions. No tabs, no ptys, no watchers, no panels, and it never
  writes `tabs.json` or `prefs.json`. The theme and "your card changed"
  come through the feed below. A deleted card shows "This card was
  deleted".
- The pop-out runs the app's own page, so it is trusted code showing the
  same content the pane shows. It is still built so that script running in
  one (a rendering bug) gets next to nothing:
  - `capabilities/canvas.json` gives `canvas-*` no permission at all
    (`"permissions": []`): no plugin command and none of Tauri's core
    commands, so a pop-out can neither listen to an event (`pty:data`
    carries every terminal) nor emit one (the main window acts on events).
    The pop-out page calls no plugin command; a test pins both.
  - The invoke guard lets `main` call everything and a `canvas-*` window
    call only a fixed list: `canvas_card`, `canvas_text`,
    `canvas_copy_image`, `canvas_copy_png`, `canvas_path`,
    `canvas_media_info`, `canvas_media_url`, `canvas_open_link` and
    `canvas_popout_feed`. Everything else is refused as before ("not
    allowed from this window").
  - From a `canvas-*` window the commands that name a card work for that
    window's own card only ("not this window's card" otherwise).
  - `canvas_open_link` takes http and https without a user name, at most
    2000 characters, opened from Rust; from a pop-out at most one a second
    ("Wait a moment before opening another link").
  - The `kcanvas` protocol follows the same rule: `main` gets every
    card, a `canvas-*` window its own card, any other window nothing (the
    same 404 as a card that does not exist).
  - A pop-out window cannot leave its page: a navigation is allowed only
    to the window's own address (origin, path and query; the fragment may
    differ), so a reload works and neither another site nor the full app
    loads in it.
  - `canvas_popout_feed(onEvent)` is how Rust talks to a pop-out, over a
    Tauri channel, which needs no permission: `{ kind: "theme", theme }`
    at once when a theme is known and again when it changes, and
    `{ kind: "changed" }` when the window's canvas changed (the pop-out
    reads its card again). One feed per window; a second call replaces the
    first.
  - `canvas_popout_theme(theme)` (main only) is how the main window hands
    Rust the theme it applied, at start and on every change; Rust keeps
    the last one (under 6 KiB, so a feed message is always sent inline)
    for new pop-outs. There are no theme
    events.
- A page card has no Tauri pop-out: its Pop out button is "Open page".
- When the main window closes, every pop-out window is closed with it and
  the app exits as before. A pop-out never keeps the app alive.
- No `kcanvas` URL becomes a top-level document, as before.

Media cards:

- `media`: no `asset`; the card points at `origin`, stored as the resolved
  path of an existing regular file. The extension decides the type: audio
  `mp3 wav ogg oga opus flac m4a aac`, video `mp4 m4v webm mkv mov`. The
  file's first bytes must also be a container that goes with the extension
  (ID3 or an MPEG audio frame, RIFF/WAVE, OggS, fLaC, ADTS, an ISO `ftyp`
  box, EBML); anything else is refused ("this is not an audio or video file
  the canvas plays"). `card.json` has `media: "audio" | "video"`, the mime
  from the extension, and `bytes` at the time it was added. Files are not
  copied: videos are large and live in project folders.
- Producers: `kansei show clip.mp4` (by extension; `--kind media` too), and
  a fifth tool, `media { path, title? }`, allowed by its exact name. A
  `path` follows the rule of the `document` tool with the media
  extensions. No hook.
- Media does not go through the `kcanvas` protocol, which keeps serving
  images only. WebKitGTK's media player refuses custom schemes outright up
  to 2.54.4 (its source element takes `http`, `https` and `blob` only), and
  from 2.54.5 wry can only hand it a whole buffer, so a large video would
  sit in memory twice. Media is served by a small HTTP listener inside
  Kansei instead:
  - bound to `127.0.0.1` on a port the system picks, started when the first
    media URL is asked for;
  - `canvas_media_url(canvasId, cardId)` returns
    `http://127.0.0.1:<port>/m/<ticket>`: a ticket is 128 random bits,
    stands for one card, and is forgotten when the card or its canvas goes
    and when the app exits. Nothing else is served: no listing, no other
    path, no other file;
  - every request: GET or HEAD only, a `Host` header of exactly
    `127.0.0.1:<port>`, a known ticket, and again the checks that the card
    is a media card and `origin` is still a regular file with the right
    first bytes; anything else gets an empty 404 (a connection over the
    limit is just closed);
  - `Range: bytes=a-b`, `a-` and `-n` (206 with `Content-Range`; 416 when
    it cannot be met), the whole file with its true `Content-Length`
    otherwise, sent in pieces of 64 KiB from the open file, so nothing
    large is held in memory; the card's audio or video mime,
    `X-Content-Type-Options: nosniff`, `Cache-Control: no-store`,
    `Accept-Ranges: bytes`, `Connection: close`;
  - at most 8 connections at a time, 8 KiB of request head, 10 s to send
    the head and 30 s without progress on a write.
  CSP: `media-src 'self' http://127.0.0.1:*`. A ticket in a URL is the only
  thing between another local program and one media file the user was
  shown anyway.
- Nothing of a media file is read by the webview until the user presses
  Play. The card body shows "Audio" or "Video", the file name, the size and
  a Play button (`data-canvas-play`); Play mounts `<audio controls
  autoplay>` or `<video controls autoplay>` on the `media` URL. Reason: the
  decoders run in the app's web process, so a file is decoded only when the
  user chooses to, as with their own player. Play asks for the media URL
  first. A playing element stays mounted while its card is.
- `canvas_media_info(canvasId, cardId)` gives `{ exists, bytes }`; a card
  whose file is gone shows "File not found: <path>" and "Check again" in place of Play (it
  asks again; so does the window regaining focus). A
  file the installed GStreamer cannot play shows "This file could not be
  played".
- Copy: "Copy path".
- Dev driver: `t.canvas.play(cardId, { muted })`, `t.canvas.seek(cardId,
  seconds)`, `t.canvas.media(cardId)` giving `{ state, currentTime,
  duration, error }`, and `t.canvas.popout(cardId)`.

To prove live: audio and video play and seek through the listener, in the
dev instance and in a build that serves the app from `tauri://localhost`
(a page there must be allowed to load media from `http://127.0.0.1`); a
200 MB video starts without
being read whole; a renamed text file is refused; a card whose file is
deleted says so; a pop-out opens for an image, a chart, a document and a
media card, copies work in it, a command outside the list is refused from
it, it closes with the main window, and the watchdog log stays quiet with
a pop-out on a hidden workspace.

Known limits: media is decoded by GStreamer inside the app's web process,
which is not sandboxed; which formats play depends on the installed
GStreamer plugins (AAC sound and software H.264 need `gst-libav`); a media
card breaks when its file is moved; the theme of a pop-out follows the
main window only while that is open, which it always is; `media-src`
allows `http://127.0.0.1:*`, so script in a webview (there is none from
card content) could send blind GETs to local ports; a local program can
hold the listener's 8 places and stop media from playing; each pop-out
is a web process of its own (about 230 MB resident, about 50 MB of it
private, in a built app); a video with sound starts on Play because the
click is a user gesture, so a script-made click without one leaves the
player paused with its controls.

