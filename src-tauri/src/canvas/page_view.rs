//! `kansei page-view <file> --title <text>`: the window of one page card, in a
//! process of its own (CONTRACT.md "Page cards in a window of their own").
//!
//! The page is HTML with scripts that nobody vouches for. What keeps it in:
//! this process and everything it starts have no network device and see no
//! socket that answers for the network, the session or the system (namespaces
//! of their own, [`isolate`]), the scope it is started in ([`super::pages`])
//! has kernel limits, WebKit's own sandbox is on, and one content security
//! policy replaces whatever the page brings. Nothing of the app is here: no
//! Tauri, no message handler, no URI scheme. When one of these cannot be had,
//! the page is not shown.
//!
//! Exit codes: 0 closed, 3 could not isolate, 4 could not start the view, 5 bad
//! arguments or file, 6 the page used too much memory, 7 the page's process
//! ended by itself, 8 the page kept taking the primary selection. A line on stderr says why, for a run by hand.

use std::cell::{Cell, RefCell};
use std::ffi::{CString, OsString};
use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::net::ToSocketAddrs;
use std::os::fd::IntoRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, glib};
use webkit2gtk::{
    AuthenticationRequestExt, ColorChooserRequestExt, DownloadExt, FileChooserRequestExt,
    HardwareAccelerationPolicy, LoadEvent, MemoryPressureSettings, NavigationPolicyDecision,
    NavigationPolicyDecisionExt, NetworkProxyMode, NetworkProxySettings, PermissionRequestExt,
    PolicyDecision, PolicyDecisionExt, PolicyDecisionType, ResponsePolicyDecision,
    ResponsePolicyDecisionExt, Settings, SettingsExt, URIRequestExt, UserContentManager,
    WebContext, WebContextExt, WebProcessTerminationReason, WebView, WebViewExt,
    WebsiteDataManager, WebsiteDataManagerExt,
};

use super::pages::{
    BAD_INPUT, CRASHED, NO_VIEW, NOT_ISOLATED, OUT_OF_MEMORY, PROBE, TOOK_SELECTION,
};

/// Sockets that are files, which a network namespace does not hide. They all
/// go with `/run`; the self-test tries these by name. The first four answer
/// name lookups, and a looked up name can carry data out: WebKit resolves
/// `<link rel=dns-prefetch>` without asking any policy.
const HIDDEN: [&str; 5] = [
    "/run/systemd/resolve/io.systemd.Resolve",
    "/run/systemd/resolve/io.systemd.Resolve.Monitor",
    "/run/avahi-daemon/socket",
    "/run/nscd/socket",
    "/run/dbus/system_bus_socket",
];
/// A name only systemd-resolved knows, and answers by itself: looking it up
/// works where its socket can be reached and sends nothing anywhere.
const RESOLVED_NAME: &str = "_localdnsstub";
/// No socket has this name. With it WebKit finds no Wayland socket to give the
/// page's process.
const NO_DISPLAY: &str = "kansei-page-none";

/// Replaces every policy of the page. `sandbox` gives it an origin of its own,
/// so there is nothing stored or shared it could reach.
const CSP: &str = "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; \
    style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; \
    base-uri 'none'; form-action 'none'";
/// Nothing listens there, and the namespace has no device to reach it by.
const NO_PROXY: &str = "http://127.0.0.1:9";
/// In MB. WebKit ends a page over it; the scope's limit is for a page that
/// keeps WebKit from looking.
const MEMORY_LIMIT: u32 = 512;

const NOTICE: &str =
    "Page made by a tool. Do not type passwords here, and check anything you copy from it.";
/// The same with and without focus and in every theme: a theme may fade what is
/// in a window without focus until it is hard to read.
const NOTICE_CSS: &str = "*, *:backdrop { background: #2b2b2b; color: #f2f2f2; \
    border: 0 solid #e5a50a; border-bottom-width: 2px; padding: 6px 10px; \
    opacity: 1; text-shadow: none; transition: none; }";
const NOT_RESPONDING: &str = "This page is not responding";

/// What is left of the host's `/dev`: enough for WebKit, and nothing that
/// types (`uinput`), records or draws. The rest of it is writable for the user,
/// and a user namespace does not change that.
const DEVICES: [&str; 5] = ["null", "zero", "full", "random", "urandom"];

/// A selection made this long after real input is taken to be the user's doing:
/// it is given up like any other, but not held against the page.
const INPUT_COUNTS: Duration = Duration::from_millis(1000);
/// A page that took the primary selection this often by itself is ended.
const MAX_TAKES: u32 = 10;

/// The session bus, a cache outside the private one, and what would switch
/// WebKit's sandbox off or open an inspector port. Kansei passes only the first
/// on; the rest is for a start by hand.
const REMOVED_ENV: [&str; 5] = [
    "DBUS_SESSION_BUS_ADDRESS",
    "GST_REGISTRY",
    "WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS",
    "WEBKIT_INSPECTOR_SERVER",
    "WEBKIT_INSPECTOR_HTTP_SERVER",
];

