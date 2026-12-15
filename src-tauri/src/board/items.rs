//! Board items.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IssueRef {
    pub repo: String,
    pub number: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SubIssues {
    pub total: u64,
    pub completed: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BoardItem {
    pub item_id: String,
    pub number: u64,
    pub repo: String,
    pub title: String,
    pub url: String,
    /// "open" | "closed" (a merged PR is closed).
    pub state: String,
    pub closed_at: Option<String>,
    pub is_pr: bool,
    pub status: Option<String>,
    pub kind: Option<String>,
    pub area: Option<String>,
    pub scheduled: Option<String>,
    pub started: Option<String>,
    pub target: Option<String>,
    pub order: Option<f64>,
    pub done_when: Option<String>,
    pub outcome: Option<String>,
    pub parent: Option<IssueRef>,
    #[serde(default)]
    pub sub_issues: SubIssues,
}

impl BoardItem {
    pub(super) fn is_epic(&self) -> bool {
        self.kind.as_deref() == Some("Epic")
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BoardSnapshot {
    /// ISO UTC; "" when the board was never fetched.
    pub fetched_at: String,
    pub items: Vec<BoardItem>,
    pub error: Option<String>,
    /// The Area field's option names, in board order.
    #[serde(default)]
    pub areas: Vec<String>,
}

const ITEM_FRAGMENT: &str = "fragment Item on ProjectV2Item { id type \
fieldValues(first: 30) { nodes { __typename \
... on ProjectV2ItemFieldSingleSelectValue { name field { ... on ProjectV2FieldCommon { name } } } \
... on ProjectV2ItemFieldDateValue { date field { ... on ProjectV2FieldCommon { name } } } \
... on ProjectV2ItemFieldNumberValue { number field { ... on ProjectV2FieldCommon { name } } } \
... on ProjectV2ItemFieldTextValue { text field { ... on ProjectV2FieldCommon { name } } } } } \
content { __typename \
... on Issue { number title url state closedAt repository { nameWithOwner } \
parent { number repository { nameWithOwner } } subIssuesSummary { total completed } } \
... on PullRequest { number title url state closedAt repository { nameWithOwner } } } }";

const FIELDS_SELECTION: &str = "fields(first: 50) { nodes { \
... on ProjectV2FieldCommon { id name dataType } \
... on ProjectV2SingleSelectField { options { id name } } } }";

pub(super) fn board_query() -> String {
    format!(
        "query($id: ID!, $after: String) {{ node(id: $id) {{ ... on ProjectV2 {{ {FIELDS_SELECTION} \
items(first: 100, after: $after) {{ pageInfo {{ hasNextPage endCursor }} nodes {{ ...Item }} }} }} }} }} {ITEM_FRAGMENT}"
    )
}

pub(super) fn item_query() -> String {
    format!(
        "query($id: ID!) {{ node(id: $id) {{ ... on ProjectV2Item {{ ...Item }} }} }} {ITEM_FRAGMENT}"
    )
}

pub(super) fn fields_query() -> String {
    format!("query($id: ID!) {{ node(id: $id) {{ ... on ProjectV2 {{ {FIELDS_SELECTION} }} }} }}")
}

pub(super) fn str_of(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

/// One `ProjectV2Item` node -> BoardItem. Draft issues and items whose
/// content is not visible (no number or repository) are skipped.
pub fn map_item(node: &Value) -> Option<BoardItem> {
    let item_id = node.get("id")?.as_str()?.to_owned();
    let content = node.get("content")?;
    let is_pr = match content.get("__typename")?.as_str()? {
        "Issue" => false,
        "PullRequest" => true,
        _ => return None,
    };
    let number = content.get("number")?.as_u64()?;
    let repo = content
        .pointer("/repository/nameWithOwner")?
        .as_str()?
        .to_owned();
    let state = match content.get("state").and_then(Value::as_str) {
        Some("OPEN") => "open",
        _ => "closed",
    };
    let parent = content
        .get("parent")
        .filter(|p| !p.is_null())
        .and_then(|p| {
            Some(IssueRef {
                repo: p.pointer("/repository/nameWithOwner")?.as_str()?.to_owned(),
                number: p.get("number")?.as_u64()?,
            })
        });
    let sub_issues = content
        .get("subIssuesSummary")
        .map(|s| SubIssues {
            total: s.get("total").and_then(Value::as_u64).unwrap_or(0),
            completed: s.get("completed").and_then(Value::as_u64).unwrap_or(0),
        })
        .unwrap_or_default();
    let mut item = BoardItem {
        item_id,
        number,
        repo,
        title: content.get("title").and_then(str_of).unwrap_or_default(),
        url: content.get("url").and_then(str_of).unwrap_or_default(),
        state: state.to_owned(),
        closed_at: content.get("closedAt").and_then(str_of),
        is_pr,
        status: None,
        kind: None,
        area: None,
        scheduled: None,
        started: None,
        target: None,
        order: None,
        done_when: None,
        outcome: None,
        parent,
        sub_issues,
    };
    let values = node
        .pointer("/fieldValues/nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for fv in values {
        let Some(name) = fv.pointer("/field/name").and_then(Value::as_str) else {
            continue;
        };
        let text = || {
            fv.get("name")
                .or_else(|| fv.get("date"))
                .or_else(|| fv.get("text"))
                .and_then(str_of)
        };
        match name.to_ascii_lowercase().as_str() {
            "status" => item.status = text(),
            "kind" => item.kind = text(),
            "area" => item.area = text(),
            "scheduled" => item.scheduled = text(),
            "started" => item.started = text(),
            "target" => item.target = text(),
            "done when" => item.done_when = text(),
            "outcome" => item.outcome = text(),
            "order" => item.order = fv.get("number").and_then(Value::as_f64),
            _ => {}
        }
    }
    Some(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::test_support::*;

    #[test]
    fn maps_graphql_items() {
        let items: Vec<BoardItem> = item_nodes().iter().filter_map(map_item).collect();
        assert_eq!(items.len(), 3, "draft and redacted items are skipped");
        let epic = &items[0];
        assert_eq!(epic.item_id, "PVTI_epic");
        assert_eq!((epic.repo.as_str(), epic.number), ("acme/hub", 20));
        assert_eq!(epic.state, "open");
        assert_eq!(epic.status.as_deref(), Some("In progress"));
        assert_eq!(epic.kind.as_deref(), Some("Epic"));
        assert_eq!(epic.area.as_deref(), Some("aibou"));
        assert_eq!(epic.started.as_deref(), Some("2026-09-29"));
        assert_eq!(epic.done_when.as_deref(), Some("On Play"));
        assert_eq!(
            epic.sub_issues,
            SubIssues {
                total: 7,
                completed: 3
            }
        );
        assert_eq!(epic.parent, None);
        assert!(!epic.is_pr);

        let task = &items[1];
        assert_eq!(task.scheduled.as_deref(), Some("2026-11-01"));
        assert_eq!(task.order, Some(2.5));
        assert_eq!(
            task.parent,
            Some(IssueRef {
                repo: "acme/hub".into(),
                number: 20
            })
        );
        assert_eq!(task.area, None);

        let pr = &items[2];
        assert!(pr.is_pr);
        assert_eq!(pr.state, "closed", "merged counts as closed");
        assert_eq!(pr.closed_at.as_deref(), Some("2026-10-30T10:00:00Z"));
        assert_eq!(pr.sub_issues, SubIssues::default());

        let json = serde_json::to_value(task).unwrap();
        for key in [
            "itemId",
            "number",
            "repo",
            "title",
            "url",
            "state",
            "closedAt",
            "isPr",
            "status",
            "kind",
            "area",
            "scheduled",
            "started",
            "target",
            "order",
            "doneWhen",
            "outcome",
            "parent",
            "subIssues",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
    }
}
