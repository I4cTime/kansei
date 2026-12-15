//! Board and Calendar (CONTRACT.md "Board and Calendar" and "Board
//! configuration").
//!
//! The source of truth is the GitHub Project v2 the user connected: the
//! `board` key of `<appData>/prefs.json` (owner, project number, hub repo and
//! the resolved id, URL and title), read per call. Without it the board
//! commands report "Board not configured" and SCHEDULE.md carries the rhythm
//! alone. Kansei keeps only a cache of the board in `<appData>/board.json`, and owns the
//! calendar layer: `<appData>/schedule.json` (weekly rhythm + per-day
//! overrides) and the generated `SCHEDULE.md` in the first workspace root.
//!
//! All GitHub traffic goes through the `gh` CLI, through a runner function the
//! tests replace (no test talks to GitHub). Every real `gh` child is spawned
//! with `GITHUB_TOKEN` removed from its environment: the token a Claude
//! session exports is read-only and would make writes fail; the keyring login
//! carries the `project` scope. Commands are async and run gh on a blocking
//! worker, so the GTK main thread never waits for the network.

mod activity;
mod cache;
mod config;
mod create;
mod dates;
mod fields;
mod gh;
mod gh_status;
mod items;
mod schedule;
mod schedule_md;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

use std::path::Path;

use serde_json::Value;

use crate::files::{app_data_dir, blocking, claude_dir};

pub use activity::{ActivityDay, MAX_ACTIVITY_DAYS, activity_between};
pub use cache::{fetch, set_field};
pub use config::{
    BoardConfig, BoardSetup, NOT_CONFIGURED, cached_for, configure, not_configured, read_config,
};
pub use create::{NewEpic, NewTask, create_epic, create_task};
pub use dates::{format_date, local_day_of_ms, local_today, parse_date};
pub use fields::Ctx;
pub use gh::real_gh;
pub use gh_status::{GhStatus, status_with};
pub use items::{BoardItem, BoardSnapshot, IssueRef};
pub use schedule::{Schedule, read_schedule, write_schedule};
pub use schedule_md::{render_now, startup_render};

use activity::activity_projects;
use dates::now_secs;
use fields::FIELDS;
use schedule_md::render_quietly;

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn configured(dir: &Path) -> Result<BoardConfig, String> {
    read_config(dir).ok_or_else(|| NOT_CONFIGURED.to_string())
}

fn real_ctx<T>(dir: &Path, config: &BoardConfig, f: impl FnOnce(&Ctx) -> T) -> T {
    let ctx = Ctx {
        gh: &real_gh,
        dir,
        fields: &FIELDS,
        config,
    };
    f(&ctx)
}

#[tauri::command]
pub async fn gh_status() -> Result<GhStatus, String> {
    blocking(|| Ok(status_with(&real_gh))).await
}

#[tauri::command]
pub async fn board_fetch(force: Option<bool>) -> Result<BoardSnapshot, String> {
    blocking(move || {
        let dir = app_data_dir()?;
        let Some(config) = read_config(&dir) else {
            return Ok(not_configured());
        };
        let snap = real_ctx(&dir, &config, |ctx| {
            fetch(ctx, force.unwrap_or(false), now_secs())
        });
        if snap.error.is_none() {
            render_quietly(&dir);
        }
        Ok(snap)
    })
    .await
}

#[tauri::command]
pub async fn board_cached() -> Result<Option<BoardSnapshot>, String> {
    blocking(|| Ok(cached_for(&app_data_dir()?))).await
}

#[tauri::command]
pub async fn board_set_field(
    item_id: String,
    field: String,
    value: Option<Value>,
) -> Result<BoardItem, String> {
    blocking(move || {
        let dir = app_data_dir()?;
        let config = configured(&dir)?;
        let item = real_ctx(&dir, &config, |ctx| {
            set_field(ctx, &item_id, &field, &value.unwrap_or(Value::Null))
        })?;
        render_quietly(&dir);
        Ok(item)
    })
    .await
}

#[tauri::command]
pub async fn board_create_task(
    repo: String,
    title: String,
    body: Option<String>,
    epic: Option<IssueRef>,
    scheduled: Option<String>,
) -> Result<BoardItem, String> {
    blocking(move || {
        let dir = app_data_dir()?;
        let t = NewTask {
            repo,
            title,
            body: body.unwrap_or_default(),
            epic,
            scheduled,
        };
        let config = configured(&dir)?;
        let item = real_ctx(&dir, &config, |ctx| create_task(ctx, &t))?;
        render_quietly(&dir);
        Ok(item)
    })
    .await
}

#[tauri::command]
pub async fn board_create_epic(
    title: String,
    body: Option<String>,
    area: Option<String>,
    done_when: Option<String>,
) -> Result<BoardItem, String> {
    blocking(move || {
        let dir = app_data_dir()?;
        let e = NewEpic {
            title,
            body: body.unwrap_or_default(),
            area,
            done_when,
        };
        let config = configured(&dir)?;
        let item = real_ctx(&dir, &config, |ctx| create_epic(ctx, &e))?;
        render_quietly(&dir);
        Ok(item)
    })
    .await
}

/// Resolve a GitHub Project and check its fields. The front end saves the
/// returned config into prefs.json.
#[tauri::command]
pub async fn board_configure(
    owner: String,
    project_number: u64,
    hub_repo: String,
) -> Result<BoardSetup, String> {
    blocking(move || {
        let dir = app_data_dir()?;
        configure(&real_gh, &dir, &FIELDS, &owner, project_number, &hub_repo)
    })
    .await
}

#[tauri::command]
pub async fn schedule_read() -> Result<Schedule, String> {
    blocking(|| read_schedule(&app_data_dir()?)).await
}

/// Write schedule.json, then SCHEDULE.md. Returns the schedule as saved.
#[tauri::command]
pub async fn schedule_write(schedule: Schedule) -> Result<Schedule, String> {
    blocking(move || {
        let dir = app_data_dir()?;
        let saved = write_schedule(&dir, schedule)?;
        render_now(&dir).map_err(|e| format!("schedule saved, but {e}"))?;
        Ok(saved)
    })
    .await
}

#[tauri::command]
pub async fn schedule_render() -> Result<String, String> {
    blocking(|| Ok(render_now(&app_data_dir()?)?.to_string_lossy().into_owned())).await
}

#[tauri::command]
pub async fn activity_days(from: String, to: String) -> Result<Vec<ActivityDay>, String> {
    blocking(move || {
        let dir = app_data_dir()?;
        let projects = activity_projects(&dir);
        activity_between(
            &from,
            &to,
            &claude_dir()?.join("history.jsonl"),
            &projects,
            &local_day_of_ms,
        )
    })
    .await
}
