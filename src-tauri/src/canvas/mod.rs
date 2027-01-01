//! The Canvas pane's backend (CONTRACT.md "Canvas").
//!
//! Every tab owns a canvas, a directory `<data>/canvas/<canvasId>/`. Its cards
//! are `cards/<cardId>/` with a `card.json` and at most one content file,
//! `asset` ([`store`]). Producers are short-lived runs of this same binary
//! (`kansei show`, [`cli`]) which find their canvas in `$KANSEI_CANVAS`; they
//! share nothing with the app but the directory, so they work when it is not
//! running. The app notices new cards by polling ([`poll`]) and hands their
//! content to the webview over the `kcanvas` URI scheme ([`protocol`]).
//!
//! This module holds the paths and id rules, `setup`, `gc` and the commands.

pub mod cli;
mod clipboard;
mod image;
pub mod poll;
pub mod protocol;
mod store;

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::files::{app_data_dir, blocking};
use store::CanvasCard;

/// Set for every pty: the absolute path of the tab's canvas dir.
pub const ENV: &str = "KANSEI_CANVAS";
/// `gc` keeps the canvas of a closed tab this long after its last card.
const GC_CANVAS_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);

// ---------------------------------------------------------------------------
// Paths and ids
// ---------------------------------------------------------------------------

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

/// Create `<appData>/canvas/` (0700). Called at every start; a failure is
/// logged and the app goes on without a canvas.
pub fn setup() {
    if let Err(e) = root().and_then(|r| setup_in(&r).map_err(|e| e.to_string())) {
        crate::watchdog::note(&format!("canvas: setup failed: {e}"));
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

/// The newest modification time of a file below `dir`, or of `dir` itself when
/// it holds no file. Symlinks are not followed, and nothing Kansei writes is
/// deeper than `cards/<cardId>/<file>`.
fn newest_mtime(dir: &Path) -> Option<SystemTime> {
    fn files(dir: &Path, levels: u32, newest: &mut Option<SystemTime>) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(meta) = e.metadata() else { continue };
            if !meta.is_dir() {
                *newest = (*newest).max(meta.modified().ok());
            } else if levels > 0 {
                files(&e.path(), levels - 1, newest);
            }
        }
    }
    let mut newest = None;
    files(dir, 2, &mut newest);
    newest.or_else(|| fs::metadata(dir).and_then(|m| m.modified()).ok())
}

/// Remove every canvas not in `keep` whose newest file is older than 14 days,
/// and the stale `.tmp-*` dirs of the others. Names that are not canvas ids
/// are left alone. Returns how many canvases went.
fn gc(root: &Path, keep: &HashSet<String>, now: SystemTime) -> usize {
    let mut removed = 0;
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name();
        let Some(id) = name.to_str().filter(|n| valid_canvas_id(n)) else {
            continue;
        };
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let dir = e.path();
        if !keep.contains(id)
            && newest_mtime(&dir).is_some_and(|t| older_than(t, now, GC_CANVAS_AGE))
        {
            removed += usize::from(fs::remove_dir_all(&dir).is_ok());
            continue;
        }
        if let Ok(Some(cards)) = store::real_cards(&dir) {
            store::sweep_tmp(&cards, now);
        }
    }
    removed
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ChangedEvent<'a> {
    canvas_id: &'a str,
}

/// Tell the webview that a canvas gained or lost cards.
fn emit_changed(app: &AppHandle, canvas_id: &str) {
    // Emit fails only while the app shuts down; nobody is left to tell.
    let _ = app.emit("canvas:changed", ChangedEvent { canvas_id });
}

/// Log an unreadable card the first time it is seen: the list is read again on
/// every change.
fn note_skipped(dir: &Path, why: &str) {
    static SEEN: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
    let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
    if seen.insert(dir.to_path_buf()) {
        crate::watchdog::note(&format!("canvas: skipped card {}: {why}", dir.display()));
    }
}

/// The canvases of the open tabs, for the poll thread. Changes after this
/// returns are reported; what is already there is not.
#[tauri::command]
pub async fn canvas_watch(
    state: State<'_, poll::CanvasState>,
    ids: Vec<String>,
) -> Result<(), String> {
    state.watch(&root()?, &ids)
}

