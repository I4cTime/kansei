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
use std::io::Read;
use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use super::store;

const MAX_OPEN: usize = 4;
/// How long a child may take to end once its stdin is closed.
const GRACE: Duration = Duration::from_secs(2);
/// No end is reported sooner than this after the start: the webview has to
/// have the answer of `canvas_open_page` first.
const SETTLE: Duration = Duration::from_millis(300);
/// The last bytes of a child's stderr that are kept.
const TAIL: usize = 4096;

/// The limits of a page's scope. The kernel enforces them on every process in
/// it; going over the memory ends them all.
const LIMITS: [&str; 5] = [
    "MemoryMax=1G",
    "MemorySwapMax=0",
    "OOMPolicy=kill",
    "TasksMax=256",
    "CPUQuota=150%",
];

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
/// `asked`: Kansei ended it. `stderr` is the end of what it printed.
fn reason(asked: bool, code: Option<i32>, signal: Option<i32>, stderr: &str) -> Option<String> {
    let told = || {
        let last = |ours: bool| {
            stderr
                .lines()
                .rev()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(|line| line.strip_prefix("kansei: ").ok_or(line))
                .find_map(|line| match line {
                    Ok(line) => Some(line),
                    Err(line) => (!ours).then_some(line),
                })
        };
        last(true).or_else(|| last(false)).map(|line| {
            let line: String = line.chars().take(300).collect();
            line.trim_end_matches('.').to_owned()
        })
    };
    match (code, signal) {
        _ if asked => None,
        (Some(0), _) => None,
        // The kernel ends the scope this way when it is over its limit.
        (_, Some(libc::SIGKILL)) => Some("This page was stopped: it used too much memory".into()),
        (Some(code), _) => Some(format!(
            "Could not open the page: {}",
            told().unwrap_or_else(|| format!("its process ended with code {code}"))
        )),
        _ => Some("This page stopped working".into()),
    }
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

/// Read to the end and keep the last [`TAIL`] bytes: a child whose stderr is
/// not read would block.
fn tail(mut from: impl Read) -> String {
    let (mut kept, mut buf) = (Vec::new(), [0; 1024]);
    while let Ok(n @ 1..) = from.read(&mut buf) {
        kept.extend(&buf[..n]);
        kept.drain(..kept.len().saturating_sub(TAIL));
    }
    String::from_utf8_lossy(&kept).into_owned()
}

fn tail_in_background(stderr: Option<ChildStderr>) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    if let Some(stderr) = stderr {
        let _ = thread::Builder::new()
            .name("canvas-page-err".into())
            .spawn(move || tx.send(tail(stderr)));
    }
    rx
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

    /// Start the page of a card with `spawn`, whose child must have stdin and
    /// stderr piped. `on_end` gets the reason when it has ended.
    fn start(
        &self,
        key: Key,
        unit: String,
        spawn: impl FnOnce() -> Result<Child, String>,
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
        let stderr = tail_in_background(child.stderr.take());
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
                // Ends with the last process that could write to it.
                let stderr = stderr
                    .recv_timeout(Duration::from_secs(1))
                    .unwrap_or_default();
                lock(&all).remove(&key);
                *lock(&page.ended) = true;
                page.ended_cv.notify_all();
                let (code, signal) = status.map_or((None, None), |s| {
                    (s.code(), std::os::unix::process::ExitStatusExt::signal(&s))
                });
                let why = reason(page.asked.load(Ordering::SeqCst), code, signal, &stderr);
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
        on_start();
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

/// The command that shows `asset`. Its environment is the app's, without what
/// belongs to an AppImage (`program` sets its own again) or to a session.
fn command(systemd_run: &Path, args: &[OsString]) -> Command {
    let mut cmd = Command::new(systemd_run);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env_remove(super::ENV);
    for var in crate::pty::CLAUDE_SESSION_VARS {
        cmd.env_remove(var);
    }
    crate::pty::drop_appimage_vars(|var| {
        cmd.env_remove(var);
    });
    cmd
}

/// Open the window of a page card. Blocks: call it off the main thread.
pub fn open(app: &AppHandle, root: &Path, canvas_id: &str, card_id: &str) -> Result<(), String> {
    let fail = |why: &dyn std::fmt::Display| format!("Could not open the page: {why}");
    let (card, asset) = store::page(&super::canvas_dir(root, canvas_id)?, card_id)?;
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
            command(&systemd_run, &args)
                .spawn()
                .map_err(|e| fail(&format_args!("could not run systemd-run: {e}")))
        },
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
                "-p",
                "MemoryMax=1G",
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
    fn every_end_has_its_reason() {
        let noise = "Gtk-Message: x\nkansei: no user namespaces.\n\n(WebKit:1): warning\n";
        for (asked, code, signal, stderr, want) in [
            (false, Some(0), None, noise, None),
            (true, None, Some(libc::SIGKILL), "", None),
            (true, Some(4), None, noise, None),
            (
                false,
                None,
                Some(libc::SIGKILL),
                noise,
                Some("This page was stopped: it used too much memory"),
            ),
            (
                false,
                None,
                Some(libc::SIGTRAP),
                noise,
                Some("This page stopped working"),
            ),
            (false, None, None, "", Some("This page stopped working")),
            (
                false,
                Some(3),
                None,
                noise,
                Some("Could not open the page: no user namespaces"),
            ),
            // systemd-run itself.
            (
                false,
                Some(1),
                None,
                "Failed to connect to bus: No medium found\n",
                Some("Could not open the page: Failed to connect to bus: No medium found"),
            ),
            (
                false,
                Some(5),
                None,
                " \n",
                Some("Could not open the page: its process ended with code 5"),
            ),
        ] {
            let got = reason(asked, code, signal, stderr);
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

    #[test]
    fn stderr_is_kept_from_the_end() {
        let long = format!("{}\nlast", "x".repeat(3 * TAIL));
        let kept = tail(long.as_bytes());
        assert_eq!(kept.len(), TAIL);
        assert!(kept.ends_with("x\nlast"));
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
                command(Path::new("/bin/sh"), &["-c".into(), script.into()])
                    .spawn()
                    .map_err(|e| e.to_string())
            },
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
        let ended = start(&pages, key("a", "1"), "echo 'kansei: no luck' >&2; exit 3").unwrap();
        assert_eq!(
            ended.recv_timeout(SOON),
            Ok(Some("Could not open the page: no luck".into()))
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
            || panic!("started"),
            |_| {},
        );
        assert_eq!(res, Err("no".into()));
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
