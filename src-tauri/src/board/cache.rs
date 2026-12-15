//! board.json.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::dates::{iso_utc, parse_iso_utc};
use super::fields::{CACHE_LOCK, Ctx, FETCH_LOCK, FieldDef, area_options, lock, parse_fields};
use super::gh::graphql;
use super::items::{BoardItem, BoardSnapshot, board_query, map_item, str_of};
use crate::files::atomic_write;

/// `board_fetch` without `force` returns a cached snapshot younger than this.
const FRESH_SECS: i64 = 60;

/// Pagination stops after this many pages of 100 items.
const MAX_PAGES: usize = 50;

pub fn read_cached(dir: &Path) -> Option<BoardSnapshot> {
    let text = fs::read_to_string(dir.join("board.json")).ok()?;
    serde_json::from_str(&text).ok()
}

pub(super) fn write_cache(dir: &Path, snap: &BoardSnapshot) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(snap).map_err(|e| e.to_string())?;
    text.push('\n');
    atomic_write(&dir.join("board.json"), text.as_bytes(), Some(0o644))
        .map_err(|e| format!("cannot write board.json: {e}"))
}

/// Replace (or add) one item in the cached snapshot. No cache, no write.
pub(super) fn cache_upsert(dir: &Path, item: &BoardItem) {
    let _g = lock(&CACHE_LOCK);
    let Some(mut snap) = read_cached(dir) else {
        return;
    };
    match snap.items.iter_mut().find(|i| i.item_id == item.item_id) {
        Some(slot) => *slot = item.clone(),
        None => snap.items.push(item.clone()),
    }
    // Background path after a successful write to GitHub: a stale cache is
    // replaced by the next fetch, so only log it.
    if let Err(e) = write_cache(dir, &snap) {
        crate::watchdog::note(&format!("board.json not updated: {e}"));
    }
}

/// Fetch the whole board (paginated at 100) and cache it. Without `force` a
/// snapshot younger than FRESH_SECS is returned as is. A failure returns the
/// cached snapshot (or an empty one) with `error` set; the cache is kept.
pub fn fetch(ctx: &Ctx, force: bool, now: i64) -> BoardSnapshot {
    let _g = lock(&FETCH_LOCK);
    let cached = read_cached(ctx.dir);
    if !force
        && let Some(c) = &cached
        && c.error.is_none()
        && parse_iso_utc(&c.fetched_at).is_some_and(|t| (0..FRESH_SECS).contains(&(now - t)))
    {
        return c.clone();
    }
    match fetch_all(ctx) {
        Ok((items, fields)) => {
            let snap = BoardSnapshot {
                fetched_at: iso_utc(now),
                items,
                error: None,
                areas: area_options(&fields),
            };
            ctx.store_fields(fields);
            let _c = lock(&CACHE_LOCK);
            match write_cache(ctx.dir, &snap) {
                Ok(()) => snap,
                Err(e) => BoardSnapshot {
                    error: Some(e),
                    ..snap
                },
            }
        }
        Err(e) => match cached {
            Some(c) => BoardSnapshot {
                error: Some(e),
                ..c
            },
            None => BoardSnapshot {
                fetched_at: String::new(),
                items: Vec::new(),
                error: Some(e),
                areas: Vec::new(),
            },
        },
    }
}

fn fetch_all(ctx: &Ctx) -> Result<(Vec<BoardItem>, Vec<FieldDef>), String> {
    let query = board_query();
    let mut items = Vec::new();
    let mut fields = Vec::new();
    let mut after: Option<String> = None;
    for page in 0..MAX_PAGES {
        let (data, errors) = graphql(
            ctx.gh,
            &query,
            json!({ "id": ctx.config.project_id, "after": after }),
        )?;
        let node =
            data.get("node")
                .filter(|n| !n.is_null())
                .ok_or_else(|| match errors.first() {
                    Some(e) => e.clone(),
                    None => ctx.config.not_found(),
                })?;
        if page == 0 {
            fields = node.get("fields").map(parse_fields).unwrap_or_default();
        }
        let conn = node
            .get("items")
            .ok_or_else(|| "the board answer has no items".to_string())?;
        if let Some(nodes) = conn.get("nodes").and_then(Value::as_array) {
            items.extend(nodes.iter().filter_map(map_item));
        }
        let next = conn
            .pointer("/pageInfo/hasNextPage")
            .and_then(Value::as_bool)
            == Some(true);
        after = conn.pointer("/pageInfo/endCursor").and_then(str_of);
        if !next || after.is_none() {
            return Ok((items, fields));
        }
    }
    Ok((items, fields))
}

