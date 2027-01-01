//! PTY sessions (CONTRACT.md "PTY").
//!
//! Each pty owns three threads:
//! - reader: blocking reads from the master, forwards raw chunks over a channel;
//! - emitter: coalesces chunks for up to ~4 ms, emits `pty:data` (base64), and on
//!   EOF waits for the child and emits `pty:exit`;
//! - writer: drains a queue of input bytes into the master, so `pty_write` never
//!   blocks the main thread and keystrokes keep their order.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

/// How long the emitter waits for more output before flushing a chunk.
const COALESCE: Duration = Duration::from_millis(4);
/// Flush early once a coalesced chunk reaches this size.
const MAX_CHUNK: usize = 64 * 1024;
/// After `pty_kill`, escalate to SIGKILL if the child is still alive after this.
#[cfg(unix)]
const KILL_GRACE: Duration = Duration::from_secs(3);

pub struct PtyHandle {
    cwd: String,
    command: String,
    master: Box<dyn MasterPty + Send>,
    input: mpsc::Sender<Vec<u8>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    pid: Option<u32>,
    alive: Arc<AtomicBool>,
    /// The tab key the front end passed (`KANSEI_TAB`), for hook events.
    tab_key: Option<String>,
}

impl PtyHandle {
    fn terminate(&mut self) {
        if !self.alive.load(Ordering::SeqCst) {
            return;
        }
        // SIGHUP on unix, TerminateProcess on Windows.
        let _ = self.killer.kill();
        #[cfg(unix)]
        if let Some(pid) = self.pid {
            let alive = self.alive.clone();
            thread::spawn(move || {
                thread::sleep(KILL_GRACE);
                if alive.load(Ordering::SeqCst) {
                    // SAFETY: plain kill(2) on a pid we spawned and have not reaped
                    // (the emitter thread reaps it and flips `alive` first).
                    unsafe {
                        libc::kill(pid as libc::pid_t, libc::SIGKILL);
                    }
                }
            });
        }
    }
}

impl Drop for PtyHandle {
    fn drop(&mut self) {
        self.terminate();
    }
}

#[derive(Default)]
pub struct PtyState {
    next_id: AtomicU64,
    ptys: Mutex<HashMap<String, PtyHandle>>,
}

impl PtyState {
    /// Called on app exit: terminate every child.
    pub fn kill_all(&self) {
        let drained: Vec<PtyHandle> = match self.ptys.lock() {
            Ok(mut map) => map.drain().map(|(_, h)| h).collect(),
            Err(poisoned) => poisoned.into_inner().drain().map(|(_, h)| h).collect(),
        };
        drop(drained); // Drop -> terminate()
    }

