//! File watching (CONTRACT.md "File watching").
//!
//! One inotify watcher (notify 9, links not followed, no access events) on
//! the folders the panels read. Each event is classified by path into an
//! area (`user`, `mcp`, `sessions`, `memory`, `project`, `projects`), the
//! areas are rate limited per area by a trailing-edge coalescer, and the
//! front end gets `watch:changed { areas }`: area names only, never paths or
//! contents. The data dir is never watched and its paths are dropped first,
//! so nothing Kansei writes there can start a reload.
//!
//! Pure parts (tested): `classify`, `Coalescer`, `parse_dir`. `plan` reads
//! the filesystem (tested on temp trees). `Worker` owns the watcher on its
//! own thread; the commands talk to it over a channel.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use notify::event::{CreateKind, EventKind, ModifyKind, RemoveKind, RenameMode};
use notify::{Config as NotifyConfig, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::files::{app_data_dir, blocking, home_dir};

/// The event the front end listens to.
pub const EVENT: &str = "watch:changed";
/// Sent when the status changes (a failure at runtime, a resync clearing one).
pub const STATUS_EVENT: &str = "watch:status";

/// Most workspace roots `watch_configure` accepts.
const MAX_ROOTS: usize = 64;
/// Recursive folder count stops here (only the `watched` number is affected).
const COUNT_CAP: usize = 200_000;
/// Smallest gap between two recomputations of the watch set.
const RESYNC_GAP: Duration = Duration::from_millis(500);

// ---------------------------------------------------------------------------
// Areas
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Area {
    User,
    Mcp,
    Sessions,
    Memory,
    Project,
    Projects,
}

impl Area {
    pub const ALL: [Area; 6] = [
        Area::User,
        Area::Mcp,
        Area::Sessions,
        Area::Memory,
        Area::Project,
        Area::Projects,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Area::User => "user",
            Area::Mcp => "mcp",
            Area::Sessions => "sessions",
            Area::Memory => "memory",
            Area::Project => "project",
            Area::Projects => "projects",
        }
    }

    /// At most one report per window. `sessions` and `mcp` churn while a
    /// session is busy (transcript appends; every running claude rewrites
    /// `~/.claude.json`), so they get the long window.
    pub fn window(self) -> Duration {
        match self {
            Area::Sessions | Area::Mcp => Duration::from_secs(2),
            _ => Duration::from_millis(500),
        }
    }
}

pub type Areas = BTreeSet<Area>;

fn names(areas: &Areas) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = areas.iter().map(|a| a.name()).collect();
    v.sort_unstable();
    v
}

// ---------------------------------------------------------------------------
// Coalescer (pure; the caller passes the clock)
// ---------------------------------------------------------------------------

#[derive(Default, Clone, Copy)]
struct Slot {
    deadline: Option<Instant>,
    last: Option<Instant>,
}

/// Trailing edge per area: the first event of an idle area arms a deadline at
/// `event + window` (and never before `last report + window`); later events
/// before it are folded in; `due` reports the areas whose deadline passed.
#[derive(Default)]
pub struct Coalescer {
    slots: HashMap<Area, Slot>,
}

impl Coalescer {
    pub fn note(&mut self, area: Area, now: Instant) {
        let w = area.window();
        let slot = self.slots.entry(area).or_default();
        if slot.deadline.is_none() {
            let mut d = now + w;
            if let Some(last) = slot.last {
                d = d.max(last + w);
            }
            slot.deadline = Some(d);
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.slots.values().filter_map(|s| s.deadline).min()
    }

    /// Areas due at `now`, sorted; each is reported once and its slot rearmed by the next event.
    pub fn due(&mut self, now: Instant) -> Areas {
        let mut out = Areas::new();
        for (area, slot) in self.slots.iter_mut() {
            if slot.deadline.is_some_and(|d| d <= now) {
                slot.deadline = None;
                slot.last = Some(now);
                out.insert(*area);
            }
        }
        out
    }

    /// Forget pending reports (the watcher was switched off).
    pub fn clear(&mut self) {
        for slot in self.slots.values_mut() {
            slot.deadline = None;
        }
    }
}

// ---------------------------------------------------------------------------
// Configuration and classification (pure)
// ---------------------------------------------------------------------------

/// What to watch: home and the data dir from the `files.rs` helpers, the
/// selected project's root and the workspace roots from the front end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WatchConfig {
    pub home: PathBuf,
    pub data_dir: PathBuf,
    pub project: Option<PathBuf>,
    pub roots: Vec<PathBuf>,
}

/// The kind of change, reduced to what classification needs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    CreateDir,
    CreateFile,
    /// Created, kind unknown.
    Create,
    RemoveDir,
    RemoveFile,
    /// Removed, kind unknown.
    Remove,
    /// Either side of a rename, kind unknown (the old name of an entry moved
    /// out of the watched folder: nothing is left to look at).
    Rename,
    /// A rename whose new name is a folder.
    RenameDir,
    /// A rename whose new name is not a folder (an editor's atomic save).
    RenameFile,
    /// Data or metadata of an existing entry.
    Content,
}

impl Change {
    pub fn of(kind: &EventKind) -> Option<Change> {
        Some(match kind {
            EventKind::Create(CreateKind::Folder) => Change::CreateDir,
            EventKind::Create(CreateKind::File) => Change::CreateFile,
            EventKind::Create(_) => Change::Create,
            EventKind::Remove(RemoveKind::Folder) => Change::RemoveDir,
            EventKind::Remove(RemoveKind::File) => Change::RemoveFile,
            EventKind::Remove(_) => Change::Remove,
            EventKind::Modify(ModifyKind::Name(_)) => Change::Rename,
            EventKind::Modify(_) | EventKind::Any => Change::Content,
            EventKind::Access(_) | EventKind::Other => return None,
        })
    }

    /// The set of entries in a folder changed (not just one entry's bytes).
    fn structural(self) -> bool {
        self != Change::Content
    }

    /// Structural and possibly a folder (files are ignored by the workspace scan).
    fn maybe_dir(self) -> bool {
        !matches!(
            self,
            Change::Content | Change::CreateFile | Change::RemoveFile | Change::RenameFile
        )
    }

    /// The entry at the path went away or changed its name.
    fn gone(self) -> bool {
        matches!(
            self,
            Change::Remove
                | Change::RemoveDir
                | Change::RemoveFile
                | Change::Rename
                | Change::RenameDir
                | Change::RenameFile
        )
    }

    /// A rename told apart by what its new name is now (`None`: it is gone too).
    fn rename_of(new_name: Option<&Path>) -> Change {
        match new_name.map(fs::symlink_metadata) {
            Some(Ok(m)) if m.is_dir() => Change::RenameDir,
            Some(Ok(_)) => Change::RenameFile,
            _ => Change::Rename,
        }
    }
}

/// The current watches an event at `path` invalidates: a watched folder (or
/// an ancestor of one) was removed or renamed. inotify dropped (or moved) its
/// watch, so it must leave the watch set to be added again when it reappears.
pub fn dropped(current: &BTreeMap<PathBuf, bool>, change: Change, path: &Path) -> Vec<PathBuf> {
    if !change.gone() {
        return Vec::new();
    }
    current
        .keys()
        .filter(|p| p.starts_with(path))
        .cloned()
        .collect()
}

/// Folder names the workspace scan skips (CONTRACT.md "Workspaces").
fn scan_skips(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "node_modules" | "target" | "dist" | "build" | "out")
}

/// Entries of a root's direct subfolder that change what the scan makes of it.
const MARKERS: [&str; 7] = [
    ".git",
    ".claude",
    "CLAUDE.md",
    ".mcp.json",
    "pnpm-workspace.yaml",
    "apps",
    "packages",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// One non-recursive watch.
    Flat,
    /// Recursive, links not followed.
    Deep,
    /// The folder and each real subfolder (scan rules applied for roots), non-recursive.
    Shallow,
}

