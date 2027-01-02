//! The Canvas pane's backend (CONTRACT.md "Canvas").
//!
//! Every tab owns a canvas, a directory `<data>/canvas/<canvasId>/`. Its cards
//! are `cards/<cardId>/` with a `card.json` and at most one content file,
//! `asset` ([`store`]); a media card names the user's file instead ([`media`]),
//! which [`media_server`] plays.
//! Producers are short-lived runs of this same binary
//! (`kansei show`, [`cli`]; the MCP server, [`mcp`]; the image hook, [`hook`])
//! which find their canvas in `$KANSEI_CANVAS`; they share nothing with the app
//! but the directory, so they work when it is not running. Claude tabs learn of
//! the last two from the files of [`wiring`]. The app notices new cards by polling ([`poll`]) and hands their
//! content to the webview over the `kcanvas` URI scheme ([`protocol`]). A page is
//! never drawn there: it gets a process with a window of its own ([`pages`] starts
//! it, [`page_view`] is what runs in it). Any other card can have a second window
//! of the app ([`popout`]).
//!
//! This module holds the paths and id rules, `setup`, `gc` and the commands.

mod chart;
pub mod cli;
mod clipboard;
pub mod hook;
mod image;
pub mod mcp;
mod media;
pub mod media_server;
#[cfg(target_os = "linux")]
pub mod page_view;
pub mod pages;
pub mod poll;
pub mod popout;
pub mod protocol;
mod store;
mod wiring;

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, Runtime, State, WebviewWindow};

use crate::files::{app_data_dir, blocking};
use store::CanvasCard;
pub use store::{plain_text, read_plain_file};

/// Set for every pty: the absolute path of the tab's canvas dir.
pub const ENV: &str = "KANSEI_CANVAS";
/// An empty file in a canvas dir that no open tab owns; its modification time
/// is when `gc` first saw the canvas without a tab.
const ORPHAN_MARKER: &str = ".orphaned";
/// `gc` keeps a canvas this long after it was marked.
const ORPHAN_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);

// ---------------------------------------------------------------------------
// Paths and ids
// ---------------------------------------------------------------------------

/// A part of `below`, the path of a file under its root, starts with a dot.
pub fn has_hidden_part(below: &Path) -> bool {
    below
        .iter()
        .any(|part| part.as_encoded_bytes().starts_with(b"."))
}

fn root_under(data_dir: &Path) -> PathBuf {
    data_dir.join("canvas")
}

/// `<appData>/canvas`, honouring `KANSEI_DATA_DIR` like the rest of the app.
pub fn root() -> Result<PathBuf, String> {
    Ok(root_under(&app_data_dir()?))
}

/// The tab key rule: nothing in it can be a path separator or a dot.
pub fn valid_canvas_id(id: &str) -> bool {
    crate::hook_events::valid_tab_key(id)
}

/// `<13 digit epoch ms>-<8 lowercase hex>`.
pub fn valid_card_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 22
        && b[..13].iter().all(u8::is_ascii_digit)
        && b[13] == b'-'
        && b[14..]
            .iter()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// The dir of a canvas. Every id from the webview goes through here.
fn canvas_dir(root: &Path, id: &str) -> Result<PathBuf, String> {
    if !valid_canvas_id(id) {
        return Err("canvasId must be 1 to 128 letters, digits, - or _".into());
    }
    Ok(root.join(id))
}

/// The canvas named by `$KANSEI_CANVAS`. The variable can be set by anything
/// that runs in the tab, so it is accepted only when it is a direct child of
/// `root` with a valid id, and not a symlink leading elsewhere.
fn canvas_from_env(root: &Path, value: Option<OsString>) -> Result<PathBuf, String> {
    let Some(value) = value.filter(|v| !v.is_empty()) else {
        return Err(format!("Not inside a Kansei tab: {ENV} is not set"));
    };
    let dir = PathBuf::from(value);
    let id_ok = dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(valid_canvas_id);
    let real = match fs::symlink_metadata(&dir) {
        Ok(m) => m.is_dir(),
        // `add` creates it.
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    };
    if !dir.is_absolute() || dir.parent() != Some(root) || !id_ok || !real {
        return Err(format!(
            "{ENV} is not a Kansei canvas: {}",
            dir.to_string_lossy()
        ));
    }
    // Rebuilt from the checked parts, so no `.` or doubled slash survives.
    Ok(dir.components().collect())
}

