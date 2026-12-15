//! Fixtures shared by the board tests (no test runs the real gh).

use std::io;
use std::sync::{LazyLock, Mutex as StdMutex};

use serde_json::{Value, json};

use super::config::BoardConfig;
use super::dates::parse_date;
use super::gh::GhOut;
use super::items::{BoardItem, BoardSnapshot, IssueRef, map_item};
use super::schedule::{DayPlan, Schedule};

/// The project every test works against (no test uses real ids).
pub(super) static CFG: LazyLock<BoardConfig> = LazyLock::new(|| BoardConfig {
    owner: "acme".into(),
    project_number: 7,
    hub_repo: "acme/hub".into(),
    project_id: "PVT_test".into(),
    url: "https://github.com/users/acme/projects/7".into(),
    title: "Plans".into(),
});

pub(super) fn d(s: &str) -> i64 {
    parse_date(s).unwrap()
}

// ---- gh runner fakes ------------------------------------------------

type Handler = Box<dyn Fn(&[&str], Option<&str>) -> GhOut + Send + Sync>;

/// Records every call; answers through `handler`.
pub(super) struct Fake {
    calls: StdMutex<Vec<(Vec<String>, Option<String>)>>,
    handler: Handler,
}

impl Fake {
    pub(super) fn new(
        handler: impl Fn(&[&str], Option<&str>) -> GhOut + Send + Sync + 'static,
    ) -> Self {
        Fake {
            calls: StdMutex::new(Vec::new()),
            handler: Box::new(handler),
        }
    }
    pub(super) fn run(&self, args: &[&str], stdin: Option<&str>) -> io::Result<GhOut> {
        self.calls.lock().unwrap().push((
            args.iter().map(|s| s.to_string()).collect(),
            stdin.map(str::to_owned),
        ));
        Ok((self.handler)(args, stdin))
    }
    pub(super) fn calls(&self) -> Vec<(Vec<String>, Option<String>)> {
        self.calls.lock().unwrap().clone()
    }
}

pub(super) fn ok(stdout: impl Into<String>) -> GhOut {
    GhOut {
        ok: true,
        stdout: stdout.into(),
        stderr: String::new(),
    }
}

pub(super) fn body_of(stdin: Option<&str>) -> Value {
    serde_json::from_str(stdin.unwrap_or("{}")).unwrap()
}

pub(super) fn fields_json(extra_area: Option<&str>) -> Value {
    let mut areas = vec![
        json!({ "id": "a-qring", "name": "q-ring" }),
        json!({ "id": "a-aibou", "name": "aibou" }),
    ];
    if let Some(a) = extra_area {
        areas.push(json!({ "id": format!("a-{a}"), "name": a }));
    }
    json!({ "nodes": [
        { "id": "F_TITLE", "name": "Title", "dataType": "TITLE" },
        { "id": "F_STATUS", "name": "Status", "dataType": "SINGLE_SELECT", "options": [
            { "id": "s-backlog", "name": "Backlog" }, { "id": "s-ready", "name": "Ready" },
            { "id": "s-prog", "name": "In progress" }, { "id": "s-review", "name": "In review" },
            { "id": "s-done", "name": "Done" } ] },
        { "id": "F_KIND", "name": "Kind", "dataType": "SINGLE_SELECT", "options": [
            { "id": "k-epic", "name": "Epic" }, { "id": "k-task", "name": "Task" } ] },
        { "id": "F_AREA", "name": "Area", "dataType": "SINGLE_SELECT", "options": areas },
        { "id": "F_SCHED", "name": "Scheduled", "dataType": "DATE" },
        { "id": "F_ORDER", "name": "Order", "dataType": "NUMBER" },
        { "id": "F_DONE", "name": "Done when", "dataType": "TEXT" },
        {}
    ] })
}

fn sv(field: &str, name: &str) -> Value {
    json!({ "__typename": "ProjectV2ItemFieldSingleSelectValue", "name": name, "field": { "name": field } })
}

