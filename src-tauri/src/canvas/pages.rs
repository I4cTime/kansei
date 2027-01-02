//! The windows of page cards, seen from the app: one child process per open
//! page (`kansei page-view`, [`super::page_view`]), started in a systemd scope
//! that limits its memory, tasks and CPU time.
//!
//! A child lives as long as the pipe to its stdin is open, so it ends when
//! Kansei does, however that happens. [`Pages::end_where`] closes the pipe and
//! kills what is left after [`GRACE`]. One thread per child waits for its exit,
//! clears its scope and reports the end.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use super::store;

/// How a helper ends when it was not simply closed.
pub(super) const NOT_ISOLATED: i32 = 3;
pub(super) const NO_VIEW: i32 = 4;
pub(super) const BAD_INPUT: i32 = 5;
pub(super) const OUT_OF_MEMORY: i32 = 6;
pub(super) const CRASHED: i32 = 7;
pub(super) const TOOK_SELECTION: i32 = 8;
/// Debug builds only: with this set, a helper prints every title its page gives
/// itself to stderr, so a probe page can report what it found.
pub(super) const PROBE: &str = "KANSEI_PAGE_PROBE";

const MAX_OPEN: usize = 4;
/// How long a child may take to end once its stdin is closed.
const GRACE: Duration = Duration::from_secs(2);
/// No end is reported sooner than this after the start: the webview has to
/// have the answer of `canvas_open_page` first.
const SETTLE: Duration = Duration::from_millis(300);

/// The limits of a page's scope. The kernel enforces them on every process in
/// it; going over the memory ends them all.
const LIMITS: [&str; 5] = [
    "MemoryMax=768M",
    "MemorySwapMax=0",
    "OOMPolicy=kill",
    "TasksMax=256",
    "CPUQuota=150%",
];

/// What a page's processes get of Kansei's environment, when it is set; also
/// everything that starts with one of [`PASSED_PREFIXES`]. A list of what may
/// pass, not of what may not: Kansei's own environment can hold tokens, and
/// some variables load code into a program or turn WebKit's sandbox off.
const PASSED: [&str; 16] = [
    "PATH",
    "HOME",
    "USER",
    "LANG",
    "LANGUAGE",
    "TZ",
    "XDG_RUNTIME_DIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_DATA_DIRS",
    "WAYLAND_DISPLAY",
    // For `systemd-run`; the helper drops it.
    "DBUS_SESSION_BUS_ADDRESS",
    "GTK_THEME",
    "GDK_SCALE",
    "GDK_DPI_SCALE",
    "KANSEI_NVIDIA_ENV",
];
const PASSED_PREFIXES: [&str; 2] = ["LC_", "XCURSOR_"];

type Vars = Vec<(OsString, OsString)>;

/// The environment of a page's processes, out of `vars`. `debug`: a debug
/// build, which may have the probe channel. On X11 WebKit would hand the page's
/// process the X socket, which separates nothing, so there has to be Wayland.
fn environment(
    vars: impl Iterator<Item = (OsString, OsString)>,
    debug: bool,
) -> Result<Vars, &'static str> {
    let passed = |name: &str| {
        PASSED.contains(&name)
            || PASSED_PREFIXES.iter().any(|p| name.starts_with(p))
            || (debug && name == PROBE)
    };
    // Inside an AppImage WebKit's own programs live under a mount in `/tmp`,
    // which the helper hides, and nobody has tried a bundle yet: refuse with a
    // reason that says so, not with a page that "stopped working".
    let mut bundled = false;
    let vars: Vars = vars
        .inspect(|(name, value)| bundled |= name == "APPIMAGE" && !value.is_empty())
        .filter(|(name, _)| name.to_str().is_some_and(passed))
        .collect();
    if bundled {
        return Err("page windows are not available in the AppImage yet");
    }
    let wayland =
        |(name, value): &(OsString, OsString)| name == "WAYLAND_DISPLAY" && !value.is_empty();
    if !vars.iter().any(wayland) {
        return Err("page windows need a Wayland session");
    }
    Ok(vars)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The arguments of `systemd-run` for one page. With `--scope` it becomes the