/// An exit code and the line that says why.
type Failure = (i32, String);

/// `<file> --title <text>`, in that order and nothing else: only Kansei starts
/// this.
fn parse(args: &[OsString]) -> Option<(PathBuf, String)> {
    match args {
        [file, option, title] if option == "--title" => {
            let file = PathBuf::from(file);
            file.is_absolute()
                .then(|| (file, title.to_string_lossy().into_owned()))
        }
        _ => None,
    }
}

/// A map of one id to itself.
fn id_map(id: u32) -> String {
    format!("{id} {id} 1\n")
}

/// A connection to the compositor, made before its socket goes out of sight.
/// Closed on exec, so nothing this process starts has it.
fn connect_wayland(runtime: &Path) -> Result<UnixStream, String> {
    let display = std::env::var_os("WAYLAND_DISPLAY")
        .filter(|d| !d.is_empty())
        .ok_or("there is no Wayland session")?;
    // An absolute `display` replaces the directory.
    UnixStream::connect(runtime.join(display))
        .map_err(|e| format!("no connection to the Wayland session: {e}"))
}

/// mount(2).
fn mount(
    source: &str,
    target: &Path,
    kind: &str,
    flags: libc::c_ulong,
    options: &str,
) -> io::Result<()> {
    let target = CString::new(target.as_os_str().as_bytes())?;
    let (source, kind, options) = (
        CString::new(source)?,
        CString::new(kind)?,
        CString::new(options)?,
    );
    // SAFETY: four C strings that outlive the call.
    let res = unsafe {
        libc::mount(
            source.as_ptr(),
            target.as_ptr(),
            kind.as_ptr(),
            flags,
            options.as_ptr().cast(),
        )
    };
    match res {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Make the mount at `target` and all below it read-only. mount_setattr(2)
/// (Linux 5.12) and not a remount: that does one mount at a time and wants every
/// flag it has repeated.
fn make_read_only(target: &Path) -> io::Result<()> {
    const MOUNT_ATTR_RDONLY: u64 = 1;
    let target = CString::new(target.as_os_str().as_bytes())?;
    // `struct mount_attr`: set, clear, propagation, user namespace.
    let attr = [MOUNT_ATTR_RDONLY, 0, 0, 0];
    // SAFETY: a C string and a struct of the given size, both outlive the call.
    let res = unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::AT_RECURSIVE,
            attr.as_ptr(),
            size_of_val(&attr),
        )
    };
    match res {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// An empty directory in memory over `dir`. What is written there counts
/// towards the memory limit of the scope.
fn empty(dir: &Path, mode: &str) -> io::Result<()> {
    let flags = libc::MS_NOSUID | libc::MS_NODEV;
    let options = format!("size=64m,mode={mode}");
    mount("tmpfs", dir, "tmpfs", flags, &options)
}

/// Replace `/dev`. The new one is put together at `aside`, where the host's
/// nodes can still be named, and moved over the old one when it is complete.
fn small_dev(aside: &Path) -> io::Result<()> {
    DirBuilder::new().create(aside)?;
    empty(aside, "0755")?;
    let dev = Path::new("/dev");
    let bind = |from: &str, name: &str| {
        let node = aside.join(name);
        File::create(&node)?;
        let from = dev.join(from);
        let from = from.to_str().ok_or(io::ErrorKind::InvalidInput)?;
        mount(from, &node, "none", libc::MS_BIND, "")
    };
    for name in DEVICES {
        bind(name, name)?;
    }
    // `bwrap` gives up without this one.
    bind("null", "tty")?;
    for (name, mode) in [("shm", 0o1777), ("pts", 0o755)] {
        let dir = aside.join(name);
        DirBuilder::new().create(&dir)?;
        // Not when it is made: the umask would apply.
        std::fs::set_permissions(&dir, Permissions::from_mode(mode))?;
    }
    for (name, to) in [
        ("fd", ""),
        ("stdin", "/0"),
        ("stdout", "/1"),
        ("stderr", "/2"),
    ] {
        symlink(format!("/proc/self/fd{to}"), aside.join(name))?;
    }
    let from = aside.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    mount(from, dev, "none", libc::MS_MOVE, "")?;
    std::fs::remove_dir(aside)
}

/// Take what a page has no business with out of sight, in a mount namespace of
/// our own. Empty directories cover the places where programs keep their
/// sockets: `/run`, `/tmp`, `/var/tmp` and `original`, the session's runtime
/// directory, when that is elsewhere. All of it at once, so a service nobody
/// thought of is hidden too. `/dev` is a small one, `home` is read-only and has
/// no keys. Returns the new runtime directory, for user `uid`.
fn hide_host(original: &Path, home: &Path, uid: u32) -> Result<PathBuf, String> {
    let at = |what: &Path, e: io::Error| format!("{}: {e}", what.display());
    let cover = |dir: &Path, mode: &str| empty(dir, mode).map_err(|e| at(dir, e));
    // The kernel already keeps our mounts from going back to the namespace
    // this one was copied from, as another user namespace owns that one. This
    // also keeps later mounts from coming in.
    let root = Path::new("/");
    mount("none", root, "none", libc::MS_REC | libc::MS_PRIVATE, "").map_err(|e| at(root, e))?;
    // The working directory would still be the one below a new mount.
    std::env::set_current_dir(root).map_err(|e| at(root, e))?;
    let original = original.canonicalize().map_err(|e| at(original, e))?;

    // First the two that can be below one of the others.
    let run = Path::new("/run");
    if !original.starts_with(run) {
        cover(&original, "0700")?;
    }
    let text = home.to_str().ok_or("HOME is not text")?;
    // Only a mount can be made read-only, so it has to be one.
    mount(text, home, "none", libc::MS_BIND | libc::MS_REC, "").map_err(|e| at(home, e))?;
    for keys in [".ssh", ".gnupg"].map(|name| home.join(name)) {
        if keys.is_dir() {
            cover(&keys, "0700")?;
        }
    }
    make_read_only(home).map_err(|e| at(home, e))?;

    cover(run, "0755")?;
    cover(Path::new("/tmp"), "1777")?;
    let var_tmp = Path::new("/var/tmp");
    // A link leads to one of the above.
    if var_tmp.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        cover(var_tmp, "1777")?;
    }
    // Another name service, with its sockets in a place of its own.
    let sss = Path::new("/var/lib/sss/pipes");
    if sss.is_dir() {
        cover(sss, "0755")?;
    }
    small_dev(&run.join("dev")).map_err(|e| format!("/dev: {e}"))?;

    let users = run.join("user");
    let runtime = users.join(uid.to_string());
    for (dir, mode) in [(&users, 0o755), (&runtime, 0o700)] {
        DirBuilder::new()
            .mode(mode)
            .create(dir)
            .map_err(|e| at(dir, e))?;
    }
    Ok(runtime)
}

/// Every path below `dir`, parents first.
fn below(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut all = Vec::new();
    for entry in dir.read_dir()? {
        let entry = entry?;
        all.push(entry.path());
        if entry.file_type()?.is_dir() {
            all.extend(below(&entry.path())?);
        }
    }
    Ok(all)
}

/// What could still reach a name service, a bus, an input device or the files in
/// `home`. `buses`: where the session's could be. `run`: all there should be in
/// `/run`.
fn self_test(buses: [&Path; 2], run: [&Path; 3], home: &Path) -> Result<(), String> {
    let mut sockets = HIDDEN.iter().map(Path::new).chain(buses);
    if let Some(open) = sockets.find(|path| UnixStream::connect(path).is_ok()) {
        return Err(format!("{} still answers", open.display()));
    }
    if (RESOLVED_NAME, 0).to_socket_addrs().is_ok() {
        return Err("names are still looked up".into());
    }
    if let Some(open) = ["/dev/uinput", "/dev/snd"]
        .iter()
        .find(|path| File::open(path).is_ok())
    {
        return Err(format!("{open} still opens"));
    }
    let file = home.join(format!(".kansei-page-{}", std::process::id()));
    if File::create_new(&file).is_ok() {
        let _ = std::fs::remove_file(&file);
        return Err("the home folder can still be written to".into());
    }
    let found = below(Path::new("/run")).map_err(|e| format!("/run: {e}"))?;
    match found.iter().find(|path| !run.contains(&path.as_path())) {
        Some(other) => Err(format!("{} is still there", other.display())),
        None => Ok(()),
    }
}

/// Move this process into a user, a network, a mount and an IPC namespace of its
/// own.
/// What it starts later is in them too. There is no network device in the new
/// one (its loopback is not up either), and no socket of a service of the
/// session or the system; the compositor is reached over one connection made
/// before, which this returns.
///
/// Must run while the process has one thread, or the kernel refuses.
fn isolate() -> Result<UnixStream, String> {
    let dir = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .ok_or_else(|| format!("{name} is not set"))
    };
    let (original, home) = (dir("XDG_RUNTIME_DIR")?, dir("HOME")?);
    // Away from the terminal Kansei may have been started from. Fails for the
    // leader of a process group, which this is only when a shell started it.
    // SAFETY: no memory is involved.
    unsafe { libc::setsid() };
    let wayland = connect_wayland(&original)?;
    enter_namespaces().map_err(|e| format!("no namespaces: {e}"))?;
    // SAFETY: a getter that cannot fail.
    let runtime = hide_host(&original, &home, unsafe { libc::getuid() })?;
    let cache = runtime.join("cache");
    DirBuilder::new()
        .mode(0o700)
        .create(&cache)
        .map_err(|e| format!("{}: {e}", cache.display()))?;
    let set: [(&str, OsString); 6] = [
        ("WAYLAND_DISPLAY", NO_DISPLAY.into()),
        ("GDK_BACKEND", "wayland".into()),
        ("NO_AT_BRIDGE", "1".into()),
        // Without the GPU's nodes GTK's GL is Mesa's software one, which would
        // start two threads for every core: all there may be, on a large machine.
        ("LP_NUM_THREADS", "0".into()),
        ("XDG_RUNTIME_DIR", runtime.clone().into()),
        ("XDG_CACHE_HOME", cache.clone().into()),
    ];
    for (name, value) in set {
        // SAFETY: no thread has been started yet.
        unsafe { std::env::set_var(name, value) };
    }
    for name in REMOVED_ENV {
        // SAFETY: as above.
        unsafe { std::env::remove_var(name) };
    }
    drop_capabilities().map_err(|e| format!("capabilities: {e}"))?;
    self_test(
        [&original.join("bus"), &runtime.join("bus")],
        [Path::new("/run/user"), &runtime, &cache],
        &home,
    )?;
    Ok(wayland)
}

