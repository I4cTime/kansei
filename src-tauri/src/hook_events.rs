//! Tab status from Claude Code hooks (CONTRACT.md "Tab status and context
//! gauge", source 1).
//!
//! At startup Kansei writes into `<data>/hooks/`:
//! - `relay.sh`, a POSIX sh script that copies one hook payload from stdin into
//!   the spool as `<ts>.<pid>.ev` (temp name, then `mv`), headed by two lines:
//!   `$KANSEI_TAB` and the timestamp in ns. It does nothing unless
//!   `$KANSEI_EVENTS` names a directory, prints nothing and always exits 0;
//! - `settings.json`, only a `hooks` block running `relay.sh` (async) on the
//!   events below. The front end adds `--settings <it>` to the args of the
//!   Claude tabs it spawns; hooks from several settings sources add up, so the
//!   user's own hooks keep running;
//! - `events/`, the spool (0700), emptied at startup.
//!
//! The activity thread calls [`HookEvents::drain`] four times a second: one
//! `read_dir` of a normally empty directory, each `.ev` file read, parsed
//! tolerantly and deleted. Events feed a per-tab state machine ([`step`]); a
//! tab that delivered one is driven by events and left out of the session-file
//! poll and of `claude agents`. `pty_write` feeds [`HookEvents::note_input`]: an
//! answer key (Enter, or a digit at a permission prompt) turns a waiting tab
//! busy, as no hook fires when a permission dialog is answered.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::activity::{TabActivity, Transcript};

/// The hook events Kansei listens to. Each one runs `relay.sh` with
/// `async: true` (Claude Code does not wait for it).
pub const EVENTS: [&str; 11] = [
    "SessionStart",
    "UserPromptSubmit",
    "PermissionRequest",
    "Notification",
    "PostToolUse",
    "PostToolUseFailure",
    "Stop",
    "StopFailure",
    "Interrupt",
    "SessionEnd",
    "SubagentStop",
];

/// An event file bigger than this is dropped unread (a PostToolUse payload
/// carries the tool's whole output).
const MAX_EVENT_BYTES: u64 = 16 * 1024 * 1024;
/// A `.tmp` file older than this is a relay that died mid-write.
const STALE_TMP: Duration = Duration::from_secs(60);
/// The transcript is re-read (when its size changed) for this long after an
/// event, in case Claude Code writes the line after the hook fired.
const SETTLE: Duration = Duration::from_secs(2);

/// The relay script. `date +%s%N` falls back to whole seconds where `%N` is
/// not supported.
pub const RELAY_SH: &str = r#"#!/bin/sh
# Kansei hook relay (CONTRACT.md "Tab status and context gauge"). Written by
# Kansei at every start; edits are overwritten. Copies one Claude Code hook
# payload into Kansei's spool. Does nothing unless KANSEI_EVENTS names a
# directory. Prints nothing, always exits 0.
exec >/dev/null 2>&1
d=$KANSEI_EVENTS
if [ -z "$d" ] || [ ! -d "$d" ]; then exit 0; fi
umask 077
ts=$(date +%s%N)
case $ts in ''|*[!0-9]*) ts=$(date +%s)000000000 ;; esac
tmp="$d/.$ts.$$.tmp"
if { printf '%s\n%s\n' "$KANSEI_TAB" "$ts"; cat; } >"$tmp"; then
  mv -f "$tmp" "$d/$ts.$$.ev" || rm -f "$tmp"
else
  rm -f "$tmp"
fi
exit 0
"#;

/// Where the hook files live.
#[derive(Debug, Clone)]
pub struct Paths {
    pub script: PathBuf,
    pub settings: PathBuf,
    pub spool: PathBuf,
}

impl Paths {
    pub fn under(data_dir: &Path) -> Self {
        let dir = data_dir.join("hooks");
        Self {
            script: dir.join("relay.sh"),
            settings: dir.join("settings.json"),
            spool: dir.join("events"),
        }
    }
}

/// `s` single-quoted for sh.
pub(crate) fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The content of the `--settings` file: a `hooks` block only, every event
/// running the relay asynchronously.
pub(crate) fn settings(script: &Path) -> serde_json::Value {
    let handler = serde_json::json!([{
        "hooks": [{
            "type": "command",
            "command": sh_quote(&script.to_string_lossy()),
            "async": true,
            "timeout": 10,
        }]
    }]);
    let hooks: serde_json::Map<String, serde_json::Value> = EVENTS
        .iter()
        .map(|e| ((*e).to_owned(), handler.clone()))
        .collect();
    serde_json::json!({ "hooks": hooks })
}

pub fn settings_json(script: &Path) -> String {
    format!("{:#}\n", settings(script))
}

/// Write the relay (0700), the settings file (0600) and an empty spool (0700).
pub fn install(paths: &Paths) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = paths
        .spool
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "spool has no parent"))?;
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    crate::files::atomic_write(&paths.script, RELAY_SH.as_bytes(), Some(0o700))?;
    fs::set_permissions(&paths.script, fs::Permissions::from_mode(0o700))?;
    crate::files::atomic_write(
        &paths.settings,
        settings_json(&paths.script).as_bytes(),
        Some(0o600),
    )?;
    fs::create_dir_all(&paths.spool)?;
    fs::set_permissions(&paths.spool, fs::Permissions::from_mode(0o700))?;
    for e in fs::read_dir(&paths.spool)?.flatten() {
        let p = e.path();
        if p.is_dir() {
            let _ = fs::remove_dir_all(&p);
        } else {
            let _ = fs::remove_file(&p);
        }
    }
    Ok(())
}