/// program it starts, so the child's pid is the page's own. No shell reads
/// this, and `--expand-environment=no` keeps a `$` in a title as it is.
fn argv(unit: &str, program: &Path, asset: &Path, title: &str) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--user",
        "--scope",
        "--quiet",
        "--collect",
        "--expand-environment=no",
    ]
    .map(Into::into)
    .into();
    args.push(format!("--unit={unit}").into());
    args.push("--description=Kansei page window".into());
    for limit in LIMITS {
        args.extend(["-p".into(), limit.into()]);
    }
    args.extend([
        "--".into(),
        program.into(),
        "page-view".into(),
        asset.into(),
        "--title".into(),
        title.into(),
    ]);
    args
}

/// What the card says about a page that ended; None after a normal close.
/// `asked`: Kansei ended it.
fn reason(asked: bool, code: Option<i32>, signal: Option<i32>) -> Option<String> {
    let why = match (code, signal) {
        _ if asked => return None,
        (Some(0), _) => return None,
        // The kernel ends the scope with SIGKILL when it is over its limit.
        (Some(OUT_OF_MEMORY), _) | (None, Some(libc::SIGKILL)) => {
            return Some("This page was stopped: it used too much memory".into());
        }
        (Some(TOOK_SELECTION), _) => {
            return Some("This page was stopped: it kept changing the selection".into());
        }
        (Some(CRASHED), _) | (None, _) => {
            return Some("This page stopped working".into());
        }
        (Some(NOT_ISOLATED), _) => "it could not be isolated on this system",
        (Some(NO_VIEW), _) => "the page view could not start",
        (Some(BAD_INPUT), _) => "the page file could not be read",
        // `systemd-run` itself (1), or GTK when it loses the compositor.
        _ => "the page window could not be started",
    };
    Some(format!("Could not open the page: {why}"))
}

/// An open page. Everything of a child ends with its scope.
struct Page {
    unit: String,
    child: Mutex<Child>,
    /// Taken to ask the child to end.
    stdin: Mutex<Option<ChildStdin>>,
    asked: AtomicBool,
    ended: Mutex<bool>,
    ended_cv: Condvar,
}

impl Page {
    fn ask(&self) {
        self.asked.store(true, Ordering::SeqCst);
        drop(lock(&self.stdin).take());
    }

    /// True once the child is gone and its scope is clear.
    fn wait_ended(&self, deadline: Instant) -> bool {
        let left = deadline.saturating_duration_since(Instant::now());
        let (ended, _) = self
            .ended_cv
            .wait_timeout_while(lock(&self.ended), left, |ended| !*ended)
            .unwrap_or_else(|p| p.into_inner());
        *ended
    }

    fn kill(&self) {
        // Does nothing once the child was reaped, so never hits another pid.
        let _ = lock(&self.child).kill();
    }

    /// Block until the child ended, then reap it.
    fn wait(&self) -> Option<ExitStatus> {
        let pid = lock(&self.child).id();
        // Waits without reaping and without the lock: the pid stays valid for
        // `kill` until the lock is held.
        loop {
            // SAFETY: waitid(2) on our own child, writing to a local.
            let res = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOWAIT)
            };
            let interrupted =
                res != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR);
            if !interrupted {
                break;
            }
        }
        lock(&self.child).wait().ok()
    }
}

/// Kill what is left in a scope. The child is the page's UI process; the
/// processes WebKit started end with it on their own, unless one hangs, and the
/// scope stays for as long as one does.
fn clear_scope(unit: &str) {
    let mut cmd = Command::new("systemctl");
    cmd.args(["--user", "--quiet", "kill", "--signal=SIGKILL", unit])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // "Unit not loaded": nothing was left.
        .stderr(Stdio::null());
    crate::pty::drop_appimage_vars(|var| {
        cmd.env_remove(var);
    });
    let _ = cmd.status();
}

/// Canvas id and card id.
type Key = (String, String);
type OpenPages = Arc<Mutex<HashMap<Key, Arc<Page>>>>;

/// The open pages.
#[derive(Default)]
pub struct Pages {
    open: OpenPages,
    next: AtomicU64,
}

impl Pages {
    /// A unit name no other page has, of this run or of another instance.
    fn unit(&self) -> String {
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        format!("kansei-page-{}-{n}.scope", std::process::id())
    }