fn enter_namespaces() -> io::Result<()> {
    // SAFETY: getters that cannot fail. Asked first: in the new namespace both
    // are the overflow id until the maps are written.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let namespaces =
        libc::CLONE_NEWUSER | libc::CLONE_NEWNET | libc::CLONE_NEWNS | libc::CLONE_NEWIPC;
    // SAFETY: no memory is involved.
    if unsafe { libc::unshare(namespaces) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let write = |name: &str, text: &str| {
        OpenOptions::new()
            .write(true)
            .open(format!("/proc/self/{name}"))?
            .write_all(text.as_bytes())
    };
    // Without this the kernel refuses a gid map from a normal user.
    write("setgroups", "deny")?;
    write("uid_map", &id_map(uid))?;
    write("gid_map", &id_map(gid))
}

/// The new namespaces come with every capability over them. Nothing here needs
/// one; what this starts has none anyway.
fn drop_capabilities() -> io::Result<()> {
    // `_LINUX_CAPABILITY_VERSION_3` and "this process", then effective,
    // permitted and inheritable, twice 32 bits each.
    let (header, none) = ([0x2008_0522u32, 0], [0u32; 6]);
    // SAFETY: the kernel reads two structs of exactly these sizes.
    match unsafe { libc::syscall(libc::SYS_capset, header.as_ptr(), none.as_ptr()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The variable that makes WebKit leave its sandbox out or open it up, if the
/// environment has it. WebKit takes itself for a snap when all three are set.
fn weakens_sandbox(is_set: impl Fn(&str) -> bool) -> Option<&'static str> {
    const DEBUG: &str = "WEBKIT_ENABLE_DEBUG_PERMISSIONS_IN_SANDBOX";
    if ["SNAP", "SNAP_NAME", "SNAP_REVISION"]
        .iter()
        .all(|v| is_set(v))
    {
        return Some("SNAP");
    }
    is_set(DEBUG).then_some(DEBUG)
}

/// Make sure WebKit's sandbox will be there. WebKit leaves it out without a
/// word inside a container, and aborts when `bwrap` fails.
fn check_sandbox() -> Result<(), String> {
    if let Some(var) = weakens_sandbox(|var| std::env::var_os(var).is_some()) {
        return Err(format!("{var} is set, which weakens WebKit's sandbox"));
    }
    let container = ["/.flatpak-info", "/.dockerenv", "/run/.containerenv"]
        .iter()
        .find(|p| Path::new(p).exists());
    if let Some(marker) = container {
        return Err(format!("WebKit has no sandbox in a container ({marker})"));
    }
    for tool in ["bwrap", "xdg-dbus-proxy"] {
        if crate::activity::in_path(tool).is_none() {
            return Err(format!(
                "WebKit's sandbox needs {tool}, which was not found"
            ));
        }
    }
    let mut cmd = Command::new("bwrap");
    cmd.args(["--unshare-user", "--unshare-pid", "--die-with-parent"])
        .args(["--ro-bind", "/", "/", "--proc", "/proc", "--dev", "/dev"])
        .args(["--", "true"])
        .stdin(Stdio::null());
    crate::pty::drop_appimage_vars(|var| {
        cmd.env_remove(var);
    });
    match cmd.output() {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stderr);
            let why = text.lines().last().unwrap_or("bwrap failed");
            Err(format!("WebKit's sandbox cannot start: {why}"))
        }
        Err(e) => Err(format!("WebKit's sandbox cannot start: {e}")),
    }
}

/// What a page does not need and could misuse is off.
fn settings() -> Settings {
    let s = Settings::new();
    s.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Never);
    s.set_enable_webgl(false);
    s.set_enable_webrtc(false);
    s.set_enable_media_stream(false);
    s.set_enable_encrypted_media(false);
    s.set_enable_webaudio(false);
    s.set_enable_mediasource(false);
    s.set_enable_developer_extras(false);
    s.set_enable_html5_local_storage(false);
    s.set_enable_html5_database(false);
    s.set_enable_offline_web_application_cache(false);
    s.set_enable_page_cache(false);
    // Link pings and name prefetching have no working switch in WebKitGTK 2.54:
    // the policy stops the first, the missing name services the second.
    s.set_javascript_can_access_clipboard(false);
    s.set_javascript_can_open_windows_automatically(false);
    s.set_allow_file_access_from_file_urls(false);
    s.set_allow_universal_access_from_file_urls(false);
    s.set_allow_top_navigation_to_data_urls(false);
    s.set_allow_modal_dialogs(false);
    s.set_enable_fullscreen(false);
    s.set_enable_back_forward_navigation_gestures(false);
    s.set_enable_write_console_messages_to_stdout(false);
    s
}

