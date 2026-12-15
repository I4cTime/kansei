//! Session context (CONTRACT.md "Session context"): the instruction files a
//! Claude Code session started in `cwd` loads before the first message, in the
//! documented load order (https://code.claude.com/docs/en/memory):
//!
//! 1. the managed policy `CLAUDE.md` (`/etc/claude-code/CLAUDE.md` on Linux),
//! 2. the user `~/.claude/CLAUDE.md`, then the user rules `~/.claude/rules/**/*.md`,
//! 3. for every directory from the top of the tree down to `cwd` (the filesystem
//!    root is skipped): `CLAUDE.md`, `.claude/CLAUDE.md`, `.claude/rules/**/*.md`,
//!    `CLAUDE.local.md` (and `AGENTS.md`, `.claude/AGENTS.md` when the
//!    "Project instructions" setting asks for them),
//! 4. the first 200 lines or 25 KB of the auto memory `MEMORY.md`.
//!
//! `@path` imports are expanded after the file that names them (relative to
//! that file, `~/` for home, at most four hops, not inside code spans or fenced
//! code blocks). Rules with a `paths:` frontmatter load on demand: listed, not
//! counted. Missing imports, cycles, repeats and over-deep imports are items
//! with a note, never an error for the whole call. Read only.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::files::{self, Access, blocking, home_dir};
use crate::memory::encode;

/// Imports may nest this many hops below the file that loads at launch.
pub const MAX_IMPORT_DEPTH: u32 = 4;
/// Auto memory: the first 200 lines or 25 KB of MEMORY.md, whichever comes first.
pub const MEMORY_MAX_LINES: usize = 200;
pub const MEMORY_MAX_BYTES: usize = 25_000;
/// Claude Code skips a CLAUDE.md file over 4 MiB.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// `context_read` refuses files bigger than this.
const MAX_READ: u64 = 32 * 1024 * 1024;
/// Rule directories nest at most this deep (guards symlink loops too).
const MAX_RULE_DEPTH: usize = 16;

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Managed,
    User,
    Rule,
    Ancestor,
    Project,
    Local,
    Import,
    Memory,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextItem {
    /// Absolute path as Claude Code reaches it (not canonicalised).
    pub path: String,
    pub kind: Kind,
    /// The file whose `@path` named this one (imports only).
    pub parent: Option<String>,
    /// Import hops below the launch file (0 for everything else).
    pub depth: u32,
    /// The file on disk (0 when it does not exist).
    pub bytes: u64,
    pub chars: u64,
    pub lines: u64,
    /// What reaches the context: after the frontmatter of a rule and block
    /// HTML comments are removed, cut to the cap for MEMORY.md. For an on
    /// demand rule, what would load once it triggers; 0 for items not loaded.
    pub loaded_bytes: u64,
    pub loaded_chars: u64,
    pub loaded_lines: u64,
    /// MEMORY.md is over its cap and only the start loads.
    pub capped: bool,
    /// A rule with `paths:` frontmatter: loads when Claude touches a match.
    pub on_demand: bool,
    /// Part of the total paid before the first message.
    pub counted: bool,
    pub note: Option<String>,
    /// Kansei may write it (inside its allowlist); otherwise view only.
    pub editable: bool,
}

/// Which instruction files the built-in AGENTS.md plugin reads
/// (`pluginConfigs["cc-plugin-agents-md@builtin"].options.instructionFiles`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Default: AGENTS.md only when no CLAUDE.md is in cwd or above.
    ClaudeOrAgents,
    ClaudeAndAgents,
    ClaudeOnly,
    ManagedOnly,
}

/// Everything outside `cwd` that the walk depends on, so tests use temp dirs.
pub struct Env {
    pub home: PathBuf,
    pub claude_dir: PathBuf,
    pub managed: PathBuf,
    pub mode: Mode,
    /// None: auto memory is off.
    pub memory_dir: Option<PathBuf>,
}

/// The managed policy CLAUDE.md for this OS.
pub fn managed_path() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/ClaudeCode/CLAUDE.md")
    } else if cfg!(windows) {
        PathBuf::from(r"C:\Program Files\ClaudeCode\CLAUDE.md")
    } else {
        PathBuf::from("/etc/claude-code/CLAUDE.md")
    }
}

// ---------------------------------------------------------------------------
// Pure text helpers

/// Fence state for fenced code blocks (``` or ~~~, closed by the same character
/// at least as long).
#[derive(Default)]
struct Fence(Option<(char, usize)>);

impl Fence {
    /// Feed one line; true when the line belongs to a fenced block (fences included).
    fn line(&mut self, line: &str) -> bool {
        let t = line.trim_start();
        let run = |c: char| t.chars().take_while(|&x| x == c).count();
        match self.0 {
            Some((c, n)) => {
                let r = run(c);
                if r >= n && t[r * c.len_utf8()..].trim().is_empty() {
                    self.0 = None;
                }
                true
            }
            None => {
                for c in ['`', '~'] {
                    let r = run(c);
                    if r >= 3 {
                        self.0 = Some((c, r));
                        return true;
                    }
                }
                false
            }
        }
    }
}

/// Split a leading `---` frontmatter block off: (frontmatter, body).
pub fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    let first_end = text.find('\n').map_or(text.len(), |i| i + 1);
    if text[..first_end].trim_end() != "---" {
        return (None, text);
    }
    let mut pos = first_end;
    while pos < text.len() {
        let end = text[pos..].find('\n').map_or(text.len(), |i| pos + i + 1);
        if text[pos..end].trim_end() == "---" {
            return (Some(&text[first_end..pos]), &text[end..]);
        }
        pos = end;
    }
    (None, text)
}

