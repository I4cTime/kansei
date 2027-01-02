# Changelog

All notable changes to Kansei are documented here. Format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). There are no
releases yet; everything so far is on `main` as 0.1.x.

## [Unreleased]

### Changed

- **Skills panel** (2027-01-01). One skill whose file Kansei may not or cannot
  read no longer fails the whole list: the others load and a note names it.
- **Links in a project's Claude files do not lead to secrets** (2027-01-01). A
  symlink such as `.claude/agents/notes.md` -> `../../.env` in a repository is no
  longer read: a linked file has to be visible and not named like a secret.
  `CLAUDE.md` -> `AGENTS.md` and skills linked from `.agents/skills/` work as
  before.
- **Worktree files are not editable from Kansei** (2027-01-01). Files inside a
  project's `.claude/worktrees/` are whole checkouts, not Claude configuration,
  so they left the file allowlist. Links to them open read-only by the rule for
  project files (see "Terminal links to project files").
- **A local listener for media** (2027-01-01). Audio and video cards play from a
  small HTTP listener inside Kansei, because WebKitGTK's player takes no custom
  scheme. It is bound to 127.0.0.1, starts with the first Play and serves one
  file per unguessable link, which stops working when the card or its tab goes.
  See `SECURITY.md`.
- **Commands from the main window only** (2027-01-01). Kansei's own commands are
  refused for any webview other than the main window's ("not allowed from this
  window"). The one exception is a canvas pop-out window, which may call nine
  commands to show and copy its own card and open its links. It has no access to
  Tauri's events or to any core or plugin command.
- **Panels follow the files on disk** (2026-12-15). A file watcher in the
  Rust core (`notify` 9, inotify) watches what the panels read: `~/.claude`
  settings, `CLAUDE.md`, agents, skills, rules, workflows and the plugin
  lists, `~/.claude.json`, transcripts and live sessions, memory folders, the
  active tab's project files (`CLAUDE.md`, `.mcp.json`, `.claude/`) and the
  top two levels of each workspace root. It reports only which area changed
  (`watch:changed { areas }`, at most every 500 ms per area, every 2 s for
  sessions and `~/.claude.json`), and the open panel reloads quietly: the old
  list stays until the new one is in, search, selection, open rows and scroll
  stay, a failed reload keeps the old data with one toast. Forms with unsaved
  changes (Hooks, Settings, Permissions, an MCP server being edited) and the
  editor sheet are never reloaded. Kansei's data dir is never watched, so its
  own writes cannot start a reload loop. Projects and Sessions keep a 60 s
  timer (was 15 s) for what a watch cannot see. While a claude is busy its
  transcript changes all the time: the Sessions list then reloads up to every
  5 s (was every 15 s), Projects rescans for session changes at most every
  15 s and Calendar and Today usage at most every 5 minutes, as before; an
  idle machine does less work than before. A folder deleted and recreated,
  or renamed away and recreated, is watched again. New commands
  `watch_configure` (only registered project and scanned workspace roots)
  and `watch_status`, events `watch:changed` and `watch:status`; Settings,
  This app: "Watch files for changes" (`watchFiles`, default on; off is the
  old timers). A refused watch (inotify limit) is one toast, sent the moment
  it happens, and the affected panels go back to their timers.

- Internal: the 3,500-line `src-tauri/src/board.rs` is split into
  `src-tauri/src/board/`, one file per section; no behaviour change (2026-12-15).