/// A tab key Kansei puts in `KANSEI_TAB`: 1 to 128 of `[A-Za-z0-9_-]` (tab
/// keys are UUIDs), so it fits the relay's one-line header.
pub fn valid_tab_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The extra pty env for a spawn: `KANSEI_TAB` with a tab key, and
/// `KANSEI_EVENTS` when the tab gets the hooks and the spool exists.
pub fn pty_env(
    tab_key: Option<&str>,
    hook_events: bool,
    spool: Option<&Path>,
) -> Vec<(String, String)> {
    let Some(key) = tab_key else {
        return Vec::new();
    };
    let mut env = vec![("KANSEI_TAB".to_owned(), key.to_owned())];
    if hook_events && let Some(spool) = spool {
        env.push((
            "KANSEI_EVENTS".to_owned(),
            spool.to_string_lossy().into_owned(),
        ));
    }
    env
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// The payload fields Kansei reads; everything else is ignored.
#[derive(Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Payload {
    pub hook_event_name: Option<String>,
    pub session_id: Option<String>,
    pub transcript_path: Option<String>,
    pub cwd: Option<String>,
    /// SessionStart: startup | resume | clear | compact | fork.
    pub source: Option<String>,
    /// Notification.
    pub notification_type: Option<String>,
    pub message: Option<String>,
    /// PermissionRequest, PostToolUse.
    pub tool_name: Option<String>,
    /// Set on events from a subagent.
    pub agent_id: Option<String>,
}

/// One spool file: the relay's header and the payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookEvent {
    pub tab: String,
    pub ts_ns: u128,
    pub payload: Payload,
}

impl HookEvent {
    pub fn name(&self) -> &str {
        self.payload.hook_event_name.as_deref().unwrap_or("")
    }
}

/// Parse a spool file: line 1 the tab key, line 2 the timestamp (ns), the rest
/// the hook's JSON. Unknown fields are ignored; a missing tab key, timestamp or
/// event name, or JSON that does not parse, is an error.
pub fn parse_event(text: &str) -> Result<HookEvent, String> {
    let mut parts = text.splitn(3, '\n');
    let tab = parts.next().unwrap_or("").trim();
    let ts = parts.next().unwrap_or("").trim();
    let body = parts.next().unwrap_or("");
    if !valid_tab_key(tab) {
        return Err("no tab key".into());
    }
    let ts_ns: u128 = ts.parse().map_err(|_| format!("bad timestamp {ts:?}"))?;
    let payload: Payload =
        serde_json::from_str(body).map_err(|e| format!("payload is not JSON: {e}"))?;
    if payload.hook_event_name.as_deref().is_none_or(str::is_empty) {
        return Err("no hook_event_name".into());
    }
    Ok(HookEvent {
        tab: tab.to_owned(),
        ts_ns,
        payload,
    })
}

/// Read and delete every finished event file in the spool, oldest first.
/// Malformed files are dropped and counted in the second value; `.tmp` files
/// older than `STALE_TMP` are removed.
pub fn drain_dir(spool: &Path) -> (Vec<HookEvent>, Vec<String>) {
    let mut events = Vec::new();
    let mut errors = Vec::new();
    let Ok(rd) = fs::read_dir(spool) else {
        return (events, errors);
    };
    for e in rd.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            let stale = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age >= STALE_TMP);
            if stale {
                let _ = fs::remove_file(&path);
            }
            continue;
        }
        if !name.ends_with(".ev") {
            continue;
        }
        let read = read_capped(&path);
        let _ = fs::remove_file(&path);
        match read.and_then(|t| parse_event(&t)) {
            Ok(ev) => events.push(ev),
            Err(err) => errors.push(format!("{name}: {err}")),
        }
    }
    events.sort_by_key(|ev| ev.ts_ns);
    (events, errors)
}

fn read_capped(path: &Path) -> Result<String, String> {
    let f = fs::File::open(path).map_err(|e| e.to_string())?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len > MAX_EVENT_BYTES {
        return Err(format!("{len} bytes, over the limit"));
    }
    let mut buf = Vec::with_capacity(len as usize);
    f.take(MAX_EVENT_BYTES)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

// ---------------------------------------------------------------------------
// State machine
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Idle,
    Busy,
    Waiting,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Idle => "idle",
            Status::Busy => "busy",
            Status::Waiting => "waiting",
        }
    }
}

/// What a waiting tab waits on, for the answer keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    /// A permission dialog: Enter or a digit answers it.
    Permission,
    /// A question or an MCP elicitation: Enter answers it.
    Input,
}

/// One tab's state from its hook events.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Machine {
    pub session_id: Option<String>,
    pub status: Status,
    pub waiting_for: Option<String>,
    pub prompt: Option<Prompt>,
    /// The subagent the prompt came from (None = the main thread).
    pub prompt_agent: Option<String>,
    /// Epoch ms of the last status change.
    pub status_at_ms: i64,
    /// Newest event (or answer key) applied, ns; older events are skipped.
    pub last_ts_ns: u128,
    pub last_event: Option<String>,
    pub events: u64,
}

fn ns_to_ms(ns: u128) -> i64 {
    (ns / 1_000_000) as i64
}

impl Machine {
    fn set(&mut self, status: Status, waiting_for: Option<String>, ts_ns: u128) {
        if self.status != status || self.waiting_for != waiting_for {
            self.status_at_ms = ns_to_ms(ts_ns);
        }
        self.status = status;
        self.waiting_for = waiting_for;
        if status != Status::Waiting {
            self.prompt = None;
            self.prompt_agent = None;
        }
    }

    fn wait(&mut self, prompt: Prompt, why: String, agent: Option<String>, ts_ns: u128) {
        self.set(Status::Waiting, Some(why), ts_ns);
        self.prompt = Some(prompt);
        self.prompt_agent = agent;
    }
}