/// A rule frontmatter that scopes the rule to paths (a non-empty `paths:`).
pub fn has_paths(frontmatter: &str) -> bool {
    let mut lines = frontmatter.lines();
    while let Some(line) = lines.next() {
        let Some(value) = line.strip_prefix("paths:") else {
            continue;
        };
        let value = value.trim();
        if !value.is_empty() {
            return !matches!(value, "[]" | "\"\"" | "''");
        }
        // A YAML list on the following indented lines.
        for next in lines.by_ref() {
            let t = next.trim();
            if !next.starts_with([' ', '\t', '-']) {
                break;
            }
            if t.strip_prefix('-').is_some_and(|v| !v.trim().is_empty()) {
                return true;
            }
        }
        return false;
    }
    false
}

/// Drop block-level HTML comments (a line starting with `<!--` through the line
/// holding `-->`), outside fenced code blocks.
pub fn strip_html_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fence = Fence::default();
    let mut in_comment = false;
    for line in text.split_inclusive('\n') {
        if in_comment {
            if line.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if !fence.line(line) {
            let t = line.trim_start();
            if let Some(rest) = t.strip_prefix("<!--") {
                in_comment = !rest.contains("-->");
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

/// The `@path` imports named in `text`, in order, as written (escaped spaces
/// unescaped). Skips code spans and fenced code blocks, quoted paths, and an
/// `@` that does not start a word (e-mail addresses).
pub fn parse_imports(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut fence = Fence::default();
    for line in text.lines() {
        if fence.line(line) {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '`' {
                let n = chars[i..].iter().take_while(|&&x| x == '`').count();
                // Look for the closing run of exactly n backticks.
                let mut j = i + n;
                let mut close = None;
                while j < chars.len() {
                    if chars[j] == '`' {
                        let m = chars[j..].iter().take_while(|&&x| x == '`').count();
                        if m == n {
                            close = Some(j + m);
                            break;
                        }
                        j += m;
                    } else {
                        j += 1;
                    }
                }
                i = close.unwrap_or(i + n);
                continue;
            }
            if c == '@' && (i == 0 || chars[i - 1].is_whitespace()) {
                let mut path = String::new();
                let mut j = i + 1;
                while j < chars.len() {
                    let ch = chars[j];
                    if ch == '\\' && chars.get(j + 1) == Some(&' ') {
                        path.push(' ');
                        j += 2;
                        continue;
                    }
                    if ch.is_whitespace() || ch == '`' {
                        break;
                    }
                    path.push(ch);
                    j += 1;
                }
                let ok = path.chars().next().is_some_and(|f| {
                    f.is_alphanumeric() || matches!(f, '.' | '/' | '~' | '_' | '-')
                });
                if ok {
                    out.push(path);
                }
                i = j;
                continue;
            }
            i += 1;
        }
    }
    out
}

/// The start of MEMORY.md that loads: at most 200 lines, then at most 25 KB
/// (cut at the last line break within the limit). Returns (loaded, capped).
pub fn memory_cap(text: &str) -> (&str, bool) {
    let mut end = text.len();
    if let Some((i, _)) = text.match_indices('\n').nth(MEMORY_MAX_LINES - 1) {
        end = i + 1;
    }
    if end > MEMORY_MAX_BYTES {
        let mut limit = MEMORY_MAX_BYTES;
        while !text.is_char_boundary(limit) {
            limit -= 1;
        }
        end = text[..limit].rfind('\n').map_or(limit, |i| i + 1);
    }
    (&text[..end], end < text.len())
}

fn line_count(text: &str) -> u64 {
    text.lines().count() as u64
}

/// Lexically normalise `.` and `..` (no filesystem access).
fn normalise(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Resolve an import against the importing file's directory.
fn resolve_import(raw: &str, base: &Path, home: &Path) -> PathBuf {
    let p = if raw == "~" {
        home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        base.join(raw)
    };
    normalise(&p)
}

// ---------------------------------------------------------------------------
// Settings and the memory dir

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// The repository root auto memory is keyed by: the main worktree of the git
/// repo that holds `cwd`, else `cwd` itself.
pub fn memory_project_root(cwd: &Path) -> PathBuf {
    for dir in cwd.ancestors() {
        let git = dir.join(".git");
        if git.is_dir() {
            return dir.to_path_buf();
        }
        if git.is_file() {
            // A worktree: `gitdir: <main>/.git/worktrees/<name>`, whose
            // `commondir` points at the main `.git`.
            let main = fs::read_to_string(&git).ok().and_then(|s| {
                let gitdir = dir.join(s.trim().strip_prefix("gitdir:")?.trim());
                let common = fs::read_to_string(gitdir.join("commondir")).ok()?;
                let common = normalise(&gitdir.join(common.trim()));
                (common.file_name()? == ".git").then(|| common.parent().map(Path::to_path_buf))?
            });
            return main.unwrap_or_else(|| dir.to_path_buf());
        }
    }
    cwd.to_path_buf()
}

/// Build the environment from the real settings: the user settings, then the
/// project's `.claude/settings.json` and `.claude/settings.local.json` (later
/// wins) for `autoMemoryEnabled` and `autoMemoryDirectory`; the user settings
/// for the instruction-files mode.
pub fn env_for(cwd: &Path, home: &Path) -> Env {
    let claude_dir = home.join(".claude");
    let user = read_json(&claude_dir.join("settings.json"));
    let layers = [
        user.clone(),
        read_json(&cwd.join(".claude/settings.json")),
        read_json(&cwd.join(".claude/settings.local.json")),
    ];
    let mut enabled = true;
    let mut custom: Option<PathBuf> = None;
    for v in layers.iter().flatten() {
        if let Some(b) = v.get("autoMemoryEnabled").and_then(Value::as_bool) {
            enabled = b;
        }
        if let Some(s) = v.get("autoMemoryDirectory").and_then(Value::as_str) {
            if let Some(rest) = s.strip_prefix("~/") {
                custom = Some(home.join(rest));
            } else if Path::new(s).is_absolute() {
                custom = Some(PathBuf::from(s));
            }
        }
    }
    let mode = user
        .as_ref()
        .and_then(|v| v.get("pluginConfigs"))
        .and_then(|p| {
            p.get("cc-plugin-agents-md@builtin")
                .or_else(|| p.get("agents-md@builtin"))
        })
        .and_then(|c| c.pointer("/options/instructionFiles"))
        .and_then(Value::as_str)
        .map_or(Mode::ClaudeOrAgents, |s| match s {
            "claude-md-and-agents-md" => Mode::ClaudeAndAgents,
            "claude-md" => Mode::ClaudeOnly,
            "managed-only" => Mode::ManagedOnly,
            _ => Mode::ClaudeOrAgents,
        });
    let memory_dir = enabled.then(|| {
        custom.unwrap_or_else(|| {
            let root = memory_project_root(cwd);
            claude_dir
                .join("projects")
                .join(encode(&root.to_string_lossy()))
                .join("memory")
        })
    });
    Env {
        home: home.to_path_buf(),
        claude_dir,
        managed: managed_path(),
        mode,
        memory_dir,
    }
}

// ---------------------------------------------------------------------------
// The walk

/// Every `.md` file below `dir`, recursively, sorted; follows symlinks.
fn rule_files(dir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, seen: &mut HashSet<PathBuf>, out: &mut Vec<PathBuf>) {
        if depth > MAX_RULE_DEPTH {
            return;
        }
        let Ok(canonical) = dir.canonicalize() else {
            return;
        };
        if !seen.insert(canonical) {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(&p, depth + 1, seen, out);
            } else if p.is_file() && p.extension().is_some_and(|e| e == "md") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, 0, &mut HashSet::new(), &mut out);
    out
}

struct Walker<'a> {
    env: &'a Env,
    editable: &'a dyn Fn(&Path) -> bool,
    items: Vec<ContextItem>,
    /// Canonical paths of the files already loaded.
    seen: HashSet<PathBuf>,
}

impl Walker<'_> {
    fn item(&self, path: &Path, kind: Kind) -> ContextItem {
        ContextItem {
            path: path.to_string_lossy().into_owned(),
            kind,
            parent: None,
            depth: 0,
            bytes: 0,
            chars: 0,
            lines: 0,
            loaded_bytes: 0,
            loaded_chars: 0,
            loaded_lines: 0,
            capped: false,
            on_demand: false,
            counted: false,
            note: None,
            editable: (self.editable)(path),
        }
    }

    fn sized(&self, path: &Path, kind: Kind, text: &str) -> ContextItem {
        ContextItem {
            bytes: text.len() as u64,
            chars: text.chars().count() as u64,
            lines: line_count(text),
            ..self.item(path, kind)
        }
    }

    fn set_loaded(item: &mut ContextItem, loaded: &str) {
        item.loaded_bytes = loaded.len() as u64;
        item.loaded_chars = loaded.chars().count() as u64;
        item.loaded_lines = line_count(loaded);
    }

    /// A file that loads at launch (not an import). Missing files are skipped,
    /// and so is a file already loaded under another role (home's
    /// `.claude/CLAUDE.md` is the user file).
    fn top(&mut self, path: &Path, kind: Kind) {
        if !path.is_file() {
            return;
        }
        let Ok(canonical) = path.canonicalize() else {
            return;
        };
        if self.seen.contains(&canonical) {
            return;
        }
        let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if size > MAX_FILE_BYTES && kind != Kind::Memory {
            self.seen.insert(canonical);
            let mut it = self.item(path, kind);
            it.bytes = size;
            it.note = Some("Over 4 MiB: Claude Code skips it".into());
            self.items.push(it);
            return;
        }
        let Ok(raw) = fs::read(path) else {
            let mut it = self.item(path, kind);
            it.note = Some("Could not be read".into());
            self.items.push(it);
            return;
        };
        let text = String::from_utf8_lossy(&raw);
        let mut it = self.sized(path, kind, &text);
        self.seen.insert(canonical.clone());
        if kind == Kind::Memory {
            let (loaded, capped) = memory_cap(&text);
            Self::set_loaded(&mut it, loaded);
            it.capped = capped;
            it.counted = true;
            if capped {
                it.note = Some(format!(
                    "Only the first {MEMORY_MAX_LINES} lines or 25 KB load; the rest is dropped"
                ));
            }
            self.items.push(it);
            return;
        }
        let body = if kind == Kind::Rule {
            let (front, body) = split_frontmatter(&text);
            if front.is_some_and(has_paths) {
                it.on_demand = true;
                it.note = Some("Has paths: loads when Claude works on a matching file".into());
            }
            body
        } else {
            &text
        };
        let loaded = strip_html_comments(body);
        Self::set_loaded(&mut it, &loaded);
        it.counted = !it.on_demand;
        let counted = it.counted;
        self.items.push(it);
        if counted {
            let mut stack = vec![canonical];
            self.imports(&loaded, path, 1, &mut stack);
        }
    }

    /// Expand the `@path` imports of the file at `from` (its loaded text).
    fn imports(&mut self, text: &str, from: &Path, depth: u32, stack: &mut Vec<PathBuf>) {
        let base = from.parent().unwrap_or(Path::new("/")).to_path_buf();
        let parent = Some(from.to_string_lossy().into_owned());
        for raw in parse_imports(text) {
            let mut target = resolve_import(&raw, &base, &self.env.home);
            // "See @README.md." : retry without trailing punctuation.
            if !target.exists() {
                let trimmed =
                    raw.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\'']);
                if !trimmed.is_empty() && trimmed != raw {
                    target = resolve_import(trimmed, &base, &self.env.home);
                }
            }
            let mut it = self.item(&target, Kind::Import);
            it.parent = parent.clone();
            it.depth = depth;
            if depth > MAX_IMPORT_DEPTH {
                it.note = Some("More than four import hops deep: not loaded".into());
                self.items.push(it);
                continue;
            }
            if !target.exists() {
                it.note = Some("Not found: Claude Code skips it".into());
                self.items.push(it);
                continue;
            }
            if target.is_dir() {
                it.note = Some("A directory: not imported".into());
                self.items.push(it);
                continue;
            }
            let Ok(canonical) = target.canonicalize() else {
                it.note = Some("Could not be resolved".into());
                self.items.push(it);
                continue;
            };
            let size = fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
            if stack.contains(&canonical) {
                it.bytes = size;
                it.note = Some("Import cycle: this file is already being loaded".into());
                self.items.push(it);
                continue;
            }
            if self.seen.contains(&canonical) {
                it.bytes = size;
                it.note = Some("Already loaded above: counted once".into());
                self.items.push(it);
                continue;
            }
            if size > MAX_FILE_BYTES {
                it.bytes = size;
                it.note = Some("Over 4 MiB: Claude Code skips it".into());
                self.items.push(it);
                continue;
            }
            let raw_bytes = match fs::read(&target) {
                Ok(b) => b,
                Err(_) => {
                    it.note = Some("Could not be read".into());
                    self.items.push(it);
                    continue;
                }
            };
            let Ok(text) = String::from_utf8(raw_bytes) else {
                it.bytes = size;
                it.note = Some("Not a text file: skipped".into());
                self.items.push(it);
                continue;
            };
            if text.contains('\0') {
                it.bytes = size;
                it.note = Some("Not a text file: skipped".into());
                self.items.push(it);
                continue;
            }
            let mut it = ContextItem {
                parent: parent.clone(),
                depth,
                ..self.sized(&target, Kind::Import, &text)
            };
            let loaded = strip_html_comments(&text);
            Self::set_loaded(&mut it, &loaded);
            it.counted = true;
            self.seen.insert(canonical.clone());
            self.items.push(it);
            stack.push(canonical);
            self.imports(&loaded, &target, depth + 1, stack);
            stack.pop();
        }
    }
}

