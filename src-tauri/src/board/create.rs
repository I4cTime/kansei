//! Creating tasks and epics.

use serde::Deserialize;
use serde_json::{Value, json};

use super::cache::cache_upsert;
use super::dates::parse_date;
use super::fields::Ctx;
use super::gh::{gh, graphql, graphql_strict};
use super::items::{BoardItem, IssueRef, str_of};

pub(super) fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

fn split_repo(repo: &str) -> (&str, &str) {
    repo.split_once('/').unwrap_or((repo, ""))
}

/// The issue URL `gh issue create` printed (its last https line) and its number.
pub fn parse_issue_url(stdout: &str) -> Option<(String, u64)> {
    let url = stdout
        .lines()
        .map(str::trim)
        .rev()
        .find(|l| l.starts_with("https://"))?;
    let number = url.rsplit('/').next()?.parse().ok()?;
    Some((url.to_owned(), number))
}

fn issue_create(ctx: &Ctx, repo: &str, title: &str, body: &str) -> Result<(String, u64), String> {
    let (repo_a, title_a, body_a) = (
        format!("--repo={repo}"),
        format!("--title={title}"),
        format!("--body={body}"),
    );
    let out = gh(
        ctx.gh,
        &["issue", "create", &repo_a, &title_a, &body_a],
        None,
    )?;
    parse_issue_url(&out)
        .ok_or_else(|| format!("gh issue create printed no issue URL: {}", out.trim()))
}