/// A context that shares nothing with another one and keeps nothing on disk.
fn context() -> WebContext {
    let mut memory = MemoryPressureSettings::new();
    memory.set_memory_limit(MEMORY_LIMIT);
    memory.set_kill_threshold(1.0);
    memory.set_poll_interval(1.0);
    // For the network process; the builder below is for the page's.
    WebsiteDataManager::set_memory_pressure_settings(&mut memory);
    let data = WebsiteDataManager::new_ephemeral();
    let mut proxy = NetworkProxySettings::new(Some(NO_PROXY), &[]);
    data.set_network_proxy_settings(NetworkProxyMode::Custom, Some(&mut proxy));
    data.set_persistent_credential_storage_enabled(false);
    let context = WebContext::builder()
        .website_data_manager(&data)
        .memory_pressure_settings(&memory)
        .build();
    // Before the first view, or WebKit refuses.
    context.set_sandbox_enabled(true);
    context.connect_download_started(|_, download| download.cancel());
    context
}

/// Whether a navigation goes to `about:blank`, where `load_bytes` puts a page.
fn is_to_blank(decision: &PolicyDecision) -> bool {
    decision
        .downcast_ref::<NavigationPolicyDecision>()
        .and_then(|d| d.navigation_action())
        .and_then(|action| action.request())
        .and_then(|request| request.uri())
        .is_some_and(|uri| uri == "about:blank")
}