/// A folder the plan wants watched (it may not exist yet).
#[derive(Clone, Debug)]
struct Wanted {
    path: PathBuf,
    mode: Mode,
    areas: Areas,
    /// Shallow children follow the workspace scan's skip rules.
    scan_rules: bool,
}

fn set(areas: &[Area]) -> Areas {
    areas.iter().copied().collect()
}

/// A configuration with its derived paths.
#[derive(Clone, Debug)]
pub struct Ctx {
    cfg: WatchConfig,
    claude: PathBuf,
    claude_json: PathBuf,
    c_data: Option<PathBuf>,
    wanted: Vec<Wanted>,
}

impl Ctx {
    pub fn new(cfg: WatchConfig) -> Ctx {
        let claude = cfg.home.join(".claude");
        let claude_json = cfg.home.join(".claude.json");
        let c_data = fs::canonicalize(&cfg.data_dir).ok();
        let user = set(&[Area::User]);
        let mut wanted = vec![
            Wanted {
                path: cfg.home.clone(),
                mode: Mode::Flat,
                areas: set(&[Area::Mcp]),
                scan_rules: false,
            },
            Wanted {
                path: claude.clone(),
                mode: Mode::Flat,
                areas: set(&[Area::User, Area::Sessions]),
                scan_rules: false,
            },
        ];
        let mut push = |path: PathBuf, mode: Mode, areas: Areas, scan_rules: bool| {
            wanted.push(Wanted {
                path,
                mode,
                areas,
                scan_rules,
            })
        };
        for (name, mode) in [
            ("agents", Mode::Flat),
            ("workflows", Mode::Flat),
            ("plugins", Mode::Flat),
            ("rules", Mode::Deep),
            ("skills", Mode::Shallow),
        ] {
            push(claude.join(name), mode, user.clone(), false);
        }
        push(
            claude.join("sessions"),
            Mode::Flat,
            set(&[Area::Sessions]),
            false,
        );
        push(
            claude.join("projects"),
            Mode::Deep,
            set(&[Area::Sessions, Area::Memory]),
            false,
        );
        if let Some(p) = &cfg.project {
            let proj = set(&[Area::Project]);
            let dot = p.join(".claude");
            push(p.clone(), Mode::Flat, proj.clone(), false);
            push(dot.clone(), Mode::Flat, proj.clone(), false);
            push(dot.join("agents"), Mode::Flat, proj.clone(), false);
            push(dot.join("rules"), Mode::Deep, proj.clone(), false);
            push(dot.join("skills"), Mode::Shallow, proj, false);
        }
        for r in &cfg.roots {
            push(r.clone(), Mode::Shallow, set(&[Area::Projects]), true);
        }
        Ctx {
            cfg,
            claude,
            claude_json,
            c_data,
            wanted,
        }
    }

    fn in_data_dir(&self, p: &Path) -> bool {
        p.starts_with(&self.cfg.data_dir) || self.c_data.as_ref().is_some_and(|c| p.starts_with(c))
    }
}

/// What an event at `path` means: the areas it reports and whether the watch
/// set must be recomputed (a planned folder, or an ancestor of one, or a
/// shallow folder's child appeared, went or was renamed).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Classified {
    pub areas: Areas,
    pub resync: bool,
}

fn rel_parts(path: &Path, base: &Path) -> Option<Vec<String>> {
    let rel = path.strip_prefix(base).ok()?;
    Some(
        rel.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect(),
    )
}

pub fn classify(ctx: &Ctx, change: Change, path: &Path) -> Classified {
    let mut out = Classified::default();
    if ctx.in_data_dir(path) {
        return out;
    }
    if path == ctx.claude_json {
        out.areas.insert(Area::Mcp);
    }
    if let Some(parts) = rel_parts(path, &ctx.claude) {
        let p: Vec<&str> = parts.iter().map(String::as_str).collect();
        match p.as_slice() {
            [] => {}
            ["settings.json" | "settings.local.json" | "CLAUDE.md"] => {
                out.areas.insert(Area::User);
            }
            ["history.jsonl"] => {
                out.areas.insert(Area::Sessions);
            }
            ["agents" | "workflows" | "rules" | "skills", ..] => {
                out.areas.insert(Area::User);
            }
            ["plugins"]
            | [
                "plugins",
                "installed_plugins.json" | "known_marketplaces.json",
            ] => {
                out.areas.insert(Area::User);
            }
            ["sessions", ..] => {
                out.areas.insert(Area::Sessions);
            }
            ["projects"] => {
                out.areas.insert(Area::Sessions);
                out.areas.insert(Area::Memory);
            }
            // A project folder itself appearing, going or renamed takes its memory with it.
            ["projects", _] if change.structural() => {
                out.areas.insert(Area::Sessions);
                out.areas.insert(Area::Memory);
            }
            ["projects", _, "memory", ..] => {
                out.areas.insert(Area::Memory);
            }
            ["projects", ..] => {
                out.areas.insert(Area::Sessions);
            }
            _ => {}
        }
    }
    if let Some(root) = &ctx.cfg.project
        && let Some(parts) = rel_parts(path, root)
    {
        let p: Vec<&str> = parts.iter().map(String::as_str).collect();
        let hit = match p.as_slice() {
            [] => change.structural(),
            ["CLAUDE.md" | "CLAUDE.local.md" | ".mcp.json" | ".claude"] => true,
            [".claude", "settings.json" | "settings.local.json"] => true,
            [".claude", "agents" | "rules" | "skills", ..] => true,
            _ => false,
        };
        if hit {
            out.areas.insert(Area::Project);
        }
    }
    for root in &ctx.cfg.roots {
        let Some(parts) = rel_parts(path, root) else {
            continue;
        };
        let p: Vec<&str> = parts.iter().map(String::as_str).collect();
        let hit = match p.as_slice() {
            [] => change.structural(),
            [name] => !scan_skips(name) && !name.ends_with(".md") && change.maybe_dir(),
            [dir, name] => {
                !scan_skips(dir)
                    && change.structural()
                    && (MARKERS.contains(name) || (!name.starts_with('.') && change.maybe_dir()))
            }
            _ => false,
        };
        if hit {
            out.areas.insert(Area::Projects);
        }
    }
    // A planned folder (or an ancestor of one) appeared, went or was renamed,
    // or a shallow folder gained or lost a child folder: recompute the plan
    // and report the folder's areas.
    if change.maybe_dir() {
        for w in &ctx.wanted {
            if w.path.starts_with(path) && w.path != ctx.cfg.home {
                out.resync = true;
                out.areas.extend(w.areas.iter().copied());
            } else if w.mode == Mode::Shallow && path.parent() == Some(w.path.as_path()) {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default();
                let skipped = if w.scan_rules {
                    scan_skips(&name) || name.ends_with(".md")
                } else {
                    name.starts_with('.')
                };
                if !skipped {
                    out.resync = true;
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Plan (reads the filesystem)
// ---------------------------------------------------------------------------

/// One inotify watch Kansei asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannedWatch {
    pub path: PathBuf,
    pub recursive: bool,
    pub areas: Areas,
}

fn is_dir(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_dir())
}

fn nearest_existing(p: &Path) -> Option<PathBuf> {
    p.ancestors()
        .skip(1)
        .find(|a| is_dir(a))
        .map(Path::to_path_buf)
}

/// Every watch the configuration asks for, deduplicated by path (a recursive
/// watch wins), without anything in the data dir. Missing folders are replaced
/// by their nearest existing ancestor (non-recursive).
pub fn plan(ctx: &Ctx) -> Vec<PlannedWatch> {
    let mut out: BTreeMap<PathBuf, (bool, Areas)> = BTreeMap::new();
    let mut add = |path: PathBuf, recursive: bool, areas: &Areas| {
        // By spelling and by what the path resolves to (a link into the data dir).
        if ctx.in_data_dir(&path) || fs::canonicalize(&path).is_ok_and(|c| ctx.in_data_dir(&c)) {
            return;
        }
        let e = out.entry(path).or_insert((false, Areas::new()));
        e.0 |= recursive;
        e.1.extend(areas.iter().copied());
    };
    for w in &ctx.wanted {
        if !is_dir(&w.path) {
            if let Some(a) = nearest_existing(&w.path) {
                add(a, false, &w.areas);
            }
            continue;
        }
        match w.mode {
            Mode::Flat => add(w.path.clone(), false, &w.areas),
            Mode::Deep => add(w.path.clone(), true, &w.areas),
            Mode::Shallow => {
                add(w.path.clone(), false, &w.areas);
                let Ok(rd) = fs::read_dir(&w.path) else {
                    continue;
                };
                let mut kids: Vec<PathBuf> = rd
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .filter(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if w.scan_rules {
                            !scan_skips(&name)
                        } else {
                            !name.starts_with('.')
                        }
                    })
                    .map(|e| e.path())
                    .collect();
                kids.sort();
                for k in kids {
                    add(k, false, &w.areas);
                }
            }
        }
    }
    out.into_iter()
        .map(|(path, (recursive, areas))| PlannedWatch {
            path,
            recursive,
            areas,
        })
        .collect()
}

/// Real folders at and below `dir` (links not followed), capped.
fn count_dirs(dir: &Path) -> usize {
    let mut n = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        n += 1;
        if n >= COUNT_CAP {
            break;
        }
        if let Ok(rd) = fs::read_dir(&d) {
            for e in rd.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    stack.push(e.path());
                }
            }
        }
    }
    n
}