    /// (pid, tab key) of every pty whose child still runs (the tab pids of
    /// CONTRACT.md "Tab status and context gauge"), ordered by pid.
    pub fn live_tabs(&self) -> Vec<(u32, Option<String>)> {
        let mut out: Vec<(u32, Option<String>)> = self
            .lock()
            .values()
            .filter(|h| h.alive.load(Ordering::SeqCst))
            .filter_map(|h| Some((h.pid?, h.tab_key.clone())))
            .collect();
        out.sort();
        out
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, PtyHandle>> {
        self.ptys.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[derive(Serialize)]
pub struct SpawnResult {
    id: String,
    pid: Option<u32>,
}

#[derive(Serialize)]
pub struct PtyInfo {
    id: String,
    cwd: String,
    command: String,
    alive: bool,
    pid: Option<u32>,
}

#[derive(Serialize, Clone)]
struct DataEvent<'a> {
    id: &'a str,
    data: String,
}

#[derive(Serialize, Clone)]
struct ExitEvent<'a> {
    id: &'a str,
    code: Option<i64>,
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.max(1),
        cols: cols.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Variables an AppImage runtime injects that must not leak into host programs
/// (they make host binaries load the bundle's libraries).
#[cfg(target_os = "linux")]
const APPIMAGE_VARS: &[&str] = &[
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "GST_PLUGIN_PATH",
    "GST_PLUGIN_PATH_1_0",
    "GST_PLUGIN_SYSTEM_PATH",
    "GST_PLUGIN_SYSTEM_PATH_1_0",
    "GST_PLUGIN_SCANNER",
    "GST_PLUGIN_SCANNER_1_0",
    "GST_REGISTRY",
    "GST_REGISTRY_1_0",
    "GTK_PATH",
    "GTK_EXE_PREFIX",
    "GTK_DATA_PREFIX",
    "GTK_IM_MODULE_FILE",
    "GDK_PIXBUF_MODULE_FILE",
    "GDK_PIXBUF_MODULEDIR",
    "GIO_MODULE_DIR",
    "GIO_EXTRA_MODULES",
    "GSETTINGS_SCHEMA_DIR",
    "PYTHONHOME",
    "PYTHONPATH",
    "PERLLIB",
    "QT_PLUGIN_PATH",
    "APPDIR",
    "APPIMAGE",
    "ARGV0",
    "OWD",
];

/// Claude Code's per-session markers. Dropped from every child Kansei starts
/// that may run `claude`, so it never thinks it is nested inside another session
/// (happens when Kansei itself is started from one, e.g. in dev).
pub const CLAUDE_SESSION_VARS: [&str; 11] = [
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
];

/// Call `drop_var` for each variable of [`APPIMAGE_VARS`] when Kansei runs from
/// an AppImage: for any host program it starts.
pub(crate) fn drop_appimage_vars(mut drop_var: impl FnMut(&str)) {
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPDIR").is_some() && std::env::var_os("APPIMAGE").is_some() {
        APPIMAGE_VARS.iter().for_each(|var| drop_var(var));
    }
    #[cfg(not(target_os = "linux"))]
    let _ = &mut drop_var;
}

fn sanitize_env(cmd: &mut CommandBuilder) {
    // Only the session markers are dropped; user-level CLAUDE_CODE_* settings
    // (for example provider switches) stay.
    for var in CLAUDE_SESSION_VARS {
        cmd.env_remove(var);
    }
    // Set again below for this tab; inherited, it is the canvas of the tab
    // Kansei itself was started from.
    cmd.env_remove(crate::canvas::ENV);
    drop_appimage_vars(|var| cmd.env_remove(var));

    #[cfg(target_os = "linux")]
    if let Some(appdir) =
        std::env::var_os("APPDIR").filter(|_| std::env::var_os("APPIMAGE").is_some())
    {
        // Drop the bundle's own entries from list-style variables.
        let appdir = Path::new(&appdir).to_path_buf();
        for var in ["PATH", "XDG_DATA_DIRS"] {
            if let Some(value) = std::env::var_os(var) {
                let kept: Vec<_> = std::env::split_paths(&value)
                    .filter(|p| !p.starts_with(&appdir))
                    .collect();
                if let Ok(joined) = std::env::join_paths(kept) {
                    cmd.env(var, joined);
                }
            }
        }
    }
}

/// Event sink for a pty session; the Tauri command forwards these to `app.emit`.
pub enum PtyEvent<'a> {
    Data { id: &'a str, data: String },
    Exit { id: &'a str, code: Option<i64> },
}

/// What a spawn adds to the plain command: the tab's key, and extra environment
/// (`KANSEI_TAB` and `KANSEI_EVENTS`, CONTRACT.md "Tab status and context
/// gauge"; `KANSEI_CANVAS`, CONTRACT.md "Canvas").
#[derive(Default)]
pub struct SpawnOptions {
    pub tab_key: Option<String>,
    pub env: Vec<(String, String)>,
}

// The pty commands are async so they run on the runtime's worker threads, never
// on the GTK main thread (a sync Tauri command runs there): fork/exec, ioctls
// and terminate() must not be able to stall the window.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn pty_spawn(
    app: AppHandle,
    state: State<'_, PtyState>,
    hooks: State<'_, crate::hook_events::HookEvents>,
    cwd: String,
    command: String,
    args: Vec<String>,
    cols: u16,
    rows: u16,
    tab_key: Option<String>,
    hook_events: Option<bool>,
    canvas_id: Option<String>,
) -> Result<SpawnResult, String> {
    if let Some(key) = &tab_key
        && !crate::hook_events::valid_tab_key(key)
    {
        return Err("tabKey must be 1 to 128 letters, digits, - or _".into());
    }
    if let Some(id) = &canvas_id
        && !crate::canvas::valid_canvas_id(id)
    {
        return Err("canvasId must be 1 to 128 letters, digits, - or _".into());
    }
    let mut env = crate::hook_events::pty_env(
        tab_key.as_deref(),
        hook_events == Some(true),
        hooks.paths().map(|p| p.spool.as_path()),
    );
    if let Some(id) = &canvas_id {
        // A terminal without a canvas beats no terminal.
        match crate::canvas::root().and_then(|root| crate::canvas::pty_env(&root, id)) {
            Ok(var) => env.push(var),
            Err(e) => crate::watchdog::note(&format!("pty spawn without a canvas: {e}")),
        }
    }
    let opts = SpawnOptions { env, tab_key };
    let root = std::path::PathBuf::from(&cwd);
    let hooked = if opts.env.iter().any(|(k, _)| k == "KANSEI_EVENTS") {
        " (hook events)"
    } else {
        ""
    };
    let what = format!("cwd {cwd} command {command} {}", args.join(" "))
        .trim_end()
        .to_string()
        + hooked;
    let spawned = spawn(&state, cwd, command, args, cols, rows, opts, move |ev| {
        // Emit fails only while the app shuts down; nobody is left to tell.
        let _ = match ev {
            PtyEvent::Data { id, data } => app.emit("pty:data", DataEvent { id, data }),
            PtyEvent::Exit { id, code } => {
                let code_s = code.map_or("none".into(), |c| c.to_string());
                crate::watchdog::note(&format!("pty exit id {id} code {code_s}"));
                app.emit("pty:exit", ExitEvent { id, code })
            }
        };
    });
    let id = spawned
        .inspect_err(|e| crate::watchdog::note(&format!("pty spawn failed, {what}: {e}")))?;
    // Project scope: files below a tab's cwd become reachable (CONTRACT.md).
    crate::files::register_project_root(&root);
    let pid = state.lock().get(&id).and_then(|h| h.pid);
    let pid_s = pid.map_or("none".into(), |p| p.to_string());
    crate::watchdog::note(&format!("pty spawn id {id} pid {pid_s} {what}"));
    Ok(SpawnResult { id, pid })
}

#[allow(clippy::too_many_arguments)]
pub fn spawn<F>(
    state: &PtyState,
    cwd: String,
    command: String,
    args: Vec<String>,
    cols: u16,
    rows: u16,
    opts: SpawnOptions,
    emit: F,
) -> Result<String, String>
where
    F: Fn(PtyEvent<'_>) + Send + 'static,
{
    if command.trim().is_empty() {
        return Err("command is empty".into());
    }
    if command.contains('\0') || args.iter().any(|a| a.contains('\0')) {
        return Err("command or args contain a NUL byte".into());
    }
    let cwd_path = Path::new(&cwd);
    if !cwd_path.is_absolute() {
        return Err(format!("cwd must be an absolute path: {cwd}"));
    }
    if !cwd_path.is_dir() {
        return Err(format!("cwd does not exist or is not a directory: {cwd}"));
    }

    let pair = native_pty_system()
        .openpty(size(cols, rows))
        .map_err(|e| format!("could not open a pty: {e}"))?;

    let mut cmd = CommandBuilder::new(&command);
    cmd.args(&args);
    cmd.cwd(cwd_path);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("KANSEI", "1");
    sanitize_env(&mut cmd);
    for (k, v) in &opts.env {
        cmd.env(k, v);
    }

    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("could not start {command}: {e}"))?;
    // Close our copy of the slave so the master sees EOF when the child exits.
    drop(pair.slave);

    let master = pair.master;
    let reader = master
        .try_clone_reader()
        .map_err(|e| format!("pty reader: {e}"));
    let writer = master.take_writer().map_err(|e| format!("pty writer: {e}"));
    let (mut reader, mut writer) = match (reader, writer) {
        (Ok(r), Ok(w)) => (r, w),
        (Err(e), _) | (_, Err(e)) => {
            let _ = child.kill();
            return Err(e);
        }
    };

    let id = (state.next_id.fetch_add(1, Ordering::SeqCst) + 1).to_string();
    let alive = Arc::new(AtomicBool::new(true));
    let killer = child.clone_killer();
    let pid = child.process_id();

    // Writer thread.
    let (input_tx, input_rx) = mpsc::channel::<Vec<u8>>();
    thread::Builder::new()
        .name(format!("pty-{id}-writer"))
        .spawn(move || {
            while let Ok(bytes) = input_rx.recv() {
                if writer
                    .write_all(&bytes)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        })
        .map_err(|e| format!("could not start writer thread: {e}"))?;

    // Reader thread.
    let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>();
    thread::Builder::new()
        .name(format!("pty-{id}-reader"))
        .spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if out_tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    // EIO on Linux once the slave side is closed.
                    Err(_) => break,
                }
            }
        })
        .map_err(|e| format!("could not start reader thread: {e}"))?;

    // Emitter thread: coalesce, emit, then reap the child.
    {
        let id = id.clone();
        let alive = alive.clone();
        thread::Builder::new()
            .name(format!("pty-{id}-emitter"))
            .spawn(move || {
                'outer: while let Ok(first) = out_rx.recv() {
                    let mut chunk = first;
                    let deadline = Instant::now() + COALESCE;
                    let mut closed = false;
                    while chunk.len() < MAX_CHUNK {
                        let now = Instant::now();
                        if now >= deadline {
                            break;
                        }
                        match out_rx.recv_timeout(deadline - now) {
                            Ok(more) => chunk.extend_from_slice(&more),
                            Err(RecvTimeoutError::Timeout) => break,
                            Err(RecvTimeoutError::Disconnected) => {
                                closed = true;
                                break;
                            }
                        }
                    }
                    emit(PtyEvent::Data {
                        id: &id,
                        data: B64.encode(&chunk),
                    });
                    if closed {
                        break 'outer;
                    }
                }
                let code = child.wait().ok().map(|s| i64::from(s.exit_code()));
                alive.store(false, Ordering::SeqCst);
                emit(PtyEvent::Exit { id: &id, code });
            })
            .map_err(|e| format!("could not start emitter thread: {e}"))?;
    }

    state.lock().insert(
        id.clone(),
        PtyHandle {
            cwd,
            command,
            master,
            input: input_tx,
            killer,
            pid,
            alive,
            tab_key: opts.tab_key,
        },
    );
    Ok(id)
}