/// Create `dir` and its missing parents, readable by the user only.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

// ---------------------------------------------------------------------------
// Setup, pty env, gc
// ---------------------------------------------------------------------------

/// Create `<appData>/canvas/` (0700) and write the files Claude tabs are
/// started with. Called at every start; a failure is logged and the app goes
/// on without a canvas. `hooks` is None when the hook events are not set up.
pub fn setup(hooks: Option<&crate::hook_events::Paths>) {
    let res = root().and_then(|root| {
        setup_in(&root)
            .and_then(|()| wire(&root, own_program(), hooks))
            .map_err(|e| e.to_string())
    });
    if let Err(e) = res {
        crate::watchdog::note(&format!("canvas: setup failed: {e}"));
    }
}

/// Write the session files, or leave none: those of an earlier start name a
/// program that may be gone or another one by now.
fn wire(
    root: &Path,
    exe: io::Result<PathBuf>,
    hooks: Option<&crate::hook_events::Paths>,
) -> io::Result<()> {
    exe.and_then(|exe| wiring::write(root, &exe, hooks))
        .map_err(|e| {
            let left = match wiring::remove(root) {
                Ok(()) => String::new(),
                Err(e) => format!("; could not remove the old session files: {e}"),
            };
            io::Error::new(e.kind(), format!("no session files: {e}{left}"))
        })
}

/// [`program`] for this process.
fn own_program() -> io::Result<PathBuf> {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    Ok(program(
        std::env::current_exe()?,
        var("APPDIR"),
        var("APPIMAGE"),
    ))
}

/// The program to start for `canvas-mcp`, `canvas-hook` and `page-view`: `exe`, the
/// running one. Inside an AppImage that is a path in the temporary mount, which
/// is gone when the app quits and cannot find its bundled libraries from a tab;
/// the AppImage file itself passes its arguments on, so that is used instead.
/// The variables alone prove nothing, as a program started from another
/// AppImage inherits them: `exe` has to be inside `$APPDIR`.
fn program(exe: PathBuf, appdir: Option<PathBuf>, appimage: Option<PathBuf>) -> PathBuf {
    let mounted = appdir.is_some_and(|dir| is_inside(&exe, &dir));
    appimage
        .filter(|p| mounted && p.is_absolute() && crate::activity::is_executable(p))
        .unwrap_or(exe)
}

/// True when `path` is inside `dir` once the links of both are resolved.
fn is_inside(path: &Path, dir: &Path) -> bool {
    match (path.canonicalize(), dir.canonicalize()) {
        (Ok(path), Ok(dir)) => path.starts_with(dir),
        _ => false,
    }
}

fn setup_in(root: &Path) -> io::Result<()> {
    create_private_dir(root)?;
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))
}