/// A small board: an epic in the hub, a task under it (in another repo), a PR, a draft.
pub(super) fn item_nodes() -> Vec<Value> {
    vec![
        json!({ "id": "PVTI_epic", "type": "ISSUE", "fieldValues": { "nodes": [
            { "__typename": "ProjectV2ItemFieldRepositoryValue" },
            { "__typename": "ProjectV2ItemFieldTextValue", "text": "Aibou app", "field": { "name": "Title" } },
            sv("Status", "In progress"), sv("Kind", "Epic"), sv("Area", "aibou"),
            { "__typename": "ProjectV2ItemFieldDateValue", "date": "2026-09-29", "field": { "name": "Started" } },
            { "__typename": "ProjectV2ItemFieldTextValue", "text": "On Play", "field": { "name": "Done when" } }
          ] },
          "content": { "__typename": "Issue", "number": 20, "title": "Aibou \u{2014} pet care", "url": "https://github.com/acme/hub/issues/20",
            "state": "OPEN", "closedAt": null, "repository": { "nameWithOwner": "acme/hub" }, "parent": null,
            "subIssuesSummary": { "total": 7, "completed": 3 } } }),
        json!({ "id": "PVTI_task", "type": "ISSUE", "fieldValues": { "nodes": [
            sv("Status", "Ready"), sv("Kind", "Task"),
            { "__typename": "ProjectV2ItemFieldDateValue", "date": "2026-11-01", "field": { "name": "Scheduled" } },
            { "__typename": "ProjectV2ItemFieldNumberValue", "number": 2.5, "field": { "name": "Order" } }
          ] },
          "content": { "__typename": "Issue", "number": 12, "title": "Refund test", "url": "https://github.com/acme/aibou/issues/12",
            "state": "OPEN", "closedAt": null, "repository": { "nameWithOwner": "acme/aibou" },
            "parent": { "number": 20, "repository": { "nameWithOwner": "acme/hub" } },
            "subIssuesSummary": { "total": 0, "completed": 0 } } }),
        json!({ "id": "PVTI_pr", "type": "PULL_REQUEST", "fieldValues": { "nodes": [ sv("Status", "Done") ] },
          "content": { "__typename": "PullRequest", "number": 5, "title": "Fix", "url": "https://github.com/acme/niwa/pull/5",
            "state": "MERGED", "closedAt": "2026-10-30T10:00:00Z", "repository": { "nameWithOwner": "acme/niwa" } } }),
        json!({ "id": "PVTI_draft", "type": "DRAFT_ISSUE", "fieldValues": { "nodes": [] },
          "content": { "__typename": "DraftIssue", "title": "An idea" } }),
        json!({ "id": "PVTI_hidden", "type": "REDACTED", "fieldValues": { "nodes": [] }, "content": null }),
    ]
}

// ---- schedule and SCHEDULE.md --------------------------------------

pub(super) fn plan(area: Option<&str>, note: &str) -> DayPlan {
    DayPlan {
        area: area.map(str::to_owned),
        note: note.into(),
    }
}

pub(super) fn sample_schedule() -> Schedule {
    let mut s = Schedule::default();
    s.rhythm.mon = plan(Some("aibou"), "Play console");
    s.rhythm.wed = plan(Some("shiori"), "");
    s.rhythm.sun = plan(Some("niwa"), "");
    s.overrides.insert(
        "2026-11-01".into(),
        plan(Some("kansei"), "Board \u{2014} calendar"),
    );
    s.overrides.insert("2026-10-28".into(), plan(None, ""));
    s
}

pub(super) fn sample_board() -> BoardSnapshot {
    let mut items: Vec<BoardItem> = item_nodes().iter().filter_map(map_item).collect();
    let mut later = items[1].clone();
    later.item_id = "PVTI_later".into();
    later.number = 13;
    later.title = "Landing for Play".into();
    later.scheduled = Some("2026-11-10".into());
    let mut far = later.clone();
    far.item_id = "PVTI_far".into();
    far.number = 14;
    far.scheduled = Some("2026-12-25".into());
    let mut loose = later.clone();
    loose.item_id = "PVTI_loose".into();
    loose.number = 15;
    loose.title = "Pairing on two devices".into();
    loose.scheduled = None;
    loose.status = Some("In progress".into());
    loose.parent = Some(IssueRef {
        repo: "acme/hub".into(),
        number: 99,
    });
    items.extend([later, far, loose]);
    BoardSnapshot {
        fetched_at: "2026-11-01T03:30:00Z".into(),
        items,
        error: None,
        areas: vec![],
    }
}

// ---- board configuration --------------------------------------------

pub(super) fn cfg_json() -> Value {
    json!({
        "owner": "acme", "projectNumber": 7, "hubRepo": "acme/hub",
        "projectId": "PVT_test", "url": "https://github.com/users/acme/projects/7", "title": "Plans"
    })
}