#[tauri::command]
pub async fn pty_write(
    state: State<'_, PtyState>,
    hooks: State<'_, crate::hook_events::HookEvents>,
    id: String,
    data: String,
) -> Result<(), String> {
    let tab_key = {
        let map = state.lock();
        let handle = map.get(&id).ok_or_else(|| format!("pty not found: {id}"))?;
        if !handle.alive.load(Ordering::SeqCst) {
            return Err(format!("pty has exited: {id}"));
        }
        // Only the answer keys matter to the hook state (one byte or two).
        let key = handle.tab_key.clone().filter(|_| data.len() <= 2);
        handle
            .input
            .send(data.clone().into_bytes())
            .map_err(|_| format!("pty input closed: {id}"))?;
        key
    };
    if let Some(key) = tab_key {
        hooks.note_input(&key, &data);
    }
    Ok(())
}

#[tauri::command]
pub async fn pty_resize(
    state: State<'_, PtyState>,
    id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let map = state.lock();
    let handle = map.get(&id).ok_or_else(|| format!("pty not found: {id}"))?;
    handle
        .master
        .resize(size(cols, rows))
        .map_err(|e| format!("resize failed: {e}"))
}

#[tauri::command]
pub async fn pty_kill(state: State<'_, PtyState>, id: String) -> Result<(), String> {
    let handle = state
        .lock()
        .remove(&id)
        .ok_or_else(|| format!("pty not found: {id}"))?;
    drop(handle); // Drop -> terminate(), closes master and input queue
    Ok(())
}