    /// Start the page of a card with `spawn`, whose child must have stdin
    /// piped. `still_there` is asked once the page is on the list: a card that
    /// was deleted just before was not found open by its deletion, so the page
    /// is ended here. `on_end` gets the reason when it has ended.
    fn start(
        &self,
        key: Key,
        unit: String,
        spawn: impl FnOnce() -> Result<Child, String>,
        still_there: impl FnOnce() -> Result<(), String>,
        on_start: impl FnOnce(),
        on_end: impl FnOnce(Option<String>) + Send + 'static,
    ) -> Result<(), String> {
        // Held while the child starts, so two calls cannot both find room.
        let mut open = lock(&self.open);
        if open.contains_key(&key) {
            return Err("This page is already open".into());
        }
        if open.len() >= MAX_OPEN {
            return Err(format!("Close a page window first: {MAX_OPEN} are open"));
        }
        let mut child = spawn()?;
        let started = Instant::now();
        let page = Arc::new(Page {
            unit,
            stdin: Mutex::new(child.stdin.take()),
            child: Mutex::new(child),
            asked: AtomicBool::new(false),
            ended: Mutex::new(false),
            ended_cv: Condvar::new(),
        });
        let waiter = {
            let (page, key, all) = (page.clone(), key.clone(), self.open.clone());
            move || {
                let status = page.wait();
                clear_scope(&page.unit);
                lock(&all).remove(&key);
                *lock(&page.ended) = true;
                page.ended_cv.notify_all();
                let (code, signal) = status.map_or((None, None), |s| {
                    (s.code(), std::os::unix::process::ExitStatusExt::signal(&s))
                });
                let why = reason(page.asked.load(Ordering::SeqCst), code, signal);
                thread::sleep(SETTLE.saturating_sub(started.elapsed()));
                on_end(why);
            }
        };
        // In the map first: the waiter takes it out.
        open.insert(key.clone(), page.clone());
        let thread = thread::Builder::new()
            .name("canvas-page".into())
            .spawn(waiter);
        if let Err(e) = thread {
            open.remove(&key);
            page.kill();
            let _ = page.wait();
            return Err(format!("Could not open the page: {e}"));
        }
        // Still under the lock: the waiter needs it before it reports the end,
        // so the end cannot be told first.
        on_start();
        drop(open);
        if let Err(e) = still_there() {
            self.end_where(|canvas, card| (canvas, card) == (&key.0, &key.1));
            return Err(e);
        }
        Ok(())
    }

    fn take_asked(&self, which: impl Fn(&str, &str) -> bool) -> Vec<Arc<Page>> {
        let pages: Vec<_> = lock(&self.open)
            .iter()
            .filter(|((canvas, card), _)| which(canvas, card))
            .map(|(_, page)| page.clone())
            .collect();
        pages.iter().for_each(|page| page.ask());
        pages
    }

    /// Close the windows of the cards (canvas id, card id) `which` picks. Does
    /// not wait for them; a thread kills those that do not end in time.
    pub fn end_where(&self, which: impl Fn(&str, &str) -> bool) {
        let pages = self.take_asked(which);
        if pages.is_empty() {
            return;
        }
        let spawned = thread::Builder::new()
            .name("canvas-page-end".into())
            .spawn(move || finish(&pages));
        if let Err(e) = spawned {
            // Asked all the same.
            crate::watchdog::note(&format!("canvas: page windows not watched: {e}"));
        }
    }

    /// Close every window and wait for it. Called when the app exits.
    pub fn end_all(&self) {
        finish(&self.take_asked(|_, _| true));
    }
}