/// Everything a page can ask of its window gets a no.
fn refuse_all(view: &WebView) {
    let (opened, answered) = (Cell::new(false), Cell::new(false));
    view.connect_decide_policy(move |_, decision, kind| {
        let allowed = match kind {
            // The first one is the `load_bytes` below; nothing of the page has
            // run before it.
            PolicyDecisionType::NavigationAction => !opened.replace(true) && is_to_blank(decision),
            PolicyDecisionType::Response => {
                let main = decision
                    .downcast_ref::<ResponsePolicyDecision>()
                    .is_some_and(|d| d.is_main_frame_main_resource());
                main && !answered.replace(true)
            }
            _ => false,
        };
        if allowed {
            decision.use_();
        } else {
            decision.ignore();
        }
        true
    });
    view.connect_create(|_, _| None);
    view.connect_permission_request(|_, request| {
        request.deny();
        true
    });
    view.connect_context_menu(|_, _, _, _| true);
    view.connect_print(|_, _| true);
    view.connect_run_file_chooser(|_, request| {
        request.cancel();
        true
    });
    view.connect_run_color_chooser(|_, request| {
        request.cancel();
        true
    });
    view.connect_script_dialog(|_, _| true);
    view.connect_show_notification(|_, _| true);
    view.connect_enter_fullscreen(|_| true);
    view.connect_authenticate(|_, request| {
        request.cancel();
        true
    });
    // No file or text can be dropped into the page.
    view.drag_dest_unset();
    // Nor dragged out of it. Not right here: GTK still uses the drag after this
    // signal, and cancelling frees it. The button is still down by then.
    view.connect_drag_begin(|_, drag| {
        let drag = drag.clone();
        glib::idle_add_local_full(glib::Priority::HIGH, move || {
            drag.drag_cancel();
            glib::ControlFlow::Break
        });
    });
}

/// The bar that says what this window shows. The page cannot draw over it.
fn notice() -> Result<gtk::Label, glib::Error> {
    let css = gtk::CssProvider::new();
    css.load_from_data(NOTICE_CSS.as_bytes())?;
    let label = gtk::Label::new(Some(NOTICE));
    label.set_line_wrap(true);
    label.set_xalign(0.0);
    // Above the user's own style sheet; for this widget only.
    let first = gtk::STYLE_PROVIDER_PRIORITY_USER + 1;
    label.style_context().add_provider(&css, first);
    Ok(label)
}

