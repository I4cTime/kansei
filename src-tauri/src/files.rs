//! Files inside the allowlist (CONTRACT.md "Files inside the allowlist").
//!
//! Allowed: `~/.claude/` (recursive), the exact file `~/.claude.json`, and the
//! app data dir `~/.local/share/kansei/`. `~/.claude/.credentials.json` is always
//! refused: it holds the OAuth tokens and must never reach the webview.
//!
//! Every path is first checked lexically (absolute, no `..`), then canonicalised
//! (nearest existing ancestor + the not-yet-existing tail) and checked again.
//! One exception: reads below `~/.claude/` may follow a symlink out of it,
//! because Omarchy links its skills from `/usr/share/omarchy` into
//! `~/.claude/skills`. Writes, mkdir and deletes never leave the allowlist.
//!
//! Project scope (CONTRACT.md "Project scope"): every pty cwd spawned this run
//! and every root returned by `project_root` is a project root. Below such a
//! root only `.claude/**`, `.mcp.json`, `CLAUDE.md`, `CLAUDE.local.md` and
//! `PROJECTS.md` (the workspace registry Kansei generates, CONTRACT.md
//! "Workspaces") are allowed, with the same `..` and symlink rules as `~/.claude`.
//! `.claude/worktrees/**` is not: those are whole checkouts, not configuration.
//! A link in that set may be read when it leads to another file of the root that
//! is neither hidden nor named like a secret (`project_files::link_target_ok`).
//! `workspace_scan` registers every workspace root, project and subproject.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::UNIX_EPOCH;

use serde::Serialize;

/// Refuse to hand the webview files bigger than this.
const MAX_READ: u64 = 32 * 1024 * 1024;

pub fn home_dir() -> Result<PathBuf, String> {
    dirs::home_dir().ok_or_else(|| "home directory not found".to_string())
}

/// `KANSEI_DATA_DIR` when it is a non-empty absolute path (anything else is
/// ignored and the normal data dir is used).
fn data_dir_override_from(var: Option<std::ffi::OsString>) -> Option<PathBuf> {
    var.filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
}

/// True when the data dir comes from `KANSEI_DATA_DIR`: a scratch or test
/// instance. Such an instance gets no default workspace root (see
/// `board::workspace_roots`), so it never writes into the real workspace.
pub fn data_dir_overridden() -> bool {
    data_dir_override_from(std::env::var_os("KANSEI_DATA_DIR")).is_some()
}

pub fn app_data_dir() -> Result<PathBuf, String> {
    // KANSEI_DATA_DIR lets a test instance keep its tabs and prefs apart from
    // the real ones without touching XDG_DATA_HOME (which would also move mise).
    if let Some(dir) = data_dir_override_from(std::env::var_os("KANSEI_DATA_DIR")) {
        return Ok(dir);
    }
    dirs::data_dir()
        .map(|d| d.join("kansei"))
        .ok_or_else(|| "data directory not found".to_string())
}

/// The app was called Tsukue until 2026-11-03. Its data dir (`<data>/tsukue`:
/// tabs, prefs, board cache, schedule, workspaces) and WebKit's per-identifier
/// dir (`<data>/studio.i4c.tsukue`) carry over to the Kansei names. Called once
/// from `run`, before anything reads the data dir; never from `app_data_dir`,
/// so tests and tools do not move real directories as a side effect.
pub fn migrate_legacy_dirs() {
    if let Some(base) = dirs::data_dir() {
        merge_legacy_dir(&base.join("tsukue"), &base.join("kansei"));
        merge_legacy_dir(
            &base.join("studio.i4c.tsukue"),
            &base.join("studio.i4c.kansei"),
        );
    }
}

/// Rename `old` to `new` when `new` does not exist yet. When both exist (an
/// instance under the old name kept running after Kansei first started and
/// wrote its tabs on exit), copy over each top-level file of `old` that is
/// newer than its namesake in `new`, logs excepted. Silent when `old` is
/// missing; a failed move or copy is reported on stderr and the app goes on
/// with whatever `new` holds.
fn merge_legacy_dir(old: &Path, new: &Path) {
    if !old.is_dir() {
        return;
    }
    if !new.exists() {
        if let Err(e) = fs::rename(old, new) {
            eprintln!(
                "kansei: could not move {} to {}: {e}",
                old.display(),
                new.display()
            );
        }
        return;
    }
    let Ok(entries) = fs::read_dir(old) else {
        return;
    };
    for entry in entries.flatten() {
        let from = entry.path();
        let name = entry.file_name();
        if !from.is_file() || name.to_string_lossy().contains(".log") {
            continue;
        }
        let to = new.join(&name);
        let newer = match (
            fs::metadata(&from).and_then(|m| m.modified()),
            fs::metadata(&to).and_then(|m| m.modified()),
        ) {
            (Ok(a), Ok(b)) => a > b,
            (Ok(_), Err(_)) => true,
            _ => false,
        };
        if newer && let Err(e) = fs::copy(&from, &to) {
            eprintln!(
                "kansei: could not copy {} to {}: {e}",
                from.display(),
                to.display()
            );
        }
    }
}

pub fn claude_dir() -> Result<PathBuf, String> {
    Ok(home_dir()?.join(".claude"))
}

pub fn claude_json() -> Result<PathBuf, String> {
    Ok(home_dir()?.join(".claude.json"))
}

/// Run blocking filesystem work off the async runtime.
pub async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("background task failed: {e}"))?
}

// ---------------------------------------------------------------------------
// Atomic write
// ---------------------------------------------------------------------------

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Write `bytes` to `path` via a temp file in the same directory + rename.
/// Creates parent directories. Keeps the permissions of an existing file;
/// `new_mode` (unix) applies when the file is new.
pub fn atomic_write(path: &Path, bytes: &[u8], new_mode: Option<u32>) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent"))?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    fs::create_dir_all(parent)?;

    let existing = fs::metadata(path).ok();
    if existing.as_ref().is_some_and(|m| m.is_dir()) {
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            "target is a directory",
        ));
    }

    let tmp = parent.join(format!(
        ".{}.kansei-{}-{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        TMP_COUNTER.fetch_add(1, Ordering::SeqCst)
    ));

    let result = (|| {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(meta) = &existing {
                f.set_permissions(meta.permissions())?;
            } else if let Some(mode) = new_mode {
                f.set_permissions(fs::Permissions::from_mode(mode))?;
            }
        }
        #[cfg(not(unix))]
        let _ = new_mode;
        f.write_all(bytes)?;
        f.flush()?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

// ---------------------------------------------------------------------------
// Allowlist
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    Read,
    Write,
}

// ---------------------------------------------------------------------------
// Project roots
// ---------------------------------------------------------------------------

