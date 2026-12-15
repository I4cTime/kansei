//! activity_days.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::dates::{format_date, parse_date};
use super::schedule_md::workspace_roots;
use crate::files::home_dir;
use crate::sessions::history_lines;
use crate::workspace;

/// `activity_days` refuses longer ranges.
pub const MAX_ACTIVITY_DAYS: i64 = 400;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct ActivityDay {
    pub date: String,
    /// Project path -> prompt count.
    pub projects: BTreeMap<String, u32>,
}

/// The deepest workspace project containing `cwd` (as scanned), else `cwd`.
fn project_for(cwd: &str, projects: &[(PathBuf, Option<PathBuf>)]) -> String {
    let p = Path::new(cwd);
    projects
        .iter()
        .filter_map(|(given, canon)| {
            // Depth of the spelling that contains cwd, so the closest project wins.
            let depth = [Some(given), canon.as_ref()]
                .into_iter()
                .flatten()
                .filter(|q| p.starts_with(q))
                .map(|q| q.components().count())
                .max()?;
            Some((depth, given))
        })
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, given)| given.to_string_lossy().into_owned())
        .unwrap_or_else(|| {
            let t = cwd.trim_end_matches('/');
            if t.is_empty() {
                cwd.to_owned()
            } else {
                t.to_owned()
            }
        })
}

/// Prompts per day (`to_day` maps epoch ms to a local day) and project from
/// history.jsonl, for every day from `from` to `to` inclusive.
pub fn activity_between(
    from: &str,
    to: &str,
    history: &Path,
    projects: &[(PathBuf, Option<PathBuf>)],
    to_day: &dyn Fn(i64) -> i64,
) -> Result<Vec<ActivityDay>, String> {
    let f = parse_date(from).ok_or_else(|| format!("not a YYYY-MM-DD date: {from}"))?;
    let t = parse_date(to).ok_or_else(|| format!("not a YYYY-MM-DD date: {to}"))?;
    if t < f {
        return Err("the range ends before it starts".into());
    }
    if t - f >= MAX_ACTIVITY_DAYS {
        return Err(format!("at most {MAX_ACTIVITY_DAYS} days at a time"));
    }
    let mut days: BTreeMap<i64, BTreeMap<String, u32>> = BTreeMap::new();
    let mut groups: HashMap<String, String> = HashMap::new();
    for h in history_lines(history) {
        let (Some(ts), Some(cwd)) = (h.timestamp, h.project.filter(|p| !p.is_empty())) else {
            continue;
        };
        let d = to_day(ts);
        if d < f || d > t {
            continue;
        }
        let key = groups
            .entry(cwd.clone())
            .or_insert_with(|| project_for(&cwd, projects))
            .clone();
        *days.entry(d).or_default().entry(key).or_insert(0) += 1;
    }
    Ok((f..=t)
        .map(|d| ActivityDay {
            date: format_date(d),
            projects: days.remove(&d).unwrap_or_default(),
        })
        .collect())
}

/// Projects of the last workspace scan, or a fresh scan of the configured roots.
pub(super) fn activity_projects(dir: &Path) -> Vec<(PathBuf, Option<PathBuf>)> {
    let last = workspace::last_projects();
    if !last.is_empty() {
        return last;
    }
    let home = home_dir().ok().and_then(|h| h.canonicalize().ok());
    let roots: Vec<String> = workspace_roots(dir, home.as_deref())
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    workspace::with_canonical(workspace::project_paths(&workspace::scan(
        &roots,
        home.as_deref(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::dates::parse_iso_utc;
    use serde_json::{Value, json};
    use std::fs;

    #[test]
    fn activity_buckets_by_local_day_and_project() {
        let tmp = tempfile::tempdir().unwrap();
        let history = tmp.path().join("history.jsonl");
        let ms = |s: &str| parse_iso_utc(s).unwrap() * 1000;
        let lines = [
            json!({ "display": "a", "timestamp": ms("2026-11-01T03:30:00Z"), "project": "/dev/products/aibou", "sessionId": "s" }),
            json!({ "display": "b", "timestamp": ms("2026-11-01T06:00:00Z"), "project": "/dev/products/aibou/web/src", "sessionId": "s" }),
            json!({ "display": "c", "timestamp": ms("2026-11-01T12:00:00Z"), "project": "/dev/sites/i4c/apps/qring", "sessionId": "t" }),
            json!({ "display": "d", "timestamp": ms("2026-11-01T12:00:00Z"), "project": "/elsewhere/", "sessionId": "t" }),
            json!({ "display": "e", "timestamp": ms("2026-11-03T12:00:00Z"), "project": "/dev/products/aibou", "sessionId": "t" }),
            json!({ "display": "no project", "timestamp": ms("2026-11-01T12:00:00Z") }),
        ];
        let text: Vec<String> = lines
            .iter()
            .map(Value::to_string)
            .chain(["garbage".to_owned()])
            .collect();
        fs::write(&history, text.join("\n")).unwrap();
        let projects = vec![
            (PathBuf::from("/dev/products/aibou"), None),
            (PathBuf::from("/dev/sites/i4c"), None),
            (
                PathBuf::from("/real/qring"),
                Some(PathBuf::from("/dev/sites/i4c/apps/qring")),
            ),
        ];
        // Local time = UTC-5: 03:30Z on the 1st is still the 31st.
        let to_day = |ms: i64| (ms / 1000 - 5 * 3600).div_euclid(86_400);
        let days =
            activity_between("2026-10-31", "2026-11-02", &history, &projects, &to_day).unwrap();
        assert_eq!(days.len(), 3);
        assert_eq!(days[0].date, "2026-10-31");
        assert_eq!(
            days[0].projects,
            BTreeMap::from([("/dev/products/aibou".to_owned(), 1)])
        );
        assert_eq!(
            days[1].projects,
            BTreeMap::from([
                ("/dev/products/aibou".to_owned(), 1),
                ("/real/qring".to_owned(), 1),
                ("/elsewhere".to_owned(), 1),
            ])
        );
        assert!(days[2].projects.is_empty(), "the 3rd is outside the range");
        assert!(
            activity_between("2026-11-02", "2026-11-01", &history, &projects, &to_day).is_err()
        );
        assert!(
            activity_between("2025-01-01", "2026-11-01", &history, &projects, &to_day).is_err()
        );
    }
}