/// How often the page took the primary selection by itself. WebKit hands a
/// page's selection to the desktop whenever a script makes one, with no click
/// and no focus, which replaces what the user has selected elsewhere.
#[derive(Default)]
struct Takes {
    input: Option<Instant>,
    count: u32,
}

impl Takes {
    /// True when nothing the user did just now explains a take.
    fn unprompted(&self, now: Instant) -> bool {
        let recent = |input| now.saturating_duration_since(input) < INPUT_COUNTS;
        !self.input.is_some_and(recent)
    }

    /// Count one; true when it was one too many.
    fn too_many(&mut self) -> bool {
        self.count += 1;
        self.count >= MAX_TAKES
    }
}

/// Input that can make a selection: buttons, a pointer that drags, keys, touch.
fn selects(event: &gdk::Event) -> bool {
    use gdk::EventType as T;
    match event.event_type() {
        T::ButtonPress | T::DoubleButtonPress | T::TripleButtonPress | T::ButtonRelease => true,
        T::KeyPress | T::TouchBegin | T::TouchUpdate | T::TouchEnd => true,
        T::MotionNotify => event
            .state()
            .is_some_and(|s| s.contains(gdk::ModifierType::BUTTON1_MASK)),
        _ => false,
    }
}

/// A source of the main loop that only looks: `ready` is asked before every
/// round, and `run` is called at once when it says yes.
#[repr(C)]
struct Watch {
    source: glib::ffi::GSource,
    /// Never freed: the source lasts as long as the process.
    hooks: *const Hooks,
}

struct Hooks {
    ready: Box<dyn Fn() -> bool>,
    run: Box<dyn Fn()>,
}

unsafe extern "C" fn watch_prepare(
    source: *mut glib::ffi::GSource,
    timeout: *mut i32,
) -> glib::ffi::gboolean {
    // SAFETY: GLib passes the source made in `watch` and a place for the
    // timeout; the hooks are never freed.
    unsafe {
        *timeout = -1;
        ((*(*source.cast::<Watch>()).hooks).ready)().into()
    }
}

unsafe extern "C" fn watch_dispatch(
    source: *mut glib::ffi::GSource,
    _: glib::ffi::GSourceFunc,
    _: glib::ffi::gpointer,
) -> glib::ffi::gboolean {
    // SAFETY: as above.
    unsafe { ((*(*source.cast::<Watch>()).hooks).run)() };
    glib::ffi::GTRUE
}

/// Add a [`Watch`] ahead of everything else in the main loop.
fn watch(hooks: Hooks) {
    static FUNCS: glib::ffi::GSourceFuncs = glib::ffi::GSourceFuncs {
        prepare: Some(watch_prepare),
        check: None,
        dispatch: Some(watch_dispatch),
        finalize: None,
        closure_callback: None,
        closure_marshal: None,
    };
    let hooks = Box::into_raw(Box::new(hooks));
    // SAFETY: GLib only reads the functions, and allocates a zeroed `Watch`,
    // which starts with its `GSource`. The context keeps a reference.
    unsafe {
        let source =
            glib::ffi::g_source_new((&raw const FUNCS).cast_mut(), size_of::<Watch>() as u32);
        (*source.cast::<Watch>()).hooks = hooks;
        glib::ffi::g_source_set_priority(source, 2 * glib::ffi::G_PRIORITY_HIGH);
        glib::ffi::g_source_attach(source, std::ptr::null_mut());
        glib::ffi::g_source_unref(source);
    }
}

/// Never let this window own the primary selection: give it up whenever the
/// page has it, and call `end_page` when the page keeps taking it by itself.
///
/// Not even a selection the user made in the page is kept. While GDK names
/// this process as the owner it cannot tell a take by the user from a later one
/// by a script, and a script that takes again and again can win the selection
/// back from another program (GDK drops the compositor's "cancelled" for a
/// source it has already replaced). So middle-click paste out of a page does
/// not work; Ctrl+C does.
///
/// The clear works because GDK then destroys its selection source, and the
/// compositor withdraws the offer with it.
///
/// GDK tells nobody on Wayland when this process takes a selection: its
/// owner-change event comes only with the keyboard focus and never names an
/// owner. What it does know is whether one of its own windows is the owner, so
/// that is asked in every round of the main loop, which is after WebKit took it
/// and before GDK sends that to the compositor.
fn guard_selection(view: &WebView, end_page: impl Fn() + 'static) {
    let takes = Rc::new(RefCell::new(Takes::default()));
    view.connect_event({
        let takes = takes.clone();
        move |_, event| {
            if selects(event) {
                takes.borrow_mut().input = Some(Instant::now());
            }
            glib::Propagation::Proceed
        }
    });
    let display = view.display();
    let clipboard = gtk::Clipboard::for_display(&display, &gdk::SELECTION_PRIMARY);
    watch(Hooks {
        ready: Box::new({
            move || {
                gdk::selection_owner_get_for_display(&display, &gdk::SELECTION_PRIMARY).is_some()
            }
        }),
        run: Box::new(move || {
            clipboard.clear();
            let mut takes = takes.borrow_mut();
            let end = takes.unprompted(Instant::now()) && takes.too_many();
            drop(takes);
            if end {
                end_page();
            }
        }),
    });
}