/// Create the tab's canvas and return its pty env entry.
pub fn pty_env(root: &Path, id: &str) -> Result<(String, String), String> {
    let dir = canvas_dir(root, id)?;
    store::create_cards(&dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    Ok((ENV.to_owned(), dir.to_string_lossy().into_owned()))
}

fn older_than(t: SystemTime, now: SystemTime, age: Duration) -> bool {
    now.duration_since(t).is_ok_and(|d| d > age)
}

/// When the canvas was marked as an orphan, None while it is not. Anything but
/// a regular file at the marker's name is an error.
fn orphaned_at(marker: &Path) -> io::Result<Option<SystemTime>> {
    match fs::symlink_metadata(marker) {
        Ok(m) if m.is_file() => m.modified().map(Some),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Update the marker of one canvas; true when the canvas has been an orphan
/// for long enough to go.
fn orphan_expired(marker: &Path, owned: bool, now: SystemTime) -> io::Result<bool> {
    match (orphaned_at(marker)?, owned) {
        (None, true) => Ok(false),
        (Some(_), true) => fs::remove_file(marker).map(|()| false),
        // `create_new` never follows or replaces what is there.
        (None, false) => OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(marker)
            .map(|_| false),
        (Some(since), false) => Ok(older_than(since, now, ORPHAN_AGE)),
    }
}

/// What a [`gc`] run did.
#[derive(Default)]
struct Swept {
    /// How many canvases went.
    removed: usize,
    /// Markers that could not be used, with the reason; their canvases stay.
    bad_markers: Vec<(PathBuf, String)>,
}

/// Mark every canvas not in `keep`, remove those marked more than 14 days ago
/// and unmark those in `keep`. Sweep the stale `.tmp-*` dirs of the canvases
/// that stay. Names that are not canvas ids are left alone.
fn gc(root: &Path, keep: &HashSet<String>, now: SystemTime) -> Swept {
    let mut swept = Swept::default();
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name();
        let Some(id) = name.to_str().filter(|n| valid_canvas_id(n)) else {
            continue;
        };
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let dir = e.path();
        let marker = dir.join(ORPHAN_MARKER);
        match orphan_expired(&marker, keep.contains(id), now) {
            Ok(true) => {
                swept.removed += usize::from(fs::remove_dir_all(&dir).is_ok());
                continue;
            }
            Ok(false) => {}
            Err(why) => swept.bad_markers.push((marker, why.to_string())),
        }
        if let Ok(Some(cards)) = store::real_cards(&dir) {
            store::sweep_tmp(&cards, now);
        }
    }
    swept
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ChangedEvent<'a> {
    canvas_id: &'a str,
}

/// Tell the main window, and the pop-outs of the canvas, that it gained or lost
/// cards.
fn emit_changed<R: Runtime>(app: &AppHandle<R>, canvas_id: &str) {
    // Emit fails only while the app shuts down; nobody is left to tell.
    let _ = app.emit("canvas:changed", ChangedEvent { canvas_id });
    app.state::<popout::Popouts>().changed(canvas_id);
}

/// Close the page windows and forget the media URLs whose card is gone, whoever
/// removed it: a command, or another process that made room for a new card. A
/// pop-out stays and says that its card was deleted; it goes with its canvas.
fn end_orphans(app: &AppHandle) {
    let Ok(root) = root() else { return };
    app.state::<pages::Pages>()
        .end_where(|canvas, card| is_gone(&root.join(canvas).join("cards").join(card)));
    popout::close_where(app, |canvas| is_gone(&root.join(canvas)));
    app.state::<media_server::MediaServer>()
        .forget_where(|canvas, card| is_gone(&root.join(canvas).join("cards").join(card)));
}

fn is_gone(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// Log a problem with a path the first time it is seen: the list is read again
/// on every change.
fn note_once(path: &Path, what: &str, why: &str) {
    static SEEN: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
    let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
    if seen.insert(path.to_path_buf()) {
        crate::watchdog::note(&format!("canvas: {what} {}: {why}", path.display()));
    }
}

/// The canvases of the open tabs, for the poll thread. Changes after this
/// returns are reported; what is already there is not. The page windows and the
/// pop-outs of a tab that is not among them any more are closed: a pop-out would
/// not hear of its card any more.
#[tauri::command]
pub async fn canvas_watch(
    app: AppHandle,
    state: State<'_, poll::CanvasState>,
    pages: State<'_, pages::Pages>,
    ids: Vec<String>,
) -> Result<(), String> {
    state.watch(&root()?, &ids)?;
    pages.end_where(|canvas, _| !ids.iter().any(|id| id == canvas));
    popout::close_where(&app, |canvas| !ids.iter().any(|id| id == canvas));
    app.state::<media_server::MediaServer>()
        .forget_where(|canvas, _| !ids.iter().any(|id| id == canvas));
    Ok(())
}

#[tauri::command]
pub async fn canvas_list(canvas_id: String) -> Result<Vec<CanvasCard>, String> {
    blocking(move || {
        let (cards, skipped) = store::list(&canvas_dir(&root()?, &canvas_id)?)?;
        for (dir, why) in skipped {
            note_once(&dir, "skipped card", &why);
        }
        Ok(cards)
    })
    .await
}

/// One card, for a window that shows nothing else.
#[tauri::command]
pub async fn canvas_card<R: Runtime>(
    window: WebviewWindow<R>,
    canvas_id: String,
    card_id: String,
) -> Result<CanvasCard, String> {
    blocking(move || {
        popout::check_card(&window, &canvas_id, &card_id)?;
        let (card, _) = store::get(&canvas_dir(&root()?, &canvas_id)?, &card_id)?;
        Ok(card)
    })
    .await
}

#[tauri::command]
pub async fn canvas_text<R: Runtime>(
    window: WebviewWindow<R>,
    canvas_id: String,
    card_id: String,
) -> Result<String, String> {
    blocking(move || {
        popout::check_card(&window, &canvas_id, &card_id)?;
        store::text(&canvas_dir(&root()?, &canvas_id)?, &card_id)
    })
    .await
}

#[tauri::command]
pub async fn canvas_delete(
    app: AppHandle,
    canvas_id: String,
    card_id: String,
) -> Result<(), String> {
    blocking(move || {
        store::delete(&canvas_dir(&root()?, &canvas_id)?, &card_id)?;
        end_orphans(&app);
        emit_changed(&app, &canvas_id);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn canvas_clear(app: AppHandle, canvas_id: String) -> Result<(), String> {
    blocking(move || {
        let res = store::clear(&canvas_dir(&root()?, &canvas_id)?);
        // Some cards may be gone even when one could not be removed.
        end_orphans(&app);
        emit_changed(&app, &canvas_id);
        res
    })
    .await
}

#[tauri::command]
pub async fn canvas_gc(app: AppHandle, keep: Vec<String>) -> Result<(), String> {
    blocking(move || {
        let swept = gc(&root()?, &keep.into_iter().collect(), SystemTime::now());
        end_orphans(&app);
        if swept.removed > 0 {
            crate::watchdog::note(&format!(
                "canvas: gc removed {} old canvases",
                swept.removed
            ));
        }
        for (marker, why) in swept.bad_markers {
            note_once(&marker, "orphan marker not used", &why);
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn canvas_copy_image<R: Runtime>(
    window: WebviewWindow<R>,
    canvas_id: String,
    card_id: String,
) -> Result<(), String> {
    blocking(move || {
        popout::check_card(&window, &canvas_id, &card_id)?;
        let (mime, asset) = store::open_image(&canvas_dir(&root()?, &canvas_id)?, &card_id)?;
        clipboard::copy_file(&mime, asset)
    })
    .await
}

/// Copy a chart card as the picture the webview made of it.
#[tauri::command]
pub async fn canvas_copy_png<R: Runtime>(
    window: WebviewWindow<R>,
    canvas_id: String,
    card_id: String,
    png_base64: String,
) -> Result<(), String> {
    blocking(move || {
        popout::check_card(&window, &canvas_id, &card_id)?;
        let canvas = canvas_dir(&root()?, &canvas_id)?;
        let png = clipboard::decode_png(&png_base64)?;
        clipboard::copy_file("image/png", store::chart_png(&canvas, &card_id, &png)?)
    })
    .await
}

#[tauri::command]
pub async fn canvas_path<R: Runtime>(
    window: WebviewWindow<R>,
    canvas_id: String,
    card_id: String,
) -> Result<String, String> {
    blocking(move || {
        popout::check_card(&window, &canvas_id, &card_id)?;
        store::path(&canvas_dir(&root()?, &canvas_id)?, &card_id)
    })
    .await
}

/// Whether the file of a media card is still there, and its size now.
#[tauri::command]
pub async fn canvas_media_info<R: Runtime>(
    window: WebviewWindow<R>,
    canvas_id: String,
    card_id: String,
) -> Result<store::MediaInfo, String> {
    blocking(move || {
        popout::check_card(&window, &canvas_id, &card_id)?;
        store::media_info(&canvas_dir(&root()?, &canvas_id)?, &card_id)
    })
    .await
}

/// The URL that plays a media card, on a listener of the app's own.
#[tauri::command]
pub async fn canvas_media_url<R: Runtime>(
    window: WebviewWindow<R>,
    canvas_id: String,
    card_id: String,
) -> Result<String, String> {
    blocking(move || {
        popout::check_card(&window, &canvas_id, &card_id)?;
        window
            .state::<media_server::MediaServer>()
            .url(&root()?, &canvas_id, &card_id)
    })
    .await
}

/// Open a link of a document in the browser.
#[tauri::command]
pub async fn canvas_open_link<R: Runtime>(
    window: WebviewWindow<R>,
    url: String,
) -> Result<(), String> {
    blocking(move || popout::open_link(&window, &url)).await
}

/// How a pop-out hears of the theme and of changes of its canvas: it may not
/// listen to events. Returns at once; the page waits for the first theme.
#[tauri::command]
pub async fn canvas_popout_feed<R: Runtime>(
    window: WebviewWindow<R>,
    on_event: Channel<popout::PopoutEvent>,
) -> Result<(), String> {
    popout::subscribe(&window, on_event)
}

/// The theme the main window applied, for the pop-outs.
#[tauri::command]
pub async fn canvas_popout_theme(
    popouts: State<'_, popout::Popouts>,
    theme: serde_json::Value,
) -> Result<(), String> {
    popouts.set_theme(theme)
}

/// Show a card in a second window of the app, or bring the one it has to the
/// front.
#[tauri::command]
pub async fn canvas_popout(
    app: AppHandle,
    canvas_id: String,
    card_id: String,
) -> Result<(), String> {
    blocking(move || popout::open(&app, &root()?, &canvas_id, &card_id)).await
}

/// Show a page card in a window of its own. Resolves when its process has been
/// started; `canvas:page` says when it ended, also when it could not open.
#[tauri::command]
pub async fn canvas_open_page(
    app: AppHandle,
    canvas_id: String,
    card_id: String,
) -> Result<(), String> {
    blocking(move || pages::open(&app, &root()?, &canvas_id, &card_id)).await
}

/// Close the window of a page card; one that is not open is fine.
#[tauri::command]
pub async fn canvas_close_page(
    pages: State<'_, pages::Pages>,
    canvas_id: String,
    card_id: String,
) -> Result<(), String> {
    pages.end_where(|canvas, card| canvas == canvas_id && card == card_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    fn age(p: &Path, by: Duration) {
        let t = SystemTime::now() - by;
        fs::File::open(p).unwrap().set_modified(t).unwrap();
    }

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    #[test]
    fn program_prefers_the_appimage_it_runs_from() {
        let tmp = tempfile::tempdir().unwrap();
        let file = |name: &str, mode| {
            let path = tmp.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "x").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            path
        };
        let image = file("Kansei.AppImage", 0o755);
        let plain = file("Plain.AppImage", 0o644);
        let inside = file("mount/usr/bin/kansei", 0o755);
        let outside = file("bin/kansei", 0o755);
        let mount = tmp.path().join("mount");
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&mount, &link).unwrap();
        let some = |p: &Path| Some(p.to_path_buf());

        for dir in [&mount, &link] {
            assert_eq!(program(inside.clone(), some(dir), some(&image)), image);
        }
        for (exe, appdir, appimage) in [
            (&inside, None, None),
            (&inside, None, some(&image)),
            (&inside, some(&mount), None),
            // Another AppImage's variables.
            (&outside, some(&mount), some(&image)),
            (&inside, some(&tmp.path().join("gone")), some(&image)),
            (&inside, some(&mount), some(&plain)),
            (&inside, some(&mount), some(tmp.path())),
            (&inside, some(&mount), some(&tmp.path().join("gone"))),
            (&inside, some(&mount), some(Path::new("Kansei.AppImage"))),
        ] {
            assert_eq!(&program(exe.clone(), appdir, appimage), exe);
        }
    }

    #[test]
    fn a_failed_wiring_leaves_no_session_files() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let names = || {
            let mut v: Vec<_> = fs::read_dir(root)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            v.sort();
            v
        };
        let written = ["mcp.json", "settings-hooks.json", "settings.json"];
        wire(root, Ok("/opt/kansei".into()), None).unwrap();
        assert_eq!(names(), written);
        let bad = PathBuf::from(std::ffi::OsStr::from_bytes(b"/opt/\xff"));
        for exe in [Ok(bad), Err(io::Error::other("no program"))] {
            wire(root, Ok("/opt/kansei".into()), None).unwrap();
            let e = wire(root, exe, None).unwrap_err().to_string();
            assert!(e.starts_with("no session files: "), "{e}");
            assert!(names().is_empty());
        }

        // The second file cannot be replaced or removed; the others go.
        wire(root, Ok("/opt/kansei".into()), None).unwrap();
        fs::remove_file(root.join("settings.json")).unwrap();
        fs::create_dir_all(root.join("settings.json/x")).unwrap();
        let e = wire(root, Ok("/opt/new".into()), None).unwrap_err();
        assert!(
            e.to_string()
                .contains("could not remove the old session files")
        );
        assert_eq!(names(), ["settings.json"]);
    }

    #[test]
    fn card_id_rule() {
        assert!(valid_card_id("1798675200000-0a1b2c3d"));
        for bad in [
            "",
            "1798675200000",
            "1798675200000-0A1B2C3D",
            "1798675200000-0a1b2c3",
            "1798675200000-0a1b2c3dd",
            "179867520000x-0a1b2c3d",
            "1798675200000_0a1b2c3d",
            ".tmp-1798675200000-0a1b2c3d",
            "../../../../etc/passwd",
            "1798675200000-0a1b2c\u{e9}",
        ] {
            assert!(!valid_card_id(bad), "{bad}");
        }
    }

    #[test]
    fn canvas_dir_refuses_bad_ids() {
        let root = Path::new("/data/canvas");
        assert_eq!(
            canvas_dir(root, "ab-1_C").unwrap(),
            Path::new("/data/canvas/ab-1_C")
        );
        let long = "a".repeat(129);
        for bad in ["", ".", "..", "a/b", "../x", "a b", "a\0", &long] {
            assert!(canvas_dir(root, bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn env_canvas_must_be_a_direct_child_of_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = root_under(tmp.path());
        setup_in(&root).unwrap();
        fs::create_dir(root.join("tab-1")).unwrap();
        fs::create_dir_all(tmp.path().join("elsewhere/tab-1")).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("elsewhere"), root.join("link")).unwrap();
        fs::write(root.join("file"), "x").unwrap();
        let get = |v: &str| canvas_from_env(&root, Some(v.into()));
        let r = root.to_str().unwrap();

        assert_eq!(get(&format!("{r}/tab-1")).unwrap(), root.join("tab-1"));
        assert_eq!(get(&format!("{r}//tab-1/")).unwrap(), root.join("tab-1"));
        assert_eq!(get(&format!("{r}/new")).unwrap(), root.join("new"));
        for bad in [
            r.to_owned(),
            format!("{r}/.."),
            format!("{r}/tab-1/.."),
            format!("{r}/tab-1/cards"),
            format!("{r}/../elsewhere/tab-1"),
            format!("{r}/../canvas/tab-1"),
            format!("{r}/a b"),
            format!("{r}/.hidden"),
            format!("{r}/link"),
            format!("{r}/file"),
            format!("{}/elsewhere/tab-1", tmp.path().display()),
            "tab-1".into(),
            "/".into(),
        ] {
            let err = get(&bad).unwrap_err();
            assert!(err.contains("is not a Kansei canvas"), "{bad}: {err}");
        }
        for unset in [None, Some(OsString::new())] {
            assert_eq!(
                canvas_from_env(&root, unset).unwrap_err(),
                "Not inside a Kansei tab: KANSEI_CANVAS is not set"
            );
        }
    }

    #[test]
    fn setup_and_pty_env_make_private_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = root_under(tmp.path());
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        setup_in(&root).unwrap();
        assert_eq!(mode(&root), 0o700);

        let (key, value) = pty_env(&root, "tab-1").unwrap();
        assert_eq!(key, "KANSEI_CANVAS");
        assert_eq!(Path::new(&value), root.join("tab-1"));
        assert_eq!(mode(&root.join("tab-1/cards")), 0o700);
        // What the pty gets is what the CLI accepts.
        assert!(canvas_from_env(&root, Some(value.into())).is_ok());
        // Spawning again in the same tab keeps the cards.
        assert!(pty_env(&root, "tab-1").is_ok());
        assert!(pty_env(&root, "../x").is_err());
        assert!(!tmp.path().join("x").exists());
    }

    /// A canvas with one card whose files are `days` old.
    fn old_canvas(root: &Path, id: &str, days: u32) -> PathBuf {
        let card = root.join(id).join("cards/1798675200000-0a1b2c3d");
        fs::create_dir_all(&card).unwrap();
        for name in ["asset", "card.json"] {
            fs::write(card.join(name), "x").unwrap();
            age(&card.join(name), DAY * days);
        }
        root.join(id)
    }

    fn run_gc(root: &Path, keep: &[&str]) -> Swept {
        let keep = keep.iter().map(|s| s.to_string()).collect();
        gc(root, &keep, SystemTime::now())
    }

    #[test]
    fn gc_counts_from_the_first_time_without_a_tab() {
        let tmp = tempfile::tempdir().unwrap();
        let root = root_under(tmp.path());
        let canvas = old_canvas(&root, "c1", 99);
        let marker = canvas.join(ORPHAN_MARKER);

        // Old cards alone are no reason to go: the first run only marks.
        assert_eq!(run_gc(&root, &[]).removed, 0);
        let meta = fs::symlink_metadata(&marker).unwrap();
        assert!(meta.is_file() && meta.len() == 0);
        assert_eq!(mode(&marker), 0o600);

        // A later run does not restart the count.
        age(&marker, DAY * 13);
        let marked = fs::metadata(&marker).unwrap().modified().unwrap();
        assert_eq!(run_gc(&root, &[]).removed, 0);
        assert_eq!(fs::metadata(&marker).unwrap().modified().unwrap(), marked);

        // A tab that owns it again does.
        age(&marker, DAY * 15);
        assert_eq!(run_gc(&root, &["c1"]).removed, 0);
        assert!(!marker.exists());
        assert!(canvas.join("cards/1798675200000-0a1b2c3d").exists());
        assert_eq!(run_gc(&root, &[]).removed, 0);

        age(&marker, DAY * 15);
        let swept = run_gc(&root, &[]);
        assert_eq!((swept.removed, swept.bad_markers.len()), (1, 0));
        assert!(!canvas.exists());
        assert_eq!(run_gc(&tmp.path().join("nope"), &[]).removed, 0);
    }

    #[test]
    fn gc_leaves_a_canvas_with_an_unusable_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let root = root_under(tmp.path());
        let outside = tmp.path().join("outside");
        fs::write(&outside, "mine").unwrap();
        age(&outside, DAY * 99);
        let missing = tmp.path().join("missing");
        let link = |to: &Path, id: &str| {
            let marker = old_canvas(&root, id, 99).join(ORPHAN_MARKER);
            std::os::unix::fs::symlink(to, marker).unwrap();
        };
        link(&outside, "link");
        link(&missing, "dangling");
        fs::create_dir(old_canvas(&root, "dir", 99).join(ORPHAN_MARKER)).unwrap();
        age(&root.join("dir").join(ORPHAN_MARKER), DAY * 99);
        store::tests::fifo(&old_canvas(&root, "fifo", 99).join(ORPHAN_MARKER));

        let ids = ["link", "dangling", "dir", "fifo"];
        for keep in [&[][..], &ids, &[]] {
            let swept = run_gc(&root, keep);
            assert_eq!((swept.removed, swept.bad_markers.len()), (0, 4));
            for id in ids {
                assert!(root.join(id).join("cards").exists(), "{id}");
                let marker = root.join(id).join(ORPHAN_MARKER);
                assert!(fs::symlink_metadata(marker).is_ok(), "{id}");
            }
            assert_eq!(fs::read(&outside).unwrap(), b"mine");
            assert!(!missing.exists());
        }
    }

    #[test]
    fn the_orphan_marker_is_no_card() {
        let tmp = tempfile::tempdir().unwrap();
        let root = root_under(tmp.path());
        let canvas = root.join("c1");
        let add = || store::add(&canvas, store::tests::inline(store::tests::PNG)).unwrap();
        let first = add();
        run_gc(&root, &[]);
        let second = add();
        let (cards, skipped) = store::list(&canvas).unwrap();
        assert_eq!(cards, [second, first]);
        assert!(skipped.is_empty());
        store::clear(&canvas).unwrap();
        assert!(canvas.join(ORPHAN_MARKER).exists());
    }

    #[test]
    fn gc_sweeps_stale_tmp_and_leaves_other_names() {
        let tmp = tempfile::tempdir().unwrap();
        let root = root_under(tmp.path());
        for id in ["kept", "orphan"] {
            let cards = old_canvas(&root, id, 99).join("cards");
            for name in ["0a1b2c3e", "0a1b2c3f"] {
                fs::create_dir(cards.join(format!(".tmp-1798675200000-{name}"))).unwrap();
            }
            age(
                &cards.join(".tmp-1798675200000-0a1b2c3e"),
                Duration::from_secs(61),
            );
        }
        fs::write(root.join("mcp.json"), "{}").unwrap();
        fs::create_dir(root.join("not an id")).unwrap();

        assert_eq!(run_gc(&root, &["kept"]).removed, 0);
        for id in ["kept", "orphan"] {
            let cards = root.join(id).join("cards");
            assert!(!cards.join(".tmp-1798675200000-0a1b2c3e").exists());
            assert!(cards.join(".tmp-1798675200000-0a1b2c3f").exists());
            assert!(cards.join("1798675200000-0a1b2c3d").exists());
        }
        assert!(!root.join("kept").join(ORPHAN_MARKER).exists());
        assert!(root.join("mcp.json").exists());
        assert_eq!(fs::read_dir(root.join("not an id")).unwrap().count(), 0);
    }

    #[test]
    fn gc_stays_inside_the_canvas() {
        let tmp = tempfile::tempdir().unwrap();
        let root = root_under(tmp.path());
        let project = tmp.path().join("project");
        // Even a name of our own making is not ours behind a link.
        let victims = [".tmp-build", ".tmp-1798675200000-0a1b2c3d"].map(|n| project.join(n));
        let link = |from: &Path| std::os::unix::fs::symlink(&project, from).unwrap();
        for v in &victims {
            fs::create_dir_all(v).unwrap();
            fs::write(v.join("main.rs"), "x").unwrap();
            age(&v.join("main.rs"), DAY * 99);
            age(v, DAY * 99);
        }
        // cards is a link, in a canvas that stays and in one that goes.
        for id in ["kept", "old"] {
            fs::create_dir_all(root.join(id)).unwrap();
            link(&root.join(id).join("cards"));
        }
        fs::write(root.join("old").join(ORPHAN_MARKER), "").unwrap();
        age(&root.join("old").join(ORPHAN_MARKER), DAY * 99);
        // A card dir and a temp dir are links, and a temp name is not ours.
        let cards = root.join("open/cards");
        fs::create_dir_all(cards.join(".tmp-build")).unwrap();
        age(&cards.join(".tmp-build"), DAY * 99);
        link(&cards.join("1798675200000-0a1b2c3d"));
        link(&cards.join(".tmp-1798675200000-0a1b2c3e"));
        // So is a whole canvas.
        link(&root.join("linked"));

        let keep = HashSet::from(["kept".to_owned(), "open".to_owned()]);
        let later = SystemTime::now() + DAY * 30;
        gc(&root, &keep, later);
        assert!(!project.join(ORPHAN_MARKER).exists());
        for v in &victims {
            assert!(v.join("main.rs").exists());
        }
        assert!(cards.join(".tmp-build").exists());
        assert!(!root.join("old").exists());
        assert!(pty_env(&root, "kept").is_err());
        assert!(pty_env(&root, "linked").is_err());
    }

    #[test]
    fn changed_event_is_camel_case() {
        assert_eq!(
            serde_json::to_string(&ChangedEvent { canvas_id: "a" }).unwrap(),
            r#"{"canvasId":"a"}"#
        );
    }
}