/// The context stack for a session started in `cwd` (absolute, existing).
pub fn stack(cwd: &Path, env: &Env, editable: &dyn Fn(&Path) -> bool) -> Vec<ContextItem> {
    let mut w = Walker {
        env,
        editable,
        items: Vec::new(),
        seen: HashSet::new(),
    };
    w.top(&env.managed, Kind::Managed);
    let full = env.mode != Mode::ManagedOnly;
    if full {
        w.top(&env.claude_dir.join("CLAUDE.md"), Kind::User);
        for rule in rule_files(&env.claude_dir.join("rules")) {
            w.top(&rule, Kind::Rule);
        }
        // Directories from the top down to cwd, skipping the filesystem root.
        let mut dirs: Vec<&Path> = cwd.ancestors().filter(|d| d.parent().is_some()).collect();
        dirs.reverse();
        let user_md = env.claude_dir.join("CLAUDE.md");
        let has_claude_md = dirs.iter().any(|d| {
            d.join("CLAUDE.md").is_file()
                || d.join("CLAUDE.local.md").is_file()
                || (d.join(".claude/CLAUDE.md").is_file() && d.join(".claude/CLAUDE.md") != user_md)
        });
        let agents = match env.mode {
            Mode::ClaudeOrAgents => !has_claude_md,
            Mode::ClaudeAndAgents => true,
            _ => false,
        };
        for dir in dirs {
            let kind = if dir == cwd {
                Kind::Project
            } else {
                Kind::Ancestor
            };
            w.top(&dir.join("CLAUDE.md"), kind);
            w.top(&dir.join(".claude/CLAUDE.md"), kind);
            for rule in rule_files(&dir.join(".claude/rules")) {
                w.top(&rule, Kind::Rule);
            }
            w.top(&dir.join("CLAUDE.local.md"), Kind::Local);
            if agents {
                w.top(&dir.join("AGENTS.md"), kind);
                w.top(&dir.join(".claude/AGENTS.md"), kind);
            }
        }
    }
    match &env.memory_dir {
        Some(dir) => w.top(&dir.join("MEMORY.md"), Kind::Memory),
        None => {
            // Auto memory is off: say so when the index exists anyway.
            let root = memory_project_root(cwd);
            let index = env
                .claude_dir
                .join("projects")
                .join(encode(&root.to_string_lossy()))
                .join("memory/MEMORY.md");
            if index.is_file() {
                let text = fs::read_to_string(&index).unwrap_or_default();
                let mut it = w.sized(&index, Kind::Memory, &text);
                it.note = Some("Auto memory is off in settings: not loaded".into());
                w.items.push(it);
            }
        }
    }
    w.items
}