/// The bar above a page that does not answer, hidden until then. `stop_page`
/// ends the page.
fn unresponsive_bar(view: &WebView, stop_page: impl Fn() + 'static) -> gtk::Box {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    bar.set_margin(8);
    bar.pack_start(&gtk::Label::new(Some(NOT_RESPONDING)), false, false, 0);
    let stop = gtk::Button::with_label("Stop page");
    bar.pack_end(&stop, false, false, 0);
    bar.show_all();
    bar.hide();
    bar.set_no_show_all(true);
    stop.connect_clicked(move |_| stop_page());
    view.connect_is_web_process_responsive_notify({
        let bar = bar.clone();
        move |view| bar.set_visible(!view.is_web_process_responsive())
    });
    bar
}

/// End with Kansei: it holds the other end of stdin, which closes when it wants
/// this window gone and when it is gone itself.
fn quit_with_stdin() -> io::Result<()> {
    thread::Builder::new()
        .name("page-stdin".into())
        .spawn(|| {
            let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
            // Runs in the main loop, also when that has not started yet.
            glib::idle_add_once(gtk::main_quit);
            thread::sleep(Duration::from_secs(3));
            // The main loop hangs, and maybe nobody is left to kill this.
            // SAFETY: ends the process without running anything of it.
            unsafe { libc::_exit(0) };
        })
        .map(|_| ())
}

/// Show the page until its window is closed or stdin ends.
fn show(html: &[u8], title: &str, wayland: UnixStream) -> Result<(), Failure> {
    let no_view = |why: String| (NO_VIEW, why);
    // The window's class on Wayland, and on X11.
    glib::set_prgname(Some("kansei-page"));
    // GTK takes the connection over, and the variable out again. Set no sooner:
    // what was started until here has neither.
    // SAFETY: no thread has been started yet.
    unsafe { std::env::set_var("WAYLAND_SOCKET", wayland.into_raw_fd().to_string()) };
    gtk::init().map_err(|e| no_view(format!("could not open a window: {e}")))?;
    gdk::set_program_class("kansei-page");

    let context = context();
    if !context.is_sandbox_enabled() {
        return Err(no_view("WebKit's sandbox is not on".into()));
    }
    let view = WebView::builder()
        .web_context(&context)
        .user_content_manager(&UserContentManager::new())
        .settings(&settings())
        .default_content_security_policy(CSP)
        .build();
    if view.default_content_security_policy().as_deref() != Some(CSP) {
        return Err(no_view("the page's policy was not taken".into()));
    }
    refuse_all(&view);
    if cfg!(debug_assertions) && std::env::var_os(PROBE).is_some() {
        view.connect_title_notify(|view| {
            eprintln!("PROBE {}", view.title().unwrap_or_default());
        });
    }

    // The window is to go: what the page's process does from now on is not
    // its own doing.
    let asked = Rc::new(Cell::new(false));
    let close = {
        let asked = asked.clone();
        move || {
            asked.set(true);
            gtk::main_quit();
        }
    };
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let notice = notice().map_err(|e| no_view(format!("the notice: {e}")))?;
    content.pack_start(&notice, false, false, 0);
    let bar = unresponsive_bar(&view, close.clone());
    content.pack_start(&bar, false, false, 0);
    content.pack_start(&view, true, true, 0);
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    // The card's title, whatever the page calls itself.
    window.set_title(&format!("{title} - page"));
    window.set_default_size(900, 700);
    window.add(&content);
    window.connect_delete_event(move |_, _| {
        close();
        glib::Propagation::Stop
    });

    let loaded = Rc::new(Cell::new(false));
    view.connect_load_changed({
        let loaded = loaded.clone();
        move |_, event| {
            if event == LoadEvent::Committed {
                loaded.set(true);
            }
        }
    });
    let failure: Rc<Cell<Option<(i32, &str)>>> = Rc::default();
    view.connect_web_process_terminated({
        let (failure, asked) = (failure.clone(), asked.clone());
        move |_, why| {
            if asked.replace(true) {
                return;
            }
            failure.set(Some(match why {
                WebProcessTerminationReason::ExceededMemoryLimit => {
                    (OUT_OF_MEMORY, "the page used too much memory")
                }
                _ if !loaded.get() => (NO_VIEW, "WebKit's page process did not start"),
                _ => (CRASHED, "the page's process ended"),
            }));
            gtk::main_quit();
        }
    });

    guard_selection(&view, {
        let (failure, asked) = (failure.clone(), asked.clone());
        move || {
            if !asked.replace(true) {
                failure.set(Some((TOOK_SELECTION, "the page kept taking the selection")));
                gtk::main_quit();
            }
        }
    });

    quit_with_stdin().map_err(|e| no_view(format!("could not watch stdin: {e}")))?;
    view.load_bytes(
        &glib::Bytes::from(html),
        Some("text/html"),
        Some("utf-8"),
        None,
    );
    window.show_all();
    gtk::main();
    asked.set(true);
    view.terminate_web_process();
    match failure.take() {
        Some((code, why)) => Err((code, why.to_owned())),
        None => Ok(()),
    }
}

