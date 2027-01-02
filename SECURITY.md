# Security Policy

## Supported Versions

Kansei has no releases yet; only the current `main` is supported.

| Version | Supported |
|---------|-----------|
| 0.1.x (`main`) | Yes |

## Reporting a Vulnerability

**Do not open a public GitHub issue for security vulnerabilities.**

Instead, please report them privately using one of the following methods:

### 1. GitHub Private Vulnerability Reporting (preferred)

**[Report a vulnerability](https://github.com/I4cTime/kansei/security/advisories/new)**

### 2. Email

Send details to the maintainer directly. You can find contact information on
the [@I4cTime GitHub profile](https://github.com/I4cTime).

## What to Include

- **Description** of the vulnerability and its potential impact.
- **Steps to reproduce** or a proof of concept.
- **Commit** you tested (`git rev-parse --short HEAD`, or the package version
  shown by `pacman -Q kansei`).
- **Environment**: distro, desktop or compositor, GPU driver, Claude Code
  version (`claude --version`), and whether it was a release or a debug
  build.
- **Suggested fix**, if you have one.

## Response Timeline

| Stage | Timeframe |
|-------|-----------|
| Acknowledgement | Within 48 hours |
| Initial assessment | Within 7 days |
| Fix or mitigation | Varies by severity |
| Public disclosure | After a fix is on `main` |

## What Kansei touches

Kansei is a local desktop app with no server behind it. Its one network listener
is on the loopback address, for playing media (see "Canvas media and pop-out
windows" below). It reads and writes your Claude Code configuration in place:

- files under `~/.claude` (memory, rules, agents, skills, workflows,
  settings, themes, history and transcripts) and `~/.claude.json` (MCP
  servers; a one-time `~/.claude.json.kansei-bak` backup is kept),
- a project's `.claude/` (not the checkouts in `.claude/worktrees/`),
  `.mcp.json` and `CLAUDE.md` files for the folder of the active tab,
- other text files in the folder a terminal tab was started in, read only, when
  you click a link to one (not hidden files or files named like secrets; see
  `CONTRACT.md`, "Terminal links"). Kansei already reads such a file when the
  pointer rests on its link, to say how it opens; only that answer reaches the
  page then. The folder is your whole home when the tab was started there,
- the audio or video file a canvas media card points at, read only, where it is,
- `PROJECTS.md`, `SCHEDULE.md` and `CLAUDE.md` in your workspace roots,
- its own data in `~/.local/share/kansei/`.

File commands go through an allowlist, except read-only ones with their own
rule: `project_file_read` and `fs_link_check` (above), `context_read` (files a
session loads), `file_executable` (a stat), and `canvas_media_info` and
`canvas_media_url` (the file of a media card). File contents are not searched
for secrets. The allowlist is described in `CONTRACT.md`, "Files inside the
allowlist", "Project scope" and "Backend behaviour notes": paths must be
absolute, `..` is refused, and **`~/.claude/.credentials.json` is always
refused** for read, write and delete, also through a symlink. A project's
`.claude/worktrees/` is outside it, but `~/.claude/worktrees/` stays editable
like the rest of `~/.claude`. The Board panel runs the `gh` CLI
with `GITHUB_TOKEN` removed from its environment, and terminal tabs run
`claude` or a shell as you.

## Canvas media and pop-out windows

**The media listener.** Audio and video cards play over HTTP from a listener
inside Kansei. It is bound to `127.0.0.1` on a port the system picks, starts with
the first Play and runs until Kansei exits.

- It answers GET and HEAD only, with a `Host` header of exactly
  `127.0.0.1:<port>`, so a web site whose name is made to point there gets
  nothing. Everything else gets an empty 404, and there is no listing.
- The URL holds a ticket of 128 random bits that stands for one card. It is
  forgotten when the card, its tab or the app goes.
- The card and its file are checked again on every request: still a regular file,
  with the first bytes of an audio or video file.

Its limits: another program on the machine that learned a ticket could fetch that
one file for as long as the ticket is valid. A local program can hold the
listener's 8 connections and stop media from playing. The app's CSP allows media
from `http://127.0.0.1:*`, any port, so script in the app's page could send GET
requests to other local ports. Content from a card does not run as script there.

**Pop-out windows.** A popped out card is the app's own page in a second window.
Its Tauri capability is empty: no events, no core commands, no plugin commands.
It may call nine of Kansei's commands, and those that name a card work for the
window's own card only. It cannot navigate away from the app's page. Links are
opened by the Rust side: http and https only, without a user name, and at most
one a second from a pop-out.

**Media decoding.** GStreamer decodes media inside the app's web process, which
is not sandboxed. A flaw in a decoder could therefore be used by a crafted file
with your permissions. This is unlike page cards, which run in a separate,
isolated process. Nothing is decoded until you press Play, and a card plays only
files that you can already open yourself; treat a file from a source you do not
trust as you would in any media player.

## Scope

In scope:

- **File access** - any way to read, write or delete outside the allowlist,
  to reach `~/.claude/.credentials.json`, or to escape through symlinks or
  path tricks.
- **Tauri IPC surface** - a command reachable from the webview that does more
  than `CONTRACT.md` says, or a webview content-injection path (rendered
  Markdown, MCP names, issue titles, transcripts) that leads to script
  execution under the app's CSP.
- **Canvas** - a way to get a file from the media listener without its ticket, or
  any file but the one the ticket stands for, or a pop-out window that reaches
  more than its own card.
- **Subprocess execution** - argument or command injection into `gh`,
  `claude`, `omarchy theme set`, `eu-stack` or the pty spawn.
- **Secrets** - MCP `env` values or tokens leaking to logs, to disk outside
  the files they came from, or to other processes. (Known: MCP `env` values
  reach the webview, masked in the UI behind an eye toggle.)
- **The dev driver socket** (`KANSEI_DRIVER`) being active in a release
  build. It is meant to be inert there.

## Out of Scope

- Vulnerabilities in Claude Code, `gh`, Omarchy, WebKitGTK or other upstream
  dependencies (report those to the respective project).
- What a `claude` session or an MCP server you run in a tab does; Kansei
  starts them with your own permissions.
- Debug builds with `KANSEI_DRIVER` set: that socket runs JavaScript in the
  webview by design, for local UI checks.
- Issues requiring physical access to an already-unlocked machine.
- Social engineering attacks.

## Recognition

We're happy to credit security researchers in the CHANGELOG unless you prefer
to remain anonymous. Let us know your preference when reporting.