#[tauri::command]
pub async fn canvas_list(canvas_id: String) -> Result<Vec<CanvasCard>, String> {
    blocking(move || {
        let (cards, skipped) = store::list(&canvas_dir(&root()?, &canvas_id)?)?;
        for (dir, why) in skipped {
            note_skipped(&dir, &why);
        }
        Ok(cards)
    })
    .await
}

#[tauri::command]
pub async fn canvas_text(canvas_id: String, card_id: String) -> Result<String, String> {
    blocking(move || store::text(&canvas_dir(&root()?, &canvas_id)?, &card_id)).await
}

#[tauri::command]
pub async fn canvas_delete(
    app: AppHandle,
    canvas_id: String,
    card_id: String,
) -> Result<(), String> {
    blocking(move || {
        store::delete(&canvas_dir(&root()?, &canvas_id)?, &card_id)?;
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
        emit_changed(&app, &canvas_id);
        res
    })
    .await
}

#[tauri::command]
pub async fn canvas_gc(keep: Vec<String>) -> Result<(), String> {
    blocking(move || {
        let removed = gc(&root()?, &keep.into_iter().collect(), SystemTime::now());
        if removed > 0 {
            crate::watchdog::note(&format!("canvas: gc removed {removed} old canvases"));
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn canvas_copy_image(canvas_id: String, card_id: String) -> Result<(), String> {
    blocking(move || {
        let (mime, asset) = store::open_image(&canvas_dir(&root()?, &canvas_id)?, &card_id)?;
        clipboard::copy_file(&mime, asset)
    })
    .await
}

#[tauri::command]
pub async fn canvas_path(canvas_id: String, card_id: String) -> Result<String, String> {
    blocking(move || store::path(&canvas_dir(&root()?, &canvas_id)?, &card_id)).await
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

    #[test]
    fn gc_removes_old_unowned_canvases_and_stale_tmp() {
        let tmp = tempfile::tempdir().unwrap();
        let root = root_under(tmp.path());
        let canvas = |id: &str, days: u32| {
            let card = root.join(id).join("cards/1798675200000-0a1b2c3d");
            fs::create_dir_all(&card).unwrap();
            for (name, extra) in [("asset", 30), ("card.json", 0)] {
                let f = card.join(name);
                fs::write(&f, "x").unwrap();
                age(&f, DAY * (days + extra));
            }
        };
        canvas("kept", 40);
        canvas("old", 15);
        canvas("recent", 13);
        let empty = root.join("empty-old/cards");
        fs::create_dir_all(&empty).unwrap();
        age(&root.join("empty-old"), DAY * 15);
        fs::create_dir_all(root.join("empty-new/cards")).unwrap();
        fs::write(root.join("mcp.json"), "{}").unwrap();
        age(&root.join("mcp.json"), DAY * 99);
        fs::create_dir_all(root.join("not an id")).unwrap();
        age(&root.join("not an id"), DAY * 99);

        let stale = root.join("kept/cards/.tmp-1798675200000-0a1b2c3e");
        let fresh = root.join("kept/cards/.tmp-1798675200000-0a1b2c3f");
        for d in [&stale, &fresh] {
            fs::create_dir(d).unwrap();
            fs::write(d.join("asset"), "x").unwrap();
        }
        age(&stale, Duration::from_secs(61));

        let keep = HashSet::from(["kept".to_owned()]);
        assert_eq!(gc(&root, &keep, SystemTime::now()), 2);
        let mut left: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["empty-new", "kept", "mcp.json", "not an id", "recent"]
        );
        assert!(!stale.exists());
        assert!(fresh.exists());
        assert!(root.join("kept/cards/1798675200000-0a1b2c3d").exists());
        assert_eq!(gc(&tmp.path().join("nope"), &keep, SystemTime::now()), 0);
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
        fs::write(root.join("old/file"), "x").unwrap();
        age(&root.join("old/file"), DAY * 99);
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