#[tauri::command]
pub async fn pty_list(state: State<'_, PtyState>) -> Result<Vec<PtyInfo>, String> {
    Ok(pty_list_inner(&state))
}

fn pty_list_inner(state: &PtyState) -> Vec<PtyInfo> {
    let map = state.lock();
    let mut out: Vec<PtyInfo> = map
        .iter()
        .map(|(id, h)| PtyInfo {
            id: id.clone(),
            cwd: h.cwd.clone(),
            command: h.command.clone(),
            alive: h.alive.load(Ordering::SeqCst),
            pid: h.pid,
        })
        .collect();
    out.sort_by_key(|p| p.id.parse::<u64>().unwrap_or(u64::MAX));
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    enum Ev {
        Data(String, Vec<u8>),
        Exit(String, Option<i64>),
    }

    fn start(
        state: &PtyState,
        cwd: &str,
        cmd: &str,
        args: &[&str],
    ) -> (String, mpsc::Receiver<Ev>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let id = spawn(
            state,
            cwd.into(),
            cmd.into(),
            args.iter().map(|s| s.to_string()).collect(),
            80,
            24,
            SpawnOptions::default(),
            move |ev| {
                let ev = match ev {
                    PtyEvent::Data { id, data } => {
                        Ev::Data(id.to_string(), B64.decode(data).unwrap())
                    }
                    PtyEvent::Exit { id, code } => Ev::Exit(id.to_string(), code),
                };
                let _ = tx.lock().unwrap().send(ev);
            },
        )
        .unwrap();
        (id, rx)
    }

    /// Collect output until exit (or timeout). Returns (bytes, exit code).
    fn drain(rx: &mpsc::Receiver<Ev>, want_id: &str) -> (Vec<u8>, Option<Option<i64>>) {
        let mut out = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(Ev::Data(id, bytes)) => {
                    assert_eq!(id, want_id);
                    out.extend(bytes);
                }
                Ok(Ev::Exit(id, code)) => {
                    assert_eq!(id, want_id);
                    return (out, Some(code));
                }
                Err(_) => {}
            }
        }
        (out, None)
    }

    #[test]
    fn runs_command_with_env_and_exit_code() {
        let state = PtyState::default();
        let (id, rx) = start(
            &state,
            "/tmp",
            "sh",
            &[
                "-c",
                "printf '%s|%s|%s|%s' \"$TERM\" \"$COLORTERM\" \"$KANSEI\" \"$PWD\"; exit 3",
            ],
        );
        let (out, code) = drain(&rx, &id);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("xterm-256color|truecolor|1|/tmp"), "{text}");
        assert_eq!(code, Some(Some(3)));
        let info = &pty_list_inner(&state)[0];
        assert!(!info.alive);
        assert!(info.pid.is_some_and(|p| p > 0));
    }

    #[test]
    fn tab_env_reaches_child_and_live_tabs_has_the_key() {
        let state = PtyState::default();
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let mut env = crate::hook_events::pty_env(Some("tab-1"), true, Some(Path::new("/spool")));
        env.push((crate::canvas::ENV.into(), "/canvas/c1".into()));
        let id = spawn(
            &state,
            "/tmp".into(),
            "sh".into(),
            vec![
                "-c".into(),
                "printf '%s|%s|%s' \"$KANSEI_TAB\" \"$KANSEI_EVENTS\" \"$KANSEI_CANVAS\"; sleep 2"
                    .into(),
            ],
            80,
            24,
            SpawnOptions {
                tab_key: Some("tab-1".into()),
                env,
            },
            move |ev| {
                let ev = match ev {
                    PtyEvent::Data { id, data } => {
                        Ev::Data(id.to_string(), B64.decode(data).unwrap())
                    }
                    PtyEvent::Exit { id, code } => Ev::Exit(id.to_string(), code),
                };
                let _ = tx.lock().unwrap().send(ev);
            },
        )
        .unwrap();
        let live = state.live_tabs();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].1.as_deref(), Some("tab-1"));
        let (out, _) = drain(&rx, &id);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("tab-1|/spool|/canvas/c1"), "{text}");
        assert!(state.live_tabs().is_empty());
    }

    #[test]
    fn write_reaches_child_and_kill_ends_it() {
        let state = PtyState::default();
        let (id, rx) = start(&state, "/tmp", "cat", &[]);
        state
            .lock()
            .get(&id)
            .unwrap()
            .input
            .send(b"ping\n".to_vec())
            .unwrap();
        // Wait for the echo, then kill.
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !String::from_utf8_lossy(&seen).contains("ping") && Instant::now() < deadline {
            if let Ok(Ev::Data(_, b)) = rx.recv_timeout(Duration::from_millis(200)) {
                seen.extend(b);
            }
        }
        assert!(String::from_utf8_lossy(&seen).contains("ping"));
        let handle = state.lock().remove(&id).unwrap();
        drop(handle);
        let (_, code) = drain(&rx, &id);
        assert!(code.is_some(), "no exit event after kill");
        assert!(pty_list_inner(&state).is_empty());
    }

    #[test]
    fn rejects_bad_cwd_and_command() {
        let state = PtyState::default();
        let noop = |_: PtyEvent<'_>| {};
        assert!(
            spawn(
                &state,
                "/definitely/not/here".into(),
                "sh".into(),
                vec![],
                80,
                24,
                SpawnOptions::default(),
                noop
            )
            .is_err()
        );
        let none = SpawnOptions::default;
        assert!(
            spawn(
                &state,
                "relative".into(),
                "sh".into(),
                vec![],
                80,
                24,
                none(),
                noop
            )
            .is_err()
        );
        assert!(
            spawn(
                &state,
                "/tmp".into(),
                "".into(),
                vec![],
                80,
                24,
                none(),
                noop
            )
            .is_err()
        );
        let err = spawn(
            &state,
            "/tmp".into(),
            "no-such-binary-kansei".into(),
            vec![],
            80,
            24,
            SpawnOptions::default(),
            noop,
        )
        .unwrap_err();
        assert!(err.contains("could not start"), "{err}");
    }
}