/// Wait for pages that were asked to end, and kill those that do not.
fn finish(pages: &[Arc<Page>]) {
    let deadline = Instant::now() + GRACE;
    for page in pages {
        if !page.wait_ended(deadline) {
            page.kill();
        }
    }
    // The scopes are cleared by the waiters, which end with the app.
    let deadline = Instant::now() + Duration::from_secs(1);
    for page in pages {
        page.wait_ended(deadline);
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct PageEvent {
    canvas_id: String,
    card_id: String,
    open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

fn emit(app: &AppHandle, (canvas_id, card_id): Key, open: bool, reason: Option<String>) {
    let event = PageEvent {
        canvas_id,
        card_id,
        open,
        reason,
    };
    // Emit fails only while the app shuts down; nobody is left to tell.
    let _ = app.emit("canvas:page", event);
}

/// The command for one page, with `vars` as its whole environment. What it
/// prints goes nowhere: a page could have a say in it.
fn command(systemd_run: &Path, args: &[OsString], vars: Vars) -> Command {
    let mut cmd = Command::new(systemd_run);
    cmd.args(args)
        .env_clear()
        .envs(vars)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

/// Open the window of a page card. Blocks: call it off the main thread.
pub fn open(app: &AppHandle, root: &Path, canvas_id: &str, card_id: &str) -> Result<(), String> {
    let fail = |why: &dyn std::fmt::Display| format!("Could not open the page: {why}");
    let canvas = super::canvas_dir(root, canvas_id)?;
    let (card, asset) = store::page(&canvas, card_id)?;
    let vars = environment(std::env::vars_os(), cfg!(debug_assertions)).map_err(|e| fail(&e))?;
    let pages = app.state::<Pages>();
    let unit = pages.unit();
    let key = (canvas_id.to_owned(), card_id.to_owned());
    let (started, ended) = ((app.clone(), key.clone()), (app.clone(), key.clone()));
    pages.start(
        key,
        unit.clone(),
        || {
            // No limits, no page.
            let systemd_run = crate::activity::in_path("systemd-run")
                .ok_or_else(|| fail(&"systemd-run was not found"))?;
            let program = super::own_program().map_err(|e| fail(&e))?;
            let args = argv(&unit, &program, &asset, &card.title);
            command(&systemd_run, &args, vars)
                .spawn()
                .map_err(|e| fail(&format_args!("could not run systemd-run: {e}")))
        },
        || store::page(&canvas, card_id).map(|_| ()),
        move || emit(&started.0, started.1, true, None),
        move |reason| {
            if let Some(why) = &reason {
                crate::watchdog::note(&format!("canvas: page {}: {why}", ended.1.1));
            }
            emit(&ended.0, ended.1, false, reason);
        },
    )
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn the_command_line_is_fixed_but_for_the_page() {
        for title in [
            "Plan",
            "a \"b\" 'c' ; rm -rf ~ | $(id) `id` ${HOME} $$ %h \\",
            "--property=MemoryMax=infinity",
            "-- caf\u{e9} \u{1f4a5}",
            "",
        ] {
            let args = argv(
                "kansei-page-1-0.scope",
                Path::new("/opt/Kansei 1.AppImage"),
                Path::new("/data/canvas/t/cards/c/asset"),
                title,
            );
            let want = [
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--expand-environment=no",
                "--unit=kansei-page-1-0.scope",
                "--description=Kansei page window",
                "-p",
                "MemoryMax=768M",
                "-p",
                "MemorySwapMax=0",
                "-p",
                "OOMPolicy=kill",
                "-p",
                "TasksMax=256",
                "-p",
                "CPUQuota=150%",
                "--",
                "/opt/Kansei 1.AppImage",
                "page-view",
                "/data/canvas/t/cards/c/asset",
                "--title",
                title,
            ];
            assert_eq!(args, want);
        }
    }

    #[test]
    fn only_listed_variables_reach_a_page() {
        let given = [
            ("PATH", "/usr/bin"),
            ("HOME", "/home/u"),
            ("WAYLAND_DISPLAY", "wayland-1"),
            ("XDG_RUNTIME_DIR", "/run/user/1"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/x"),
            ("LC_ALL", "C.UTF-8"),
            ("XCURSOR_SIZE", "24"),
            ("LANGUAGE", "en"),
            ("TZ", "UTC"),
            ("GDK_DPI_SCALE", "1.5"),
            ("KANSEI_PAGE_PROBE", "1"),
            ("GITHUB_TOKEN", "x"),
            ("SNAP", "x"),
            ("SNAP_NAME", "x"),
            ("SNAP_REVISION", "x"),
            ("LD_PRELOAD", "x"),
            ("LD_LIBRARY_PATH", "x"),
            ("GTK_MODULES", "x"),
            ("GST_PLUGIN_PATH", "x"),
            ("WEBKIT_ENABLE_DEBUG_PERMISSIONS_IN_SANDBOX", "1"),
            ("WAYLAND_SOCKET", "3"),
            ("KANSEI_CANVAS", "x"),
            ("PATH_X", "x"),
            ("XLC_ALL", "x"),
            ("home", "x"),
        ];
        let vars = |left_out: &'static str| {
            let set = given.iter().filter(move |(name, _)| *name != left_out);
            set.map(|(name, value)| ((*name).into(), (*value).into()))
        };
        let names = |debug| -> Vec<String> {
            let vars = environment(vars(""), debug).unwrap();
            vars.into_iter()
                .map(|(name, _)| name.into_string().unwrap())
                .collect()
        };
        let want = [
            "PATH",
            "HOME",
            "WAYLAND_DISPLAY",
            "XDG_RUNTIME_DIR",
            "DBUS_SESSION_BUS_ADDRESS",
            "LC_ALL",
            "XCURSOR_SIZE",
            "LANGUAGE",
            "TZ",
            "GDK_DPI_SCALE",
        ];
        assert_eq!(names(false), want);
        assert_eq!(names(true), [&want[..], &["KANSEI_PAGE_PROBE"]].concat());

        let bundled = [
            ("WAYLAND_DISPLAY".into(), "wayland-1".into()),
            ("APPIMAGE".into(), "/opt/Kansei.AppImage".into()),
        ];
        assert_eq!(
            environment(bundled.into_iter(), false),
            Err("page windows are not available in the AppImage yet")
        );

        let no_wayland = Err("page windows need a Wayland session");
        assert_eq!(environment(vars("WAYLAND_DISPLAY"), true), no_wayland);
        let empty = [("WAYLAND_DISPLAY".into(), "".into())];
        assert_eq!(environment(empty.into_iter(), true), no_wayland);
    }

    /// The child sees the given variables and nothing of this process.
    #[test]
    fn the_environment_is_replaced() {
        let vars = vec![("LC_ALL".into(), "C".into())];
        let out = command(Path::new("/usr/bin/env"), &[], vars)
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "LC_ALL=C\n");
    }

    #[test]
    fn every_end_has_its_reason() {
        let memory = Some("This page was stopped: it used too much memory");
        let stopped = Some("This page stopped working");
        for (asked, code, signal, want) in [
            (false, Some(0), None, None),
            (true, None, Some(libc::SIGKILL), None),
            (true, Some(4), None, None),
            (true, Some(7), None, None),
            (false, Some(6), None, memory),
            (false, None, Some(libc::SIGKILL), memory),
            (false, Some(7), None, stopped),
            (
                false,
                Some(8),
                None,
                Some("This page was stopped: it kept changing the selection"),
            ),
            (false, None, Some(libc::SIGTRAP), stopped),
            (false, None, None, stopped),
            (
                false,
                Some(3),
                None,
                Some("Could not open the page: it could not be isolated on this system"),
            ),
            (
                false,
                Some(4),
                None,
                Some("Could not open the page: the page view could not start"),
            ),
            (
                false,
                Some(5),
                None,
                Some("Could not open the page: the page file could not be read"),
            ),
            (
                false,
                Some(1),
                None,
                Some("Could not open the page: the page window could not be started"),
            ),
        ] {
            let got = reason(asked, code, signal);
            assert_eq!(got.as_deref(), want, "{code:?} {signal:?}");
        }
    }

    #[test]
    fn the_event_has_the_contract_shape() {
        let event = |open, reason: Option<&str>| {
            serde_json::to_value(PageEvent {
                canvas_id: "a".into(),
                card_id: "b".into(),
                open,
                reason: reason.map(Into::into),
            })
            .unwrap()
        };
        assert_eq!(
            event(false, None),
            serde_json::json!({ "canvasId": "a", "cardId": "b", "open": false })
        );
        assert_eq!(event(false, Some("x"))["reason"], "x");
    }

    fn key(canvas: &str, card: &str) -> Key {
        (canvas.into(), card.into())
    }

    /// Start `sh -c script` as the page of a card.
    fn start(
        pages: &Pages,
        key: Key,
        script: &str,
    ) -> Result<mpsc::Receiver<Option<String>>, String> {
        let (tx, rx) = mpsc::channel();
        pages.start(
            key,
            // No such unit: clearing it does nothing.
            "kansei-page-test.scope".into(),
            || {
                let vars = std::env::vars_os().filter(|(name, _)| name == "PATH");
                let args = ["-c".into(), script.into()];
                command(Path::new("/bin/sh"), &args, vars.collect())
                    .spawn()
                    .map_err(|e| e.to_string())
            },
            || Ok(()),
            || {},
            move |reason| tx.send(reason).unwrap(),
        )?;
        Ok(rx)
    }

    const SOON: Duration = Duration::from_secs(10);

    #[test]
    fn four_pages_at_a_time_and_each_once() {
        let pages = Pages::default();
        // `cat` ends at the end of its stdin, as the page's process does.
        let open = |canvas, card| start(&pages, key(canvas, card), "exec cat");
        let a: Vec<_> = ["1", "2", "3"].map(|c| open("a", c).unwrap()).into();
        let other = open("b", "1").unwrap();
        assert_eq!(open("a", "2").unwrap_err(), "This page is already open");
        let full = "Close a page window first: 4 are open";
        assert_eq!(open("b", "2").unwrap_err(), full);

        pages.end_where(|canvas, card| canvas == "a" && card == "2");
        assert_eq!(a[1].recv_timeout(SOON), Ok(None));
        let again = open("a", "2").unwrap();
        assert_eq!(open("b", "2").unwrap_err(), full);

        pages.end_where(|canvas, _| canvas == "a");
        for ended in [&a[0], &a[2], &again] {
            assert_eq!(ended.recv_timeout(SOON), Ok(None));
        }
        assert!(other.try_recv().is_err());
        pages.end_all();
        assert!(lock(&pages.open).is_empty());
        assert_eq!(other.recv_timeout(SOON), Ok(None));
    }

    #[test]
    fn a_page_that_ends_on_its_own_says_why() {
        let pages = Pages::default();
        let begun = Instant::now();
        let ended = start(&pages, key("a", "1"), "exit 3").unwrap();
        assert_eq!(
            ended.recv_timeout(SOON),
            Ok(Some(
                "Could not open the page: it could not be isolated on this system".into()
            ))
        );
        assert!(begun.elapsed() >= SETTLE);
        let ended = start(&pages, key("a", "1"), "kill -9 $$").unwrap();
        assert_eq!(
            ended.recv_timeout(SOON),
            Ok(Some(
                "This page was stopped: it used too much memory".into()
            ))
        );
        assert!(lock(&pages.open).is_empty());

        let res = pages.start(
            key("a", "1"),
            "x".into(),
            || Err("no".into()),
            || panic!("asked"),
            || panic!("started"),
            |_| {},
        );
        assert_eq!(res, Err("no".into()));
        assert!(lock(&pages.open).is_empty());
    }

    /// The deletion came before the page was on the list, so it ended nothing.
    #[test]
    fn a_page_whose_card_went_meanwhile_is_ended() {
        let pages = Pages::default();
        let (tx, rx) = mpsc::channel();
        let started = tx.clone();
        let res = pages.start(
            key("a", "1"),
            "kansei-page-test.scope".into(),
            || {
                command(Path::new("/bin/cat"), &[], Vec::new())
                    .spawn()
                    .map_err(|e| e.to_string())
            },
            || Err("no such card".into()),
            move || started.send(Some("started".into())).unwrap(),
            move |reason| tx.send(reason).unwrap(),
        );
        assert_eq!(res, Err("no such card".into()));
        // Told as opened, then as closed.
        assert_eq!(rx.recv_timeout(SOON), Ok(Some("started".into())));
        assert_eq!(rx.recv_timeout(SOON), Ok(None));
        assert!(lock(&pages.open).is_empty());
    }

    #[test]
    fn a_page_that_does_not_end_is_killed() {
        let pages = Pages::default();
        let ended = start(&pages, key("a", "1"), "exec sleep 60").unwrap();
        let begun = Instant::now();
        pages.end_all();
        assert!(begun.elapsed() >= GRACE);
        // Asked for, so no reason.
        assert_eq!(ended.recv_timeout(SOON), Ok(None));
        assert!(lock(&pages.open).is_empty());
    }
}