fn add_sub_issue(ctx: &Ctx, parent: &IssueRef, child_repo: &str, child: u64) -> Result<(), String> {
    let (po, pn) = split_repo(&parent.repo);
    let (co, cn) = split_repo(child_repo);
    let (data, _) = graphql(
        ctx.gh,
        "query($po: String!, $pn: String!, $pi: Int!, $co: String!, $cn: String!, $ci: Int!) { \
parent: repository(owner: $po, name: $pn) { issue(number: $pi) { id } } \
child: repository(owner: $co, name: $cn) { issue(number: $ci) { id } } }",
        json!({ "po": po, "pn": pn, "pi": parent.number, "co": co, "cn": cn, "ci": child }),
    )?;
    let parent_id = data
        .pointer("/parent/issue/id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("epic {}#{} not found", parent.repo, parent.number))?;
    let child_id = data
        .pointer("/child/issue/id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("issue {child_repo}#{child} not found"))?;
    graphql_strict(
        ctx.gh,
        "mutation($parent: ID!, $child: ID!) { addSubIssue(input: { issueId: $parent, subIssueId: $child }) { issue { id } } }",
        json!({ "parent": parent_id, "child": child_id }),
    )?;
    Ok(())
}

/// `gh project item-add` (idempotent) -> the item id.
fn item_add(ctx: &Ctx, url: &str) -> Result<String, String> {
    let number = ctx.config.project_number.to_string();
    let out = gh(
        ctx.gh,
        &[
            "project",
            "item-add",
            &number,
            "--owner",
            &ctx.config.owner,
            "--url",
            url,
            "--format",
            "json",
        ],
        None,
    )?;
    serde_json::from_str::<Value>(out.trim())
        .ok()
        .and_then(|v| str_of(v.get("id")?))
        .ok_or_else(|| "gh project item-add returned no item id".to_string())
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct NewTask {
    pub repo: String,
    pub title: String,
    pub body: String,
    pub epic: Option<IssueRef>,
    pub scheduled: Option<String>,
}

/// Create an issue, link it under its epic, add it to the board as a Task
/// (with Scheduled when given). Errors after the issue exists name its URL.
pub fn create_task(ctx: &Ctx, t: &NewTask) -> Result<BoardItem, String> {
    let repo = t.repo.trim();
    let title = t.title.trim();
    if !valid_repo(repo) {
        return Err(format!("not an owner/name repository: {repo}"));
    }
    if title.is_empty() {
        return Err("a task needs a title".into());
    }
    if let Some(e) = &t.epic
        && !valid_repo(&e.repo)
    {
        return Err(format!("not an owner/name repository: {}", e.repo));
    }
    let scheduled = t
        .scheduled
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(s) = scheduled {
        parse_date(s).ok_or_else(|| format!("not a YYYY-MM-DD date: {s}"))?;
    }
    let (url, number) = issue_create(ctx, repo, title, &t.body)?;
    let after = |what: &str| {
        let url = url.clone();
        let what = what.to_owned();
        move |e: String| format!("created {url}, but {what} failed: {e}")
    };
    if let Some(epic) = &t.epic {
        add_sub_issue(ctx, epic, repo, number).map_err(after("linking it to its epic"))?;
    }
    let item_id = item_add(ctx, &url).map_err(after("adding it to the board"))?;
    ctx.set_value(&item_id, "kind", &json!("Task"))
        .map_err(after("setting Kind"))?;
    if let Some(s) = scheduled {
        ctx.set_value(&item_id, "scheduled", &json!(s))
            .map_err(after("setting Scheduled"))?;
    }
    let item = ctx.fetch_item(&item_id).map_err(after("reading it back"))?;
    cache_upsert(ctx.dir, &item);
    Ok(item)
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct NewEpic {
    pub title: String,
    pub body: String,
    pub area: Option<String>,
    pub done_when: Option<String>,
}

/// Create an epic issue in the configured hub repo and add it to the board as an Epic.
pub fn create_epic(ctx: &Ctx, e: &NewEpic) -> Result<BoardItem, String> {
    let title = e.title.trim();
    if title.is_empty() {
        return Err("an epic needs a title".into());
    }
    let (url, _) = issue_create(ctx, &ctx.config.hub_repo, title, &e.body)?;
    let after = |what: &str| {
        let url = url.clone();
        let what = what.to_owned();
        move |err: String| format!("created {url}, but {what} failed: {err}")
    };
    let item_id = item_add(ctx, &url).map_err(after("adding it to the board"))?;
    ctx.set_value(&item_id, "kind", &json!("Epic"))
        .map_err(after("setting Kind"))?;
    if let Some(a) = e.area.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        ctx.set_value(&item_id, "area", &json!(a))
            .map_err(after("setting Area"))?;
    }
    if let Some(d) = e
        .done_when
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        ctx.set_value(&item_id, "doneWhen", &json!(d))
            .map_err(after("setting Done when"))?;
    }
    let item = ctx.fetch_item(&item_id).map_err(after("reading it back"))?;
    cache_upsert(ctx.dir, &item);
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::gh::GhOut;
    use crate::board::test_support::*;
    use std::sync::Mutex;

    #[test]
    fn create_task_runs_the_expected_gh_calls() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = Fake::new(|args, stdin| {
            if args[0] == "issue" {
                return ok(
                    "Creating issue in acme/aibou\n\nhttps://github.com/acme/aibou/issues/12\n",
                );
            }
            if args[0] == "project" {
                return ok(r#"{"id":"PVTI_task","title":"Refund test"}"#);
            }
            let body = body_of(stdin);
            let q = body["query"].as_str().unwrap();
            let v = &body["variables"];
            if q.contains("parent: repository") {
                assert_eq!(
                    (v["po"].as_str(), v["pn"].as_str(), v["pi"].as_u64()),
                    (Some("acme"), Some("hub"), Some(20))
                );
                assert_eq!(
                    (v["co"].as_str(), v["cn"].as_str(), v["ci"].as_u64()),
                    (Some("acme"), Some("aibou"), Some(12))
                );
                return ok(json!({ "data": { "parent": { "issue": { "id": "I_epic" } }, "child": { "issue": { "id": "I_new" } } } }).to_string());
            }
            if q.contains("addSubIssue") {
                assert_eq!(v["parent"], "I_epic");
                assert_eq!(v["child"], "I_new");
                return ok(
                    json!({ "data": { "addSubIssue": { "issue": { "id": "I_epic" } } } })
                        .to_string(),
                );
            }
            if q.contains("fields(first: 50)") {
                return ok(
                    json!({ "data": { "node": { "fields": fields_json(None) } } }).to_string(),
                );
            }
            if q.contains("updateProjectV2ItemFieldValue") {
                return ok(json!({ "data": { "updateProjectV2ItemFieldValue": { "projectV2Item": { "id": "PVTI_task" } } } }).to_string());
            }
            if q.contains("... on ProjectV2Item") {
                return ok(json!({ "data": { "node": item_nodes()[1] } }).to_string());
            }
            panic!("unexpected {args:?} {q}");
        });
        let run = |a: &[&str], s: Option<&str>| fake.run(a, s);
        let cache = Mutex::new(None);
        let ctx = Ctx {
            gh: &run,
            dir: tmp.path(),
            fields: &cache,
            config: &CFG,
        };
        let t = NewTask {
            repo: "acme/aibou".into(),
            title: "--Refund test".into(),
            body: String::new(),
            epic: Some(IssueRef {
                repo: "acme/hub".into(),
                number: 20,
            }),
            scheduled: Some("2026-11-01".into()),
        };
        let item = create_task(&ctx, &t).unwrap();
        assert_eq!(item.number, 12);
        let calls = fake.calls();
        assert_eq!(
            calls[0].0,
            [
                "issue",
                "create",
                "--repo=acme/aibou",
                "--title=--Refund test",
                "--body="
            ]
        );
        assert_eq!(
            calls[3].0,
            [
                "project",
                "item-add",
                "7",
                "--owner",
                "acme",
                "--url",
                "https://github.com/acme/aibou/issues/12",
                "--format",
                "json"
            ]
        );
        let values: Vec<Value> = calls
            .iter()
            .filter_map(|(_, s)| s.as_deref())
            .map(|s| body_of(Some(s)))
            .filter(|b| {
                b["query"]
                    .as_str()
                    .unwrap()
                    .contains("updateProjectV2ItemFieldValue")
            })
            .map(|b| b["variables"]["value"].clone())
            .collect();
        assert_eq!(
            values,
            vec![
                json!({ "singleSelectOptionId": "k-task" }),
                json!({ "date": "2026-11-01" })
            ]
        );

        // Validation happens before any gh call.
        let before = fake.calls().len();
        assert!(
            create_task(
                &ctx,
                &NewTask {
                    repo: "aibou".into(),
                    title: "x".into(),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(
            create_task(
                &ctx,
                &NewTask {
                    repo: "acme/aibou".into(),
                    title: " ".into(),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(
            create_task(
                &ctx,
                &NewTask {
                    repo: "acme/aibou".into(),
                    title: "x".into(),
                    scheduled: Some("soon".into()),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert_eq!(fake.calls().len(), before);
    }

    #[test]
    fn create_epic_goes_to_the_hub_and_reports_partial_failures() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = Fake::new(|args, _| {
            if args[0] == "issue" {
                return ok("https://github.com/acme/hub/issues/31\n");
            }
            GhOut {
                ok: false,
                stdout: String::new(),
                stderr: "gh: missing project scope".into(),
            }
        });
        let run = |a: &[&str], s: Option<&str>| fake.run(a, s);
        let cache = Mutex::new(None);
        let ctx = Ctx {
            gh: &run,
            dir: tmp.path(),
            fields: &cache,
            config: &CFG,
        };
        let e = create_epic(
            &ctx,
            &NewEpic {
                title: "Kansei board".into(),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(
            e,
            "created https://github.com/acme/hub/issues/31, but adding it to the board failed: missing project scope"
        );
        assert_eq!(fake.calls()[0].0[2], "--repo=acme/hub");
    }
}