fn non_empty(s: &Option<String>) -> Option<String> {
    s.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Apply one event. Returns false when it was older than the newest one
/// applied (the relays run in parallel, so files can land out of order) and
/// changed nothing.
///
/// | event | effect |
/// |---|---|
/// | SessionStart (not `compact`) | idle, session id |
/// | UserPromptSubmit | busy |
/// | PermissionRequest | waiting, "permission to use <tool>" |
/// | Notification `permission_prompt` | waiting, the message |
/// | Notification `elicitation_dialog`, `elicitation_url_dialog`, `agent_needs_input` | waiting, the message |
/// | Notification `idle_prompt` | idle, when busy |
/// | PostToolUse, PostToolUseFailure, SubagentStop | busy, when waiting on a prompt from the same agent |
/// | Stop, StopFailure, Interrupt, SessionEnd | idle |
///
/// Every event sets the session id from its payload.
pub fn step(m: &mut Machine, ev: &HookEvent) -> bool {
    if ev.ts_ns < m.last_ts_ns {
        return false;
    }
    m.last_ts_ns = ev.ts_ns;
    m.events += 1;
    m.last_event = Some(ev.name().to_owned());
    let p = &ev.payload;
    if let Some(id) = non_empty(&p.session_id) {
        m.session_id = Some(id);
    }
    let ts = ev.ts_ns;
    match ev.name() {
        "SessionStart" if p.source.as_deref() != Some("compact") => m.set(Status::Idle, None, ts),
        "UserPromptSubmit" => m.set(Status::Busy, None, ts),
        "PermissionRequest" => {
            let why = match non_empty(&p.tool_name) {
                Some(tool) => format!("permission to use {tool}"),
                None => "permission prompt".to_owned(),
            };
            m.wait(Prompt::Permission, why, non_empty(&p.agent_id), ts);
        }
        "Notification" => match p.notification_type.as_deref() {
            Some("permission_prompt") => {
                let why = non_empty(&p.message).unwrap_or_else(|| "permission prompt".into());
                // Keep the agent of a PermissionRequest that came first.
                let agent = if m.prompt == Some(Prompt::Permission) {
                    m.prompt_agent.clone()
                } else {
                    non_empty(&p.agent_id)
                };
                m.wait(Prompt::Permission, why, agent, ts);
            }
            Some("elicitation_dialog" | "elicitation_url_dialog" | "agent_needs_input") => {
                let why = non_empty(&p.message).unwrap_or_else(|| "input needed".into());
                m.wait(Prompt::Input, why, non_empty(&p.agent_id), ts);
            }
            Some("idle_prompt") if m.status == Status::Busy => m.set(Status::Idle, None, ts),
            _ => {}
        },
        "PostToolUse" | "PostToolUseFailure" | "SubagentStop"
            if m.status == Status::Waiting && m.prompt_agent == non_empty(&p.agent_id) =>
        {
            m.set(Status::Busy, None, ts);
        }
        "Stop" | "StopFailure" | "Interrupt" | "SessionEnd" => m.set(Status::Idle, None, ts),
        _ => {}
    }
    true
}

/// True when this keyboard input answers the prompt the machine waits on:
/// Enter for any prompt, a single digit 1 to 9 for a permission dialog (its
/// options are numbered). Escape is left to the Interrupt event.
pub fn answers(prompt: Option<Prompt>, data: &str) -> bool {
    match prompt {
        None => false,
        Some(_) if data == "\r" || data == "\n" => true,
        Some(Prompt::Permission) => data.len() == 1 && matches!(data.as_bytes()[0], b'1'..=b'9'),
        Some(Prompt::Input) => false,
    }
}

/// Keyboard input to a tab at `now_ns`: a waiting machine answered becomes busy.
pub fn step_input(m: &mut Machine, data: &str, now_ns: u128) -> bool {
    if m.status != Status::Waiting || !answers(m.prompt, data) {
        return false;
    }
    m.last_ts_ns = m.last_ts_ns.max(now_ns);
    m.set(Status::Busy, None, now_ns);
    true
}

// ---------------------------------------------------------------------------
// Live state
// ---------------------------------------------------------------------------

/// A tab's machine, the pty pid it belongs to, and its transcript.
#[derive(Default)]
struct Tab {
    pid: Option<u32>,
    machine: Machine,
    transcript: Transcript,
    transcript_session: Option<String>,
    transcript_hint: Option<PathBuf>,
    cwd: Option<String>,
    settle_until: Option<Instant>,
    last_event_at_ms: i64,
}

/// What `hook_events_status` reports per live tab (dev driver).
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TabSource {
    pub tab_key: Option<String>,
    pub pid: u32,
    /// "hooks" once the tab delivered an event, else "poll".
    pub source: &'static str,
    pub events: u64,
    pub last_event: Option<String>,
    /// Epoch ms the last event was drained, 0 when none.
    pub last_event_at: i64,
    pub session_id: Option<String>,
    pub status: Option<&'static str>,
    pub waiting_for: Option<String>,
}

#[derive(Default)]
struct Inner {
    tabs: HashMap<String, Tab>,
}

/// Managed state: the hook paths (None when the install failed) and the
/// per-tab machines.
pub struct HookEvents {
    paths: Option<Paths>,
    projects_dir: Option<PathBuf>,
    inner: Mutex<Inner>,
    /// Set by `note_input` when it changed a machine.
    dirty: AtomicBool,
    logged: AtomicBool,
}

fn now_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

impl HookEvents {
    pub fn new(paths: Option<Paths>, projects_dir: Option<PathBuf>) -> Self {
        Self {
            paths,
            projects_dir,
            inner: Mutex::new(Inner::default()),
            dirty: AtomicBool::new(false),
            logged: AtomicBool::new(false),
        }
    }

    /// Install the hook files under the app data dir; logs and disables the
    /// hooks when that fails.
    pub fn setup() -> Self {
        let projects = crate::files::claude_dir().ok().map(|c| c.join("projects"));
        let paths = match crate::files::app_data_dir().map(|d| Paths::under(&d)) {
            Ok(paths) => match install(&paths) {
                Ok(()) => Some(paths),
                Err(e) => {
                    crate::watchdog::note(&format!("hook events: install failed: {e}"));
                    None
                }
            },
            Err(e) => {
                crate::watchdog::note(&format!("hook events: {e}"));
                None
            }
        };
        Self::new(paths, projects)
    }

    pub fn paths(&self) -> Option<&Paths> {
        self.paths.as_ref()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Forget tabs that are gone and reset a tab whose pty pid changed (a
    /// restart). `live` is (pid, tab key) per live pty.
    pub fn sync(&self, live: &[(u32, Option<String>)]) {
        let by_key: HashMap<&str, u32> = live
            .iter()
            .filter_map(|(pid, key)| Some((key.as_deref()?, *pid)))
            .collect();
        let mut inner = self.lock();
        inner
            .tabs
            .retain(|key, _| by_key.contains_key(key.as_str()));
        for (key, tab) in inner.tabs.iter_mut() {
            let pid = by_key[key.as_str()];
            match tab.pid {
                None => tab.pid = Some(pid),
                Some(old) if old != pid => {
                    *tab = Tab {
                        pid: Some(pid),
                        ..Tab::default()
                    }
                }
                _ => {}
            }
        }
    }

    /// Drain the spool into the machines. True when anything changed
    /// (including an answer key noted since the last call).
    pub fn drain(&self) -> bool {
        let dirty = self.dirty.swap(false, Ordering::SeqCst);
        let Some(paths) = &self.paths else {
            return dirty;
        };
        let (events, errors) = drain_dir(&paths.spool);
        if let Some(first) = errors.first()
            && !self.logged.swap(true, Ordering::SeqCst)
        {
            crate::watchdog::note(&format!(
                "hook events: dropped a malformed event file ({first}); further ones are not logged"
            ));
        }
        if events.is_empty() {
            return dirty;
        }
        let at_ms = ns_to_ms(now_ns());
        let mut inner = self.lock();
        for ev in &events {
            let tab = inner.tabs.entry(ev.tab.clone()).or_default();
            step(&mut tab.machine, ev);
            tab.last_event_at_ms = at_ms;
            tab.settle_until = Some(Instant::now() + SETTLE);
            if let Some(p) = non_empty(&ev.payload.transcript_path) {
                tab.transcript_hint = Some(PathBuf::from(p));
            }
            if let Some(cwd) = non_empty(&ev.payload.cwd) {
                tab.cwd = Some(cwd);
            }
        }
        true
    }

    /// Keyboard input written to a tab's pty (pty_write).
    pub fn note_input(&self, tab_key: &str, data: &str) {
        let mut inner = self.lock();
        if let Some(tab) = inner.tabs.get_mut(tab_key)
            && step_input(&mut tab.machine, data, now_ns())
        {
            self.dirty.store(true, Ordering::SeqCst);
        }
    }

    /// The activity of every tab driven by events: it delivered one since its
    /// pty started and knows its session. Refreshes the context gauge of tabs
    /// that had an event in the last `SETTLE`.
    pub fn activities(&self, live: &[(u32, Option<String>)]) -> Vec<TabActivity> {
        let mut inner = self.lock();
        let mut out = Vec::new();
        for (pid, key) in live {
            let Some(tab) = key.as_deref().and_then(|k| inner.tabs.get_mut(k)) else {
                continue;
            };
            if tab.pid != Some(*pid) || tab.machine.events == 0 {
                continue;
            }
            let Some(session) = tab.machine.session_id.clone() else {
                continue;
            };
            if tab.transcript_session.as_deref() != Some(session.as_str()) {
                tab.transcript = Transcript::default();
                tab.transcript_session = Some(session.clone());
            }
            if tab.settle_until.is_some_and(|t| Instant::now() < t)
                && let Some(projects) = &self.projects_dir
            {
                let hint = tab
                    .transcript_hint
                    .as_deref()
                    .filter(|p| transcript_allowed(projects, p, &session));
                tab.transcript
                    .refresh_with(projects, hint, tab.cwd.as_deref(), &session);
            } else if tab.settle_until.is_some() {
                tab.settle_until = None;
            }
            out.push(TabActivity {
                pid: *pid,
                session_id: session,
                status: tab.machine.status.as_str().to_owned(),
                waiting_for: tab.machine.waiting_for.clone(),
                status_updated_at: tab.machine.status_at_ms,
                context: tab.transcript.context.clone(),
            });
        }
        out
    }

    /// Pids driven by events (left out of the session-file poll).
    pub fn driven_pids(&self, live: &[(u32, Option<String>)]) -> HashSet<u32> {
        let inner = self.lock();
        live.iter()
            .filter(|(pid, key)| {
                key.as_deref()
                    .and_then(|k| inner.tabs.get(k))
                    .is_some_and(|t| {
                        t.pid == Some(*pid)
                            && t.machine.events > 0
                            && t.machine.session_id.is_some()
                    })
            })
            .map(|(pid, _)| *pid)
            .collect()
    }

    /// Per live tab: which source drives it and its last event.
    pub fn sources(&self, live: &[(u32, Option<String>)]) -> Vec<TabSource> {
        let driven = self.driven_pids(live);
        let inner = self.lock();
        live.iter()
            .map(|(pid, key)| {
                let tab = key
                    .as_deref()
                    .and_then(|k| inner.tabs.get(k))
                    .filter(|t| t.pid == Some(*pid));
                let m = tab.map(|t| &t.machine);
                TabSource {
                    tab_key: key.clone(),
                    pid: *pid,
                    source: if driven.contains(pid) {
                        "hooks"
                    } else {
                        "poll"
                    },
                    events: m.map_or(0, |m| m.events),
                    last_event: m.and_then(|m| m.last_event.clone()),
                    last_event_at: tab.map_or(0, |t| t.last_event_at_ms),
                    session_id: m.and_then(|m| m.session_id.clone()),
                    status: m.filter(|m| m.events > 0).map(|m| m.status.as_str()),
                    waiting_for: m.and_then(|m| m.waiting_for.clone()),
                }
            })
            .collect()
    }
}

/// A payload's transcript path is used only when it is `<projects>/*/<session>.jsonl`.
fn transcript_allowed(projects: &Path, p: &Path, session: &str) -> bool {
    p.is_absolute()
        && p.starts_with(projects)
        && p.file_name().and_then(|n| n.to_str()) == Some(&format!("{session}.jsonl"))
        && !p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HookInfo {
    /// The `--settings` file for Claude tabs; null when the hooks could not be installed.
    settings_path: Option<String>,
    spool: Option<String>,
}

/// Where the hook settings file and the spool are (null when not installed).
#[tauri::command]
pub async fn hook_events_info(state: tauri::State<'_, HookEvents>) -> Result<HookInfo, String> {
    let paths = state.paths();
    Ok(HookInfo {
        settings_path: paths.map(|p| p.settings.to_string_lossy().into_owned()),
        spool: paths.map(|p| p.spool.to_string_lossy().into_owned()),
    })
}

/// Per live pty: whether hooks or the poll drive it, and its last event.
#[tauri::command]
pub async fn hook_events_status(
    state: tauri::State<'_, HookEvents>,
    ptys: tauri::State<'_, crate::pty::PtyState>,
) -> Result<Vec<TabSource>, String> {
    Ok(state.sources(&ptys.live_tabs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Payloads captured from Claude Code 2.1.347 (`claude -p ... --settings`,
    // 2026-12-14), paths shortened. Notification is the documented shape:
    // headless runs show no dialogs.
    const SESSION_START: &str = r#"{"session_id": "f3f4e9bc-7d91-4f78-9077-897f5d8c0524", "transcript_path": "/home/me/.claude/projects/-tmp-work/f3f4e9bc-7d91-4f78-9077-897f5d8c0524.jsonl", "cwd": "/tmp/work", "hook_event_name": "SessionStart", "source": "startup"}"#;
    const SESSION_START_RESUME: &str = r#"{"session_id": "7ab36718-9085-4fd4-b14e-6d6ce3b97b71", "transcript_path": "/home/me/.claude/projects/-tmp-work/7ab36718-9085-4fd4-b14e-6d6ce3b97b71.jsonl", "cwd": "/tmp/work", "hook_event_name": "SessionStart", "source": "resume"}"#;
    const USER_PROMPT_SUBMIT: &str = r#"{"session_id": "f3f4e9bc-7d91-4f78-9077-897f5d8c0524", "transcript_path": "/home/me/.claude/projects/-tmp-work/f3f4e9bc-7d91-4f78-9077-897f5d8c0524.jsonl", "cwd": "/tmp/work", "prompt_id": "22f305a6-37c5-497e-a115-fb968111a0f9", "permission_mode": "auto", "hook_event_name": "UserPromptSubmit", "prompt": "Run the shell command: echo hi. Then reply ok."}"#;
    const PERMISSION_REQUEST: &str = r#"{"session_id": "7ab36718-9085-4fd4-b14e-6d6ce3b97b71", "transcript_path": "/home/me/.claude/projects/-tmp-work/7ab36718-9085-4fd4-b14e-6d6ce3b97b71.jsonl", "cwd": "/tmp/work", "prompt_id": "19a3b83c-9543-4216-b85a-6a5793101c48", "permission_mode": "default", "effort": {"level": "medium"}, "model": "claude-haiku-5-5", "context_window": {"context_window_size": 1000000}, "hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_input": {"command": "touch made-by-test.txt", "description": "Create empty file made-by-test.txt in working directory"}, "permission_suggestions": [{"type": "addDirectories", "directories": ["/tmp/work"], "destination": "session"}, {"type": "setMode", "mode": "acceptEdits", "destination": "session"}]}"#;
    const POST_TOOL_USE: &str = r#"{"session_id": "f3f4e9bc-7d91-4f78-9077-897f5d8c0524", "transcript_path": "/home/me/.claude/projects/-tmp-work/f3f4e9bc-7d91-4f78-9077-897f5d8c0524.jsonl", "cwd": "/tmp/work", "prompt_id": "22f305a6-37c5-497e-a115-fb968111a0f9", "permission_mode": "auto", "effort": {"level": "medium"}, "model": "claude-haiku-5-5", "context_window": {"context_window_size": 1000000}, "hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": {"command": "echo hi", "description": "Print hi"}, "tool_response": {"stdout": "hi", "stderr": "", "interrupted": false, "isImage": false, "noOutputExpected": false}, "tool_use_id": "toolu_01XEzMLxmgKo9KZNvS8Vw1oa", "duration_ms": 69}"#;
    const STOP: &str = r#"{"session_id": "f3f4e9bc-7d91-4f78-9077-897f5d8c0524", "transcript_path": "/home/me/.claude/projects/-tmp-work/f3f4e9bc-7d91-4f78-9077-897f5d8c0524.jsonl", "cwd": "/tmp/work", "prompt_id": "22f305a6-37c5-497e-a115-fb968111a0f9", "permission_mode": "auto", "effort": {"level": "medium"}, "model": "claude-haiku-5-5", "context_window": {"context_window_size": 1000000}, "hook_event_name": "Stop", "stop_hook_active": false, "last_assistant_message": "ok", "background_tasks": [], "session_crons": []}"#;
    const SESSION_END: &str = r#"{"session_id": "f3f4e9bc-7d91-4f78-9077-897f5d8c0524", "transcript_path": "/home/me/.claude/projects/-tmp-work/f3f4e9bc-7d91-4f78-9077-897f5d8c0524.jsonl", "cwd": "/tmp/work", "prompt_id": "22f305a6-37c5-497e-a115-fb968111a0f9", "hook_event_name": "SessionEnd", "reason": "other"}"#;
    const NOTIFICATION_PERMISSION: &str = r#"{"session_id": "7ab36718-9085-4fd4-b14e-6d6ce3b97b71", "transcript_path": "/home/me/.claude/projects/-tmp-work/7ab36718-9085-4fd4-b14e-6d6ce3b97b71.jsonl", "cwd": "/tmp/work", "hook_event_name": "Notification", "message": "Claude needs your permission to use Bash", "notification_type": "permission_prompt"}"#;
    const NOTIFICATION_IDLE: &str = r#"{"session_id": "f3f4e9bc-7d91-4f78-9077-897f5d8c0524", "transcript_path": "/x.jsonl", "cwd": "/tmp/work", "hook_event_name": "Notification", "message": "Claude is waiting for your input", "notification_type": "idle_prompt"}"#;

    const TAB: &str = "0b9c6a0e-5f1d-4c3e-9a63-2a7f2f3c1d11";

    fn file(tab: &str, ts: u128, json: &str) -> String {
        format!("{tab}\n{ts}\n{json}")
    }

    fn ev(ts: u128, json: &str) -> HookEvent {
        parse_event(&file(TAB, ts, json)).unwrap()
    }

    #[test]
    fn parses_captured_payloads() {
        let e = ev(5, PERMISSION_REQUEST);
        assert_eq!(e.tab, TAB);
        assert_eq!(e.ts_ns, 5);
        assert_eq!(e.name(), "PermissionRequest");
        assert_eq!(e.payload.tool_name.as_deref(), Some("Bash"));
        assert_eq!(
            e.payload.session_id.as_deref(),
            Some("7ab36718-9085-4fd4-b14e-6d6ce3b97b71")
        );
        assert_eq!(e.payload.agent_id, None);
        let s = ev(1, SESSION_START_RESUME);
        assert_eq!(s.payload.source.as_deref(), Some("resume"));
        let n = ev(1, NOTIFICATION_PERMISSION);
        assert_eq!(
            n.payload.notification_type.as_deref(),
            Some("permission_prompt")
        );
        // Unknown events parse (and are ignored by `step`); unknown fields too.
        let u = ev(1, r#"{"hook_event_name":"FutureThing","whatever":[1,2]}"#);
        assert_eq!(u.name(), "FutureThing");
    }

    #[test]
    fn rejects_malformed_files() {
        assert!(parse_event("").is_err());
        assert!(parse_event(&file("", 1, STOP)).is_err());
        assert!(parse_event(&file("bad key", 1, STOP)).is_err());
        assert!(parse_event(&format!("{TAB}\nnot-a-number\n{STOP}")).is_err());
        assert!(parse_event(&file(TAB, 1, "{broken")).is_err());
        assert!(parse_event(&file(TAB, 1, r#"{"session_id":"x"}"#)).is_err());
        assert!(parse_event(&file(TAB, 1, "[1,2]")).is_err());
    }

    #[test]
    fn a_turn_goes_busy_then_idle() {
        let mut m = Machine::default();
        assert!(step(&mut m, &ev(1_000_000, SESSION_START)));
        assert_eq!(m.status, Status::Idle);
        assert_eq!(
            m.session_id.as_deref(),
            Some("f3f4e9bc-7d91-4f78-9077-897f5d8c0524")
        );
        step(&mut m, &ev(2_000_000, USER_PROMPT_SUBMIT));
        assert_eq!((m.status, m.status_at_ms), (Status::Busy, 2));
        // A tool use while busy changes nothing.
        step(&mut m, &ev(3_000_000, POST_TOOL_USE));
        assert_eq!((m.status, m.status_at_ms), (Status::Busy, 2));
        step(&mut m, &ev(4_000_000, STOP));
        assert_eq!((m.status, m.status_at_ms), (Status::Idle, 4));
        assert_eq!(m.events, 4);
        assert_eq!(m.last_event.as_deref(), Some("Stop"));
        // A late PostToolUse (older than Stop) is skipped.
        assert!(!step(&mut m, &ev(3_500_000, POST_TOOL_USE)));
        assert_eq!(m.status, Status::Idle);
        assert_eq!(m.events, 4);
        step(&mut m, &ev(5_000_000, SESSION_END));
        assert_eq!(m.status, Status::Idle);
    }

    #[test]
    fn permission_waits_and_the_tool_result_resumes() {
        let mut m = Machine::default();
        step(&mut m, &ev(1, USER_PROMPT_SUBMIT));
        step(&mut m, &ev(2, PERMISSION_REQUEST));
        assert_eq!(m.status, Status::Waiting);
        assert_eq!(m.waiting_for.as_deref(), Some("permission to use Bash"));
        assert_eq!(m.prompt, Some(Prompt::Permission));
        // The notification for the same dialog brings its message.
        step(&mut m, &ev(3, NOTIFICATION_PERMISSION));
        assert_eq!(
            m.waiting_for.as_deref(),
            Some("Claude needs your permission to use Bash")
        );
        // A subagent's tool result does not answer the main thread's prompt.
        let sub = POST_TOOL_USE.replace(
            r#""hook_event_name""#,
            r#""agent_id": "agent-1", "hook_event_name""#,
        );
        step(&mut m, &ev(4, &sub));
        assert_eq!(m.status, Status::Waiting);
        step(&mut m, &ev(5, POST_TOOL_USE));
        assert_eq!(m.status, Status::Busy);
        assert_eq!((m.waiting_for.clone(), m.prompt), (None, None));
    }

    #[test]
    fn a_subagent_prompt_is_answered_by_its_own_tool_result() {
        let mut m = Machine::default();
        step(&mut m, &ev(1, USER_PROMPT_SUBMIT));
        let req = PERMISSION_REQUEST.replace(
            r#""hook_event_name""#,
            r#""agent_id": "agent-7", "hook_event_name""#,
        );
        step(&mut m, &ev(2, &req));
        assert_eq!(m.prompt_agent.as_deref(), Some("agent-7"));
        step(&mut m, &ev(3, POST_TOOL_USE));
        assert_eq!(m.status, Status::Waiting);
        let done = POST_TOOL_USE.replace(
            r#""hook_event_name""#,
            r#""agent_id": "agent-7", "hook_event_name""#,
        );
        step(&mut m, &ev(4, &done));
        assert_eq!(m.status, Status::Busy);
    }

    #[test]
    fn answer_keys_turn_a_prompt_busy() {
        let mut m = Machine::default();
        step(&mut m, &ev(10, USER_PROMPT_SUBMIT));
        step(&mut m, &ev(20, PERMISSION_REQUEST));
        // Arrows, Escape and terminal reports do not answer.
        for data in ["\x1b[B", "\x1b", "\x1b[I", "y", "12"] {
            assert!(!step_input(&mut m, data, 30), "{data:?}");
        }
        assert!(step_input(&mut m, "1", 40_000_000));
        assert_eq!((m.status, m.status_at_ms), (Status::Busy, 40));
        // The notification for that dialog, written before the key, is stale now.
        assert!(!step(&mut m, &ev(35_000_000, NOTIFICATION_PERMISSION)));
        assert_eq!(m.status, Status::Busy);
        // Busy or idle: keys change nothing.
        assert!(!step_input(&mut m, "\r", 50_000_000));
        // A question: Enter answers, digits are typed text.
        let ask = r#"{"session_id":"s","hook_event_name":"Notification","notification_type":"elicitation_dialog","message":"Server wants input"}"#;
        step(&mut m, &ev(60_000_000, ask));
        assert_eq!(m.waiting_for.as_deref(), Some("Server wants input"));
        assert!(!step_input(&mut m, "1", 61_000_000));
        assert!(step_input(&mut m, "\r", 62_000_000));
        assert_eq!(m.status, Status::Busy);
    }

    #[test]
    fn session_start_and_stop_paths() {
        let mut m = Machine::default();
        step(&mut m, &ev(1, USER_PROMPT_SUBMIT));
        // Auto compaction mid-turn keeps the turn busy.
        let compact = SESSION_START.replace(r#""startup""#, r#""compact""#);
        step(&mut m, &ev(2, &compact));
        assert_eq!(m.status, Status::Busy);
        // /clear starts a new session: idle, new id.
        let clear = SESSION_START.replace(r#""startup""#, r#""clear""#).replace(
            "f3f4e9bc-7d91-4f78-9077-897f5d8c0524",
            "11111111-2222-4333-8444-555555555555",
        );
        step(&mut m, &ev(3, &clear));
        assert_eq!(m.status, Status::Idle);
        assert_eq!(
            m.session_id.as_deref(),
            Some("11111111-2222-4333-8444-555555555555")
        );
        // idle_prompt only fixes a stuck busy.
        step(&mut m, &ev(4, NOTIFICATION_IDLE));
        assert_eq!(m.status, Status::Idle);
        step(&mut m, &ev(5, USER_PROMPT_SUBMIT));
        step(&mut m, &ev(6, NOTIFICATION_IDLE));
        assert_eq!(m.status, Status::Idle);
        for name in ["StopFailure", "Interrupt"] {
            step(&mut m, &ev(7, USER_PROMPT_SUBMIT));
            let json = format!(r#"{{"session_id":"s2","hook_event_name":"{name}"}}"#);
            step(&mut m, &ev(8, &json));
            assert_eq!(m.status, Status::Idle, "{name}");
        }
        // Unknown events count but change nothing.
        step(&mut m, &ev(9, USER_PROMPT_SUBMIT));
        step(&mut m, &ev(10, r#"{"hook_event_name":"FutureThing"}"#));
        assert_eq!(m.status, Status::Busy);
        assert_eq!(m.last_event.as_deref(), Some("FutureThing"));
    }

    #[test]
    fn settings_file_and_env() {
        let json: serde_json::Value =
            serde_json::from_str(&settings_json(Path::new("/d/it's/relay.sh"))).unwrap();
        let hooks = json["hooks"].as_object().unwrap();
        assert_eq!(json.as_object().unwrap().len(), 1, "only a hooks block");
        assert_eq!(hooks.len(), EVENTS.len());
        let h = &hooks["Stop"][0]["hooks"][0];
        assert_eq!(h["type"], "command");
        assert_eq!(h["async"], true);
        assert_eq!(h["command"], r"'/d/it'\''s/relay.sh'");

        assert!(valid_tab_key(TAB) && valid_tab_key("t_1"));
        assert!(!valid_tab_key("") && !valid_tab_key("a\nb") && !valid_tab_key("a b"));
        assert!(!valid_tab_key(&"a".repeat(129)));
        let spool = Path::new("/data/hooks/events");
        assert!(pty_env(None, true, Some(spool)).is_empty());
        assert_eq!(
            pty_env(Some("k"), false, Some(spool)),
            vec![("KANSEI_TAB".into(), "k".into())]
        );
        assert_eq!(
            pty_env(Some("k"), true, Some(spool)),
            vec![
                ("KANSEI_TAB".into(), "k".into()),
                ("KANSEI_EVENTS".into(), "/data/hooks/events".into())
            ]
        );
        assert_eq!(pty_env(Some("k"), true, None).len(), 1);
    }

    #[test]
    fn install_writes_private_files_and_empties_the_spool() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::under(tmp.path());
        fs::create_dir_all(&paths.spool).unwrap();
        fs::write(paths.spool.join("1.2.ev"), "old").unwrap();
        install(&paths).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&paths.script), 0o700);
        assert_eq!(mode(&paths.settings), 0o600);
        assert_eq!(mode(&paths.spool), 0o700);
        assert_eq!(fs::read_dir(&paths.spool).unwrap().count(), 0);
        assert_eq!(fs::read_to_string(&paths.script).unwrap(), RELAY_SH);
        // Idempotent.
        install(&paths).unwrap();
    }

    #[test]
    fn drain_reads_deletes_and_orders() {
        let tmp = tempfile::tempdir().unwrap();
        let spool = tmp.path();
        fs::write(spool.join("200.1.ev"), file(TAB, 200, STOP)).unwrap();
        fs::write(spool.join("100.1.ev"), file(TAB, 100, USER_PROMPT_SUBMIT)).unwrap();
        fs::write(spool.join("150.1.ev"), "garbage").unwrap();
        fs::write(spool.join(".300.1.tmp"), "in flight").unwrap();
        fs::write(spool.join("other.txt"), "not ours").unwrap();
        let (events, errors) = drain_dir(spool);
        assert_eq!(
            events.iter().map(|e| e.name()).collect::<Vec<_>>(),
            vec!["UserPromptSubmit", "Stop"]
        );
        assert_eq!(errors.len(), 1);
        let left: HashSet<String> = fs::read_dir(spool)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        // A fresh .tmp stays (a relay is writing it); unknown files are left alone.
        assert_eq!(
            left,
            [".300.1.tmp", "other.txt"]
                .map(String::from)
                .into_iter()
                .collect()
        );
        assert_eq!(drain_dir(spool).0.len(), 0);
        assert_eq!(drain_dir(&spool.join("missing")).0.len(), 0);
    }

    fn assistant_line(tokens: u64) -> String {
        format!(
            r#"{{"type":"assistant","message":{{"model":"m","usage":{{"input_tokens":{tokens}}}}}}}"#
        )
    }

    #[test]
    fn live_state_drives_tabs_by_events() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::under(tmp.path());
        install(&paths).unwrap();
        let projects = tmp.path().join("projects");
        let session = "f3f4e9bc-7d91-4f78-9077-897f5d8c0524";
        let tdir = projects.join("-tmp-work");
        fs::create_dir_all(&tdir).unwrap();
        let transcript = tdir.join(format!("{session}.jsonl"));
        fs::write(&transcript, assistant_line(1234) + "\n").unwrap();
        let hooks = HookEvents::new(Some(paths.clone()), Some(projects.clone()));
        let other = "1f1f1f1f-0000-4000-8000-000000000000";
        let live = vec![
            (200, Some(TAB.to_owned())),
            (300, Some(other.to_owned())),
            (400, None),
        ];
        hooks.sync(&live);
        assert!(!hooks.drain());
        assert!(hooks.activities(&live).is_empty());
        assert!(hooks.driven_pids(&live).is_empty());

        let start = SESSION_START.replace("/home/me/.claude/projects", &projects.to_string_lossy());
        fs::write(paths.spool.join("1.1.ev"), file(TAB, 1_000_000, &start)).unwrap();
        fs::write(
            paths.spool.join("2.1.ev"),
            file(TAB, 2_000_000, USER_PROMPT_SUBMIT),
        )
        .unwrap();
        assert!(hooks.drain());
        hooks.sync(&live);
        let list = hooks.activities(&live);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].pid, list[0].status.as_str()), (200, "busy"));
        assert_eq!(list[0].session_id, session);
        assert_eq!(list[0].context.as_ref().map(|c| c.tokens), Some(1234));
        assert_eq!(hooks.driven_pids(&live), HashSet::from([200]));

        hooks.note_input(TAB, "\r");
        assert!(!hooks.drain(), "Enter while busy changes nothing");
        fs::write(
            paths.spool.join("3.1.ev"),
            file(
                TAB,
                3_000_000,
                PERMISSION_REQUEST
                    .replace("7ab36718-9085-4fd4-b14e-6d6ce3b97b71", session)
                    .as_str(),
            ),
        )
        .unwrap();
        assert!(hooks.drain());
        assert_eq!(hooks.activities(&live)[0].status, "waiting");
        hooks.note_input(TAB, "2");
        assert!(hooks.drain(), "an answer key is a change");
        assert_eq!(hooks.activities(&live)[0].status, "busy");

        let sources = hooks.sources(&live);
        assert_eq!(sources.len(), 3);
        assert_eq!((sources[0].source, sources[0].events), ("hooks", 3));
        assert_eq!(sources[0].last_event.as_deref(), Some("PermissionRequest"));
        assert_eq!((sources[1].source, sources[2].source), ("poll", "poll"));

        // A restart (new pid for the same key) starts over on the poll.
        let restarted = vec![(201, Some(TAB.to_owned()))];
        hooks.sync(&restarted);
        assert!(hooks.activities(&restarted).is_empty());
        assert_eq!(hooks.sources(&restarted)[0].source, "poll");
        // A closed tab is forgotten.
        hooks.sync(&[]);
        assert!(hooks.lock().tabs.is_empty());
    }

    #[test]
    fn transcript_hint_must_be_the_sessions_file_under_projects() {
        let projects = Path::new("/h/.claude/projects");
        let s = "abc";
        assert!(transcript_allowed(
            projects,
            Path::new("/h/.claude/projects/-w/abc.jsonl"),
            s
        ));
        assert!(!transcript_allowed(
            projects,
            Path::new("/etc/abc.jsonl"),
            s
        ));
        assert!(!transcript_allowed(
            projects,
            Path::new("/h/.claude/projects/-w/other.jsonl"),
            s
        ));
        assert!(!transcript_allowed(
            projects,
            Path::new("/h/.claude/projects/../x/abc.jsonl"),
            s
        ));
        assert!(!transcript_allowed(projects, Path::new("rel/abc.jsonl"), s));
    }

    /// Run the relay with only `env` (plus PATH) and `stdin`.
    fn run_relay(script: &Path, env: &[(&str, &str)], stdin: &str) -> std::process::Output {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut cmd = Command::new("sh");
        cmd.arg(script)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().unwrap();
        // The no-op path may exit before reading; a broken pipe is fine.
        let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
        child.wait_with_output().unwrap()
    }

    #[test]
    fn relay_script_spools_one_event_or_does_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::under(tmp.path());
        install(&paths).unwrap();
        let spool = paths.spool.to_string_lossy().into_owned();

        // Without KANSEI_EVENTS: nothing written, nothing printed, exit 0.
        let out = run_relay(&paths.script, &[("KANSEI_TAB", TAB)], STOP);
        assert!(out.status.success());
        assert!(out.stdout.is_empty() && out.stderr.is_empty());
        assert_eq!(fs::read_dir(&paths.spool).unwrap().count(), 0);
        // KANSEI_EVENTS naming a missing directory: the same.
        let missing = tmp.path().join("nope").to_string_lossy().into_owned();
        let out = run_relay(
            &paths.script,
            &[("KANSEI_TAB", TAB), ("KANSEI_EVENTS", &missing)],
            STOP,
        );
        assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
        assert!(!tmp.path().join("nope").exists());

        // With it: one .ev file, private, that drains to the event.
        let before = now_ns();
        let out = run_relay(
            &paths.script,
            &[("KANSEI_TAB", TAB), ("KANSEI_EVENTS", &spool)],
            STOP,
        );
        assert!(out.status.success());
        assert!(out.stdout.is_empty() && out.stderr.is_empty());
        let names: Vec<String> = fs::read_dir(&paths.spool)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].ends_with(".ev"), "{names:?}");
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(paths.spool.join(&names[0]))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0);
        }
        let (events, errors) = drain_dir(&paths.spool);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].tab, TAB);
        assert_eq!(events[0].name(), "Stop");
        // The timestamp is the wall clock in ns (or whole seconds without %N).
        assert!(
            events[0].ts_ns + 1_000_000_000 >= before,
            "{} < {before}",
            events[0].ts_ns
        );

        // No tab key: the file is written but dropped as malformed on drain.
        run_relay(&paths.script, &[("KANSEI_EVENTS", &spool)], STOP);
        let (events, errors) = drain_dir(&paths.spool);
        assert!(events.is_empty());
        assert_eq!(errors.len(), 1);
    }
}