/// Project roots seen this run (pty cwds and `project_root` results), stored
/// both as given (cleaned) and canonicalised.
static PROJECT_ROOTS: LazyLock<Mutex<HashSet<PathBuf>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/// Remember `dir` as a project root for the allowlist. Relative or `..` paths
/// are ignored.
pub fn register_project_root(dir: &Path) {
    let Some(clean) = dir.to_str().and_then(|s| lexical(s, Path::new("/")).ok()) else {
        return;
    };
    let canonical = clean.canonicalize().ok();
    let mut set = PROJECT_ROOTS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(c) = canonical {
        set.insert(c);
    }
    set.insert(clean);
}

/// `dir` was registered as a project root (as given or canonicalised).
pub fn is_project_root(dir: &Path) -> bool {
    let set = PROJECT_ROOTS.lock().unwrap_or_else(|p| p.into_inner());
    set.contains(dir) || dir.canonicalize().is_ok_and(|c| set.contains(&c))
}

fn project_roots() -> Vec<PathBuf> {
    PROJECT_ROOTS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .cloned()
        .collect()
}

/// Below a project's root, where Claude Code keeps the project's worktrees.
pub const WORKTREES: &str = ".claude/worktrees";

/// The part of a project below its root that Kansei may touch. Worktrees are
/// whole checkouts, not configuration: `project_files.rs` has their rule.
fn project_rel_ok(rel: &Path) -> bool {
    if rel.starts_with(WORKTREES) {
        return false;
    }
    let mut parts = rel.components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(first)), None) => {
            first == ".mcp.json"
                || first == "CLAUDE.md"
                || first == "PROJECTS.md"
                || first == "CLAUDE.local.md"
                || first == ".claude"
        }
        (Some(Component::Normal(first)), Some(_)) => first == ".claude",
        _ => false,
    }
}

/// The allowlist roots, as given (lexical) and canonicalised.
pub struct Roots {
    claude_dir: PathBuf,
    claude_json: PathBuf,
    app_data: PathBuf,
    credentials: PathBuf,
    c_claude_dir: PathBuf,
    c_claude_json: PathBuf,
    c_app_data: PathBuf,
    c_credentials: PathBuf,
    /// Project roots as (given, canonical) pairs; all absolute, no `..`.
    projects: Vec<(PathBuf, PathBuf)>,
}

impl Roots {
    pub fn new(home: &Path, app_data: &Path) -> io::Result<Self> {
        let claude_dir = home.join(".claude");
        let claude_json = home.join(".claude.json");
        let credentials = claude_dir.join(".credentials.json");
        Ok(Self {
            c_claude_dir: canonical_nearest(&claude_dir)?,
            c_claude_json: canonical_nearest(&claude_json)?,
            c_app_data: canonical_nearest(app_data)?,
            c_credentials: canonical_nearest(&credentials)?,
            claude_dir,
            claude_json,
            app_data: app_data.to_path_buf(),
            credentials,
            projects: Vec::new(),
        })
    }

    /// Add project roots (see `register_project_root`).
    pub fn with_projects(mut self, roots: impl IntoIterator<Item = PathBuf>) -> Self {
        for root in roots {
            let canonical = canonical_nearest(&root).unwrap_or_else(|_| root.clone());
            self.projects.push((root, canonical));
        }
        self
    }

    pub fn current() -> Result<Self, String> {
        Ok(Self::new(&home_dir()?, &app_data_dir()?)
            .map_err(|e| format!("could not resolve allowed roots: {e}"))?
            .with_projects(project_roots()))
    }

    /// `p` is in a project's allowed set, judged against the given root paths.
    fn project_lexical_ok(&self, p: &Path) -> bool {
        self.projects
            .iter()
            .any(|(root, _)| p.strip_prefix(root).is_ok_and(project_rel_ok))
    }

    /// `p` is in a project's allowed set, judged against the canonical roots.
    fn project_canonical_ok(&self, p: &Path) -> bool {
        self.projects
            .iter()
            .any(|(_, root)| p.strip_prefix(root).is_ok_and(project_rel_ok))
    }

    /// Lexically one of the fixed roots (`~/.claude`, `~/.claude.json`, app data).
    /// These keep their own rules even when home is also a project root.
    fn fixed_lexical(&self, p: &Path) -> bool {
        p.starts_with(&self.claude_dir) || p == self.claude_json || p.starts_with(&self.app_data)
    }

    /// Project rule for a path reached through a project root: the resolved
    /// `target` must stay inside the canonical form of a root that `lexical`
    /// matched. Writes must land in its allowed set; reads may also land on any
    /// file there that is neither hidden nor named like a secret.
    fn project_target_ok(&self, lexical: &Path, target: &Path, access: Access) -> bool {
        self.projects.iter().any(|(root, c_root)| {
            lexical.strip_prefix(root).is_ok_and(project_rel_ok)
                && match access {
                    Access::Read => target.strip_prefix(c_root).is_ok_and(|rel| {
                        project_rel_ok(rel) || crate::project_files::link_target_ok(rel)
                    }),
                    Access::Write => target.strip_prefix(c_root).is_ok_and(project_rel_ok),
                }
        })
    }

    fn lexical_ok(&self, p: &Path) -> bool {
        p != self.credentials && (self.fixed_lexical(p) || self.project_lexical_ok(p))
    }

    fn canonical_ok(&self, p: &Path) -> bool {
        p != self.c_credentials
            && (p.starts_with(&self.c_claude_dir)
                || p == self.c_claude_json
                || p.starts_with(&self.c_app_data)
                || self.project_canonical_ok(p))
    }

    pub fn is_claude_json(&self, canonical: &Path) -> bool {
        canonical == self.c_claude_json
    }

    /// Check `path` and return (lexical, canonical).
    pub fn resolve(
        &self,
        home: &Path,
        path: &str,
        access: Access,
    ) -> Result<(PathBuf, PathBuf), String> {
        let denied = || format!("path not allowed: {path}");
        let lexical = lexical(path, home).map_err(|_| denied())?;
        if !self.lexical_ok(&lexical) {
            return Err(denied());
        }
        let canonical =
            canonical_nearest(&lexical).map_err(|e| format!("cannot resolve {path}: {e}"))?;
        if canonical == self.c_credentials {
            return Err(denied());
        }
        let ok = if self.fixed_lexical(&lexical) {
            // ~/.claude reads may follow symlinks out (Omarchy skills).
            self.canonical_ok(&canonical)
                || (access == Access::Read && lexical.starts_with(&self.claude_dir))
        } else {
            self.project_target_ok(&lexical, &canonical, access)
        };
        if ok {
            Ok((lexical, canonical))
        } else {
            Err(denied())
        }
    }
}

impl Roots {
    /// Like `resolve` for Write, but the final component is not followed, so a
    /// symlink inside the allowlist can be removed even if it points outside.
    pub fn resolve_no_follow(&self, home: &Path, path: &str) -> Result<PathBuf, String> {
        let denied = || format!("path not allowed: {path}");
        let lexical = lexical(path, home).map_err(|_| denied())?;
        if !self.lexical_ok(&lexical) {
            return Err(denied());
        }
        let (Some(parent), Some(name)) = (lexical.parent(), lexical.file_name()) else {
            return Err(denied());
        };
        let target = canonical_nearest(parent)
            .map_err(|e| format!("cannot resolve {path}: {e}"))?
            .join(name);
        let ok = if self.fixed_lexical(&lexical) {
            self.canonical_ok(&target)
        } else {
            // The link itself must live inside the same project root.
            self.project_target_ok(&lexical, &target, Access::Write)
        };
        if ok && target != self.c_credentials {
            Ok(target)
        } else {
            Err(denied())
        }
    }
}

