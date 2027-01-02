<h1 align="center">Kansei</h1>

<p align="center">
  <b>A Claude Code cockpit for Omarchy.</b><br>
  One window: a sidebar that edits everything Claude Code reads, a rail of terminal tabs that run <code>claude</code>, and the terminal filling the rest.
</p>

<p align="center">
  <a href="https://github.com/I4cTime/kansei/actions/workflows/ci.yml"><img src="https://github.com/I4cTime/kansei/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-blue" alt="License: AGPL-3.0"></a>
  <img src="https://img.shields.io/badge/platform-Linux-informational" alt="Platform: Linux">
</p>

<p align="center">
  <a href="#what-it-is">What it is</a> &middot;
  <a href="#status">Status</a> &middot;
  <a href="#install">Install</a> &middot;
  <a href="#panels">Panels</a> &middot;
  <a href="#keyboard">Keyboard</a> &middot;
  <a href="#development">Development</a> &middot;
  <a href="#license">License</a>
</p>

---

## What it is

Kansei (管制, "control", as in a control tower) is a personal Claude Code
cockpit for [Omarchy](https://omarchy.org) (Arch + Hyprland). It was called
Tsukue ("desk") until 2026-11-03.

Claude Code keeps its state in plain files: `CLAUDE.md` memory, rules, MCP
servers in `~/.claude.json`, agents, skills, workflows, hooks and
`settings.json`, spread over `~/.claude` and every project's `.claude/`.
Kansei puts all of that in a left sidebar where you can read and edit the real
files, next to the terminals you run `claude` in. Each tab on the top rail is
a pty running `claude` (or a login shell) in a folder you pick, and all tabs
stay alive with their scrollback while you switch. Projects, sessions, a work
board and a calendar sit in the same sidebar, and the whole window can follow
the live Omarchy theme or wear one of seven sci-fi presets.

Built with Tauri 2 + React 19 + Tailwind v4 + xterm.js + CodeMirror 6, with
the pty in Rust (portable-pty). No Electron, no local HTTP server.

<p align="center">
  <img src="docs/screenshots/night-city.png" alt="Kansei with the Night City preset: the Settings Appearance section in the sidebar and a colour demo in the terminal" width="49%">
  <img src="docs/screenshots/grid.png" alt="Kansei with The Grid preset: the Settings Appearance section in the sidebar and a colour demo in the terminal" width="49%">
</p>
<p align="center"><sub>Night City (left) and The Grid (right), two of the seven presets.</sub></p>

## Status

Kansei is a personal tool published as-is, not a product (yet). Read this
before you install it:

- **No releases, no binaries.** Build from source (see [Install](#install)).
  The version is 0.1.x and everything is on `main`.
- **Linux only.** The webview is WebKitGTK. It is built and used every day on
  Omarchy with an NVIDIA GPU, and `src-tauri/src/main.rs` carries
  NVIDIA/WebKitGTK workarounds for that setup (see [Run](#run)). Other
  distros and GPUs should work but get no testing.
- **Board and Calendar need a GitHub Project of yours.** Connect your own
  GitHub Project in Settings or the Board panel (owner, project number and a
  hub repo for epics); the project needs a few fields, listed under
  [Board](#board). Until then the Board shows a setup card and the Calendar
  plans days without tasks.
- **Everything else is generic Claude Code tooling**: Projects, Sessions,
  Memory, Rules, MCPs, Agents, Skills, Plugins, Workflows, Hooks, Settings, Themes and
  the terminal tabs work on any machine with Claude Code, and they edit the
  real files under `~/.claude` and `~/.claude.json`. Kansei never touches
  `~/.claude/.credentials.json`.
- Some defaults follow the author's layout (workspace root `~/Develop`, a
  `~/.local/bin/claude` launcher when one exists); both are settings.

## Install

### Releases

Tagged releases on the
[Releases page](https://github.com/I4cTime/kansei/releases) carry an
AppImage, a `.deb`, an `.rpm` and an Arch package (`.pkg.tar.zst`, install
with `sudo pacman -U`). The AppImage needs `chmod +x Kansei_*.AppImage` before
it runs. Until the first tag, build from source as below.

### Requirements

- [Claude Code](https://claude.com/claude-code) (`claude` on
  your `PATH`): what the terminal tabs run.
- Node 22+ and [pnpm](https://pnpm.io) (the repo pins `pnpm@12.3.4` through
  `packageManager`).
- Rust stable via [rustup](https://rustup.rs).
- `webkit2gtk-4.1` and the other
  [Tauri Linux prerequisites](https://v2.tauri.app/start/prerequisites/#linux).
- The [`gh` CLI](https://cli.github.com), logged in with the `project` scope,
  for the Board panel only.
- `wl-clipboard` (Wayland) or `xclip` (X11), only for copying images from the
  canvas (see [Run](#run)).
- For page cards in the canvas only: a Wayland session, Linux 5.12 or newer,
  systemd 254 or newer with user scopes, `bubblewrap` and `xdg-dbus-proxy`.
- For audio and video cards in the canvas only: GStreamer plugins for the
  formats you play (see [Run](#run)).
- Omarchy is optional: when it is present, themes can follow it.

### Arch Linux (and Omarchy)

The PKGBUILD in `packaging/arch` builds the current `main` from GitHub and
installs `/usr/bin/kansei`, a desktop entry and icons:

```sh
git clone https://github.com/I4cTime/kansei.git
cd kansei/packaging/arch
makepkg -si
```

To build your local checkout instead (its committed state, not uncommitted
edits), point `KANSEI_SOURCE` at it:

```sh
cd packaging/arch
KANSEI_SOURCE=file://$PWD/../.. makepkg -f
sudo pacman -U kansei-*.pkg.tar.zst
```

More in [Packaging](#packaging).

### Other distros

Install the Tauri prerequisites for your distro, then:

```sh
pnpm install
pnpm tauri build --no-bundle   # binary at src-tauri/target/release/kansei
pnpm tauri build               # or deb, rpm and AppImage bundles
```

### From a checkout, in dev mode

```sh
pnpm install
pnpm tauri dev   # or ./run-dev.sh, see Run below
```

## Panels

The sidebar has thirteen panels. Ten of them have Ctrl+Shift+1..9 and 0
shortcuts (see [Keyboard](#keyboard)).

- **Projects**: every project under your workspace roots as a tree; open one
  as a Claude tab, open it with related projects, describe and link them, or
  see its session context. See [Projects and workspaces](#projects-and-workspaces).
- **Board**: a GitHub Project you connect (epics, tasks, lanes, dates), read
  and edited through `gh`. See [Board](#board).
- **Calendar**: a weekly rhythm, per-day notes and the board's scheduled
  tasks, written out to `SCHEDULE.md`. See [Calendar](#calendar).
- **Sessions**: Claude Code history, live sessions and transcripts; resume
  one into a tab. From three characters the search box also searches the
  text of every transcript (your prompts and Claude's replies, subagents
  included) through a small index in the app data dir, with highlighted
  snippets; the command palette shows those hits too when few commands match.
  The chevron on a row opens which models did the work in that session: the
  main thread and each subagent run (agent type, description, model, tokens,
  tool uses) and the share of output tokens each side wrote.
- **Memory**: the `CLAUDE.md` files and the per-project memory folders under
  `~/.claude/projects`. The List / Graph switch in the header shows every
  memory note of every folder as a node graph of the `[[links]]` between
  them, coloured by project accent (home notes grey), with unresolved links
  as short dashed stubs. Drag to pan, wheel to zoom, Fit to reset; hover for
  the description and link counts, click to open the note, right click to
  reveal it in the list or copy its `[[name]]`. The search box fades the
  notes that do not match. Read only.
- **Rules**: user and project `.claude/rules` files, with their path globs.
- **MCPs**: MCP servers in `~/.claude.json` and `.mcp.json`, user and project
  scope, plus a read-only list of plugin, claude.ai and built-in servers. Each
  server gets a health dot from a real `initialize` handshake (green started,
  yellow reachable but needs sign-in, red failed or timed out, grey skipped or
  not checked); failed rows unfold to the server's stderr. Check one server
  or all of them; the check also runs 5 s after startup (Settings, This app,
  "Check MCP servers at startup") and the MCPs icon gets a red dot when one
  failed.
- **Agents**: subagent definitions in `~/.claude/agents` and the project's
  `.claude/agents`.
- **Skills**: skills in `~/.claude/skills` and the project's `.claude/skills`.
- **Plugins**: the installed Claude Code plugins, grouped by marketplace, with
  a search box. Each shows what it adds to a session (skills, commands,
  agents, hook events, MCP and LSP servers, output styles and more; its
  files open read only) and an enabled switch that writes `enabledPlugins` in
  `~/.claude/settings.json`, or in the project's `.claude/settings.json` or
  `.claude/settings.local.json`, with a warning when another settings file
  overrides it. Kansei never installs, updates or removes a plugin: it shows
  the `claude plugin` command to copy. A read-only Marketplaces list shows
  where they come from. A running session picks up a change after
  `/reload-plugins` or at its next start.
- **Workflows**: the workflow scripts in `~/.claude/workflows`.
- **Hooks**: the hooks in the user `settings.json` or the project's
  `.claude/settings.json`.
- **Settings**: Claude Code's settings files (and a project's `CLAUDE.md`
  files), plus Kansei's own preferences (Appearance, This app). The
  Permissions tab edits the allow, ask and deny rules and the default mode of
  the user, project or project local `settings.json`, checks each new rule
  against Claude Code's syntax, and its Effective view lists every rule from
  every scope in the order Claude Code checks them (deny, ask, allow), with
  where each comes from: the place to look when Claude asks more, or less,
  than expected.

Rules, Agents, Skills, Plugins, MCPs, Hooks and Settings have a User / Project scope
switch; Project means the folder of the active tab.

**Live reload**: the panels follow the files they show. One inotify watcher
in the Rust core looks at `~/.claude` (settings, agents, skills, rules,
workflows, the plugin lists, transcripts, live sessions, memory),
`~/.claude.json`, the active tab's project files and the top two levels of
each workspace root, and tells the open panel which kind of file changed;
the panel reloads quietly, keeping your search, selection, open rows and
scroll position. It never reloads an editor or a form with unsaved changes
(that waits until you save or revert), and never watches Kansei's own data
dir, project source trees or `node_modules`. Projects and Sessions still
refresh once a minute for what a watch cannot see (a crashed session, deeper
project folders, the "5 min ago" times). Turn it off in Settings, This app,
"Watch files for changes": then Projects and Sessions refresh every 15 s and
the rest on their Refresh button, as before. If the system's inotify limit
refuses a folder, one toast says so and the panels that read it go back to
their timers.

**Command palette**: Ctrl+Shift+P opens a fuzzy palette over the terminal
column: switch, open, close, restart or rename tabs, open any panel, open a
project (or open it with its related projects), resume one of the 40 most
recent sessions, start, review or finish board tasks, show the active tab's
session context, and switch themes. Type
to filter, Up/Down to move, Enter to run, Esc to close; the commands you ran
last come first. Ctrl+K stays with the shell.

## Run

```sh
pnpm install
./run-dev.sh          # detached dev build, log in /tmp/kansei-dev.log
pnpm tauri build      # release bundle (deb, rpm, AppImage)
```

On a machine with the NVIDIA driver the binary sets two driver variables for
itself before GTK starts (main.rs), overriding the session (a gaming profile
in ~/.config/environment.d exports `__GL_SYNC_TO_VBLANK=1`; set
`KANSEI_NVIDIA_ENV=keep` to opt out):
`__NV_DISABLE_EXPLICIT_SYNC=1`, because NVIDIA explicit sync makes WebKitGTK's
DMA-BUF renderer die with "Missing acquire timeline" (the software fallback
`WEBKIT_DISABLE_DMABUF_RENDERER=1` works too but types with visible lag), and
`__GL_SYNC_TO_VBLANK=0`, because otherwise a repaint while the window sits on a
hidden Hyprland workspace blocks the main thread in eglSwapBuffers until the
workspace is shown again ("Application Not Responding"). `run-dev.sh` sets
`KANSEI_DRIVER=/tmp/kansei-driver.sock`, a debug-only socket that runs
JavaScript inside the webview for UI checks (release builds ignore it):

```sh
./drive.py 'return t.store.get(t.tabs.tabsAtom).map(x => x.title)'
./drive.py --shot /tmp/kansei.png
```

`run-dev.sh` records the dev process group in `/tmp/kansei-dev.pid` and on the
next run stops only that group (plus whatever holds the Vite port 1420), never
processes by name, so an installed `kansei` keeps running. `./run-dev.sh stop`
only stops it. `drive.py --shot` prefers the dev window (`target/debug/kansei`)
when both are open.

A dev instance on a scratch data dir (`KANSEI_DATA_DIR=/tmp/kansei-scratch
./run-dev.sh`) starts with no projects: workspace roots default to
`~/Develop` only for the normal data dir. To try the Projects panel or the
calendar there, put a throwaway root in the scratch prefs first, for example
`{"workspaceRoots": ["/tmp/kansei-scratch-root"]}` in
`/tmp/kansei-scratch/prefs.json`.

Claude tabs run `~/.local/bin/claude` when that file is executable (a launcher
that can load MCP credentials before starting claude), otherwise `claude` from
PATH; set Settings, This app, "Claude command" to use something else.

**New tab with options**: the caret next to `+` (or Ctrl+Shift+N, the
palette's "New tab with options", a Projects row's sliders icon) opens a small
sheet for a Claude tab that starts on another model, in a permission mode
(plan, accept edits, auto...), at an effort level, in its own git worktree, or
with extra arguments. It starts in the active tab's folder ("Change..." picks
another), remembers the last choice per folder, and the flags become the tab's
own args, so a restart brings it back the same way. Tabs started with options
show a small chip such as "opus plan" after the title. Enter starts, Esc closes.

**Resume on restart**: tabs come back when Kansei starts (tabs.json), and a
Claude tab comes back in its conversation: each tab remembers the newest
session its Claude reported (it changes after `/clear`) and the restored tab
runs `claude --resume <id>`, replacing the `--resume` of a tab opened from
Sessions. A session with no transcript yet (no prompt was sent) starts fresh
instead. Restarting a dead tab still runs a fresh Claude. Turn it off in
Settings, This app, Tabs, "Resume conversations on restart"
(`resumeOnRestart` in prefs.json).

**Split**: two tabs side by side, to watch one agent while prompting another.
Ctrl+Shift+\\ splits with the next tab in the rail (and unsplits), right click
on a tab offers "Open on the right", and dragging a tab from the rail onto the
right half of the terminal area does the same; the palette has "Split with
<tab>" and "Close the right pane". The left pane is always the active tab;
clicking the right tab in the rail swaps the two panes. Drag the divider to
resize (30 to 70 %), double click it for half and half. The right tab shows a
columns icon in the rail, the focused pane an accent line on top, and the
split is kept in tabs.json across restarts.

**Links**: links in a terminal (the ones claude prints and plain URLs) open
on click. Hovering one shows where it really goes in a strip at the bottom
left of its pane: the full URL (long ones shortened in the middle, the host
always whole), or for a file the path and what a click does; a link whose text
is a URL on another host is marked "different from the text". Web and mail
links go to the system handler. A file link to something Kansei edits (a
memory note, a rule, a CLAUDE.md) opens in the editor sheet at its line
(`#L12` or `:12`). Any other text file inside the folder the tab was started in
opens in the same sheet read-only, up to 2 MiB; hidden files, files in hidden
folders and files whose name says they hold secrets (`server.key`, `id_rsa`,
`credentials-prod.json`, `terraform.tfvars`, but not source code such as
`secrets.rs`) do not. The same goes for the files of a worktree in the
project's `.claude/worktrees/`; the rest of its `.claude/` folder opens
editable. Everything else is shown in the file manager, as is any file link with
Ctrl+click. Other schemes are refused with a toast.

**Find**: Ctrl+Shift+F (or "Find in terminal" in the palette) opens a find
bar at the top right of the focused terminal pane. It searches the scrollback
as you type and highlights the matches with a "3 of 17" counter; Enter and
Shift+Enter go to the next and previous match, the two toggles switch to
case-sensitive and regular expression search, and Esc closes the bar and
returns to the terminal. Each tab keeps its last query for the next time.

**Scratchpad**: Ctrl+Shift+Space (or the pencil at the end of the tab rail,
or "Open scratchpad" in the palette) opens a drawer above the terminal to
compose a long prompt in a Markdown editor. Ctrl+Enter sends it to the active
tab as one bracketed paste and submits it, Ctrl+Shift+Enter (or Paste) pastes
it without submitting, Ctrl+L or Clear empties it (asking first over 200
characters), Esc goes back to the terminal with the drawer still open. Drafts
are kept per project in `~/.local/share/kansei/scratch/` (saved 400 ms after
the last edit) and switch with the active tab; the Drafts menu opens another
one until the next tab change. Dropping a Projects row or a file from the file
manager on the editor, or picking files with "@", inserts `@path`
references, relative inside the tab's project. Drag the drawer's bottom edge
to resize it (up to 60 % of the column), double click it for the default.

**Canvas**: a pane to the right of the terminal for what a terminal cannot
draw. Each tab has its own. Claude can show cards in it, and so can any program
in the tab:

```sh
kansei show shot.png
kansei show --title "Before the fix" build/before.webp
some-plotter | kansei show --kind image -     # stdin needs --kind
kansei show sales.json                        # a chart, see below
kansei show notes.md                          # a markdown document
some-report | kansei show --kind document -
kansei show report.html                       # a page, in a window of its own
kansei show clip.mp4                          # a player for audio or video
```

The full form is `kansei show [--kind <kind>] [--title <text>] <path | ->`. It
prints the card's id, and it works in Kansei's tabs only: the tab's
`KANSEI_CANVAS` variable names its canvas. The kinds are `image`, `chart`,
`document`, `page` and `media`.

Images are PNG, JPEG, GIF, WebP, AVIF and SVG, recognised by the file's bytes,
not its name (a name with another extension needs `--kind image`). An image can
have up to 32 MiB and 64 megapixels; a tab keeps its newest 200 cards and at
most 1 GiB, and the oldest go first. An SVG made of plain shapes is drawn at
once; one that uses heavier features (`use`, filters, patterns, embedded styles
and the like) or is over 1 MiB shows a "Render it" button first, because a small
hostile SVG can use a great deal of memory.

A chart is a JSON file, or JSON on stdin with `--kind chart`, that Kansei draws
in the theme's colours. Save this as `sales.json` and run
`kansei show --title "Sales" sales.json`:

```json
{
  "type": "bar",
  "x": { "label": "Month" },
  "y": { "label": "Revenue", "unit": "EUR" },
  "series": [
    { "name": "2025", "data": [["Jan", 12000], ["Feb", 15500], ["Mar", 11200]] },
    { "name": "2026", "data": [["Jan", 14100], ["Feb", 19300], ["Mar", 22400]] }
  ]
}
```

`type` is `line`, `area`, `bar`, `scatter` or `pie`, and each point is
`[x, y]`: x a name, a number or an ISO 8601 date, y a number, or null for a gap.
Optional are `x.type` (`category`, `number` or `time`, else worked out from the
data), `y.min` and `y.max`, `"stacked": true` for bars and areas, and
`"horizontal": true` for bars. A chart has 1 to 12 series of at most 5000 points
each, and 2 MiB in all. A pie takes one series without negative values or gaps;
past 8 slices the smallest are summed as "Other". A mistake is refused with a
message that names the field. Hover the chart to read its values.

A document is GitHub flavoured markdown of up to 2 MiB, with tables, task lists
and strikethrough; `.txt` files are documents too. Raw HTML in it is shown as
text, images are not loaded (their alt text stands in for them), and only http
and https links are live; they open in the browser. A link with a user name in
it, or with an address or title over 2000 characters, is shown as text. A long
document shows its first 480 px with a "Show all" button that expands the card.
One with more than 5000 parts (table cells count) is plain text in the list,
and "Show all" formats it, up to 50000 parts. One that is over that, is nested
too deeply or takes more than 5 seconds to format stays plain text.

A page is an HTML file of up to 4 MiB (`.html`, `.htm`, or `--kind page`).
Kansei never draws it in its own window. The card shows its size and an "Open
page" button, and nothing runs until you press that; the page then opens in a
window of its own and the button becomes "Close page". Scripts run, but
everything has to be inline: styles and scripts in the page, images and fonts as
`data:` URLs. A page has no network, no name lookups, no storage and no sound,
it cannot read files, and nothing comes back from it to Kansei or Claude.

Each page runs in a helper process, apart from the app and its terminals, with
at most 768 MB of memory, 256 tasks and one and a half CPU cores. When a page
stops by itself or cannot be opened, the card says why, for example "This page
was stopped: it used too much memory". At most four page windows can be open, and
each closes when its card is deleted, its tab closes or Kansei exits. A page can
imitate another program inside its own area, so a bar above it, which the page
cannot draw over, always says "Page made by a tool. Do not type passwords here,
and check anything you copy from it." A page window never holds the
middle-click selection, so copy from a page with Ctrl+C.

Pages need Linux with Wayland and the rest of what
[Requirements](#requirements) lists for them; when something is missing, the
page is not opened. They do not open from the AppImage yet, and screen readers
cannot see a page window.

A media card (`--kind media`) is a player for an audio file (`.mp3`, `.wav`,
`.ogg`, `.oga`, `.opus`, `.flac`, `.m4a`, `.aac`) or a video file (`.mp4`,
`.m4v`, `.webm`, `.mkv`, `.mov`). Kansei checks the first bytes when the card is
added; nothing else of the file is read until you press Play. The file is not
copied: when it is moved or deleted, the card shows "File not found: <path>".
What plays depends on the installed GStreamer plugins. The base and good sets
cover Opus, Vorbis, MP3, FLAC, WAV, VP8 and VP9 and the WebM, MKV and MP4
containers. Most MP4 files also need AAC sound and H.264 or H.265. On Arch
`sudo pacman -S gst-plugins-good gst-libav` brings both sets (WebKitGTK lists
them as optional). A file that the plugins cannot play shows
"This file could not be played".

Claude tabs get a `kansei_canvas` MCP server with five tools, `image`, `chart`,
`document`, `page` and `media` (`mcp__kansei_canvas__image`,
`mcp__kansei_canvas__chart`, `mcp__kansei_canvas__document`,
`mcp__kansei_canvas__page`, `mcp__kansei_canvas__media`), so you can ask Claude
to show you a screenshot, to chart some numbers, to lay out a plan, to mock up a
page or to play you a clip; none of them asks for permission first. `image`
shows files inside the tab's folder or the temp folder only; for any other file
run `kansei show` yourself. `document` takes the text itself or a `.md`,
`.markdown` or `.txt` file inside those folders and not in a hidden folder,
`page` takes the HTML itself or a `.html` or `.htm` file by the same rule, and
`media` takes an audio or video file by that rule; for any other file run
`kansei show --kind document <path>`, `--kind page <path>` or
`--kind media <path>` yourself. Images Claude opens with its Read tool appear as
cards on their own (not SVGs, which Claude reads as text), each one once while
its card is there, and Kansei keeps a copy of each until you delete the card.
Both are toggles in Settings, This app, Canvas: "Give Claude the canvas tools"
(`canvas` in prefs.json, for tabs started after the change) and "Show images
Claude reads" (`canvasAutoImages`, needs the first one). Nothing in `~/.claude`
changes: Kansei keeps the files in its data dir (`canvas/mcp.json`,
`canvas/settings.json`, `canvas/settings-hooks.json`) and passes them to
`claude` with `--mcp-config` and `--settings`. A tab with its own `--settings`
gets no permission rule and no automatic images, and gets the tools only when
its arguments begin with a `--` option, so Claude may ask before it shows a card
there. A tab with its own `--mcp-config` or `--strict-mcp-config` does not get
the tools, only the automatic images. A tab started with `--restricted`,
`--safe-mode` or `--bare` gets none of it. As with any Claude Code hook, the
folder has to be trusted first.

The pane opens by itself when a card arrives in the active tab, or when you
switch to a tab with new cards, and the keyboard stays in the terminal. Turn
that off in Settings, This app, Canvas, "Open the pane when a card arrives"
(`canvasAutoOpen` in prefs.json). With it off, or when the window leaves less
than 640 px for the terminal and the pane together, a dot on the tab and a
count on the rail's canvas button show the new cards instead. Ctrl+Shift+G, the
canvas button after the pencil in the tab rail, and "Open canvas" in the
palette open and close it. Drag the pane's left edge to resize it (320 px up to
60 % of the width), double click it for the default.

Cards are listed newest first. A card's buttons copy it (an image, an SVG's
source or the path of the file; a chart as an image, its data as CSV or its spec
as JSON; a document as its text; a page as its source; an audio or video file as
its path), expand it to fill the pane (Esc or Back returns), pop it out and
delete it; Clear in the header deletes all of them, after asking. Copying as an
image needs `wl-clipboard` on Wayland or `xclip` on X11. Cards are copies kept
in `~/.local/share/kansei/canvas/`, so they outlive the original file (except
audio and video, which are not copied) and come back with their tab after a
restart. Closing a tab leaves its cards on disk; Kansei removes them 14 days
after the first start that finds the canvas without a tab.

"Pop out" shows a card in a window of its own, 900 x 700 to start with, with the
card's copy button. Up to six can be open; a second click brings the card's
window to the front. They close with their tab and with the main window. A page
card has "Open page" in that place instead.

In a dev build, `kansei` on your PATH may be an installed release, which can be
older and lack `show`: run the dev binary instead
(`src-tauri/target/debug/kansei show shot.png`).

**Project accents**: every workspace project has a colour from the terminal
palette (red, yellow, green, cyan, blue, magenta), picked from a hash of its
path or set in the Projects panel's Edit sheet (Accent: Auto or one of the
six). Each tab shows its project's colour as a thin left edge, the line under
the tab rail takes the active tab's colour, an unfocused right pane shows its
own colour on top, and a chip right of the "kansei" label in the sidebar
header names the active tab's project. A tab whose folder is in no workspace
project uses its folder's colour and name. Projects tree rows show the colour
as a dot, and the Calendar's activity dots use the same colours. Turn it off
in Settings, This app, Appearance, "Project accents" (`projectAccents` in
prefs.json); the Calendar dots keep their colours.

The MCPs panel also lists, read only, the servers Claude Code loads from
installed plugins (`~/.claude/plugins`), the claude.ai connectors and the
built-in Chrome server, below the editable ones.

`KANSEI_DATA_DIR=/some/dir` runs an instance with its own tabs.json and
prefs.json (useful for trying the release binary while a dev instance runs).
Such an instance has no default workspace root: until its prefs.json sets
`workspaceRoots`, it sees no projects and writes nothing into a workspace
(no `PROJECTS.md`, `SCHEDULE.md` or `CLAUDE.md` import), so a scratch data
dir cannot overwrite the files the real instance generates in `~/Develop`.

## Projects and workspaces

The Projects panel shows every workspace root (default `~/Develop`, edit the list
in Settings, This app, Projects) as a tree: projects directly under the root
(a top-level folder that is a repo itself, like `marketing`), groups, projects (also inside
wrapper folders like `products/mineui`) and monorepo apps and packages as
subprojects. Each can be opened as its own Claude project, opened with related
projects (`claude --add-dir ...`), described (Edit) and linked (Related...).

Descriptions, status, relations and accents live in `<appData>/workspaces.json`. From
them Kansei keeps `<root>/PROJECTS.md` up to date (it is overwritten; edit in
the panel) and, the first time it sees a root, creates `<root>/CLAUDE.md`
importing `@PROJECTS.md` (or appends the import once to an existing one), so
every Claude session under the root knows the sibling projects. Related...
also writes `permissions.additionalDirectories` in the project's
`.claude/settings.json`, keeping entries added by hand.

**Session context**: the scroll icon on a project row (or "Show session
context" in the palette, for the active tab's folder) lists what a Claude
session started there loads before your first message: the managed policy
`CLAUDE.md`, `~/.claude/CLAUDE.md` and `~/.claude/rules`, every `CLAUDE.md`,
`.claude/CLAUDE.md`, `.claude/rules` and `CLAUDE.local.md` from the top of the
tree down to the folder, the files they `@import` (four hops deep), and the
first 200 lines or 25 KB of the project's auto memory `MEMORY.md`. Largest
first, each with a size bar, its kind, about how many tokens (characters / 4,
an estimate) and lines, and which file imported it; the total at the top reads
"about N tokens before your first message". Rules with a `paths:` frontmatter
load on demand and are listed apart, outside the total; missing imports,
repeats and cycles are listed as not loaded. Tool and MCP definitions, the
skills list and the system prompt are not counted (Kansei cannot measure them
from files). Click a file to open it in the editor (view only when it is
outside the files Kansei edits); closing the editor comes back to the list.
Read only.

Git worktrees (a `.git` file pointing elsewhere) show a "worktree" chip, are
marked "git worktree" in PROJECTS.md and do not list their monorepo apps.
Projects you hide in the panel (and their subprojects) are left out of
PROJECTS.md; unhide them to bring them back.

Prefs (`prefs.json`) for this: `workspaceRoots`, `collapsedPaths` (collapsed
roots and groups), `expandedPaths` (projects with their subprojects shown).

## Board

The Board panel shows a GitHub Project (v2) you connect, owned by your user
or one of your organisations: epics (issues in a hub repo you name, Kind Epic,
Area = the project) and tasks (issues in the product repos, sub-issues of
their epic, Kind Task). One collapsible section per lane (Backlog, Ready, In progress, In
review, Done; Done starts collapsed and shows the ten most recently closed),
tasks grouped under their epic's title, a Tasks / Epics / All filter and a
search over title, repo, area and number. Rows show the repo (or the area for
epics), `#n`, the Scheduled date (red when it is past and the item is not
Done) and an epic's sub-issue progress. Row actions: move to another lane,
schedule (date, or clear), open on GitHub, and open a tab in the workspace
project that matches the area or repo name. The header has refresh, an "as of"
stamp, New task (gh issue create, linked under its epic, added to the board as
a Task) and New epic.

### Connecting a project

Until a project is connected the Board panel shows a setup card; the same
three fields live in Settings, This app, Board (with Reconnect and
Disconnect):

- **Owner**: the GitHub user or organisation that owns the project.
- **Project number**: the N in `github.com/users/<owner>/projects/N` (or
  `github.com/orgs/<owner>/projects/N`).
- **Hub repo**: `owner/name`, the repository New epic creates its issues in.

Connect looks the project up through `gh` (as a user's project, then as an
organisation's), saves it as `board` in `prefs.json` together with its
resolved node id, URL and title, and fetches the board. Kansei relies on
these fields (names match case-insensitively):

| Field | Type | Options |
| --- | --- | --- |
| Status | single select | Backlog, Ready, In progress, In review, Done |
| Kind | single select | Epic, Task |
| Area | single select | any (one per project; matched to workspace projects by folder name) |
| Scheduled | date | |
| Order | number | (rank inside Ready) |

Started, Target, Done when and Outcome (dates and text) are optional; New
epic fills Done when, so leave that box empty on a project without it. A project that lacks a required field or option still
connects; one toast says what is missing and what stops working (no Order
field: ordering is disabled). For example, owner `octocat`, project number
`1`, hub repo `octocat/plans`.

Without a connected project nothing is fetched: the Calendar keeps its
rhythm, notes and activity dots with a "No board connected" line instead of
tasks, the Today strip shows the area only, and `SCHEDULE.md` carries the
plan without task lines. CONTRACT.md, "Board and Calendar" and "Board
configuration", has the full model.

All GitHub traffic goes through the `gh` CLI, run off the main thread and
always without `GITHUB_TOKEN` in its environment (a Claude session's token is
read only; the keyring login needs the `project` scope:
`gh auth refresh -s project`). Kansei keeps only a cache in
`<appData>/board.json`; the board on GitHub is the source of truth. Lane moves
and dates change the panel right away and roll back with a toast when GitHub
refuses. When `gh` is missing or logged out the panels show the cached board
with a notice.

## Calendar

The Calendar panel plans days: a weekly rhythm (an area per weekday, with a
note) and per-day overrides (an area and a one-line note), kept in
`<appData>/schedule.json`, plus the board tasks whose Scheduled date falls on
each day. Week view (default, one card per day) or Month view; prev, Today,
next. A day shows its area (muted when it comes from the rhythm), the override
note, up to four tasks with their lane colour, and one dot per project that had
Claude prompts that day (from `~/.claude/history.jsonl`, hover for counts).
Click a day for the Day sheet (area, note, the day's tasks with unschedule, and
"Schedule a task"); the repeat icon opens the weekly rhythm. Drag a task (from
a day or from the Unscheduled list of Ready and In progress tasks without a
date) onto another day to set its date.

Usage: under the grid a strip of bars shows the tokens sent to Claude per day
for the last 14 days (today in the accent colour, hover a bar for its numbers,
click it to pick that day), and a Usage block shows the picked day (today
unless you opened or picked another): tokens in (fresh input plus cache writes
and reads), tokens out, the cache hit share and the turn count, the five
projects with the most tokens in. A Models block below shows, for that day,
the visible week or month or the last 14 days, each model's input, cache
write, cache read and output tokens with its share of the total, and the
headline "main N % / subagents M % of output": how much of the writing the
main session did and how much its subagents did. Tokens only, no prices. The numbers come from the transcripts under `~/.claude/projects`
(subagents count towards their session, and are kept apart for the split),
indexed incrementally into
`<appData>/usage/` with the activity dots' five-minute refresh or the block's
Refresh button. The Today strip adds today's total (`· 31M tok`).

Kansei writes `SCHEDULE.md` into the first workspace root (`~/Develop`) at
startup, after every board fetch, task date change and schedule change: today,
this week, the next 30 days, the weekly rhythm and the unscheduled tasks. The
first time, it appends `Schedule: @SCHEDULE.md` to that root's `CLAUDE.md`
(once; remove the line and it stays removed), so every Claude session there
knows the plan. The sidebar's Today strip (`Today · <area> · <n> tasks`, the
count only with a connected board, then today's tokens in when there are any) opens
the Calendar, and the Projects panel marks the project of today's area with a
`today` chip and lists it first in its group.

## Tab status

Every tab running Claude Code shows what that session is doing: a dot before
the title (accent = busy, warn with a ring = waiting for you, muted = idle,
red = exited, hollow = starting; hover it for why it waits) and a 2 px bar
under the title with how full the context window is (green below 70 %, amber
to 90 %, red above; hover it for the tokens and the model). Status comes from
Claude Code hooks: Kansei starts each Claude tab with `--settings
~/.local/share/kansei/hooks/settings.json`, a file with only a `hooks` block
(your `~/.claude/settings.json` is not changed and your own hooks still run);
with the [canvas tools](#run) on it is `canvas/settings-hooks.json`, the same
hooks plus the canvas's own.
Its relay script copies each event (prompt sent, permission asked, tool done,
turn finished) into `~/.local/share/kansei/hooks/events/`, which Kansei reads
four times a second; the pty tells the script where with `KANSEI_EVENTS` and
which tab with `KANSEI_TAB`. Answering a permission prompt with Enter or a
number shows the tab busy again at once. A tab with its own `--settings`, an
older Claude Code without these hooks, or the pref "Tab status from Claude
Code hooks" turned off falls back to polling `~/.claude/sessions` every
second, plus `claude agents --json` every 4 s while a session is busy.
A session that finishes its turn shows as waiting until you type in its tab
or look at it. The context is read from the end of the session transcript;
the window is Settings, This app, "Context window" (200k by default), and a
session that goes past 200k is measured against 1M. When a tab you are not
looking at starts waiting, a desktop notification says so
(`omarchy-notification-send`, else `notify-send`); turn it off with "Notify
when a hidden tab needs you".

## Themes

Settings, Appearance. A theme is a palette in the shape of an Omarchy
`colors.toml`, and it can come from three places:

- **Match system, Dark, Light**: the built-in tokens in `src/index.css`.
- **Follow Omarchy**: the live desktop theme, read from
  `~/.local/state/omarchy/current` and re-applied the moment `omarchy theme set`
  swaps it. Chrome and every open terminal retint together, with the same
  colour mapping Omarchy uses for Alacritty.
- **Presets**: seven bundled sci-fi palettes - Night City (cyberpunk), The
  Grid (Tron), Phosphor (Matrix), Replicant (Blade Runner amber CRT), Mother
  (Alien), NERV (Evangelion) and Outrun (synthwave). Some carry static visual
  effects (accent glow, a faint scanline overlay on the terminal, square
  corners) that the Visual effects switch turns off.

Claude Code in the tabs takes its colours from its own theme file, so with
"Theme Claude Code too" on (the default) Kansei renders
`~/.claude/themes/kansei.json` from the same palette and sets
`theme: "custom:kansei"` in `~/.claude/settings.json`; going back to a built-in
theme restores the previous value. A preset can also become a desktop theme:
"Export as Omarchy theme" writes `~/.config/omarchy/themes/kansei-<id>/` (with
the current wallpaper as its background) and "Export and apply" runs
`omarchy theme set` on it, so the whole desktop follows Kansei instead of the
other way round. Spec: `CONTRACT.md`, "Themes".

## Keyboard

Ctrl+Shift+T new tab, Ctrl+Shift+N new tab with options, Ctrl+Shift+W close, Ctrl+PageUp/PageDown switch,
Ctrl+Shift+B toggle sidebar, Ctrl+Shift+1..9 and 0 open Projects, Board,
Calendar, Sessions, Memory, Rules, MCPs, Agents, Skills and Workflows,
Ctrl+Shift+H opens Hooks and Ctrl+Shift+, Settings (Plugins has no key; use
the palette), Ctrl+Shift+P toggles the command palette (see
[Panels](#panels)), Ctrl+Shift+\\ toggles the split terminal and Ctrl+Shift+Space the
prompt scratchpad (see [Run](#run); inside it Ctrl+Enter sends, Ctrl+Shift+Enter
pastes, Ctrl+L clears, Esc returns to the terminal), Ctrl+Shift+G toggles the
canvas (see [Run](#run); inside it Esc leaves an expanded card), Ctrl+Shift+F finds in the terminal (see [Run](#run); Enter and Shift+Enter step, Esc closes), Esc closes the editor sheet, the palette and the
Projects, Board and Calendar sheets, Ctrl+S saves in the editor, Ctrl+Enter saves the Edit sheet,
Ctrl+Shift+C / V copy and paste in the terminal.

## Packaging

The Arch Linux package (`packaging/arch/PKGBUILD`) builds from git, so it
sees committed work only: by default `main` on GitHub, or your own checkout
with `KANSEI_SOURCE=file://<path>` (see [Install](#arch-linux-and-omarchy)).
Commit first when building a local checkout.

```sh
cd packaging/arch && makepkg -si
```

That installs `/usr/bin/kansei`, a desktop entry and hicolor icons, and
replaces an older `tsukue` package. Node and pnpm from mise are not pacman
packages, so `makepkg -si` would try to install the repo `nodejs` and `pnpm`;
to build with the mise ones instead, use `makepkg -f --nodeps` and then
`sudo pacman -U kansei-*.pkg.tar.zst`.

Page cards in the canvas need `bubblewrap`, `xdg-dbus-proxy` and `systemd`; on
Arch the first two come with `webkit2gtk-4.1`.

## Diagnosing a hang

A watchdog thread pings the GTK main thread every 500 ms. If no answer comes
back for more than 3 s it writes `stall start ...` to the log and captures every
thread's stack once with `eu-stack` (elfutils), then `stall end, lasted ... ms`
when the main thread answers again. At most 5 captures per run.

- Log: `<appData>/kansei.log` (`~/.local/share/kansei/kansei.log`, or under
  `KANSEI_DATA_DIR`), rotated to `kansei.log.1` past 1 MB. It also records
  startup (version, pid, `__NV_DISABLE_EXPLICIT_SYNC`, `GDK_BACKEND`), pty
  spawns and exits, and app exit. Times are UTC (no offset is written).
- Stacks: `<appData>/stalls/<unix ts>.txt`. Rust names are mangled;
  `c++filt < ~/.local/share/kansei/stalls/<ts>.txt` demangles them.

The package keeps the symbol table (`options=('!strip')` plus
`CARGO_PROFILE_RELEASE_STRIP=false` in the PKGBUILD) so Rust frames are
named; that makes `/usr/bin/kansei` about 11 MB instead of 7 MB.

If the app is stuck and the watchdog did not fire (no new file in `stalls/`),
choose Wait in the "Application Not Responding" dialog and, in a terminal:

```sh
sudo eu-stack -p $(pgrep -x kansei)
# more detail if needed:
sudo gdb -p <pid> -batch -ex "thread apply all bt"
```

Debug builds also have a `debug_block_main` command to force a stall:
`./drive.py 't.invoke("debug_block_main", {ms: 5000}); return 1'`.

## Development

Set up as in [Install](#install), then `pnpm tauri dev` or `./run-dev.sh`
(see [Run](#run)). Contributions are welcome within the limits in
[CONTRIBUTING.md](CONTRIBUTING.md).

### Checks

```sh
pnpm typecheck && pnpm test && pnpm build
cd src-tauri && cargo fmt --all --check && cargo clippy --all-targets -- -D warnings && cargo test
```

`pnpm test` runs the vitest unit tests (calendar grids, plan precedence,
board grouping, `areaProject`, shortcuts). `cargo test` needs the Tauri Linux
system packages, since the crate depends on `tauri`. The Rust board tests
replace the gh runner, so no test talks to GitHub;
`cargo test live_board_read -- --ignored` reads (only reads) the board
connected in your `prefs.json`.
CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) runs the same
checks on every push to `main` and every pull request into it.

### Cutting a release

[`.github/workflows/release.yml`](.github/workflows/release.yml) builds the
AppImage, deb and rpm on Ubuntu and the Arch package in an `archlinux`
container. To release `X.Y.Z`: bump `version` in `src-tauri/tauri.conf.json`,
`src-tauri/Cargo.toml` and `package.json` and move `[Unreleased]` in
`CHANGELOG.md` to `[X.Y.Z] - date`, all in one commit "Version X.Y.Z" through a
PR. After it merges, tag the merge commit and push the tag:

```sh
git tag -a vX.Y.Z -m "Kansei vX.Y.Z" && git push origin vX.Y.Z
```

The workflow checks the tag against the three version fields, creates a
draft release with generated notes, uploads the four files and publishes it
(as a pre-release when the tag has a hyphen, like `v0.2.0-rc1`). A manual run
(Actions, Release, Run workflow) and any pull request that touches the
workflow, `packaging/` or `tauri.conf.json` is a dry run: the same builds,
with the files attached to the run as artifacts and no release.

### Design of record

[`CONTRACT.md`](CONTRACT.md) is the design of record: layout, Rust commands,
events, module ownership, persistence, tokens, and one section per feature
(Sessions, Projects, Workspaces, Board and Calendar, Themes). Change the
contract first, then the code, and keep the two in agreement in the same
commit.

### House style

No em dashes in any copy (UI strings, docs, commit messages): use a plain
hyphen.

## License

AGPL-3.0-only - see [LICENSE](LICENSE).

Security issues: see [SECURITY.md](SECURITY.md). Changes: see
[CHANGELOG.md](CHANGELOG.md).