- **Tab status from Claude Code hooks** (2026-12-14). The Claude tabs Kansei
  spawns now report busy, waiting and done through Claude Code hooks instead
  of Kansei polling Claude Code's session files every second and running
  `claude agents --json` every 4 s while a tab is busy. Kansei writes a
  hooks-only settings file and a small relay script into its data dir
  (`hooks/`) and starts Claude tabs with `--settings <that file>`; your
  `~/.claude/settings.json` is not touched and your own hooks keep running.
  Each hook drops its payload into a private spool that Kansei reads four
  times a second. A permission prompt shows what it asks for ("permission to
  use Bash", or Claude's own notification text), and answering it with Enter
  or a number shows the tab busy again right away. The context gauge is
  re-read when an event arrives. Tabs that deliver no event (an older Claude
  Code, a tab with its own `--settings`, the pref off) keep the old polling.
  The pty gets `KANSEI_TAB` and `KANSEI_EVENTS`; new Rust commands
  `hook_events_info` and `hook_events_status`; Settings, This app, Terminal:
  "Tab status from Claude Code hooks" (`hookEvents`, default on).

### Added

- **Terminal links to project files** (2027-01-01). A link to a text file inside
  the folder a tab was started in opens in the editor sheet, read-only and at the
  link's line, instead of the file manager. Not shown that way are hidden files
  and files in hidden folders, files whose name says they hold secrets, binary
  files, files over 2 MiB and links that lead out of the folder; those still go
  to the file manager, as does Ctrl+click. Files Kansei edits open editable as
  before. New command `project_file_read`; `fs_link_check` takes the tab's `cwd`
  and answers `"project"` for such a file.
- **Canvas pop-out windows** (2027-01-01). "Pop out" on a card shows it in a
  window of its own (900 x 700) with its copy button, in the main window's theme.
  At most six are open at a time; a second click brings the card's window to the
  front. They close with their tab and with the main window, and a card that is
  deleted meanwhile says so. Page cards keep "Open page". New commands
  `canvas_popout`, `canvas_card`, `canvas_open_link`, `canvas_popout_feed` and
  `canvas_popout_theme`.
- **Canvas media cards** (2027-01-01). The canvas plays audio (mp3, wav, ogg, oga,
  opus, flac, m4a, aac) and video (mp4, m4v, webm, mkv, mov):
  `kansei show clip.mp4`, or `--kind media`. Claude gets a fifth tool, `media`
  (`mcp__kansei_canvas__media`), allowed by its exact name like the others; it
  takes a file by the rule of `document`. Only the first bytes are read, to check
  the type, until you press Play. The file is not copied, so a card whose file is
  moved or deleted shows "File not found: <path>". Copy offers "Copy path". What
  plays depends on the installed GStreamer plugins; most mp4 files need
  `gst-libav`. New commands `canvas_media_info` and `canvas_media_url`.
- **Canvas page cards** (2027-01-01). HTML pages open in a window of their own:
  `kansei show report.html`, or `--kind page` with `-` for stdin, adds a card
  with "Open page", "Close page" and "Copy source", and nothing runs before the
  click. Claude gets a fourth tool, `page` (`mcp__kansei_canvas__page`), allowed
  by its exact name like the others; it takes the HTML itself or a `.html` or
  `.htm` file by the rule of `document`. The page, up to 4 MiB, runs in a helper
  process (`kansei page-view`) with limits on memory, tasks and CPU. Its scripts
  run, but it has no network, name lookups, storage or sound and cannot read
  files, so everything has to be inline. A fixed bar above the page warns against
  typing passwords into it, and the card says why a page was stopped. At most
  four page windows are open at a time, and each closes with its card, its tab or
  Kansei. Pages need a Wayland session, Linux 5.12 or newer, systemd 254 or newer with user scopes,
  `bubblewrap` and `xdg-dbus-proxy`; they do not open from the AppImage yet, and
  screen readers cannot see them. New commands `canvas_open_page` and
  `canvas_close_page`, and the event `canvas:page`.
- **Canvas document cards** (2027-01-01). The canvas shows markdown documents:
  `kansei show notes.md` (`.txt` too), or `--kind document` with `-` for stdin.
  Claude gets a third tool, `document` (`mcp__kansei_canvas__document`), allowed
  by its exact name like the others; it takes the text itself or a `.md`,
  `.markdown` or `.txt` file inside the tab's folder or the temp folder, not a
  hidden one or one in a hidden folder. A document is GitHub flavoured markdown
  of up to 2 MiB; raw HTML is shown as text, images are not loaded and only http
  and https links are live. One that has too many parts, is nested too deeply or
  takes more than 5 seconds to format is shown as plain text. Copy offers "Copy
  text". HTML pages are not drawn inside the app; they open in a window of their
  own (see "Canvas page cards").
- **Canvas chart cards** (2027-01-01). The canvas draws charts: line, area, bar,
  scatter and pie, in the theme's colours, with a legend from two series on and
  the values under the pointer. `kansei show sales.json`, or `--kind chart` with
  `-` for stdin, adds one from a small JSON spec (`type`, `series` of `[x, y]`
  points, optional `x`, `y`, `stacked` and `horizontal`), and Claude gets a
  second tool, `chart` (`mcp__kansei_canvas__chart`), allowed by its exact name
  like `image`. A chart has 1 to 12 series of at most 5000 points each and 2 MiB
  in all; a pie takes one series and sums the smallest slices as "Other" past 8.
  A spec that breaks a rule is refused with a message that names the field; the
  pane checks the stored spec again with the same rules. Copy offers "Copy as
  image" (a PNG at twice the size, on the card's background), "Copy data as CSV"
  and "Copy spec as JSON". The series colours run blue, yellow, red, cyan, green,
  magenta, an order chosen to keep the first ones apart for colour-blind readers.
  New command `canvas_copy_png`.
- **Canvas tools for Claude** (2027-01-01). Claude can now show cards itself.
  Each Claude tab gets a `kansei_canvas` MCP server (`kansei canvas-mcp`)
  through `--mcp-config`, with a first tool, `image`
  (`mcp__kansei_canvas__image`); the settings file the tab starts with allows
  exactly that tool, so showing a card does not ask for permission. The tool
  reads only inside the tab's folder or the temp folder. Images Claude opens
  with its Read tool appear as cards on their own through a `PostToolUse` hook
  (`kansei canvas-hook`), SVGs excepted, and an image whose card is already in
  the canvas is not added again. An SVG that is not plain shapes, or is over
  1 MiB, is drawn only after "Render it" (`render` in card.json). Kansei writes
  `canvas/mcp.json`, `canvas/settings.json` and `canvas/settings-hooks.json`
  (the last one with the tab status hooks too) into its data dir at every
  start; nothing in `~/.claude` is changed. A tab with its own `--settings` gets
  no permission rule or image hook, and the tool only when its arguments begin
  with a `--` option; a tab with its own `--mcp-config` or
  `--strict-mcp-config` gets those two but not the tool; a tab with
  `--restricted`, `--safe-mode` or `--bare` gets none of it.
  Settings, This app, Canvas: "Give Claude the canvas tools" (`canvas`, default
  on, for tabs started after the change) and "Show images Claude reads"
  (`canvasAutoImages`, default on, needs the first one).
- **Canvas** (2026-12-31). A pane to the right of the terminal for what a
  terminal cannot draw. Any program in a tab adds a card with
  `kansei show [--kind <kind>] [--title <text>] <path | ->`; the tab's pty gets
  `KANSEI_CANVAS`, which names its canvas. This first stage shows images (PNG,
  JPEG, GIF, WebP, AVIF, SVG, recognised by their bytes; up to 32 MiB and 64
  megapixels each). Documents, pages, audio and video, and the pop-out
  window follow in later builds. The pane opens by
  itself when a card arrives in the active tab, or on switching to a tab with
  new cards, without taking the keyboard from the terminal; with the setting
  off, or in a row under 640 px, a dot on the tab and a count on the rail's new
  canvas button show them instead. Ctrl+Shift+G, that button and the palette's
  "Open canvas" and "Close canvas" toggle it. Each card can be copied (the
  image through `wl-copy` or `xclip`, an SVG's source, the file's path),
  expanded and deleted; Clear, also "Clear canvas" in the palette, asks first.
  Cards are copies in the data dir (`canvas/`), at most 200 cards and 1 GiB per
  tab, and come back with their tab after a restart (`canvas` and `canvasOpen`
  per tab in tabs.json); a closed tab's canvas is removed 14 days after the
  first start that finds it without a tab. Settings, This app, Canvas: "Open the
  pane when a card arrives" (`canvasAutoOpen`, default on); the pane's width is
  `canvasWidth` (default 480). New commands `canvas_watch`, `canvas_list`,
  `canvas_text`, `canvas_path`, `canvas_copy_image`, `canvas_delete`,
  `canvas_clear` and `canvas_gc`, the event `canvas:changed`, and a read-only
  `kcanvas:` protocol that serves card images to the webview.
- **Plugins panel** (2026-12-14). A new sidebar panel after Skills lists the
  installed Claude Code plugins (`~/.claude/plugins/installed_plugins.json`)
  grouped by marketplace, with a search box over names, descriptions and
  everything a plugin adds. Each row shows its version, what it contributes
  (skills, commands, agents, hook events, MCP and LSP servers, output styles,
  workflows, themes, monitors, executables) and an enabled switch; the detail
  lists every item with its `/plugin:name` form, opens skills, commands and
  agents read only in the editor, and says which settings file decides the
  state. The switch writes `enabledPlugins` in `~/.claude/settings.json`, or
  in the project's `.claude/settings.json` or `.claude/settings.local.json`,
  keeping every other key, and warns when a higher-precedence file overrides
  it. Install, update and uninstall stay with the CLI: the panel shows the
  exact `claude plugin` command with a copy button and never runs it. A
  read-only Marketplaces list shows each marketplace's source, and ids enabled
  in a settings file but not installed get their install command. Missing or
  malformed manifests are listed with a note. The MCPs panel's plugin servers
  get "Show in Plugins". Ctrl+Shift+1..9,0 are now bound to their panels by
  id, so Workflows keeps Ctrl+Shift+0; Plugins has no key of its own.
- **Model breakdown** (2026-12-14). See which model did the work. The
  Calendar's Usage block gets a Models block for the day, the visible week or
  month, or the last 14 days: per model the input, cache write, cache read
  and output tokens and the share of the total, under the headline
  "main N % / subagents M % of output". In Sessions a row's chevron opens the
  session as a tree: the main thread with its models and tokens, then each
  subagent run in start order with its agent type, description, model,
  tokens and tool uses. Model ids are shortened by rule (`claude-` prefix and
  date suffix dropped). The usage index moves to version 2 and is rebuilt
  once; the tree is read on demand (the new `session_breakdown` command) from
  both transcript layouts, subagent files with their meta and the older
  sidechain lines inside the main transcript.
- **Find in terminal** (2026-12-14). Ctrl+Shift+F or "Find in terminal" in
  the palette opens a find bar at the top right of the focused terminal pane
  (each pane of the split has its own). It searches the scrollback as you
  type and highlights every match in the theme's accent, the current one in
  its warn colour, with a "3 of 17" counter; Enter and Shift+Enter step
  through the matches, the toggles switch to case-sensitive and regular
  expression search, and Esc closes the bar, clears the highlights and goes
  back to the terminal. Each tab keeps its query, so reopening the bar
  restores it. Uses `@xterm/addon-search` 0.16.
- **Session context** (2026-12-14). What every session pays before the first
  message: a Projects row action (the scroll icon) and the palette command
  "Show session context" (active tab's folder) open a sheet listing every
  instruction file a Claude Code session started there loads, in the
  documented order (managed policy, user `CLAUDE.md` and rules, each
  `CLAUDE.md`, `.claude/CLAUDE.md`, `.claude/rules` and `CLAUDE.local.md` from
  the top of the tree down, `@path` imports up to four hops, the first 200
  lines or 25 KB of `MEMORY.md`), largest first with a size bar, kind, about
  N tokens (characters / 4) and lines, and the importing file. The total at
  the top counts only what loads at launch; path-scoped rules are listed as on
  demand, missing imports, repeats and cycles as not loaded, and a line says
  what files cannot show (tools, MCP definitions, skills, system prompt).
  Clicking a file opens it in the editor, view only outside Kansei's
  allowlist. New commands `context_stack` and `context_read`; read only.
- **Permissions editor** (2026-12-14). Settings gets a Permissions tab for the
  `allow`, `ask` and `deny` rules and `defaultMode` of `~/.claude/settings.json`,
  a project's `.claude/settings.json` or its `.claude/settings.local.json`.
  Rules are added through one input checked against the documented syntax
  (malformed rules, `mcp__` rules with parentheses, unanchored allow globs and
  duplicates are refused; risky but valid rules get a warning), removed, or
  moved to another list; a rule in several lists of one file shows which list
  wins (deny, then ask, then allow). The mode select offers only the documented
  modes and says when Claude Code ignores `auto` or `bypassPermissions` in a
  project file. The Effective view merges every scope in evaluation order with
  each rule's source, crosses out rules an earlier one always beats, marks
  project allow rules that wait for folder trust, and filters by text. Saving
  rewrites only those four keys, keeps every other key and its order, leaves
  `additionalDirectories` alone, and asks before overwriting a file that
  changed on disk.
- **New tab with options** (2026-12-14). The caret next to `+` in the tab
  rail, Ctrl+Shift+N, the palette's "New tab with options" and the Projects
  row's "Open with options..." open a small sheet that starts a Claude tab
  with a model (Default, fable, opus, sonnet, haiku, opusplan, opus[1m],
  sonnet[1m] or any model id), a permission mode (plan, acceptEdits, auto,
  dontAsk, bypassPermissions, manual), an effort level, a git worktree
  (`--worktree <name>`, a name generated when left empty) and extra arguments
  split like a shell (`--resume`, `--continue` and `--settings` are refused:
  Kansei manages them). The choice becomes the tab's own args, so it survives
  a restart, and composes with resume on restart and the hook settings; a
  worktree tab resumes its conversation in the same worktree
  (`session_resumable` takes an optional `worktree`). Tabs started with
  options show chips such as "opus plan" in the rail and the tooltip. The
  sheet remembers the last choice per folder (`launchMemory`, 30 folders);
  "Reset to defaults" clears it. Enter starts, Esc closes.

- **Resume on restart** (2026-12-14). Each tab remembers the newest Claude
  session seen on its terminal (it follows `/clear` and resumes inside
  Claude) and tabs.json keeps it as an optional `sessionId` per tab, so files
  from older versions still load. When Kansei starts, a restored Claude tab
  runs `claude --resume <id>` (an older `--resume` from the Sessions panel is
  replaced, not doubled) when the session's transcript exists in the tab
  folder's project dir and is not empty; otherwise it starts fresh, silently.
  Restarting a dead tab keeps running a fresh Claude. New Rust command
  `session_resumable`; Settings, This app, Tabs: "Resume conversations on
  restart" (`resumeOnRestart`, default on).
- **Link targets and file links** (2026-12-14). Hovering a link in a
  terminal shows its real target in a one-line strip at the bottom left of
  that pane, as a browser does: long URLs shortened in the middle with the
  scheme and host kept whole, file links as a `~` path with what a click will
  do, and a warning mark with "different from the text" when a hyperlink's
  text is a URL on another host than the one it opens. The strip never takes
  the pointer or focus and goes away on leave, scroll, typing and tab
  switches. A `file://` link to a text file Kansei edits opens in the editor
  sheet (read only where the sidebar would show it read only) at its `#L12` or
  `:12` line; other files are shown in the file manager, Ctrl+click always
  shows the file manager, and a missing file says so in a toast. New command
  `fs_link_check`; the file allowlist is unchanged.

- **Prompt scratchpad** (2026-11-04). Ctrl+Shift+Space, the pencil at the end
  of the tab rail or "Open scratchpad" in the palette opens a drawer between
  the tab rail and the terminal with a Markdown editor for long prompts.
  Ctrl+Enter (Send) puts the draft into the active tab as one bracketed paste
  and submits it, Ctrl+Shift+Enter (Paste) leaves it on the prompt line; a
  dead or starting tab is never written to. Drafts are kept per project in
  `scratch/<project>.md` in the data dir, follow the active tab, and the
  Drafts menu reopens older ones. Projects rows and files dropped from the
  OS, or picked with "@", become `@path` references (relative inside the
  tab's project). The drawer's height drags from 120 px to 60 % of the column
  and is kept in prefs.json with its open state.

- **Memory graph** (2026-11-04). The Memory panel's header gets a List /
  Graph switch (kept in prefs as `memoryView`). The graph shows every note in
  every `~/.claude/projects/*/memory` folder and the `[[links]]` between them
  (matched by `name:`, then file name, case-insensitive, `[[name|label]]`
  aliases too): circles sized by backlinks in the project's accent colour,
  home notes grey, unresolved links as short dashed stubs, and a MEMORY.md
  index node only when an index links notes in other folders. Drag pans,
  the wheel zooms around the cursor (0.5x to 4x), names show from 1.2x or 3
  backlinks; hover highlights a note's links and shows its description and
  counts, click opens it in the editor, right click offers Open, Reveal in
  list and Copy [[name]]. The search box fades non-matching notes to 25 %.
  The layout is computed once per graph (about 25 ms for 217 notes) and the
  view never writes files.

- **MCP health** (2026-11-04). Every MCP server (user, the active project's,
  plugin servers) is probed with a real `initialize` handshake: stdio servers
  are started, sent one JSON-RPC line and stopped again (8 s at most, SIGTERM
  then SIGKILL, always reaped), http servers get the same request through
  curl (401 or 403 means reachable, needs sign-in). The MCPs panel shows a dot
  per server with the latency and server name in its title, failed and timed
  out rows unfold to the stderr tail, and each row has a Check button next to
  a Check all in the header. The MCPs nav icon gets a red dot while a fresh
  check failed. Runs 5 s after startup unless Settings, This app, "Check MCP
  servers at startup" is off; results are kept in `mcp-health.json`.

- **Project accents** (2026-11-04). Every workspace project gets a stable
  colour from the terminal palette: a 3 px left edge on each tab, the line
  under the tab rail in the active tab's colour, the unfocused right pane's
  top line in its own colour, and a chip with the active tab's project name
  next to the brand in the sidebar header. Projects tree rows show it as a
  dot and the Edit sheet picks it (Auto, from a hash of the path, or one of
  six names; saved in workspaces.json). The Calendar's activity dots use the
  same colours (unchanged for every path left on Auto). Settings, Appearance,
  "Project accents" turns the tinting off.

- **Split terminal** (2026-11-04). Two tabs side by side: Ctrl+Shift+\\, a
  tab's right click menu ("Open on the right"), dragging a tab onto the right
  half of the terminal area, or "Split with <tab>" in the palette. The left
  pane is the active tab and activating the right tab swaps them; the divider
  drags from 30 to 70 % and resets on double click; closing the right tab
  unsplits. tabs.json keeps the split. A focused right pane counts as seen
  for the tab status.

- **Usage** (2026-11-04). The Calendar shows how many tokens Claude used:
  a 14-day strip of tokens in per day under the grid, and a Usage block for
  the picked day (today by default) with tokens in and out, the cache hit
  share, the turn count, the top five projects with share bars and the turns
  per model. The Today strip appends today's total. The numbers come from an
  incremental index of the transcripts (subagents included, streamed copies
  of a message counted once) under `~/.local/share/kansei/usage/`, refreshed
  with the Calendar's activity every five minutes or from the block's
  Refresh button. Tokens only, no prices.
- **Session search** (2026-11-04). The Sessions search box searches the
  transcripts themselves from three characters on: every word must occur in
  a message, "quoted phrases" match literally, and each session shows its
  latest matching message with the match highlighted, the project, when it
  was said and the hit count; Enter or a click resumes it. The text comes
  from an index of user and assistant text (no thinking, tool calls or
  attachments) under `~/.local/share/kansei/search/`, refreshed incrementally
  when it is older than a minute or from its Refresh button. The command
  palette lists up to five transcript hits when a query leaves fewer than
  five commands.
- **Command palette** (2026-11-04). Ctrl+Shift+P opens a fuzzy palette over
  the terminal: switch to a tab, open a new, shell, closed, restarted or
  renamed one, open any panel or toggle the sidebar, open a project (or open
  it with its related projects), resume one of the 40 most recent sessions,
  start, review or finish board tasks, refresh the board, and switch the
  theme, visual effects or the Claude Code theme. Prefix matches rank first,
  then word starts; the empty palette lists the last eight commands you ran
  (kept in `prefs.json` as `paletteRecent`). Ctrl+K stays with the shell.
- **Release pipeline** (2026-11-04). Pushing a `vX.Y.Z` tag builds an
  AppImage, a deb, an rpm and an Arch package and publishes them as a GitHub
  release, after checking the tag against the version in
  `tauri.conf.json`, `Cargo.toml` and `package.json`. A manual run, or a pull
  request that touches the pipeline, is a dry run that attaches the same
  files to the workflow run. README gains "Releases" and "Cutting a release".
- **Tab status and context gauge** (2026-11-04). Each Claude tab shows
  whether its session is busy, waiting for you (a permission prompt, a
  question, or a finished turn you have not looked at yet) or idle, and a
  thin bar with how full its context window is. A tab you are not looking at
  that starts waiting raises a desktop notification. Settings, This app,
  Terminal gains "Context window" and "Notify when a hidden tab needs you";
  the Sessions panel's LIVE badge shows the status too.
- **Board configuration** (2026-11-03). The Board and Calendar work with any
  GitHub Project (v2) you own, as a user or through an organisation: connect
  it from the Board panel's setup card or Settings, This app, Board (owner,
  project number, hub repo for epics; Reconnect and Disconnect there).
  Connecting checks the Status, Kind, Area, Scheduled and Order fields and
  says in one toast what the project lacks. Nothing about the author's board
  is compiled in any more. Without a connected project the Calendar keeps its
  rhythm, notes and activity, and `SCHEDULE.md` is written without tasks.
- **Public repo files** (2026-11-03): README rewritten for a public audience,
  CONTRIBUTING, SECURITY, this changelog, CI for the frontend and Rust checks,
  Dependabot, issue and pull request templates. AGPL-3.0-only licence.
- **Themes** (2026-11-03). Settings, Appearance gains Follow Omarchy (the
  live desktop theme, re-applied the moment `omarchy theme set` swaps it,
  chrome and every open terminal together) and seven sci-fi presets: Night
  City, The Grid, Phosphor, Replicant, Mother, NERV and Outrun, some with
  glow, scanline and square-corner effects behind a Visual effects switch.
  "Theme Claude Code too" renders `~/.claude/themes/kansei.json` from the same
  palette so Claude Code in the tabs matches. A preset can be exported as an
  Omarchy theme, and applied to the whole desktop.
- **Board and Calendar panels** (2026-11-01). The Board shows a GitHub
  Project of epics and tasks by lane, with lane moves, dates, new tasks and
  epics, all through the `gh` CLI with a local cache. The Calendar plans days
  with a weekly rhythm, per-day notes and the board's scheduled tasks, shows
  which projects had Claude prompts each day, and writes `SCHEDULE.md` into
  the workspace root so every Claude session knows the plan. A Today strip
  in the sidebar and a `today` chip in Projects.
- Letter shortcuts for Hooks (Ctrl+Shift+H) and Settings (Ctrl+Shift+,)
  (2026-11-01).
- **Projects, Workspaces, Rules and Sessions** (2026-10-31). Projects shows
  every project under the workspace roots as a tree (groups, wrapper folders,
  monorepo apps and packages, git worktrees), opens one as a Claude tab or
  with related projects (`--add-dir`), and keeps `PROJECTS.md` and a
  `CLAUDE.md` import up to date. Rules edits user and project `.claude/rules`
  with path globs. Sessions indexes history, live sessions and transcripts
  and resumes one into a tab.
- Project scope (2026-10-31): Rules, Agents, Skills, MCPs, Hooks and Settings
  switch between the user files and the active tab's project files.
- MCPs panel lists, read only, the servers from installed plugins, claude.ai
  connectors and the built-in Chrome server (2026-10-31).
- "Claude command" preference, defaulting to `~/.local/bin/claude` when that
  launcher exists (2026-10-31).
- Main-thread watchdog with a stack capture (`eu-stack`) on stalls, and a log
  in the app data dir (2026-10-31).
- Arch Linux PKGBUILD and desktop entry; `KANSEI_DATA_DIR` for separate test
  instances (2026-10-31).
- A content security policy for release and dev builds (2026-10-31).
- **Initial cockpit** (2026-10-31): Tauri 2 + React shell with a resizable
  sidebar, a rail of terminal tabs (Rust pty, xterm.js, all tabs kept alive),
  a CodeMirror editor sheet, and the Memory, MCPs, Agents, Skills, Workflows,
  Hooks and Settings panels editing the real files under `~/.claude` and
  `~/.claude.json` through a path allowlist that always refuses
  `~/.claude/.credentials.json`. A debug-only driver socket for UI checks.

### Changed

- **Renamed from Tsukue to Kansei** (2026-11-03). The binary, package, data
  dir and environment variables changed name with it. The app moves
  `~/.local/share/tsukue` to `~/.local/share/kansei` at startup, merging newer
  files when both exist, and the Arch package replaces `tsukue`.
- The NVIDIA workarounds (`__NV_DISABLE_EXPLICIT_SYNC=1`,
  `__GL_SYNC_TO_VBLANK=0`) are set inside the binary and override the
  session's values; `KANSEI_NVIDIA_ENV=keep` opts out (2026-11-01).

### Fixed

- Hooks: a group that was added and then emptied again no longer keeps the form
  on old content after the file changed on disk (2027-01-01).
- Canvas image checks can no longer be tricked by a crafted file. A GIF or AVIF
  could state a small size and decode to far more than 64 megapixels, and a
  small SVG could ask for millions of dashes, which could stall the window. Such
  a GIF or AVIF is now refused with a message that says why, and such an SVG
  waits for "Render it" (2027-01-01).
- The memory graph test "lays out 300 nodes in under 100 ms" no longer fails at
  random in CI. It measured wall-clock time on GitHub's hosted runners, which
  are slower than a desktop, and missed by 12 and 18 ms in two of about fifteen
  runs. It now takes the best of five runs and allows 300 ms when `CI` is set;
  the 100 ms budget holds everywhere else (2026-12-15).
- Saving in the editor no longer silently overwrites a file that changed on
  disk after the editor read it (Claude edits memory notes, CLAUDE.md and
  settings while the editor is open), nor a new file that something else
  created meanwhile. Save checks the file first and, if it changed or was
  deleted, writes nothing and shows a bar with Overwrite, Reload from disk (or
  Keep editing for a deleted file) and Cancel. If the file already holds the
  text being saved, it counts as saved (2026-12-15).
- A scratch instance (`KANSEI_DATA_DIR` set, no `workspaceRoots` in its
  prefs.json) no longer defaults to `~/Develop` as its workspace root, so it
  cannot rewrite the real `SCHEDULE.md` from an empty board cache, regenerate
  `PROJECTS.md` from an empty registry or append imports to `CLAUDE.md`. The
  normal data dir keeps the `~/Develop` default (2026-12-14).
- Background failures that used to vanish now show one toast when they start
  (again only after the action worked in between): keystrokes to a tab whose
  pty no longer accepts input, the waiting notification, the minute refresh
  of today's usage and the midnight SCHEDULE.md render (2026-12-14).
- Links that claude prints as hyperlinks (OSC 8) open again. They used to show
  a "Do you want to navigate" popup and then do nothing, because xterm's
  built-in handler ends in `window.open()`, which the webview ignores. Web and
  mail links now go straight to the system handler, a `file://` link is shown
  in the file manager, and anything that cannot be opened says so in a toast
  (2026-12-14).
- A hidden tab's terminal (and its pty) no longer shrinks to 11x5 when it is
  hidden: WebKitGTK measured the display:none container as a small box
  instead of nothing, so the fit now skips a host with no size (2026-11-04).
- No more main-thread hang while the window sits on a hidden Hyprland
  workspace on NVIDIA (`__GL_SYNC_TO_VBLANK=0`, 2026-10-31; kept when a
  gaming profile in `environment.d` sets it back, 2026-11-01).
- Terminal spawn and fit no longer depend on `requestAnimationFrame` firing,
  so tabs opened on a hidden Wayland surface start correctly (2026-10-31).
- pty commands run off the main thread (2026-10-31).
- Raw MCP secrets are masked in the MCPs panel (2026-10-31).