fn checked_cwd(cwd: &str) -> Result<PathBuf, String> {
    let p = Path::new(cwd);
    if !p.is_absolute() || !p.is_dir() {
        return Err(format!("not an existing folder: {cwd}"));
    }
    // Claude Code runs in the resolved folder.
    p.canonicalize()
        .map_err(|e| format!("cannot resolve {cwd}: {e}"))
}

fn live_stack(cwd: &str) -> Result<Vec<ContextItem>, String> {
    let cwd = checked_cwd(cwd)?;
    let home = home_dir()?;
    let env = env_for(&cwd, &home);
    let editable = |p: &Path| {
        p.to_str()
            .is_some_and(|s| files::allowed(s, Access::Write).is_ok())
    };
    Ok(stack(&cwd, &env, &editable))
}

#[tauri::command]
pub async fn context_stack(cwd: String) -> Result<Vec<ContextItem>, String> {
    blocking(move || live_stack(&cwd)).await
}

/// The text of one file in `items` that exists, for viewing. The credentials
/// file is never returned.
pub fn read_listed(
    items: &[ContextItem],
    path: &str,
    credentials: &Path,
) -> Result<String, String> {
    let denied = || format!("not part of this session's context: {path}");
    let item = items
        .iter()
        .find(|i| i.path == path && i.bytes > 0)
        .ok_or_else(denied)?;
    let p = Path::new(&item.path);
    let canonical = p
        .canonicalize()
        .map_err(|e| format!("cannot read {path}: {e}"))?;
    let c_credentials = credentials
        .canonicalize()
        .unwrap_or_else(|_| credentials.to_path_buf());
    if canonical == c_credentials {
        return Err(denied());
    }
    let size = fs::metadata(&canonical)
        .map_err(|e| format!("cannot read {path}: {e}"))?
        .len();
    if size > MAX_READ {
        return Err(format!("too large to open: {path}"));
    }
    let raw = fs::read(&canonical).map_err(|e| format!("cannot read {path}: {e}"))?;
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

/// View a file from the context stack of `cwd` that is outside Kansei's
/// allowlist (an ancestor's import, the managed policy file). Recomputes the
/// stack, so only files a session there loads can be read.
#[tauri::command]
pub async fn context_read(cwd: String, path: String) -> Result<String, String> {
    blocking(move || {
        let items = live_stack(&cwd)?;
        let credentials = home_dir()?.join(".claude/.credentials.json");
        read_listed(&items, &path, &credentials)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    struct T {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        home: PathBuf,
    }

    fn setup() -> T {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        T {
            _tmp: tmp,
            root,
            home,
        }
    }

    fn write(p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    impl T {
        fn env(&self) -> Env {
            Env {
                home: self.home.clone(),
                claude_dir: self.home.join(".claude"),
                managed: self.root.join("etc/claude-code/CLAUDE.md"),
                mode: Mode::ClaudeOrAgents,
                memory_dir: None,
            }
        }
        fn run(&self, cwd: &Path, env: &Env) -> Vec<ContextItem> {
            stack(cwd, env, &|_| false)
        }
        fn rel(&self, it: &ContextItem) -> String {
            it.path
                .strip_prefix(&*self.root.to_string_lossy())
                .unwrap()
                .to_string()
        }
    }

    fn find<'a>(items: &'a [ContextItem], suffix: &str) -> &'a ContextItem {
        items
            .iter()
            .find(|i| i.path.ends_with(suffix))
            .unwrap_or_else(|| panic!("no item {suffix}"))
    }

    #[test]
    fn chain_order_follows_the_docs() {
        let t = setup();
        let proj = t.home.join("dev/app");
        write(&t.root.join("etc/claude-code/CLAUDE.md"), "managed\n");
        write(&t.home.join(".claude/CLAUDE.md"), "user\n");
        write(&t.home.join(".claude/rules/b.md"), "b\n");
        write(&t.home.join(".claude/rules/sub/a.md"), "a\n");
        write(&t.home.join(".claude/rules/notes.txt"), "not a rule\n");
        write(&t.home.join("dev/CLAUDE.md"), "dev\n");
        write(&t.home.join("dev/CLAUDE.local.md"), "dev local\n");
        write(&proj.join("CLAUDE.md"), "project\n");
        write(&proj.join(".claude/CLAUDE.md"), "dot claude\n");
        write(&proj.join(".claude/rules/style.md"), "style\n");
        write(&proj.join("CLAUDE.local.md"), "local\n");
        write(&proj.join("AGENTS.md"), "agents\n");
        write(&proj.join("sub/CLAUDE.md"), "subdir loads on demand\n");
        let items = t.run(&proj, &t.env());
        let got: Vec<(String, Kind)> = items.iter().map(|i| (t.rel(i), i.kind)).collect();
        let want = vec![
            ("/etc/claude-code/CLAUDE.md", Kind::Managed),
            ("/home/.claude/CLAUDE.md", Kind::User),
            ("/home/.claude/rules/b.md", Kind::Rule),
            ("/home/.claude/rules/sub/a.md", Kind::Rule),
            ("/home/dev/CLAUDE.md", Kind::Ancestor),
            ("/home/dev/CLAUDE.local.md", Kind::Local),
            ("/home/dev/app/CLAUDE.md", Kind::Project),
            ("/home/dev/app/.claude/CLAUDE.md", Kind::Project),
            ("/home/dev/app/.claude/rules/style.md", Kind::Rule),
            ("/home/dev/app/CLAUDE.local.md", Kind::Local),
        ];
        let want: Vec<(String, Kind)> = want.into_iter().map(|(p, k)| (p.to_string(), k)).collect();
        assert_eq!(got, want);
        assert!(items.iter().all(|i| i.counted && i.note.is_none()));
        let user = find(&items, "/home/.claude/CLAUDE.md");
        assert_eq!((user.bytes, user.chars, user.lines), (5, 5, 1));
        assert_eq!(user.loaded_chars, 5);
    }

    #[test]
    fn agents_md_only_without_claude_md() {
        let t = setup();
        let proj = t.home.join("app");
        write(&t.home.join(".claude/CLAUDE.md"), "user does not count\n");
        write(&proj.join("AGENTS.md"), "agents\n");
        write(&proj.join(".claude/AGENTS.md"), "dot agents\n");
        let items = t.run(&proj, &t.env());
        assert!(
            items
                .iter()
                .any(|i| i.path.ends_with("/app/AGENTS.md") && i.kind == Kind::Project)
        );
        assert!(
            items
                .iter()
                .any(|i| i.path.ends_with("/app/.claude/AGENTS.md"))
        );
        let mut env = t.env();
        env.mode = Mode::ClaudeOnly;
        assert!(
            !t.run(&proj, &env)
                .iter()
                .any(|i| i.path.ends_with("AGENTS.md"))
        );
        write(&proj.join("CLAUDE.local.md"), "local\n");
        assert!(
            !t.run(&proj, &t.env())
                .iter()
                .any(|i| i.path.ends_with("AGENTS.md"))
        );
        env.mode = Mode::ClaudeAndAgents;
        assert!(
            t.run(&proj, &env)
                .iter()
                .any(|i| i.path.ends_with("/app/AGENTS.md"))
        );
        env.mode = Mode::ManagedOnly;
        assert!(t.run(&proj, &env).is_empty());
    }

    #[test]
    fn imports_nested_relative_home_and_order() {
        let t = setup();
        let ws = t.home.join("ws");
        let proj = ws.join("app");
        write(
            &ws.join("CLAUDE.md"),
            "# ws\nSee @PROJECTS.md and @docs/focus.md\n@~/shared.md\n",
        );
        write(&ws.join("PROJECTS.md"), "projects\n");
        write(&ws.join("docs/focus.md"), "focus @../SCHEDULE.md\n");
        write(&ws.join("SCHEDULE.md"), "schedule\n");
        write(&t.home.join("shared.md"), "shared\n");
        fs::create_dir_all(&proj).unwrap();
        let items = t.run(&proj, &t.env());
        let got: Vec<(String, Option<String>, u32)> = items
            .iter()
            .map(|i| {
                (
                    t.rel(i),
                    i.parent.as_ref().map(|p| {
                        p.strip_prefix(&*t.root.to_string_lossy())
                            .unwrap()
                            .to_string()
                    }),
                    i.depth,
                )
            })
            .collect();
        let s = |x: &str| x.to_string();
        assert_eq!(
            got,
            vec![
                (s("/home/ws/CLAUDE.md"), None, 0),
                (s("/home/ws/PROJECTS.md"), Some(s("/home/ws/CLAUDE.md")), 1),
                (
                    s("/home/ws/docs/focus.md"),
                    Some(s("/home/ws/CLAUDE.md")),
                    1
                ),
                (
                    s("/home/ws/SCHEDULE.md"),
                    Some(s("/home/ws/docs/focus.md")),
                    2
                ),
                (s("/home/shared.md"), Some(s("/home/ws/CLAUDE.md")), 1),
            ]
        );
        assert!(items.iter().all(|i| i.counted));
        assert!(items[1..].iter().all(|i| i.kind == Kind::Import));
    }

    #[test]
    fn import_cycle_and_repeat_are_noted_not_counted() {
        let t = setup();
        let proj = t.home.join("app");
        write(&proj.join("CLAUDE.md"), "@a.md @b.md\n");
        write(&proj.join("a.md"), "a imports @b.md\n");
        write(&proj.join("b.md"), "b imports @a.md and @CLAUDE.md\n");
        let items = t.run(&proj, &t.env());
        let rels: Vec<(String, bool, Option<String>)> = items
            .iter()
            .map(|i| (t.rel(i), i.counted, i.note.clone()))
            .collect();
        let cycle = Some("Import cycle: this file is already being loaded".to_string());
        let again = Some("Already loaded above: counted once".to_string());
        assert_eq!(
            rels,
            vec![
                ("/home/app/CLAUDE.md".into(), true, None),
                ("/home/app/a.md".into(), true, None),
                ("/home/app/b.md".into(), true, None),
                ("/home/app/a.md".into(), false, cycle.clone()),
                ("/home/app/CLAUDE.md".into(), false, cycle),
                ("/home/app/b.md".into(), false, again),
            ]
        );
        let dup = items.last().unwrap();
        assert_eq!(dup.loaded_chars, 0);
        assert!(dup.bytes > 0);
    }

    #[test]
    fn missing_deep_and_directory_imports() {
        let t = setup();
        let proj = t.home.join("app");
        write(
            &proj.join("CLAUDE.md"),
            "@nope.md and @1.md and @src\nSee @2.md.\n",
        );
        fs::create_dir_all(proj.join("src")).unwrap();
        write(&proj.join("1.md"), "@2.md\n");
        write(&proj.join("2.md"), "@3.md\n");
        write(&proj.join("3.md"), "@4.md\n");
        write(&proj.join("4.md"), "@5.md\n");
        write(&proj.join("5.md"), "too deep\n");
        let items = t.run(&proj, &t.env());
        let missing = find(&items, "/nope.md");
        assert_eq!(
            (missing.counted, missing.note.as_deref()),
            (false, Some("Not found: Claude Code skips it"))
        );
        let dir = find(&items, "/app/src");
        assert_eq!(dir.note.as_deref(), Some("A directory: not imported"));
        // 1 -> 2 -> 3 -> 4 are hops 1..4; 5 would be hop 5.
        assert_eq!(find(&items, "/4.md").depth, 4);
        assert!(find(&items, "/4.md").counted);
        let deep = find(&items, "/5.md");
        assert_eq!((deep.depth, deep.counted), (5, false));
        assert_eq!(
            deep.note.as_deref(),
            Some("More than four import hops deep: not loaded")
        );
        // "@2.md." resolves without the full stop, and 2.md was already loaded via 1.md.
        let again: Vec<&ContextItem> = items.iter().filter(|i| i.path.ends_with("/2.md")).collect();
        assert_eq!(again.len(), 2);
        assert_eq!(
            again[1].note.as_deref(),
            Some("Already loaded above: counted once")
        );
    }

    #[test]
    fn path_scoped_rules_are_on_demand_and_frontmatter_is_not_loaded() {
        let t = setup();
        let proj = t.home.join("app");
        write(
            &t.home.join(".claude/rules/env.md"),
            "---\npaths:\n  - \"**/.env*\"\n---\n\n# Env\n@x.md\n",
        );
        write(&t.home.join(".claude/rules/x.md"), "x\n");
        write(
            &proj.join(".claude/rules/inline.md"),
            "---\npaths: \"src/**/*.ts\"\n---\nts\n",
        );
        write(
            &proj.join(".claude/rules/plain.md"),
            "---\ndescription: always\n---\nplain\n",
        );
        write(
            &proj.join(".claude/rules/empty.md"),
            "---\npaths:\n---\nempty paths\n",
        );
        let items = t.run(&proj, &t.env());
        let env = find(&items, "/rules/env.md");
        assert!(env.on_demand && !env.counted);
        assert_eq!(env.loaded_chars, "\n# Env\n@x.md\n".len() as u64);
        // The on-demand rule's import is not expanded; x.md loads as its own rule.
        assert_eq!(
            items.iter().filter(|i| i.path.ends_with("/x.md")).count(),
            1
        );
        assert_eq!(find(&items, "/x.md").kind, Kind::Rule);
        assert!(find(&items, "/inline.md").on_demand);
        let plain = find(&items, "/plain.md");
        assert!(!plain.on_demand && plain.counted);
        assert_eq!(plain.loaded_chars, 6);
        assert!(find(&items, "/empty.md").counted);
    }

    #[test]
    fn memory_index_is_capped() {
        let t = setup();
        let proj = t.home.join("app");
        fs::create_dir_all(&proj).unwrap();
        let mem = t.home.join(".claude/projects/x/memory");
        let long: String = (0..250).map(|i| format!("- line {i}\n")).collect();
        write(&mem.join("MEMORY.md"), &long);
        write(&mem.join("topic.md"), "topic files load on demand\n");
        let mut env = t.env();
        env.memory_dir = Some(mem.clone());
        let items = t.run(&proj, &env);
        assert_eq!(items.len(), 1);
        let m = &items[0];
        assert_eq!(
            (m.kind, m.lines, m.loaded_lines, m.capped, m.counted),
            (Kind::Memory, 250, 200, true, true)
        );
        assert!(m.note.as_deref().unwrap().contains("200 lines"));

        // Byte cap: 150 lines of 200 bytes reach 25,000 bytes at line 125, before 200 lines.
        let wide: String = (0..150).map(|_| format!("{}\n", "x".repeat(199))).collect();
        write(&mem.join("MEMORY.md"), &wide);
        let m = &t.run(&proj, &env)[0];
        assert_eq!(
            (m.loaded_bytes, m.loaded_lines, m.capped),
            (25_000, 125, true)
        );

        write(&mem.join("MEMORY.md"), "- short\n");
        let m = &t.run(&proj, &env)[0];
        assert!(!m.capped && m.note.is_none());
    }

    #[test]
    fn memory_off_is_listed_but_not_counted() {
        let t = setup();
        let proj = t.home.join("app");
        fs::create_dir_all(&proj).unwrap();
        let mem = t
            .home
            .join(".claude/projects")
            .join(encode(&proj.to_string_lossy()))
            .join("memory");
        write(&mem.join("MEMORY.md"), "- a\n");
        let items = t.run(&proj, &t.env());
        assert_eq!(items.len(), 1);
        assert!(!items[0].counted);
        assert_eq!(
            items[0].note.as_deref(),
            Some("Auto memory is off in settings: not loaded")
        );
    }

    #[test]
    fn html_comments_are_not_loaded_and_hide_imports() {
        let t = setup();
        let proj = t.home.join("app");
        write(
            &proj.join("CLAUDE.md"),
            "<!-- note @hidden.md -->\nkeep\n<!--\nmulti\n-->\n```\n<!-- in code -->\n@code.md\n```\n",
        );
        let items = t.run(&proj, &t.env());
        assert_eq!(items.len(), 1);
        let it = &items[0];
        assert_eq!(
            it.loaded_chars,
            "keep\n```\n<!-- in code -->\n@code.md\n```\n".len() as u64
        );
        assert!(it.chars > it.loaded_chars);
    }

    #[test]
    fn oversized_and_binary_files() {
        let t = setup();
        let proj = t.home.join("app");
        write(&proj.join("CLAUDE.md"), "@bin.dat\n");
        fs::write(proj.join("bin.dat"), [0u8, 159, 146, 150]).unwrap();
        let big = vec![b'a'; (MAX_FILE_BYTES + 1) as usize];
        fs::write(proj.join("CLAUDE.local.md"), big).unwrap();
        let items = t.run(&proj, &t.env());
        assert_eq!(
            find(&items, "/bin.dat").note.as_deref(),
            Some("Not a text file: skipped")
        );
        let local = find(&items, "/CLAUDE.local.md");
        assert!(!local.counted);
        assert_eq!(
            local.note.as_deref(),
            Some("Over 4 MiB: Claude Code skips it")
        );
    }

    #[test]
    fn home_dot_claude_is_the_user_file_once() {
        let t = setup();
        write(&t.home.join(".claude/CLAUDE.md"), "user\n");
        write(&t.home.join(".claude/rules/r.md"), "r\n");
        let items = t.run(&t.home, &t.env());
        let kinds: Vec<Kind> = items.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, vec![Kind::User, Kind::Rule]);
    }

    #[test]
    fn parse_imports_rules() {
        let text = "a @one.md, b@mail.com `@code.md` ``x `@two` y`` @\"quoted.md\"\n\
                    ```md\n@fenced.md\n```\n@Design\\ Docs/api.md and @~/x.md @/abs/y.md @@at @#no\n\
                    ~~~\n@tilde-fence.md\n~~~\n@last.md";
        assert_eq!(
            parse_imports(text),
            vec![
                "one.md,",
                "Design Docs/api.md",
                "~/x.md",
                "/abs/y.md",
                "last.md"
            ]
        );
    }

    #[test]
    fn frontmatter_and_paths() {
        assert_eq!(
            split_frontmatter("---\na: 1\n---\nbody\n"),
            (Some("a: 1\n"), "body\n")
        );
        assert_eq!(split_frontmatter("no\n---\n"), (None, "no\n---\n"));
        assert_eq!(
            split_frontmatter("---\nunterminated\n"),
            (None, "---\nunterminated\n")
        );
        assert!(has_paths("paths:\n  - \"a/**\"\n"));
        assert!(has_paths("paths: a/**, b/**\n"));
        assert!(has_paths("other: x\npaths: [\"a\"]\n"));
        assert!(!has_paths("paths: []\n"));
        assert!(!has_paths("paths:\nname: x\n"));
        assert!(!has_paths("description: paths: no\n"));
    }

    #[test]
    fn memory_cap_counts() {
        assert_eq!(memory_cap("a\nb\n"), ("a\nb\n", false));
        let s: String = "l\n".repeat(201);
        let (loaded, capped) = memory_cap(&s);
        assert_eq!((loaded.len(), capped), (400, true));
        let exact: String = "l\n".repeat(200);
        assert_eq!(memory_cap(&exact), (exact.as_str(), false));
    }

    #[test]
    fn worktrees_share_the_main_repo_memory() {
        let t = setup();
        let main = t.root.join("repo");
        let wt = main.join(".claude/worktrees/w1");
        fs::create_dir_all(main.join(".git/worktrees/w1")).unwrap();
        fs::write(main.join(".git/worktrees/w1/commondir"), "../..\n").unwrap();
        write(
            &wt.join(".git"),
            &format!("gitdir: {}\n", main.join(".git/worktrees/w1").display()),
        );
        fs::create_dir_all(wt.join("src")).unwrap();
        assert_eq!(memory_project_root(&wt.join("src")), main);
        assert_eq!(memory_project_root(&main), main);
        let plain = t.root.join("plain/sub");
        fs::create_dir_all(&plain).unwrap();
        assert_eq!(memory_project_root(&plain), plain);
    }

    #[test]
    fn env_reads_memory_settings_and_mode() {
        let t = setup();
        let proj = t.home.join("app");
        fs::create_dir_all(proj.join(".claude")).unwrap();
        let env = env_for(&proj, &t.home);
        assert_eq!(env.mode, Mode::ClaudeOrAgents);
        assert_eq!(
            env.memory_dir.unwrap(),
            t.home
                .join(".claude/projects")
                .join(encode(&proj.to_string_lossy()))
                .join("memory")
        );
        write(
            &t.home.join(".claude/settings.json"),
            r#"{"autoMemoryDirectory":"~/mem","pluginConfigs":{"cc-plugin-agents-md@builtin":{"options":{"instructionFiles":"claude-md"}}}}"#,
        );
        let env = env_for(&proj, &t.home);
        assert_eq!(env.mode, Mode::ClaudeOnly);
        assert_eq!(env.memory_dir.unwrap(), t.home.join("mem"));
        write(
            &proj.join(".claude/settings.local.json"),
            r#"{"autoMemoryEnabled":false}"#,
        );
        assert!(env_for(&proj, &t.home).memory_dir.is_none());
    }

    #[test]
    fn read_listed_only_reads_listed_files() {
        let t = setup();
        let proj = t.home.join("app");
        write(
            &proj.join("CLAUDE.md"),
            "@~/.claude/.credentials.json\n@other.md\n",
        );
        write(&t.home.join(".claude/.credentials.json"), "{}");
        write(&proj.join("other.md"), "other\n");
        write(&proj.join("secret.md"), "no\n");
        let items = t.run(&proj, &t.env());
        let creds = t.home.join(".claude/.credentials.json");
        let p = |rel: &str| proj.join(rel).to_string_lossy().into_owned();
        assert_eq!(
            read_listed(&items, &p("other.md"), &creds).unwrap(),
            "other\n"
        );
        assert!(read_listed(&items, &p("secret.md"), &creds).is_err());
        assert!(read_listed(&items, &creds.to_string_lossy(), &creds).is_err());
    }

    #[test]
    fn item_json_shape() {
        let t = setup();
        let proj = t.home.join("app");
        write(&proj.join("CLAUDE.md"), "x\n");
        let items = t.run(&proj, &t.env());
        let v = serde_json::to_value(&items[0]).unwrap();
        for key in [
            "path",
            "kind",
            "parent",
            "depth",
            "bytes",
            "chars",
            "lines",
            "loadedBytes",
            "loadedChars",
            "loadedLines",
            "capped",
            "onDemand",
            "counted",
            "note",
            "editable",
        ] {
            assert!(v.get(key).is_some(), "missing {key}");
        }
        assert_eq!(v["kind"], "project");
    }
}