/// Expand a leading `~`, require an absolute path, drop `.`, refuse `..`.
fn lexical(path: &str, home: &Path) -> Result<PathBuf, ()> {
    if path.is_empty() || path.contains('\0') {
        return Err(());
    }
    let expanded = if path == "~" {
        home.to_path_buf()
    } else if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    };
    if !expanded.is_absolute() {
        return Err(());
    }
    let mut out = PathBuf::new();
    for c in expanded.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => return Err(()),
            other => out.push(other.as_os_str()),
        }
    }
    Ok(out)
}

/// Canonicalise the nearest existing ancestor and re-append the missing tail.
pub fn canonical_nearest(p: &Path) -> io::Result<PathBuf> {
    let mut existing = p;
    let mut tail = Vec::new();
    loop {
        match existing.canonicalize() {
            Ok(mut c) => {
                for part in tail.iter().rev() {
                    c.push(part);
                }
                return Ok(c);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let (Some(name), Some(parent)) = (existing.file_name(), existing.parent()) else {
                    return Err(e);
                };
                tail.push(name.to_os_string());
                existing = parent;
            }
            Err(e) => return Err(e),
        }
    }
}

fn check(path: &str, access: Access) -> Result<(Roots, PathBuf, PathBuf), String> {
    let home = home_dir()?;
    let roots = Roots::current()?;
    let (lex, canon) = roots.resolve(&home, path, access)?;
    Ok((roots, lex, canon))
}

/// Allowlist check for other modules: returns (lexical, canonical).
pub fn allowed(path: &str, access: Access) -> Result<(PathBuf, PathBuf), String> {
    check(path, access).map(|(_, lex, canon)| (lex, canon))
}

// ---------------------------------------------------------------------------
// project_root
// ---------------------------------------------------------------------------

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectExists {
    agents: bool,
    skills: bool,
    rules: bool,
    settings: bool,
    settings_local: bool,
    mcp_json: bool,
    claude_md: bool,
    claude_local_md: bool,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    root: String,
    exists: ProjectExists,
}

/// True when `dir` looks like a project root. `home/.claude` is the user
/// config dir, so it does not mark home as a project on its own.
fn is_project_dir(dir: &Path, home: Option<&Path>) -> bool {
    let claude_marker = home != Some(dir) && dir.join(".claude").is_dir();
    claude_marker
        || dir.join(".mcp.json").exists()
        || dir.join("CLAUDE.md").exists()
        || dir.join(".git").exists()
}

/// Walk up from `cwd` (canonicalised) to the nearest project dir; fall back to cwd.
pub fn find_project_root(cwd: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    let bad = || format!("cwd does not exist or is not a directory: {cwd}");
    let start = Path::new(cwd);
    if !start.is_absolute() || !start.is_dir() {
        return Err(bad());
    }
    let start = start.canonicalize().map_err(|_| bad())?;
    let home = home.and_then(|h| h.canonicalize().ok());
    let found = start
        .ancestors()
        .find(|d| is_project_dir(d, home.as_deref()))
        .unwrap_or(&start)
        .to_path_buf();
    Ok(found)
}

pub fn project_info(root: &Path) -> ProjectInfo {
    let c = root.join(".claude");
    ProjectInfo {
        root: s(root),
        exists: ProjectExists {
            agents: c.join("agents").is_dir(),
            skills: c.join("skills").is_dir(),
            rules: c.join("rules").is_dir(),
            settings: c.join("settings.json").is_file(),
            settings_local: c.join("settings.local.json").is_file(),
            mcp_json: root.join(".mcp.json").is_file(),
            claude_md: root.join("CLAUDE.md").is_file(),
            claude_local_md: root.join("CLAUDE.local.md").is_file(),
        },
    }
}

#[tauri::command]
pub async fn project_root(cwd: String) -> Result<ProjectInfo, String> {
    blocking(move || {
        let home = home_dir().ok();
        let root = find_project_root(&cwd, home.as_deref())?;
        register_project_root(&root);
        Ok(project_info(&root))
    })
    .await
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Paths {
    home: String,
    claude_dir: String,
    claude_json: String,
    settings: String,
    settings_local: String,
    agents_dir: String,
    skills_dir: String,
    workflows_dir: String,
    projects_dir: String,
    app_data: String,
    /// `app_data` comes from `KANSEI_DATA_DIR` (no default workspace root).
    app_data_override: bool,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
    modified_ms: u64,
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[tauri::command]
pub async fn claude_paths() -> Result<Paths, String> {
    blocking(|| {
        let home = home_dir()?;
        let claude = home.join(".claude");
        let app_data = app_data_dir()?;
        // Best effort: a data dir that cannot be created fails each write with its own message.
        let _ = fs::create_dir_all(&app_data);
        Ok(Paths {
            home: s(&home),
            claude_json: s(&home.join(".claude.json")),
            settings: s(&claude.join("settings.json")),
            settings_local: s(&claude.join("settings.local.json")),
            agents_dir: s(&claude.join("agents")),
            skills_dir: s(&claude.join("skills")),
            workflows_dir: s(&claude.join("workflows")),
            projects_dir: s(&claude.join("projects")),
            claude_dir: s(&claude),
            app_data: s(&app_data),
            app_data_override: data_dir_overridden(),
        })
    })
    .await
}

pub fn read_text(path: &str) -> Result<String, String> {
    let (_, lex, _) = check(path, Access::Read)?;
    let meta = fs::metadata(&lex).map_err(|e| format!("cannot read {path}: {e}"))?;
    if meta.is_dir() {
        return Err(format!("is a directory: {path}"));
    }
    if meta.len() > MAX_READ {
        return Err(format!("file too large ({} bytes): {path}", meta.len()));
    }
    let bytes = fs::read(&lex).map_err(|e| format!("cannot read {path}: {e}"))?;
    String::from_utf8(bytes).map_err(|_| format!("not valid UTF-8: {path}"))
}

pub fn write_text(path: &str, content: &str) -> Result<(), String> {
    let (roots, _, canon) = check(path, Access::Write)?;
    let write = || {
        atomic_write(&canon, content.as_bytes(), None)
            .map_err(|e| format!("cannot write {path}: {e}"))
    };
    if roots.is_claude_json(&canon) {
        crate::mcp::with_claude_json_lock(|| {
            crate::mcp::backup_once(&canon, &crate::mcp::BACKUP_DONE)?;
            write()
        })
    } else {
        write()
    }
}

pub fn delete(path: &str) -> Result<(), String> {
    let home = home_dir()?;
    let roots = Roots::current()?;
    let target = roots.resolve_no_follow(&home, path)?;
    if target == roots.c_claude_json {
        return Err("refusing to delete ~/.claude.json".into());
    }
    let meta = fs::symlink_metadata(&target).map_err(|e| format!("cannot delete {path}: {e}"))?;
    if meta.is_dir() {
        return Err(format!("not a file: {path}"));
    }
    fs::remove_file(&target).map_err(|e| format!("cannot delete {path}: {e}"))
}

pub fn list(path: &str) -> Result<Vec<Entry>, String> {
    let (_, lex, _) = check(path, Access::Read)?;
    let rd = fs::read_dir(&lex).map_err(|e| format!("cannot list {path}: {e}"))?;
    let mut out = Vec::new();
    for item in rd.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        // Follow symlinks for type/size; fall back to the link itself if dangling.
        let meta = match fs::metadata(item.path()) {
            Ok(m) => m,
            Err(_) => match item.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            },
        };
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        out.push(Entry {
            path: s(&lex.join(&name)),
            name,
            is_dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified_ms,
        });
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(out)
}

pub fn exists(path: &str) -> Result<bool, String> {
    let (_, lex, _) = check(path, Access::Read)?;
    Ok(lex.exists())
}

pub fn mkdir(path: &str) -> Result<(), String> {
    let (_, _, canon) = check(path, Access::Write)?;
    fs::create_dir_all(&canon).map_err(|e| format!("cannot create {path}: {e}"))
}

// ---------------------------------------------------------------------------
// fs_link_check (CONTRACT.md "Terminal links")
// ---------------------------------------------------------------------------

/// How a `file://` link clicked in a terminal can open: in the editor sheet
/// (`mode` "edit", "view" or "project") or, with `mode` null, only in the file
/// manager.
#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LinkCheck {
    exists: bool,
    mode: Option<&'static str>,
    /// Why `mode` is null; for the dev driver, not shown to the user.
    reason: Option<&'static str>,
}