// ---------------------------------------------------------------------------
// Status
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub path: String,
    pub reason: String,
    pub areas: Vec<&'static str>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WatchStatus {
    pub running: bool,
    pub watched: usize,
    pub failures: Vec<Failure>,
}

fn reason_of(e: &notify::Error) -> String {
    match &e.kind {
        notify::ErrorKind::MaxFilesWatch => {
            "inotify watch limit reached (fs.inotify.max_user_watches)".into()
        }
        notify::ErrorKind::Io(io) if io.raw_os_error() == Some(libc::EMFILE) => {
            "too many inotify instances (fs.inotify.max_user_instances)".into()
        }
        notify::ErrorKind::Io(io) => io.to_string(),
        notify::ErrorKind::PathNotFound => "folder not found".into(),
        notify::ErrorKind::Generic(s) => s.clone(),
        notify::ErrorKind::WatchStartFailed => "the watcher thread did not start".into(),
        other => format!("{other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Worker thread
// ---------------------------------------------------------------------------

enum Msg {
    Fs(notify::Result<notify::Event>),
    Configure(Option<WatchConfig>, Sender<WatchStatus>),
}

/// What the worker reports.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// Areas changed (sorted names): `watch:changed`.
    Changed(Vec<&'static str>),
    /// The status changed (a failure appeared or cleared, the count moved): `watch:status`.
    Status(WatchStatus),
}

/// How long the old name of a rename waits for its new name.
const RENAME_PAIR: Duration = Duration::from_millis(100);

struct Engine<E: Fn(Out)> {
    tx: Sender<Msg>,
    emit: E,
    watcher: Option<RecommendedWatcher>,
    ctx: Option<Ctx>,
    /// Current watches: path -> recursive.
    current: BTreeMap<PathBuf, bool>,
    /// The last plan (path -> areas), to give runtime failures their areas.
    planned: Vec<PlannedWatch>,
    /// Failures by plan path; retried at the next resync.
    failures: BTreeMap<PathBuf, Failure>,
    watched: usize,
    coalescer: Coalescer,
    resync_at: Option<Instant>,
    last_resync: Option<Instant>,
    /// Old names of renames waiting for their new name: (tracker, path, deadline).
    renames: Vec<(usize, PathBuf, Instant)>,
    /// The last status sent as `Out::Status`.
    published: Option<WatchStatus>,
    status: Arc<Mutex<WatchStatus>>,
}

impl<E: Fn(Out)> Engine<E> {
    fn new(tx: Sender<Msg>, emit: E, status: Arc<Mutex<WatchStatus>>) -> Self {
        Engine {
            tx,
            emit,
            watcher: None,
            ctx: None,
            current: BTreeMap::new(),
            planned: Vec::new(),
            failures: BTreeMap::new(),
            watched: 0,
            coalescer: Coalescer::default(),
            resync_at: None,
            last_resync: None,
            renames: Vec::new(),
            published: None,
            status,
        }
    }

    /// Store the status for `watch_status` and send it when it changed.
    fn publish(&mut self) -> WatchStatus {
        let s = WatchStatus {
            running: self.watcher.is_some() && self.ctx.is_some(),
            watched: self.watched,
            failures: self.failures.values().cloned().collect(),
        };
        *self.status.lock().unwrap_or_else(|p| p.into_inner()) = s.clone();
        if self.published.as_ref() != Some(&s) {
            self.published = Some(s.clone());
            (self.emit)(Out::Status(s.clone()));
        }
        s
    }

    fn configure(&mut self, cfg: Option<WatchConfig>) {
        let Some(cfg) = cfg else {
            self.watcher = None;
            self.ctx = None;
            self.current.clear();
            self.planned.clear();
            self.failures.clear();
            self.watched = 0;
            self.coalescer.clear();
            self.resync_at = None;
            self.renames.clear();
            return;
        };
        let home = cfg.home.clone();
        self.ctx = Some(Ctx::new(cfg));
        if self.watcher.is_none() {
            let tx = self.tx.clone();
            let handler = move |res: notify::Result<notify::Event>| {
                let _ = tx.send(Msg::Fs(res));
            };
            let config = NotifyConfig::default()
                .with_follow_symlinks(false)
                .with_event_kinds(EventKindMask::CORE);
            match RecommendedWatcher::new(handler, config) {
                Ok(w) => self.watcher = Some(w),
                Err(e) => {
                    self.failures.clear();
                    self.failures.insert(
                        home.clone(),
                        Failure {
                            path: home.to_string_lossy().into_owned(),
                            reason: format!("could not start the watcher: {}", reason_of(&e)),
                            areas: Area::ALL.iter().map(|a| a.name()).collect(),
                        },
                    );
                    crate::watchdog::note(&format!("watch: could not start: {e}"));
                    return;
                }
            }
        }
        // A new configuration retries everything that failed.
        let failed: Vec<PathBuf> = self.failures.keys().cloned().collect();
        if let Some(w) = self.watcher.as_mut() {
            for p in &failed {
                if self.current.remove(p).is_some() {
                    let _ = w.unwatch(p);
                }
            }
        }
        self.failures.clear();
        self.resync(false);
    }

    /// Recompute the plan and apply the difference. With `report_new`, a
    /// watch added for a folder that just (re)appeared reports its areas, so
    /// a file written into it before the watch existed is not missed.
    fn resync(&mut self, report_new: bool) {
        self.resync_at = None;
        let now = Instant::now();
        self.last_resync = Some(now);
        let (Some(ctx), Some(watcher)) = (self.ctx.as_ref(), self.watcher.as_mut()) else {
            return;
        };
        let planned = plan(ctx);
        let want: BTreeMap<PathBuf, bool> = planned
            .iter()
            .map(|w| (w.path.clone(), w.recursive))
            .collect();
        let gone: Vec<PathBuf> = self
            .current
            .iter()
            .filter(|(p, r)| want.get(*p) != Some(*r))
            .map(|(p, _)| p.clone())
            .collect();
        for p in gone {
            // A removed folder already lost its watch; that error means nothing.
            let _ = watcher.unwatch(&p);
            self.current.remove(&p);
        }
        // Failed entries are retried below; drop the stale failures of folders no longer planned.
        self.failures.retain(|p, _| want.contains_key(p));
        for w in &planned {
            if self.current.contains_key(&w.path) && !self.failures.contains_key(&w.path) {
                continue;
            }
            let mode = if w.recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            match watcher.watch(&w.path, mode) {
                Ok(()) => {
                    let fresh = self.current.insert(w.path.clone(), w.recursive).is_none();
                    self.failures.remove(&w.path);
                    if fresh && report_new {
                        for a in &w.areas {
                            self.coalescer.note(*a, now);
                        }
                    }
                }
                Err(e) => {
                    // A recursive watch refused partway (ENOSPC) keeps the folders it
                    // already added: remove them all, so nothing is watched unrecorded.
                    let _ = watcher.unwatch(&w.path);
                    self.current.remove(&w.path);
                    if matches!(e.kind, notify::ErrorKind::PathNotFound) {
                        // Gone between the plan and the watch: the parent's event resyncs.
                        continue;
                    }
                    self.failures.insert(
                        w.path.clone(),
                        Failure {
                            path: w.path.to_string_lossy().into_owned(),
                            reason: reason_of(&e),
                            areas: names(&w.areas),
                        },
                    );
                }
            }
        }
        self.watched = self
            .current
            .iter()
            .map(|(p, r)| if *r { count_dirs(p) } else { 1 })
            .sum();
        self.planned = planned;
    }

    /// A failure the handler reported after the watch was set up (a new folder
    /// under a recursive watch refused): recorded against the plan entry that
    /// contains the path, retried at the next resync, and sent at once.
    fn runtime_failure(&mut self, e: notify::Error) {
        let reason = reason_of(&e);
        let path = e.paths.first().cloned();
        let entry = path.as_ref().and_then(|p| {
            self.planned
                .iter()
                .filter(|w| p.starts_with(&w.path))
                .max_by_key(|w| w.path.components().count())
        });
        let (key, areas) = match entry {
            Some(w) => (w.path.clone(), names(&w.areas)),
            None => match &self.ctx {
                Some(ctx) => (
                    ctx.cfg.home.clone(),
                    Area::ALL.iter().map(|a| a.name()).collect(),
                ),
                None => return,
            },
        };
        let shown = path.unwrap_or_else(|| key.clone());
        self.failures.insert(
            key,
            Failure {
                path: shown.to_string_lossy().into_owned(),
                reason,
                areas,
            },
        );
        self.publish();
    }

    fn event(&mut self, ev: notify::Event, now: Instant) {
        if self.ctx.is_none() {
            return;
        }
        if ev.need_rescan() {
            for a in Area::ALL {
                self.coalescer.note(a, now);
            }
            self.schedule_resync(now);
            return;
        }
        let Some(mut change) = Change::of(&ev.kind) else {
            return;
        };
        if let EventKind::Modify(ModifyKind::Name(mode)) = ev.kind {
            let tracker = ev.tracker();
            match mode {
                // The old name: wait briefly for the new one, which tells a file from a folder.
                RenameMode::From => {
                    if let (Some(t), [p]) = (tracker, ev.paths.as_slice()) {
                        self.renames.push((t, p.clone(), now + RENAME_PAIR));
                        return;
                    }
                }
                // [old, new]: the new name has already been handled by its own To event.
                RenameMode::Both => {
                    if let Some(t) = tracker {
                        self.renames.retain(|(x, _, _)| *x != t);
                    }
                    let change = Change::rename_of(ev.paths.get(1).map(PathBuf::as_path));
                    self.apply(change, &ev.paths[..ev.paths.len().min(1)], now);
                    return;
                }
                _ => change = Change::rename_of(ev.paths.last().map(PathBuf::as_path)),
            }
        }
        self.apply(change, &ev.paths, now);
    }

    /// Classify `change` at each path: forget invalidated watches, note areas, resync.
    fn apply(&mut self, change: Change, paths: &[PathBuf], now: Instant) {
        let Some(ctx) = self.ctx.as_ref() else {
            return;
        };
        let mut resync = false;
        for p in paths {
            for g in dropped(&self.current, change, p) {
                if let Some(w) = self.watcher.as_mut() {
                    // inotify already dropped a deleted folder's watch; the error means nothing.
                    let _ = w.unwatch(&g);
                }
                self.current.remove(&g);
                resync = true;
            }
            let c = classify(ctx, change, p);
            for a in c.areas {
                self.coalescer.note(a, now);
            }
            resync |= c.resync;
        }
        if resync {
            self.schedule_resync(now);
        }
    }

    /// Old names whose new name never came (moved out of the watched folders).
    fn expire_renames(&mut self, now: Instant) {
        let (due, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.renames)
            .into_iter()
            .partition(|(_, _, at)| *at <= now);
        self.renames = keep;
        for (_, p, _) in due {
            self.apply(Change::Rename, &[p], now);
        }
    }

    fn schedule_resync(&mut self, now: Instant) {
        if self.resync_at.is_some() {
            return;
        }
        let at = self.last_resync.map_or(now, |l| (l + RESYNC_GAP).max(now));
        self.resync_at = Some(at);
    }

    fn run(mut self, rx: mpsc::Receiver<Msg>) {
        loop {
            let now = Instant::now();
            let next = [
                self.coalescer.next_deadline(),
                self.resync_at,
                self.renames.iter().map(|r| r.2).min(),
            ]
            .into_iter()
            .flatten()
            .min();
            let timeout = next.map_or(Duration::from_secs(3600), |d| {
                d.saturating_duration_since(now)
            });
            match rx.recv_timeout(timeout) {
                Ok(Msg::Fs(Ok(ev))) => self.event(ev, Instant::now()),
                Ok(Msg::Fs(Err(e))) => {
                    if self.ctx.is_some() {
                        self.runtime_failure(e);
                    }
                }
                Ok(Msg::Configure(cfg, reply)) => {
                    self.configure(cfg);
                    let _ = reply.send(self.publish());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let now = Instant::now();
            self.expire_renames(now);
            if self.resync_at.is_some_and(|t| t <= now) {
                self.resync(true);
                self.publish();
            }
            let due = self.coalescer.due(now);
            if !due.is_empty() {
                (self.emit)(Out::Changed(names(&due)));
            }
        }
    }
}

/// The watcher thread's handle. Cheap to clone.
#[derive(Clone)]
pub struct Worker {
    tx: Sender<Msg>,
    status: Arc<Mutex<WatchStatus>>,
}

impl Worker {
    /// Start the thread; `emit` gets each report (area changes, status changes).
    pub fn spawn<E>(emit: E) -> std::io::Result<Worker>
    where
        E: Fn(Out) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(WatchStatus::default()));
        let engine = Engine::new(tx.clone(), emit, status.clone());
        thread::Builder::new()
            .name("file-watch".into())
            .spawn(move || engine.run(rx))?;
        Ok(Worker { tx, status })
    }

    /// Apply a configuration (None switches watching off) and return the status after it.
    pub fn configure(&self, cfg: Option<WatchConfig>) -> Result<WatchStatus, String> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(Msg::Configure(cfg, reply))
            .map_err(|_| "the file watcher stopped".to_string())?;
        rx.recv_timeout(Duration::from_secs(30))
            .map_err(|_| "the file watcher did not answer".to_string())
    }

    pub fn status(&self) -> WatchStatus {
        self.status
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// Managed state: the worker, started by the first `watch_configure`.
#[derive(Default)]
pub struct WatchState {
    worker: Mutex<Option<Worker>>,
}

#[derive(Serialize, Clone)]
struct Changed {
    areas: Vec<&'static str>,
}

/// An absolute folder path without `..` (trailing slashes dropped).
pub fn parse_dir(s: &str) -> Result<PathBuf, String> {
    let denied = || format!("watch path not allowed: {s}");
    let t = s.trim();
    if t.is_empty() || t.contains('\0') {
        return Err(denied());
    }
    let p = Path::new(t);
    if !p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(denied());
    }
    Ok(p.components().collect())
}

/// The project and roots `watch_configure` accepts, by the rules the other
/// commands apply to them: the project must be a registered project root (the
/// files.rs allowlist: terminal cwds, `project_root` results, scanned
/// projects) and each root a workspace root registered by `workspace_scan`
/// this run (the rule `workspace_claude_md` uses). Anything else is refused.
pub fn checked(
    project: Option<&str>,
    roots: &[String],
    is_project: impl Fn(&Path) -> bool,
    is_root: impl Fn(&Path) -> bool,
) -> Result<(Option<PathBuf>, Vec<PathBuf>), String> {
    if roots.len() > MAX_ROOTS {
        return Err(format!("too many workspace roots (at most {MAX_ROOTS})"));
    }
    let project = match project {
        Some(s) => {
            let p = parse_dir(s)?;
            if !is_project(&p) {
                return Err(format!("watch path not allowed: {s}"));
            }
            Some(p)
        }
        None => None,
    };
    let mut parsed = Vec::with_capacity(roots.len());
    for r in roots {
        let p = parse_dir(r)?;
        if !is_root(&p) {
            return Err(format!("watch path not allowed: {r}"));
        }
        if !parsed.contains(&p) {
            parsed.push(p);
        }
    }
    Ok((project, parsed))
}

impl WatchConfig {
    /// The same configuration with every folder canonicalised (the existing
    /// part resolved, a missing tail kept), so plan and classify compare real
    /// paths: a root given through a link cannot bring the data dir into a watch.
    pub fn canonical(self) -> WatchConfig {
        let c = |p: PathBuf| crate::files::canonical_nearest(&p).unwrap_or(p);
        let mut roots: Vec<PathBuf> = Vec::with_capacity(self.roots.len());
        for r in self.roots.into_iter().map(c) {
            if !roots.contains(&r) {
                roots.push(r);
            }
        }
        WatchConfig {
            home: c(self.home),
            data_dir: c(self.data_dir),
            project: self.project.map(c),
            roots,
        }
    }
}

fn worker(app: &AppHandle, state: &WatchState) -> Result<Worker, String> {
    let mut slot = state.worker.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(w) = slot.as_ref() {
        return Ok(w.clone());
    }
    let app = app.clone();
    let w = Worker::spawn(move |out| {
        let sent = match out {
            Out::Changed(areas) => app.emit(EVENT, Changed { areas }),
            Out::Status(status) => app.emit(STATUS_EVENT, status),
        };
        if let Err(e) = sent {
            crate::watchdog::note(&format!("watch: emit failed: {e}"));
        }
    })
    .map_err(|e| format!("could not start the file watcher: {e}"))?;
    *slot = Some(w.clone());
    Ok(w)
}

#[tauri::command]
pub async fn watch_configure(
    app: AppHandle,
    state: State<'_, WatchState>,
    enabled: bool,
    project: Option<String>,
    roots: Vec<String>,
) -> Result<WatchStatus, String> {
    let (project, parsed) = blocking(move || {
        checked(
            project.as_deref(),
            &roots,
            crate::files::is_project_root,
            crate::workspace::is_workspace_root,
        )
    })
    .await?;
    let w = worker(&app, &state)?;
    blocking(move || {
        let cfg = if enabled {
            Some(
                WatchConfig {
                    home: home_dir()?,
                    data_dir: app_data_dir()?,
                    project,
                    roots: parsed,
                }
                .canonical(),
            )
        } else {
            None
        };
        w.configure(cfg)
    })
    .await
}

#[tauri::command]
pub fn watch_status(state: State<'_, WatchState>) -> WatchStatus {
    state
        .worker
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(Worker::status)
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(home: &str) -> WatchConfig {
        WatchConfig {
            home: PathBuf::from(home),
            data_dir: PathBuf::from(format!("{home}/.local/share/kansei")),
            project: Some(PathBuf::from(format!("{home}/code/app"))),
            roots: vec![PathBuf::from(format!("{home}/Develop"))],
        }
    }

    fn areas_of(ctx: &Ctx, change: Change, path: &str) -> Vec<&'static str> {
        names(&classify(ctx, change, Path::new(path)).areas)
    }

    #[test]
    fn user_config_is_user() {
        let ctx = Ctx::new(cfg("/h"));
        for p in [
            "/h/.claude/settings.json",
            "/h/.claude/settings.local.json",
            "/h/.claude/CLAUDE.md",
            "/h/.claude/agents/reviewer.md",
            "/h/.claude/skills/focus",
            "/h/.claude/skills/focus/SKILL.md",
            "/h/.claude/rules/web/react.md",
            "/h/.claude/workflows/ship.js",
            "/h/.claude/plugins/installed_plugins.json",
            "/h/.claude/plugins/known_marketplaces.json",
        ] {
            assert_eq!(areas_of(&ctx, Change::Content, p), ["user"], "{p}");
        }
        // Plugin cache trees, temp files and unrelated entries report nothing.
        for p in [
            "/h/.claude/plugins/cache/x/plugin.json",
            "/h/.claude/plugins/up-to-date-pins.json",
            "/h/.claude/.settings.json.kansei-1-2.tmp",
            "/h/.claude/telemetry/x.json",
            "/h/.claude/.credentials.json",
            "/h/.claude/commands/x.md",
        ] {
            assert!(areas_of(&ctx, Change::Content, p).is_empty(), "{p}");
        }
    }

    #[test]
    fn claude_json_is_mcp_only() {
        let ctx = Ctx::new(cfg("/h"));
        assert_eq!(areas_of(&ctx, Change::Content, "/h/.claude.json"), ["mcp"]);
        assert_eq!(areas_of(&ctx, Change::Rename, "/h/.claude.json"), ["mcp"]);
        for p in [
            "/h/.claude.json.kansei-bak",
            "/h/.zsh_history",
            "/h/.claude.json.tmp.123",
        ] {
            assert!(areas_of(&ctx, Change::Content, p).is_empty(), "{p}");
        }
    }

    #[test]
    fn memory_is_split_from_sessions() {
        let ctx = Ctx::new(cfg("/h"));
        let enc = "/h/.claude/projects/-h-code-app";
        assert_eq!(
            areas_of(&ctx, Change::Content, &format!("{enc}/memory/note.md")),
            ["memory"]
        );
        assert_eq!(
            areas_of(&ctx, Change::CreateDir, &format!("{enc}/memory")),
            ["memory"]
        );
        assert_eq!(
            areas_of(&ctx, Change::Content, &format!("{enc}/MEMORY.md")),
            ["sessions"]
        );
        assert_eq!(
            areas_of(&ctx, Change::Content, &format!("{enc}/0b1c.jsonl")),
            ["sessions"]
        );
        assert_eq!(
            areas_of(
                &ctx,
                Change::CreateFile,
                &format!("{enc}/0b1c/subagents/agent-1.jsonl")
            ),
            ["sessions"]
        );
        assert_eq!(
            areas_of(&ctx, Change::Content, "/h/.claude/sessions/123.json"),
            ["sessions"]
        );
        assert_eq!(
            areas_of(&ctx, Change::Content, "/h/.claude/history.jsonl"),
            ["sessions"]
        );
    }

    #[test]
    fn project_files_are_project() {
        let ctx = Ctx::new(cfg("/h"));
        for p in [
            "/h/code/app/CLAUDE.md",
            "/h/code/app/CLAUDE.local.md",
            "/h/code/app/.mcp.json",
            "/h/code/app/.claude",
            "/h/code/app/.claude/settings.json",
            "/h/code/app/.claude/settings.local.json",
            "/h/code/app/.claude/agents/a.md",
            "/h/code/app/.claude/rules/x/y.md",
            "/h/code/app/.claude/skills/s/SKILL.md",
        ] {
            assert_eq!(areas_of(&ctx, Change::Content, p), ["project"], "{p}");
        }
        for p in [
            "/h/code/app/README.md",
            "/h/code/app/src/main.rs",
            "/h/code/app/.claude/worktrees/x",
            "/h/code/app/.git/index",
        ] {
            assert!(areas_of(&ctx, Change::Content, p).is_empty(), "{p}");
        }
    }

    #[test]
    fn home_as_project_reports_both() {
        let mut c = cfg("/h");
        c.project = Some(PathBuf::from("/h"));
        let ctx = Ctx::new(c);
        assert_eq!(
            areas_of(&ctx, Change::Content, "/h/.claude/agents/a.md"),
            ["project", "user"]
        );
        assert_eq!(areas_of(&ctx, Change::Content, "/h/CLAUDE.md"), ["project"]);
    }

    #[test]
    fn workspace_roots_report_folder_changes_only() {
        let ctx = Ctx::new(cfg("/h"));
        let r = "/h/Develop";
        assert_eq!(
            areas_of(&ctx, Change::CreateDir, &format!("{r}/games")),
            ["projects"]
        );
        assert_eq!(
            areas_of(&ctx, Change::RemoveDir, &format!("{r}/games")),
            ["projects"]
        );
        assert_eq!(
            areas_of(&ctx, Change::Rename, &format!("{r}/games")),
            ["projects"]
        );
        assert_eq!(
            areas_of(&ctx, Change::CreateDir, &format!("{r}/lab/new-thing")),
            ["projects"]
        );
        assert_eq!(
            areas_of(&ctx, Change::CreateFile, &format!("{r}/lab/CLAUDE.md")),
            ["projects"]
        );
        assert_eq!(
            areas_of(&ctx, Change::CreateDir, &format!("{r}/lab/.git")),
            ["projects"]
        );
        // Files, data changes, dot names, generated Markdown, skipped folders, depth 3.
        for (change, p) in [
            (Change::CreateFile, format!("{r}/notes.txt")),
            (Change::Content, format!("{r}/games")),
            (Change::Rename, format!("{r}/PROJECTS.md")),
            (Change::Rename, format!("{r}/SCHEDULE.md")),
            (Change::CreateDir, format!("{r}/.cache")),
            (Change::CreateDir, format!("{r}/node_modules")),
            (Change::CreateFile, format!("{r}/lab/notes.txt")),
            (Change::Content, format!("{r}/lab/CLAUDE.md")),
            (Change::CreateDir, format!("{r}/lab/kansei/src")),
            (Change::CreateDir, format!("{r}/node_modules/x")),
        ] {
            assert!(areas_of(&ctx, change, &p).is_empty(), "{change:?} {p}");
        }
    }

    #[test]
    fn self_writes_report_no_area() {
        // A scratch data dir inside a workspace root, and the root also the selected project.
        let c = WatchConfig {
            home: PathBuf::from("/h"),
            data_dir: PathBuf::from("/h/Develop/scratch-data"),
            project: Some(PathBuf::from("/h/Develop")),
            roots: vec![PathBuf::from("/h/Develop")],
        };
        let ctx = Ctx::new(c);
        let data = "/h/Develop/scratch-data";
        let mut quiet: Vec<String> = [
            "prefs.json",
            "tabs.json",
            "workspaces.json",
            "schedule.json",
            "mcp-health.json",
            "kansei.log",
            "hooks/events/1.ev",
            "hooks/settings.json",
            "search/index.json",
            "usage/x.json",
            "scratch/x.md",
            "stalls/1.txt",
            ".prefs.json.kansei-1-2.tmp",
        ]
        .iter()
        .map(|f| format!("{data}/{f}"))
        .collect();
        quiet.push(data.to_string());
        for f in ["PROJECTS.md", "SCHEDULE.md"] {
            quiet.push(format!("/h/Develop/{f}"));
            quiet.push(format!("/h/Develop/.{f}.kansei-7-1.tmp"));
        }
        quiet.push("/h/Develop/.CLAUDE.md.kansei-7-2.tmp".into());
        for p in &quiet {
            for change in [
                Change::CreateFile,
                Change::Content,
                Change::Rename,
                Change::RemoveFile,
            ] {
                let c = classify(&ctx, change, Path::new(p));
                assert!(c.areas.is_empty() && !c.resync, "{change:?} {p}: {c:?}");
            }
        }
        // The one exception: CLAUDE.md of a root that is the selected project is a
        // `project` event, and project reloads only read.
        assert_eq!(
            areas_of(&ctx, Change::Rename, "/h/Develop/CLAUDE.md"),
            ["project"]
        );
    }

    #[test]
    fn missing_folder_appearing_resyncs() {
        let ctx = Ctx::new(cfg("/h"));
        let c = classify(&ctx, Change::CreateDir, Path::new("/h/.claude/agents"));
        assert!(c.resync);
        assert_eq!(names(&c.areas), ["user"]);
        // ~/.claude itself appearing: every area below it.
        let c = classify(&ctx, Change::CreateDir, Path::new("/h/.claude"));
        assert!(c.resync);
        assert_eq!(names(&c.areas), ["memory", "sessions", "user"]);
        // A project's .claude appearing.
        let c = classify(&ctx, Change::CreateDir, Path::new("/h/code/app/.claude"));
        assert!(c.resync);
        assert_eq!(names(&c.areas), ["project"]);
        // A new skill folder and a new group folder resync (their children get watches).
        assert!(classify(&ctx, Change::CreateDir, Path::new("/h/.claude/skills/new")).resync);
        assert!(classify(&ctx, Change::CreateDir, Path::new("/h/Develop/games")).resync);
        assert!(
            !classify(
                &ctx,
                Change::CreateDir,
                Path::new("/h/Develop/node_modules")
            )
            .resync
        );
        // A file write never resyncs.
        assert!(!classify(&ctx, Change::Content, Path::new("/h/.claude/agents")).resync);
        assert!(!classify(&ctx, Change::CreateFile, Path::new("/h/.claude/skills/x")).resync);
    }

    #[test]
    fn coalescer_trailing_edge_per_area() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut c = Coalescer::default();
        assert_eq!(c.next_deadline(), None);
        c.note(Area::User, t0);
        c.note(Area::User, t0 + ms(100));
        c.note(Area::User, t0 + ms(400));
        assert_eq!(c.next_deadline(), Some(t0 + ms(500)));
        assert!(c.due(t0 + ms(499)).is_empty());
        assert_eq!(names(&c.due(t0 + ms(500))), ["user"]);
        assert!(c.due(t0 + ms(501)).is_empty());
        assert_eq!(c.next_deadline(), None);
        // The next event right after a report still waits a full window from it.
        c.note(Area::User, t0 + ms(520));
        assert_eq!(c.next_deadline(), Some(t0 + ms(1020)));
        // An event long after the last report arms event + window.
        let mut c = Coalescer::default();
        c.note(Area::Memory, t0);
        c.due(t0 + ms(500));
        c.note(Area::Memory, t0 + ms(5000));
        assert_eq!(c.next_deadline(), Some(t0 + ms(5500)));
    }

    #[test]
    fn coalescer_sessions_and_mcp_at_two_seconds() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut c = Coalescer::default();
        // A busy session: an append every 100 ms for 5 s. The append after a
        // report arms the next deadline a full window later (2100 + 2000).
        let mut reports = Vec::new();
        for i in 0..=50 {
            let now = t0 + ms(i * 100);
            c.note(Area::Sessions, now);
            c.note(Area::Mcp, now);
            let due = c.due(now);
            if !due.is_empty() {
                reports.push((i * 100, names(&due)));
            }
        }
        assert_eq!(
            reports,
            [
                (2000, vec!["mcp", "sessions"]),
                (4100, vec!["mcp", "sessions"])
            ]
        );
    }

    #[test]
    fn coalescer_reports_due_areas_together_and_clears() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut c = Coalescer::default();
        c.note(Area::User, t0);
        c.note(Area::Project, t0 + ms(10));
        c.note(Area::Sessions, t0);
        assert_eq!(names(&c.due(t0 + ms(600))), ["project", "user"]);
        c.clear();
        assert_eq!(c.next_deadline(), None);
        assert!(c.due(t0 + ms(5000)).is_empty());
    }

    #[test]
    fn parse_dir_rules() {
        assert_eq!(parse_dir("/a/b/").unwrap(), PathBuf::from("/a/b"));
        assert!(parse_dir("a/b").is_err());
        assert!(parse_dir("/a/../b").is_err());
        assert!(parse_dir("").is_err());
        assert_eq!(parse_dir("x").unwrap_err(), "watch path not allowed: x");
    }

    fn tree() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        (tmp, base)
    }

    fn mkdirs(base: &Path, dirs: &[&str]) {
        for d in dirs {
            fs::create_dir_all(base.join(d)).unwrap();
        }
    }

    fn plan_paths(ctx: &Ctx, base: &Path) -> Vec<(String, bool)> {
        plan(ctx)
            .into_iter()
            .map(|w| {
                let rel = w
                    .path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                (rel, w.recursive)
            })
            .collect()
    }

    #[test]
    fn plan_on_a_temp_home() {
        let (_tmp, base) = tree();
        let home = base.join("home");
        mkdirs(
            &home,
            &[
                ".claude/agents",
                ".claude/rules",
                ".claude/skills/focus",
                ".claude/skills/.hidden",
                ".claude/projects/-x/memory",
                "Develop/lab/kansei/src",
                "Develop/node_modules/x",
                "Develop/.git",
                "Develop/data",
                "elsewhere/big/tree",
            ],
        );
        // A symlinked skill folder pointing at a large tree is not planned.
        std::os::unix::fs::symlink(home.join("elsewhere"), home.join(".claude/skills/linked"))
            .unwrap();
        let ctx = Ctx::new(WatchConfig {
            home: home.clone(),
            data_dir: home.join("Develop/data"),
            project: Some(home.join("code/missing-app")),
            roots: vec![home.join("Develop"), home.join("NoSuchRoot/deeper")],
        });
        let got = plan_paths(&ctx, &base);
        let want: Vec<(String, bool)> = [
            ("home", false),
            ("home/.claude", false),
            ("home/.claude/agents", false),
            ("home/.claude/projects", true),
            ("home/.claude/rules", true),
            ("home/.claude/skills", false),
            ("home/.claude/skills/focus", false),
            ("home/Develop", false),
            ("home/Develop/lab", false),
        ]
        .iter()
        .map(|(p, r)| (p.to_string(), *r))
        .collect();
        assert_eq!(got, want);
        // Missing workflows, plugins, sessions, project and the missing root all fall
        // back to an existing ancestor (home, ~/.claude), which is in the plan once.
        let areas: BTreeMap<String, Vec<&str>> = plan(&ctx)
            .into_iter()
            .map(|w| {
                (
                    w.path
                        .strip_prefix(&base)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    names(&w.areas),
                )
            })
            .collect();
        assert_eq!(areas["home"], ["mcp", "project", "projects"]);
        assert_eq!(areas["home/.claude"], ["sessions", "user"]);

        // The folder appears: the next plan watches it.
        fs::create_dir_all(home.join(".claude/workflows")).unwrap();
        fs::create_dir_all(home.join("code/missing-app/.claude")).unwrap();
        let got = plan_paths(&ctx, &base);
        assert!(got.contains(&("home/.claude/workflows".into(), false)));
        assert!(got.contains(&("home/code/missing-app".into(), false)));
        assert!(got.contains(&("home/code/missing-app/.claude".into(), false)));
    }

    #[test]
    fn count_dirs_does_not_follow_links() {
        let (_tmp, base) = tree();
        mkdirs(&base, &["a/b/c", "big/1", "big/2", "big/3"]);
        std::os::unix::fs::symlink(base.join("big"), base.join("a/link")).unwrap();
        assert_eq!(count_dirs(&base.join("a")), 3);
    }

    /// The real watcher on a temp home. Generous timeouts: only the upper bound waits.
    #[test]
    fn real_watcher_reports_areas() {
        let (_tmp, base) = tree();
        let home = base.join("home");
        mkdirs(&home, &[".claude/agents", ".claude/projects/-x"]);
        let (worker, rx, _statuses) = spawn_test_worker();
        let status = worker
            .configure(Some(WatchConfig {
                home: home.clone(),
                data_dir: base.join("data"),
                project: None,
                roots: vec![],
            }))
            .unwrap();
        assert!(status.running, "{status:?}");
        assert!(status.failures.is_empty(), "{status:?}");
        assert!(status.watched >= 4, "{status:?}");

        let wait_for = |area: &str| wait_area(&rx, area, Duration::from_secs(20));

        fs::write(home.join(".claude/agents/a.md"), "x").unwrap();
        assert!(wait_for("user"), "agent file");
        fs::create_dir_all(home.join(".claude/projects/-x/memory")).unwrap();
        fs::write(home.join(".claude/projects/-x/memory/n.md"), "x").unwrap();
        assert!(wait_for("memory"), "memory note");
        // A folder that was missing at configure time is picked up once it appears:
        // its appearance reports the area, then the resync adds a watch on it.
        fs::create_dir_all(home.join(".claude/workflows")).unwrap();
        assert!(wait_for("user"), "workflows folder appears");
        let until = Instant::now() + Duration::from_secs(20);
        while worker.status().watched <= status.watched && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            worker.status().watched > status.watched,
            "{:?}",
            worker.status()
        );
        fs::write(home.join(".claude/workflows/w.js"), "x").unwrap();
        assert!(wait_for("user"), "file in the new folder");

        let off = worker.configure(None).unwrap();
        assert!(!off.running);
        assert_eq!(off.watched, 0);
    }
    type Areas_ = Vec<&'static str>;

    fn spawn_test_worker() -> (Worker, mpsc::Receiver<Areas_>, mpsc::Receiver<WatchStatus>) {
        let (tx, rx) = mpsc::channel::<Areas_>();
        let (stx, srx) = mpsc::channel::<WatchStatus>();
        let worker = Worker::spawn(move |out| match out {
            Out::Changed(a) => {
                let _ = tx.send(a);
            }
            Out::Status(s) => {
                let _ = stx.send(s);
            }
        })
        .unwrap();
        (worker, rx, srx)
    }

    /// True when a report naming `area` arrives within `limit`.
    fn wait_area(rx: &mpsc::Receiver<Areas_>, area: &str, limit: Duration) -> bool {
        let until = Instant::now() + limit;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(areas) if areas.contains(&area) => return true,
                Ok(_) => continue,
                Err(_) => return false,
            }
        }
        false
    }

    /// Wait for quiet (no report for `quiet`), then drop what came.
    fn drain(rx: &mpsc::Receiver<Areas_>, quiet: Duration) {
        while rx.recv_timeout(quiet).is_ok() {}
    }

    #[test]
    fn removed_or_renamed_watch_is_dropped() {
        let current: BTreeMap<PathBuf, bool> = [
            ("/h/.claude", false),
            ("/h/.claude/agents", false),
            ("/h/.claude/projects", true),
            ("/h/.claude/skills", false),
            ("/h/.claude/skills/focus", false),
        ]
        .iter()
        .map(|(p, r)| (PathBuf::from(p), *r))
        .collect();
        let d = |c: Change, p: &str| -> Vec<String> {
            dropped(&current, c, Path::new(p))
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        };
        for c in [
            Change::RemoveDir,
            Change::Remove,
            Change::Rename,
            Change::RenameDir,
        ] {
            assert_eq!(d(c, "/h/.claude/agents"), ["/h/.claude/agents"], "{c:?}");
        }
        // An ancestor going takes every watch below it.
        assert_eq!(
            d(Change::RemoveDir, "/h/.claude/skills"),
            ["/h/.claude/skills", "/h/.claude/skills/focus"]
        );
        // Creation, content and unrelated paths keep the watches.
        assert!(d(Change::CreateDir, "/h/.claude/agents").is_empty());
        assert!(d(Change::Content, "/h/.claude/agents").is_empty());
        assert!(d(Change::RemoveFile, "/h/.claude/agents/a.md").is_empty());
        assert!(d(Change::RemoveDir, "/h/.claude/projects/-x").is_empty());
    }

    #[test]
    fn renames_report_projects_for_folders_only() {
        let ctx = Ctx::new(cfg("/h"));
        let r = "/h/Develop";
        // An editor's atomic save (the new name is a file) in a root or a project.
        assert!(areas_of(&ctx, Change::RenameFile, &format!("{r}/notes.txt")).is_empty());
        assert!(areas_of(&ctx, Change::RenameFile, &format!("{r}/lab/notes.txt")).is_empty());
        assert!(
            areas_of(
                &ctx,
                Change::RenameFile,
                &format!("{r}/lab/file___jb_tmp___")
            )
            .is_empty()
        );
        // A marker file renamed into place still counts.
        assert_eq!(
            areas_of(&ctx, Change::RenameFile, &format!("{r}/lab/CLAUDE.md")),
            ["projects"]
        );
        assert_eq!(
            areas_of(&ctx, Change::RenameDir, &format!("{r}/games")),
            ["projects"]
        );
        assert_eq!(
            areas_of(&ctx, Change::RenameDir, &format!("{r}/lab/new-thing")),
            ["projects"]
        );
        // Kind unknown (the old name of an entry moved out): counted as a folder.
        assert_eq!(
            areas_of(&ctx, Change::Rename, &format!("{r}/lab/gone")),
            ["projects"]
        );
    }

    #[test]
    fn project_folder_rename_reports_memory_too() {
        let ctx = Ctx::new(cfg("/h"));
        let enc = "/h/.claude/projects/-h-code-app";
        for c in [
            Change::Rename,
            Change::RenameDir,
            Change::RemoveDir,
            Change::CreateDir,
        ] {
            assert_eq!(areas_of(&ctx, c, enc), ["memory", "sessions"], "{c:?}");
        }
        // A transcript in it stays sessions only.
        assert_eq!(
            areas_of(&ctx, Change::CreateFile, &format!("{enc}/1.jsonl")),
            ["sessions"]
        );
    }

    #[test]
    fn checked_applies_the_registered_rules() {
        let is_project = |p: &Path| p == Path::new("/h/code/app");
        let is_root = |p: &Path| p == Path::new("/h/Develop");
        let (p, r) = checked(
            Some("/h/code/app/"),
            &["/h/Develop".into(), "/h/Develop/".into()],
            is_project,
            is_root,
        )
        .unwrap();
        assert_eq!(p, Some(PathBuf::from("/h/code/app")));
        assert_eq!(r, [PathBuf::from("/h/Develop")]);
        assert_eq!(
            checked(Some("/etc"), &[], is_project, is_root).unwrap_err(),
            "watch path not allowed: /etc"
        );
        assert_eq!(
            checked(None, &["/".into()], is_project, is_root).unwrap_err(),
            "watch path not allowed: /"
        );
        assert!(checked(None, &["relative".into()], is_project, is_root).is_err());
        assert!(checked(None, &[], is_project, is_root).unwrap().0.is_none());
        let many: Vec<String> = (0..=MAX_ROOTS).map(|_| "/h/Develop".into()).collect();
        assert!(checked(None, &many, is_project, is_root).is_err());
    }

    #[test]
    fn symlinked_root_cannot_bring_the_data_dir_in() {
        let (_tmp, base) = tree();
        let home = base.join("home");
        mkdirs(&home, &[".claude", "real/data/hooks", "real/proj"]);
        std::os::unix::fs::symlink(home.join("real"), home.join("link")).unwrap();
        // A child of a root that is itself a link into the data dir.
        std::os::unix::fs::symlink(home.join("real/data"), home.join("real/data-link")).unwrap();
        let ctx = Ctx::new(
            WatchConfig {
                home: home.clone(),
                data_dir: home.join("real/data"),
                project: Some(home.join("link/proj")),
                roots: vec![home.join("link"), home.join("real")],
            }
            .canonical(),
        );
        assert_eq!(ctx.cfg.roots, [home.join("real")]);
        assert_eq!(ctx.cfg.project, Some(home.join("real/proj")));
        let got = plan_paths(&ctx, &base);
        assert!(got.iter().all(|(p, _)| !p.contains("data")), "{got:?}");
        assert!(got.contains(&("home/real".into(), false)), "{got:?}");
        assert!(got.contains(&("home/real/proj".into(), false)), "{got:?}");
        // Events under the data dir by either spelling report nothing.
        for p in ["real/data/prefs.json", "link/data/prefs.json"] {
            let c = classify(&ctx, Change::CreateFile, &home.join(p));
            assert!(c.areas.is_empty(), "{p}: {c:?}");
        }
    }

    /// A watched folder deleted and recreated, or renamed away and recreated,
    /// is watched again. Generous timeouts: only the upper bounds wait.
    #[test]
    fn real_watcher_survives_delete_and_recreate() {
        let (_tmp, base) = tree();
        let home = base.join("home");
        mkdirs(&home, &[".claude/agents"]);
        let (worker, rx, statuses) = spawn_test_worker();
        let status = worker
            .configure(Some(WatchConfig {
                home: home.clone(),
                data_dir: base.join("data"),
                project: None,
                roots: vec![],
            }))
            .unwrap();
        assert!(status.running && status.failures.is_empty(), "{status:?}");
        // The configure published its status as an event too.
        assert_eq!(
            statuses.recv_timeout(Duration::from_secs(5)).ok(),
            Some(status)
        );
        let agents = home.join(".claude/agents");
        let long = Duration::from_secs(20);
        let settle = Duration::from_millis(1500);
        for round in 0..3 {
            fs::remove_dir(&agents).unwrap();
            fs::create_dir(&agents).unwrap();
            assert!(wait_area(&rx, "user", long), "round {round}: recreate");
            drain(&rx, settle);
            fs::write(agents.join(format!("a{round}.md")), "x").unwrap();
            assert!(
                wait_area(&rx, "user", long),
                "round {round}: file in the new folder"
            );
            drain(&rx, settle);
            fs::remove_file(agents.join(format!("a{round}.md"))).unwrap();
            drain(&rx, settle);
        }
        // Renamed away, then recreated: the new folder reports, the old one does not.
        let old = home.join(".claude/agents.old");
        fs::rename(&agents, &old).unwrap();
        fs::create_dir(&agents).unwrap();
        assert!(wait_area(&rx, "user", long), "recreate after rename");
        drain(&rx, settle);
        fs::write(old.join("stale.md"), "x").unwrap();
        assert!(
            !wait_area(&rx, "user", settle),
            "the renamed folder is not watched"
        );
        fs::write(agents.join("b.md"), "x").unwrap();
        assert!(wait_area(&rx, "user", long), "file in the recreated folder");
        let s = worker.status();
        assert!(s.running && s.failures.is_empty(), "{s:?}");
    }
}