pub fn set_field(ctx: &Ctx, item_id: &str, key: &str, value: &Value) -> Result<BoardItem, String> {
    if item_id.trim().is_empty() {
        return Err("no board item given".into());
    }
    ctx.set_value(item_id, key, value)?;
    let item = ctx.fetch_item(item_id)?;
    cache_upsert(ctx.dir, &item);
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::config::BoardConfig;
    use crate::board::gh::GhOut;
    use crate::board::test_support::*;
    use std::io;
    use std::sync::Mutex;

    /// A fake board: two pages of items, the field list, mutations and item reads.
    fn board_fake(fields: Value) -> Fake {
        Fake::new(move |args, stdin| {
            assert_eq!(&args[..2], &["api", "graphql"]);
            let body = body_of(stdin);
            let q = body["query"].as_str().unwrap();
            let vars = &body["variables"];
            if q.contains("items(first: 100") {
                let nodes = item_nodes();
                let page = if vars["after"].is_null() {
                    json!({ "pageInfo": { "hasNextPage": true, "endCursor": "C1" }, "nodes": nodes[..2].to_vec() })
                } else {
                    assert_eq!(vars["after"], "C1");
                    json!({ "pageInfo": { "hasNextPage": false, "endCursor": "C2" }, "nodes": nodes[2..].to_vec() })
                };
                ok(json!({ "data": { "node": { "fields": fields, "items": page } } }).to_string())
            } else if q.contains("updateProjectV2ItemFieldValue") {
                ok(json!({ "data": { "updateProjectV2ItemFieldValue": { "projectV2Item": { "id": vars["item"] } } } }).to_string())
            } else if q.contains("clearProjectV2ItemFieldValue") {
                ok(json!({ "data": { "clearProjectV2ItemFieldValue": { "projectV2Item": { "id": vars["item"] } } } }).to_string())
            } else if q.contains("... on ProjectV2Item") {
                let node = item_nodes()
                    .into_iter()
                    .find(|n| n["id"] == vars["id"])
                    .unwrap_or(json!(null));
                ok(json!({ "data": { "node": node } }).to_string())
            } else if q.contains("fields(first: 50)") {
                ok(json!({ "data": { "node": { "fields": fields } } }).to_string())
            } else {
                panic!("unexpected query {q}");
            }
        })
    }

    #[test]
    fn fetch_paginates_caches_and_honours_freshness() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = board_fake(fields_json(None));
        let run = |a: &[&str], s: Option<&str>| fake.run(a, s);
        let cache = Mutex::new(None);
        let ctx = Ctx {
            gh: &run,
            dir: tmp.path(),
            fields: &cache,
            config: &CFG,
        };
        let now = 1_793_503_800;

        let snap = fetch(&ctx, false, now);
        assert_eq!(snap.error, None);
        assert_eq!(snap.items.len(), 3);
        assert_eq!(snap.fetched_at, "2026-11-01T03:30:00Z");
        assert_eq!(snap.areas, vec!["q-ring", "aibou"]);
        assert_eq!(fake.calls().len(), 2, "two pages");
        assert_eq!(read_cached(tmp.path()), Some(snap.clone()));
        assert!(
            cache.lock().unwrap().is_some(),
            "the field list is cached from the fetch"
        );

        // Within 60 s and not forced: no gh call.
        assert_eq!(fetch(&ctx, false, now + 30), snap);
        assert_eq!(fake.calls().len(), 2);
        // Forced: fetched again.
        fetch(&ctx, true, now + 30);
        assert_eq!(fake.calls().len(), 4);

        // A failing fetch keeps the cache and reports the error.
        let failing = |_: &[&str], _: Option<&str>| -> io::Result<GhOut> {
            Ok(GhOut {
                ok: false,
                stdout: String::new(),
                stderr: "gh: HTTP 502".into(),
            })
        };
        let ctx2 = Ctx {
            gh: &failing,
            dir: tmp.path(),
            fields: &cache,
            config: &CFG,
        };
        let bad = fetch(&ctx2, true, now + 100);
        assert_eq!(bad.error.as_deref(), Some("HTTP 502"));
        assert_eq!(bad.items.len(), 3);
        assert_eq!(read_cached(tmp.path()).unwrap().error, None);

        // No gh at all, no cache: an empty snapshot with the error.
        let empty = tempfile::tempdir().unwrap();
        let missing = |_: &[&str], _: Option<&str>| -> io::Result<GhOut> {
            Err(io::Error::from(io::ErrorKind::NotFound))
        };
        let ctx3 = Ctx {
            gh: &missing,
            dir: empty.path(),
            fields: &cache,
            config: &CFG,
        };
        let none = fetch(&ctx3, false, now);
        assert_eq!(none.fetched_at, "");
        assert_eq!(
            none.error.as_deref(),
            Some("gh is not installed (or not on PATH)")
        );
    }

    #[test]
    fn set_field_writes_reads_back_and_updates_the_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = board_fake(fields_json(None));
        let run = |a: &[&str], s: Option<&str>| fake.run(a, s);
        let cache = Mutex::new(None);
        let ctx = Ctx {
            gh: &run,
            dir: tmp.path(),
            fields: &cache,
            config: &CFG,
        };
        fetch(&ctx, true, 1_793_503_800);
        let before = fake.calls().len();

        let item = set_field(&ctx, "PVTI_task", "status", &json!("Done")).unwrap();
        assert_eq!(item.item_id, "PVTI_task");
        let calls = fake.calls();
        assert_eq!(
            calls.len(),
            before + 2,
            "mutation + read back, field ids from the fetch"
        );
        let m = body_of(calls[before].1.as_deref());
        assert!(
            m["query"]
                .as_str()
                .unwrap()
                .contains("updateProjectV2ItemFieldValue")
        );
        assert_eq!(m["variables"]["project"], "PVT_test");
        assert_eq!(m["variables"]["item"], "PVTI_task");
        assert_eq!(m["variables"]["field"], "F_STATUS");
        assert_eq!(
            m["variables"]["value"],
            json!({ "singleSelectOptionId": "s-done" })
        );

        set_field(&ctx, "PVTI_task", "scheduled", &Value::Null).unwrap();
        let m = body_of(fake.calls()[before + 2].1.as_deref());
        assert!(
            m["query"]
                .as_str()
                .unwrap()
                .contains("clearProjectV2ItemFieldValue")
        );
        assert_eq!(m["variables"]["field"], "F_SCHED");
        assert_eq!(read_cached(tmp.path()).unwrap().items.len(), 3);
    }

    #[test]
    fn writes_use_the_configured_project() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = board_fake(fields_json(None));
        let run = |a: &[&str], s: Option<&str>| fake.run(a, s);
        let cache = Mutex::new(None);
        let other = BoardConfig {
            owner: "beta".into(),
            project_number: 12,
            hub_repo: "beta/goals".into(),
            project_id: "PVT_beta".into(),
            url: "https://github.com/orgs/beta/projects/12".into(),
            title: "Goals".into(),
        };
        let ctx = Ctx {
            gh: &run,
            dir: tmp.path(),
            fields: &cache,
            config: &other,
        };
        fetch(&ctx, true, 1_793_503_800);
        let first = body_of(fake.calls()[0].1.as_deref());
        assert_eq!(first["variables"]["id"], "PVT_beta");
        set_field(&ctx, "PVTI_task", "status", &json!("Ready")).unwrap();
        let calls = fake.calls();
        let m = body_of(calls[calls.len() - 2].1.as_deref());
        assert_eq!(m["variables"]["project"], "PVT_beta");
    }
}
