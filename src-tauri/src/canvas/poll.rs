//! The `canvas-poll` thread: notices cards that other processes added.
//!
//! Adding or removing a card renames a dir inside `cards/`, which moves the
//! modification time of `cards/`, so one `stat` per open tab is the whole
//! check. The data dir is outside `watch.rs` on purpose.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, SystemTime};

use tauri::{AppHandle, Manager};

const TICK: Duration = Duration::from_millis(250);
/// File times move in steps of a few ms. A dir changed less than this ago can
/// change again without its time moving, so it is reported once more when it
/// has settled.
const SETTLE: Duration = Duration::from_millis(20);

struct Watched {
    cards: PathBuf,
    /// The time last reported; None while the dir does not exist.
    seen: Option<SystemTime>,
    /// Read before it settled: report again once it has.
    unsettled: bool,
}

/// The canvases of the open tabs, by id.
#[derive(Default)]
pub struct CanvasState {
    watched: Mutex<BTreeMap<String, Watched>>,
}

fn mtime(cards: &Path) -> Option<SystemTime> {
    fs::symlink_metadata(cards)
        .ok()
        .filter(|m| m.is_dir())?
        .modified()
        .ok()
}

fn is_settled(t: Option<SystemTime>, now: SystemTime) -> bool {
    // A time in the future counts as settled, or it would never be reported.
    t.is_none_or(|t| now.duration_since(t).map_or(true, |age| age >= SETTLE))
}

impl CanvasState {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Watched>> {
        self.watched.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Replace the watched set. A canvas that stays keeps its state, a new one
    /// starts from what is on disk now.
    pub fn watch(&self, root: &Path, ids: &[String]) -> Result<(), String> {
        let dirs = ids
            .iter()
            .map(|id| Ok((id, super::canvas_dir(root, id)?.join("cards"))))
            .collect::<Result<Vec<_>, String>>()?;
        let mut watched = self.lock();
        let mut old = std::mem::take(&mut *watched);
        for (id, cards) in dirs {
            let w = old.remove(id).unwrap_or_else(|| {
                let seen = mtime(&cards);
                Watched {
                    unsettled: !is_settled(seen, SystemTime::now()),
                    cards,
                    seen,
                }
            });
            watched.insert(id.clone(), w);
        }
        Ok(())
    }

    /// The canvases that changed since the last call.
    fn changed(&self, now: SystemTime) -> Vec<String> {
        let mut out = Vec::new();
        for (id, w) in self.lock().iter_mut() {
            let t = mtime(&w.cards);
            let settled = is_settled(t, now);
            // A new time is reported at once, or a steady producer could hold
            // the pane back for as long as it runs.
            if t != w.seen || (w.unsettled && settled) {
                w.seen = t;
                out.push(id.clone());
            }
            w.unsettled = !settled;
        }
        out
    }
}

pub fn start(app: &AppHandle) {
    let app = app.clone();
    let spawned = thread::Builder::new()
        .name("canvas-poll".into())
        .spawn(move || {
            loop {
                thread::sleep(TICK);
                let changed = app.state::<CanvasState>().changed(SystemTime::now());
                if !changed.is_empty() {
                    super::end_orphaned_pages(&app);
                }
                for id in changed {
                    super::emit_changed(&app, &id);
                }
            }
        });
    if let Err(e) = spawned {
        crate::watchdog::note(&format!("canvas: could not start poller: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::super::store;
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// A moment at which everything written so far has settled.
    fn later() -> SystemTime {
        SystemTime::now() + Duration::from_secs(1)
    }

    fn set_mtime(dir: &Path, t: SystemTime) {
        fs::File::open(dir).unwrap().set_modified(t).unwrap();
    }

    #[test]
    fn reports_added_and_deleted_cards_once() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let state = CanvasState::default();
        state.watch(root, &ids(&["a", "b"])).unwrap();
        assert!(state.changed(later()).is_empty());

        // The first card also creates cards/.
        let add = || store::add(&root.join("b"), store::tests::inline(store::tests::PNG)).unwrap();
        let card = add();
        assert_eq!(state.changed(later()), ["b"]);
        assert!(state.changed(later()).is_empty());

        set_mtime(&root.join("b/cards"), SystemTime::UNIX_EPOCH);
        assert_eq!(state.changed(later()), ["b"]);
        store::delete(&root.join("b"), &card.id).unwrap();
        assert_eq!(state.changed(later()), ["b"]);

        // Watching again keeps the state; an unwatched canvas is silent.
        state.watch(root, &ids(&["b"])).unwrap();
        assert!(state.changed(later()).is_empty());
        add();
        state.watch(root, &ids(&["b"])).unwrap();
        assert_eq!(state.changed(later()), ["b"]);
        state.watch(root, &[]).unwrap();
        add();
        assert!(state.changed(later()).is_empty());
    }

    #[test]
    fn a_fresh_change_is_reported_at_once_and_again_when_settled() {
        let tmp = tempfile::tempdir().unwrap();
        let cards = tmp.path().join("a/cards");
        fs::create_dir_all(&cards).unwrap();
        let ms = Duration::from_millis;
        let t = SystemTime::now() - Duration::from_secs(60);
        set_mtime(&cards, t);
        let state = CanvasState::default();
        state.watch(tmp.path(), &ids(&["a"])).unwrap();

        let moved = t + Duration::from_secs(1);
        set_mtime(&cards, moved);
        assert_eq!(state.changed(moved + ms(5)), ["a"]);
        assert!(state.changed(moved + ms(10)).is_empty());
        assert_eq!(state.changed(moved + ms(255)), ["a"]);
        assert!(state.changed(moved + ms(505)).is_empty());
        // A time in the future still counts as settled.
        assert!(!is_settled(Some(moved), moved));
        assert!(is_settled(Some(moved), moved - ms(1)));
    }

    #[test]
    fn a_steady_producer_is_reported_on_every_tick() {
        let tmp = tempfile::tempdir().unwrap();
        let cards = tmp.path().join("a/cards");
        fs::create_dir_all(&cards).unwrap();
        let state = CanvasState::default();
        state.watch(tmp.path(), &ids(&["a"])).unwrap();
        // Never settled when looked at: changed 1 ms before each tick.
        let mut now = SystemTime::now();
        for _ in 0..20 {
            now += TICK;
            set_mtime(&cards, now - Duration::from_millis(1));
            assert_eq!(state.changed(now), ["a"]);
        }
        assert_eq!(state.changed(now + TICK), ["a"]);
        assert!(state.changed(now + TICK * 2).is_empty());
    }

    #[test]
    fn a_link_in_place_of_cards_is_no_canvas() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("a")).unwrap();
        std::os::unix::fs::symlink("/", tmp.path().join("a/cards")).unwrap();
        assert_eq!(mtime(&tmp.path().join("a/cards")), None);
    }

    #[test]
    fn a_bad_id_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let state = CanvasState::default();
        state.watch(tmp.path(), &ids(&["a"])).unwrap();
        assert!(state.watch(tmp.path(), &ids(&["b", "../c"])).is_err());
        assert_eq!(state.lock().keys().collect::<Vec<_>>(), ["a"]);
    }
}