fn page_view(args: &[OsString]) -> Result<(), Failure> {
    let (file, title) = parse(args).ok_or((
        BAD_INPUT,
        "usage: kansei page-view <absolute path> --title <text>".to_owned(),
    ))?;
    let html = super::store::page_html(&file)
        .map_err(|e| (BAD_INPUT, format!("could not read the page: {e}")))?;
    let wayland =
        isolate().map_err(|e| (NOT_ISOLATED, format!("the page could not be isolated: {e}")))?;
    crate::nvidia_workarounds();
    check_sandbox().map_err(|e| (NO_VIEW, e))?;
    show(&html, &title, wayland)
}

/// Run `kansei page-view` with the arguments after it; returns the exit code.
/// Must be called before the process starts a thread.
pub fn run(args: &[OsString]) -> i32 {
    match page_view(args) {
        Ok(()) => 0,
        Err((code, why)) => {
            let _ = writeln!(io::stderr(), "kansei: {}", why.replace(['\n', '\r'], " "));
            code
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(Into::into).collect()
    }

    #[test]
    fn takes_a_file_and_a_title() {
        for title in ["T", "", "--title", "a\nb $HOME"] {
            assert_eq!(
                parse(&os(&["/a/asset", "--title", title])),
                Some(("/a/asset".into(), title.into()))
            );
        }
        for bad in [
            &[][..],
            &["/a"],
            &["/a", "--title"],
            &["a", "--title", "T"],
            &["--title", "T", "/a"],
            &["/a", "--name", "T"],
            &["/a", "--title", "T", "x"],
        ] {
            assert_eq!(parse(&os(bad)), None, "{bad:?}");
        }
    }

    /// Both end before anything is isolated or opened.
    #[test]
    fn bad_input_ends_with_its_code() {
        assert_eq!(run(&[]), BAD_INPUT);
        let tmp = tempfile::tempdir().unwrap();
        let asset = tmp.path().join("asset");
        let go = || run(&os(&[asset.to_str().unwrap(), "--title", "T"]));
        assert_eq!(go(), BAD_INPUT);
        let f = std::fs::File::create(&asset).unwrap();
        f.set_len(super::super::store::Kind::Page.cap() + 1)
            .unwrap();
        assert_eq!(go(), BAD_INPUT);
    }

    #[test]
    fn a_variable_that_weakens_the_sandbox_is_found() {
        let debug = "WEBKIT_ENABLE_DEBUG_PERMISSIONS_IN_SANDBOX";
        for (set, want) in [
            (&["PATH"][..], None),
            (&["SNAP", "SNAP_NAME"], None),
            (&["SNAP", "SNAP_NAME", "SNAP_REVISION"], Some("SNAP")),
            (&[debug], Some(debug)),
        ] {
            assert_eq!(weakens_sandbox(|var| set.contains(&var)), want, "{set:?}");
        }
    }

    #[test]
    fn only_takes_without_input_count_against_the_page() {
        let mut takes = Takes::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        // No input at all.
        assert!(takes.unprompted(at(1)));
        // Within a second of input, and after it.
        takes.input = Some(at(100));
        assert!(!takes.unprompted(at(100)));
        assert!(!takes.unprompted(at(1099)));
        assert!(takes.unprompted(at(1100)));
        assert!(takes.unprompted(at(60_000)));

        let ends: Vec<_> = (0..MAX_TAKES).filter(|_| takes.too_many()).collect();
        assert_eq!(ends, [MAX_TAKES - 1]);
    }

    #[test]
    fn lists_everything_below_a_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("a/b"));
        std::fs::create_dir(&a).unwrap();
        std::fs::write(&b, "").unwrap();
        // Not followed.
        let link = tmp.path().join("a/up");
        std::os::unix::fs::symlink(tmp.path(), &link).unwrap();
        let mut found = below(tmp.path()).unwrap();
        found.sort();
        assert_eq!(found, [a, b, link]);
        assert!(below(&tmp.path().join("none")).is_err());
    }

    #[test]
    fn an_id_maps_to_itself() {
        assert_eq!(id_map(1000), "1000 1000 1\n");
    }

    #[test]
    fn the_policy_is_the_one_of_the_contract() {
        assert_eq!(
            CSP,
            "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; base-uri 'none'; form-action 'none'"
        );
    }
}