impl LinkCheck {
    fn no(exists: bool, reason: &'static str) -> Self {
        Self {
            exists,
            mode: None,
            reason: Some(reason),
        }
    }
}

/// Bytes sniffed to decide that a file is text.
const SNIFF: u64 = 8192;

/// No NUL byte and valid UTF-8 in the first `SNIFF` bytes (a character cut
/// at the end of the sample is fine).
fn looks_like_text(path: &Path) -> bool {
    use std::io::Read;
    let mut buf = Vec::new();
    let Ok(f) = fs::File::open(path) else {
        return false;
    };
    if f.take(SNIFF).read_to_end(&mut buf).is_err() {
        return false;
    }
    if buf.contains(&0) {
        return false;
    }
    match std::str::from_utf8(&buf) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    }
}

/// Decide how a file link opens. Existence is reported for any absolute path
/// (a stat, like `file_executable`); everything else only inside the read
/// allowlist. "edit" when the write allowlist passes too, except below
/// `~/.claude/plugins/` (Claude Code manages those; the MCPs panel shows them
/// read-only), "view" otherwise.
pub fn link_check_with(roots: &Roots, home: &Path, path: &str) -> LinkCheck {
    let p = Path::new(path);
    if path.contains('\0') || !p.is_absolute() {
        return LinkCheck::no(false, "not an absolute path");
    }
    if !p.exists() {
        return LinkCheck::no(false, "does not exist");
    }
    let Ok((lex, _)) = roots.resolve(home, path, Access::Read) else {
        return LinkCheck::no(true, "outside the files Kansei edits");
    };
    let Ok(meta) = fs::metadata(&lex) else {
        return LinkCheck::no(true, "cannot be read");
    };
    if !meta.is_file() {
        return LinkCheck::no(true, "not a regular file");
    }
    if meta.len() > MAX_READ {
        return LinkCheck::no(true, "too large");
    }
    if !looks_like_text(&lex) {
        return LinkCheck::no(true, "not a text file");
    }
    let managed = lex.starts_with(roots.claude_dir.join("plugins"));
    let writable = !managed && roots.resolve(home, path, Access::Write).is_ok();
    LinkCheck {
        exists: true,
        mode: Some(if writable { "edit" } else { "view" }),
        reason: None,
    }
}

/// [`link_check_with`], then for a file it leaves to the file manager the rule
/// for a project's files: "project" when `project_file_read` shows it to a tab
/// that runs in `cwd`.
fn link_check_in(roots: &Roots, home: &Path, path: &str, cwd: Option<&str>) -> LinkCheck {
    let check = link_check_with(roots, home, path);
    let Some(cwd) = cwd.filter(|_| check.exists && check.mode.is_none()) else {
        return check;
    };
    match crate::project_files::read(cwd, path) {
        Ok(_) => LinkCheck {
            exists: true,
            mode: Some("project"),
            reason: None,
        },
        Err(why) => LinkCheck::no(true, why),
    }
}

#[tauri::command]
pub async fn fs_link_check(path: String, cwd: Option<String>) -> Result<LinkCheck, String> {
    blocking(move || {
        let home = home_dir()?;
        let roots = Roots::current()?;
        Ok(link_check_in(&roots, &home, &path, cwd.as_deref()))
    })
    .await
}

#[tauri::command]
pub async fn fs_read_text(path: String) -> Result<String, String> {
    blocking(move || read_text(&path)).await
}

#[tauri::command]
pub async fn fs_write_text(path: String, content: String) -> Result<(), String> {
    blocking(move || write_text(&path, &content)).await
}

#[tauri::command]
pub async fn fs_delete(path: String) -> Result<(), String> {
    blocking(move || delete(&path)).await
}

#[tauri::command]
pub async fn fs_list(path: String) -> Result<Vec<Entry>, String> {
    blocking(move || list(&path)).await
}

#[tauri::command]
pub async fn fs_exists(path: String) -> Result<bool, String> {
    blocking(move || exists(&path)).await
}

#[tauri::command]
pub async fn fs_mkdir(path: String) -> Result<(), String> {
    blocking(move || mkdir(&path)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_override_needs_an_absolute_path() {
        let o = |v: &str| data_dir_override_from(Some(v.into()));
        assert_eq!(data_dir_override_from(None), None);
        assert_eq!(o(""), None);
        assert_eq!(o("relative/dir"), None);
        assert_eq!(o("/tmp/scratch"), Some(PathBuf::from("/tmp/scratch")));
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        home: PathBuf,
        roots: Roots,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap().join("home");
        fs::create_dir_all(home.join(".claude/skills")).unwrap();
        fs::create_dir_all(home.join(".ssh")).unwrap();
        fs::write(home.join(".ssh/id"), "secret").unwrap();
        fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();
        fs::write(home.join(".claude.json"), "{}").unwrap();
        let app_data = home.join(".local/share/kansei");
        let roots = Roots::new(&home, &app_data).unwrap();
        Fixture {
            _tmp: tmp,
            home,
            roots,
        }
    }

    fn r(f: &Fixture, p: &str, a: Access) -> Result<(PathBuf, PathBuf), String> {
        f.roots.resolve(&f.home, p, a)
    }

    #[test]
    fn allows_roots_and_children() {
        let f = fixture();
        let h = f.home.to_string_lossy().to_string();
        assert!(r(&f, &format!("{h}/.claude"), Access::Read).is_ok());
        assert!(r(&f, &format!("{h}/.claude/agents/new/x.md"), Access::Write).is_ok());
        assert!(
            r(
                &f,
                &format!("{h}/.claude/rules/frontend/react.md"),
                Access::Write
            )
            .is_ok()
        );
        assert!(r(&f, &format!("{h}/.claude.json"), Access::Write).is_ok());
        assert!(
            r(
                &f,
                &format!("{h}/.local/share/kansei/tabs.json"),
                Access::Write
            )
            .is_ok()
        );
        assert!(r(&f, "~/.claude/settings.json", Access::Read).is_ok());
    }

    #[test]
    fn refuses_outside_traversal_and_credentials() {
        let f = fixture();
        let h = f.home.to_string_lossy().to_string();
        for p in [
            format!("{h}/.ssh/id"),
            format!("{h}/.claude/../.ssh/id"),
            format!("{h}/.claude.json.bak"),
            format!("{h}/.claudex/y"),
            format!("{h}/.claude/.credentials.json"),
            format!("{h}/.local/share/other"),
            "relative/.claude/x".to_string(),
            String::new(),
        ] {
            let err = r(&f, &p, Access::Read).unwrap_err();
            assert!(err.starts_with("path not allowed"), "{p}: {err}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlink_out_of_claude_dir_is_read_only() {
        let f = fixture();
        let outside = f.home.join("outside-skill");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("SKILL.md"), "hi").unwrap();
        std::os::unix::fs::symlink(&outside, f.home.join(".claude/skills/linked")).unwrap();
        // A symlink pointing at the credentials file is refused even for reads.
        std::os::unix::fs::symlink(
            f.home.join(".claude/.credentials.json"),
            f.home.join(".claude/creds"),
        )
        .unwrap();

        let h = f.home.to_string_lossy().to_string();
        let p = format!("{h}/.claude/skills/linked/SKILL.md");
        assert!(r(&f, &p, Access::Read).is_ok());
        assert!(r(&f, &p, Access::Write).is_err());
        assert!(r(&f, &format!("{h}/.claude/creds"), Access::Read).is_err());
    }

    fn project_fixture() -> (Fixture, PathBuf, Roots) {
        let f = fixture();
        let proj = f.home.join("Develop/app");
        fs::create_dir_all(proj.join(".claude/agents")).unwrap();
        fs::create_dir_all(proj.join("src")).unwrap();
        fs::write(proj.join("src/main.rs"), "fn main() {}").unwrap();
        fs::write(proj.join(".env"), "SECRET=1").unwrap();
        let app_data = f.home.join(".local/share/kansei");
        let roots = Roots::new(&f.home, &app_data)
            .unwrap()
            .with_projects([proj.clone()]);
        (f, proj, roots)
    }

    #[test]
    fn project_root_allows_only_the_claude_set() {
        let (f, proj, roots) = project_fixture();
        let p = proj.to_string_lossy().to_string();
        for (rel, access) in [
            (".claude/agents/x.md", Access::Write),
            (".claude/skills/new/SKILL.md", Access::Write),
            (".claude/rules/frontend/react.md", Access::Write),
            (".claude/settings.json", Access::Write),
            (".claude/settings.local.json", Access::Read),
            (".claude", Access::Read),
            (".mcp.json", Access::Write),
            ("CLAUDE.md", Access::Write),
            ("CLAUDE.local.md", Access::Read),
        ] {
            let path = format!("{p}/{rel}");
            assert!(roots.resolve(&f.home, &path, access).is_ok(), "{rel}");
        }
        for rel in [
            "src/main.rs",
            ".env",
            "",
            ".claudex/y",
            "sub/.claude/x.md",
            "sub/CLAUDE.md",
            ".claude/../src/main.rs",
            "CLAUDE.md.bak",
        ] {
            let path = format!("{p}/{rel}");
            let err = roots.resolve(&f.home, &path, Access::Read).unwrap_err();
            assert!(err.starts_with("path not allowed"), "{rel}: {err}");
        }
        // Without the project root registered, nothing in it is allowed.
        let none = Roots::new(&f.home, &f.home.join(".local/share/kansei")).unwrap();
        assert!(
            none.resolve(&f.home, &format!("{p}/CLAUDE.md"), Access::Read)
                .is_err()
        );
        // Credentials stay refused even when home is a project root.
        let home_proj = Roots::new(&f.home, &f.home.join(".local/share/kansei"))
            .unwrap()
            .with_projects([f.home.clone()]);
        let h = f.home.to_string_lossy().to_string();
        assert!(
            home_proj
                .resolve(
                    &f.home,
                    &format!("{h}/.claude/.credentials.json"),
                    Access::Read
                )
                .is_err()
        );
        assert!(
            home_proj
                .resolve(&f.home, &format!("{h}/CLAUDE.md"), Access::Write)
                .is_ok()
        );
        assert!(
            home_proj
                .resolve(&f.home, &format!("{h}/.ssh/id"), Access::Read)
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn project_symlinks_must_stay_inside_the_root() {
        use std::os::unix::fs::symlink;
        let (f, proj, roots) = project_fixture();
        let h = f.home.to_string_lossy().to_string();
        let p = proj.to_string_lossy().to_string();

        // Outside targets: a file, a folder, ~/.claude.json, ~/.ssh, credentials.
        let outside = f.home.join("shared-agents");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("a.md"), "hi").unwrap();
        symlink(outside.join("a.md"), proj.join(".claude/agents/out.md")).unwrap();
        symlink(&outside, proj.join(".claude/linked")).unwrap();
        symlink(f.home.join(".claude.json"), proj.join(".mcp.json")).unwrap();
        symlink(f.home.join(".ssh/id"), proj.join("CLAUDE.md")).unwrap();
        symlink(
            f.home.join(".claude/.credentials.json"),
            proj.join(".claude/creds"),
        )
        .unwrap();
        for rel in [
            ".claude/agents/out.md",
            ".claude/linked",
            ".claude/linked/a.md",
            ".mcp.json",
            "CLAUDE.md",
            ".claude/creds",
        ] {
            let path = format!("{p}/{rel}");
            // fs_read_text, fs_list and fs_exists all go through resolve(Read).
            let err = roots.resolve(&f.home, &path, Access::Read).unwrap_err();
            assert!(err.starts_with("path not allowed"), "{rel}: {err}");
            assert!(
                roots.resolve(&f.home, &path, Access::Write).is_err(),
                "{rel}"
            );
        }
        // The links themselves live inside the root, so they can be deleted.
        for rel in [
            ".claude/agents/out.md",
            ".mcp.json",
            "CLAUDE.md",
            ".claude/linked",
        ] {
            let target = roots
                .resolve_no_follow(&f.home, &format!("{p}/{rel}"))
                .unwrap();
            assert_eq!(target, proj.join(rel));
        }

        // Inside targets are fine: reads anywhere in the root, writes only in the set.
        fs::create_dir_all(proj.join(".claude/shared")).unwrap();
        fs::write(proj.join(".claude/shared/b.md"), "b").unwrap();
        symlink(
            proj.join(".claude/shared/b.md"),
            proj.join(".claude/agents/in.md"),
        )
        .unwrap();
        symlink(proj.join("src/main.rs"), proj.join("CLAUDE.local.md")).unwrap();
        symlink(proj.join(".claude/shared"), proj.join(".claude/skills")).unwrap();
        for rel in [
            ".claude/agents/in.md",
            "CLAUDE.local.md",
            ".claude/skills",
            ".claude/skills/b.md",
        ] {
            assert!(
                roots
                    .resolve(&f.home, &format!("{p}/{rel}"), Access::Read)
                    .is_ok(),
                "{rel}"
            );
        }
        assert!(
            roots
                .resolve(&f.home, &format!("{p}/.claude/agents/in.md"), Access::Write)
                .is_ok()
        );
        assert!(
            roots
                .resolve(&f.home, &format!("{p}/CLAUDE.local.md"), Access::Write)
                .is_err()
        );

        // A link outside the root (but inside the allowlist) cannot be deleted
        // through a project path that leaves the root.
        symlink(f.home.join(".claude"), proj.join(".claude/up")).unwrap();
        assert!(
            roots
                .resolve_no_follow(&f.home, &format!("{p}/.claude/up/settings.json"))
                .is_err()
        );
        // ~/.claude itself is untouched by the project rules.
        assert!(
            roots
                .resolve(
                    &f.home,
                    &format!("{h}/.claude/settings.json"),
                    Access::Write
                )
                .is_ok()
        );
    }

    #[cfg(unix)]
    #[test]
    fn home_as_root_keeps_claude_dir_rules() {
        use std::os::unix::fs::symlink;
        let f = fixture();
        let h = f.home.to_string_lossy().to_string();
        let roots = Roots::new(&f.home, &f.home.join(".local/share/kansei"))
            .unwrap()
            .with_projects([f.home.clone()]);
        // Omarchy-style skill linked in from outside home.
        let omarchy = f
            .home
            .parent()
            .unwrap()
            .join("usr-share-omarchy/skills/omarchy");
        fs::create_dir_all(&omarchy).unwrap();
        fs::write(omarchy.join("SKILL.md"), "skill").unwrap();
        symlink(&omarchy, f.home.join(".claude/skills/omarchy")).unwrap();
        for rel in [".claude/skills/omarchy", ".claude/skills/omarchy/SKILL.md"] {
            assert!(
                roots
                    .resolve(&f.home, &format!("{h}/{rel}"), Access::Read)
                    .is_ok(),
                "{rel}"
            );
        }
        assert!(
            roots
                .resolve(
                    &f.home,
                    &format!("{h}/.claude/skills/omarchy/SKILL.md"),
                    Access::Write
                )
                .is_err()
        );
        assert!(
            roots
                .resolve(
                    &f.home,
                    &format!("{h}/.claude/.credentials.json"),
                    Access::Read
                )
                .is_err()
        );
        assert!(
            roots
                .resolve(&f.home, &format!("{h}/.claude.json"), Access::Write)
                .is_ok()
        );
        // Home's own project files still use the strict rule.
        symlink(f.home.join("AGENTS.md"), f.home.join("CLAUDE.local.md")).unwrap();
        fs::write(f.home.join("AGENTS.md"), "# agents").unwrap();
        fs::write(f.home.join("CLAUDE.md"), "# home").unwrap();
        assert!(
            roots
                .resolve(&f.home, &format!("{h}/CLAUDE.md"), Access::Write)
                .is_ok()
        );
        assert!(
            roots
                .resolve(&f.home, &format!("{h}/CLAUDE.local.md"), Access::Read)
                .is_ok()
        );
        let outside = f.home.parent().unwrap().join("elsewhere.md");
        fs::write(&outside, "x").unwrap();
        fs::remove_file(f.home.join("CLAUDE.local.md")).unwrap();
        symlink(&outside, f.home.join("CLAUDE.local.md")).unwrap();
        assert!(
            roots
                .resolve(&f.home, &format!("{h}/CLAUDE.local.md"), Access::Read)
                .is_err()
        );
    }

    #[test]
    fn project_rel_rules() {
        for ok in [
            ".mcp.json",
            "CLAUDE.md",
            "PROJECTS.md",
            "CLAUDE.local.md",
            ".claude",
            ".claude/a/b.md",
        ] {
            assert!(project_rel_ok(Path::new(ok)), "{ok}");
        }
        for bad in [
            "",
            "src",
            ".mcp.json/x",
            "CLAUDE.md/x",
            "PROJECTS.md/x",
            "sub/PROJECTS.md",
            "FOCUS.md",
            "a/.claude",
            ".git/config",
        ] {
            assert!(!project_rel_ok(Path::new(bad)), "{bad}");
        }
    }

    #[test]
    fn finds_project_root_by_walking_up() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let home = base.join("home");
        let repo = home.join("Develop/repo");
        let deep = repo.join("src/deep");
        fs::create_dir_all(&deep).unwrap();
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::create_dir_all(repo.join(".git")).unwrap();
        let h = Some(home.as_path());

        assert_eq!(find_project_root(&s(&deep), h).unwrap(), repo);
        assert_eq!(find_project_root(&s(&repo), h).unwrap(), repo);

        // A CLAUDE.md nearer than .git wins.
        fs::write(repo.join("src/CLAUDE.md"), "# x").unwrap();
        assert_eq!(find_project_root(&s(&deep), h).unwrap(), repo.join("src"));

        // ~/.claude alone does not make home the project: fall back to cwd.
        let loose = home.join("notes/day");
        fs::create_dir_all(&loose).unwrap();
        assert_eq!(find_project_root(&s(&loose), h).unwrap(), loose);
        assert_eq!(find_project_root(&s(&home), h).unwrap(), home);
        // ...but ~/CLAUDE.md does.
        fs::write(home.join("CLAUDE.md"), "# home").unwrap();
        assert_eq!(find_project_root(&s(&loose), h).unwrap(), home);

        // .mcp.json and .claude/ mark a root too.
        let other = home.join("other/a");
        fs::create_dir_all(other.join(".claude")).unwrap();
        fs::create_dir_all(other.join("b")).unwrap();
        assert_eq!(find_project_root(&s(&other.join("b")), h).unwrap(), other);

        for bad in ["relative/dir", "/definitely/not/here/kansei"] {
            let err = find_project_root(bad, h).unwrap_err();
            assert!(err.starts_with("cwd does not exist"), "{err}");
        }
        let file = repo.join("file.txt");
        fs::write(&file, "x").unwrap();
        assert!(find_project_root(&s(&file), h).is_err());
    }

    #[test]
    fn project_info_reports_existing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::create_dir_all(root.join(".claude/agents")).unwrap();
        fs::create_dir_all(root.join(".claude/rules/frontend")).unwrap();
        fs::write(root.join(".claude/settings.json"), "{}").unwrap();
        fs::write(root.join(".mcp.json"), "{}").unwrap();
        fs::write(root.join("CLAUDE.md"), "# x").unwrap();
        let info = project_info(&root);
        assert_eq!(info.root, s(&root));
        assert_eq!(
            info.exists,
            ProjectExists {
                agents: true,
                skills: false,
                rules: true,
                settings: true,
                settings_local: false,
                mcp_json: true,
                claude_md: true,
                claude_local_md: false,
            }
        );
        let v = serde_json::to_value(&info).unwrap();
        assert_eq!(v["exists"]["rules"], true);
        assert_eq!(v["exists"]["settingsLocal"], false);
        assert_eq!(v["exists"]["mcpJson"], true);
        assert_eq!(v["exists"]["claudeLocalMd"], false);
    }

    #[test]
    fn register_ignores_relative_and_dotdot() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap().join("reg-test");
        fs::create_dir_all(&dir).unwrap();
        register_project_root(Path::new("relative/x"));
        register_project_root(Path::new(&format!("{}/../x", dir.display())));
        register_project_root(&dir);
        let roots = project_roots();
        assert!(roots.contains(&dir));
        assert!(
            !roots
                .iter()
                .any(|r| r.is_relative() || r.components().any(|c| c == Component::ParentDir))
        );
    }

    #[test]
    fn atomic_write_creates_parents_and_replaces() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a/b/c.txt");
        atomic_write(&p, b"one", None).unwrap();
        atomic_write(&p, b"two", None).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "two");
        let leftovers: Vec<_> = fs::read_dir(p.parent().unwrap())
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(leftovers.len(), 1, "temp file left behind");
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_keeps_mode() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("x.json");
        fs::write(&p, "{}").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        atomic_write(&p, b"{\"a\":1}", None).unwrap();
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let q = tmp.path().join("new.json");
        atomic_write(&q, b"{}", Some(0o600)).unwrap();
        assert_eq!(
            fs::metadata(&q).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    #[test]
    fn merge_legacy_dir_moves_then_merges_newer_files() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("tsukue");
        let new = dir.path().join("kansei");
        fs::create_dir(&old).unwrap();
        fs::write(old.join("tabs.json"), "v1").unwrap();
        fs::write(old.join("tsukue.log"), "log").unwrap();
        // No new dir yet: the whole dir is renamed.
        merge_legacy_dir(&old, &new);
        assert!(!old.exists());
        assert_eq!(fs::read_to_string(new.join("tabs.json")).unwrap(), "v1");
        // Both exist: only files newer than their namesake come over, logs never.
        fs::create_dir(&old).unwrap();
        fs::write(old.join("prefs.json"), "old-only").unwrap();
        fs::write(old.join("tsukue.log"), "log2").unwrap();
        fs::write(old.join("tabs.json"), "v2").unwrap();
        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
        fs::File::open(new.join("tabs.json"))
            .unwrap()
            .set_modified(past)
            .unwrap();
        fs::write(old.join("board.json"), "stale").unwrap();
        fs::File::open(old.join("board.json"))
            .unwrap()
            .set_modified(past)
            .unwrap();
        fs::write(new.join("board.json"), "fresh").unwrap();
        merge_legacy_dir(&old, &new);
        assert!(old.exists());
        assert_eq!(fs::read_to_string(new.join("tabs.json")).unwrap(), "v2");
        assert_eq!(
            fs::read_to_string(new.join("prefs.json")).unwrap(),
            "old-only"
        );
        assert_eq!(fs::read_to_string(new.join("board.json")).unwrap(), "fresh");
        assert_eq!(
            fs::read_to_string(new.join("tsukue.log")).unwrap(),
            "log",
            "logs are never merged"
        );
    }

    #[test]
    fn link_check_decides_editor_or_file_manager() {
        let (f, proj, roots) = project_fixture();
        let h = f.home.to_string_lossy().to_string();
        let p = proj.to_string_lossy().to_string();
        fs::write(f.home.join(".claude/CLAUDE.md"), "# notes\n").unwrap();
        fs::write(proj.join("CLAUDE.md"), "# project\n").unwrap();
        fs::write(f.home.join(".claude/blob.bin"), [0u8, 1, 2, 3]).unwrap();
        fs::write(f.home.join(".claude/latin1.txt"), [0x66u8, 0xe9, 0x65]).unwrap();
        fs::create_dir_all(f.home.join(".claude/plugins/x")).unwrap();
        fs::write(f.home.join(".claude/plugins/x/.mcp.json"), "{}").unwrap();
        let c = |path: String| link_check_with(&roots, &f.home, &path);

        let edit = c(format!("{h}/.claude/CLAUDE.md"));
        assert_eq!((edit.exists, edit.mode), (true, Some("edit")));
        assert_eq!(c(format!("{p}/CLAUDE.md")).mode, Some("edit"));
        assert_eq!(
            c(format!("{h}/.claude/plugins/x/.mcp.json")).mode,
            Some("view")
        );

        for (path, exists, reason) in [
            (
                format!("{p}/src/main.rs"),
                true,
                "outside the files Kansei edits",
            ),
            (
                format!("{h}/.ssh/id"),
                true,
                "outside the files Kansei edits",
            ),
            (
                format!("{h}/.claude/.credentials.json"),
                true,
                "outside the files Kansei edits",
            ),
            (format!("{h}/.claude/skills"), true, "not a regular file"),
            (format!("{h}/.claude/blob.bin"), true, "not a text file"),
            (format!("{h}/.claude/latin1.txt"), true, "not a text file"),
            (format!("{h}/.claude/missing.md"), false, "does not exist"),
            ("relative/x.md".to_string(), false, "not an absolute path"),
        ] {
            let got = c(path.clone());
            assert_eq!(got.mode, None, "{path}");
            assert_eq!(got.exists, exists, "{path}");
            assert_eq!(got.reason, Some(reason), "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn link_check_symlink_out_of_claude_dir_is_view_only() {
        let f = fixture();
        let outside = f.home.join("outside-skill");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("SKILL.md"), "hi").unwrap();
        std::os::unix::fs::symlink(&outside, f.home.join(".claude/skills/linked")).unwrap();
        let h = f.home.to_string_lossy().to_string();
        let got = link_check_with(
            &f.roots,
            &f.home,
            &format!("{h}/.claude/skills/linked/SKILL.md"),
        );
        assert_eq!(got.mode, Some("view"));
    }

    #[test]
    fn link_check_shows_a_project_file_read_only() {
        let (f, proj, roots) = project_fixture();
        register_project_root(&proj);
        fs::write(proj.join("CLAUDE.md"), "# x").unwrap();
        let p = s(&proj);
        let c = |path: &str, cwd: Option<&str>| link_check_in(&roots, &f.home, path, cwd);
        let main = format!("{p}/src/main.rs");
        assert_eq!(c(&main, Some(&p)).mode, Some("project"));
        // Without a folder, or from a tab in another one: the file manager.
        assert_eq!(c(&main, None).mode, None);
        assert_eq!(
            c(&main, Some(&s(&f.home.join(".claude")))),
            LinkCheck::no(true, "no project folder")
        );
        assert_eq!(
            c(&format!("{p}/.env"), Some(&p)),
            LinkCheck::no(true, "hidden")
        );
        // A worktree is a checkout, the rest of `.claude/` is configuration.
        // What is editable stays editable; a missing file stays missing.
        fs::create_dir_all(proj.join(".claude/worktrees/x")).unwrap();
        for (rel, mode) in [
            (".claude/worktrees/x/a.rs", Some("project")),
            (".claude/worktrees/x/CLAUDE.md", Some("project")),
            (".claude/worktrees/x/.env", None),
            (".claude/worktrees/x/secrets.yaml", None),
            (".claude/settings.json", Some("edit")),
            (".claude/agents/a.md", Some("edit")),
            ("CLAUDE.md", Some("edit")),
        ] {
            fs::write(proj.join(rel), "x").unwrap();
            assert_eq!(c(&format!("{p}/{rel}"), Some(&p)).mode, mode, "{rel}");
        }
        assert!(!c(&format!("{p}/nope.rs"), Some(&p)).exists);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_configuration_does_not_open_secrets() {
        use std::os::unix::fs::symlink;
        let (f, proj, roots) = project_fixture();
        for dir in [
            ".agents/skills/a",
            ".git",
            ".claude/skills",
            ".claude/worktrees/x",
            "docs",
            "pkg/.claude/worktrees/x",
        ] {
            fs::create_dir_all(proj.join(dir)).unwrap();
        }
        for file in [
            "AGENTS.md",
            "docs/claude.md",
            "server.key",
            ".git/config",
            ".agents/notes.md",
            ".agents/skills/a/SKILL.md",
            ".agents/skills/a/.env",
            ".claude/shared.md",
            ".claude/worktrees/x/a.md",
            "pkg/.claude/worktrees/x/.env",
        ] {
            fs::write(proj.join(file), "x").unwrap();
        }
        let ask = |at: &str, to: &str, below: &str, access| {
            let link = proj.join(at);
            symlink(proj.join(to), &link).unwrap();
            let got = roots.resolve(&f.home, &s(&link.join(below)), access);
            fs::remove_file(&link).unwrap();
            got.is_ok()
        };
        for (at, to, below, read) in [
            ("CLAUDE.md", "AGENTS.md", "", true),
            ("CLAUDE.md", "docs/claude.md", "", true),
            ("CLAUDE.md", "server.key", "", false),
            (".claude/agents/notes.md", "AGENTS.md", "", true),
            (".claude/agents/notes.md", ".env", "", false),
            (".claude/agents/notes.md", ".git/config", "", false),
            (".claude/agents/notes.md", ".agents/notes.md", "", false),
            (
                ".claude/agents/notes.md",
                ".claude/worktrees/x/a.md",
                "",
                false,
            ),
            (
                ".claude/agents/notes.md",
                "pkg/.claude/worktrees/x/.env",
                "",
                false,
            ),
            (".claude/up", "", "docs/claude.md", true),
            (".claude/up", "", ".env", false),
            (".claude/skills/a", ".agents/skills/a", "", true),
            (".claude/skills/a", ".agents/skills/a", "SKILL.md", true),
            (".claude/skills/a", ".agents/skills/a", ".env", false),
        ] {
            assert_eq!(ask(at, to, below, Access::Read), read, "{at} -> {to}");
            assert!(!ask(at, to, below, Access::Write), "write {at} -> {to}");
        }
        // Inside the configuration nothing changed.
        for access in [Access::Read, Access::Write] {
            assert!(ask("CLAUDE.md", ".claude/shared.md", "", access));
        }

        // The link is no way around the rule for a project's files either.
        register_project_root(&proj);
        symlink("../../.env", proj.join(".claude/agents/notes.md")).unwrap();
        let path = s(&proj.join(".claude/agents/notes.md"));
        assert_eq!(
            link_check_in(&roots, &f.home, &path, Some(&s(&proj))),
            LinkCheck::no(true, "hidden")
        );
    }

    #[cfg(unix)]
    #[test]
    fn worktrees_are_not_configuration() {
        use std::os::unix::fs::symlink;
        let (f, proj, roots) = project_fixture();
        let tree = proj.join(".claude/worktrees/x");
        fs::create_dir_all(tree.join(".claude")).unwrap();
        fs::write(tree.join("a.rs"), "old").unwrap();
        fs::write(tree.join("CLAUDE.md"), "old").unwrap();
        symlink(tree.join("a.rs"), proj.join(".claude/agents/link.md")).unwrap();
        symlink("worktrees", proj.join(".claude/trees")).unwrap();
        for rel in [
            ".claude/worktrees",
            ".claude/worktrees/x/a.rs",
            ".claude/worktrees/x/.claude/settings.json",
            ".claude/agents/link.md",
            ".claude/trees/x/a.rs",
        ] {
            for access in [Access::Read, Access::Write] {
                let path = s(&proj.join(rel));
                assert!(roots.resolve(&f.home, &path, access).is_err(), "{rel}");
            }
        }

        // The commands, which know the project as a terminal's folder.
        register_project_root(&proj);
        let path = s(&tree.join("a.rs"));
        let denied = format!("path not allowed: {path}");
        assert_eq!(write_text(&path, "new"), Err(denied.clone()));
        assert_eq!(read_text(&path), Err(denied));
        assert!(write_text(&s(&proj.join(".claude/agents/link.md")), "new").is_err());
        assert!(write_text(&s(&tree.join("new.rs")), "new").is_err());
        assert!(delete(&path).is_err());
        assert!(!tree.join("new.rs").exists());
        assert_eq!(fs::read_to_string(tree.join("a.rs")).unwrap(), "old");
        assert_eq!(
            write_text(&s(&proj.join(".claude/agents/a.md")), "new"),
            Ok(())
        );

        // A terminal in the worktree makes it a project with its own set.
        let roots = roots.with_projects([tree.clone()]);
        let ok = |rel: &str| {
            let path = s(&tree.join(rel));
            roots.resolve(&f.home, &path, Access::Write).is_ok()
        };
        assert!(ok("CLAUDE.md") && ok(".claude/settings.json"));
        assert!(!ok("a.rs"));
    }

    #[test]
    fn looks_like_text_allows_a_cut_character_at_the_end() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.md");
        let mut bytes = vec![b'a'; SNIFF as usize - 1];
        bytes.extend_from_slice("\u{e9}".as_bytes()); // 2 bytes: the sample ends mid-character
        fs::write(&path, &bytes).unwrap();
        assert!(looks_like_text(&path));
    }
}
