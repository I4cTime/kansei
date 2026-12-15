//! Board configuration (prefs.json `board`).

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::cache::read_cached;
use super::create::valid_repo;
use super::fields::{CACHE_LOCK, FieldDef, lock, parse_fields};
use super::gh::{Runner, graphql};
use super::items::{BoardSnapshot, fields_query, str_of};
use super::schedule_md::LANES;

/// What the board commands answer when prefs.json has no usable `board`.
pub const NOT_CONFIGURED: &str = "Board not configured";

/// The connected GitHub Project: what the user gave (owner, number, hub repo)
/// and what `board_configure` resolved (node id, URL, title). Same shape as
/// the front end's `prefs.board`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BoardConfig {
    /// GitHub user or organisation login.
    pub owner: String,
    pub project_number: u64,
    /// "owner/name": where epics are created.
    pub hub_repo: String,
    /// `PVT_...`
    pub project_id: String,
    pub url: String,
    pub title: String,
}

/// A GitHub login: letters, digits, `-`, `_` and `.` (as in a repo part).
fn valid_login(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

impl BoardConfig {
    /// The same rule as the front end's `sanitizePrefs`: every string
    /// non-empty, a positive project number, `hubRepo` as owner/name.
    pub fn is_valid(&self) -> bool {
        [&self.owner, &self.project_id, &self.url, &self.title]
            .iter()
            .all(|s| !s.trim().is_empty())
            && self.project_number > 0
            && valid_repo(&self.hub_repo)
    }

    pub(super) fn not_found(&self) -> String {
        format!(
            "project {} of {} was not found",
            self.project_number, self.owner
        )
    }
}

/// The `board` key of `<dir>/prefs.json`, when present and valid.
pub fn read_config(dir: &Path) -> Option<BoardConfig> {
    let prefs: Value =
        serde_json::from_str(&fs::read_to_string(dir.join("prefs.json")).ok()?).ok()?;
    serde_json::from_value::<BoardConfig>(prefs.get("board")?.clone())
        .ok()
        .filter(BoardConfig::is_valid)
}

/// What `board_fetch` and `board_cached` answer without a config.
pub fn not_configured() -> BoardSnapshot {
    BoardSnapshot {
        fetched_at: String::new(),
        items: Vec::new(),
        error: Some(NOT_CONFIGURED.into()),
        areas: Vec::new(),
    }
}

/// `board_cached`: the not-configured snapshot without a config, else board.json.
pub fn cached_for(dir: &Path) -> Option<BoardSnapshot> {
    match read_config(dir) {
        None => Some(not_configured()),
        Some(_) => read_cached(dir),
    }
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BoardSetup {
    pub config: BoardConfig,
    /// Required fields the project lacks (or has with another type).
    pub missing_fields: Vec<String>,
    /// Field -> required option names it lacks.
    pub missing_options: BTreeMap<String, Vec<String>>,
}

/// The fields the panels rely on: name, data type, required options.
const REQUIRED_FIELDS: [(&str, &str, &[&str]); 5] = [
    ("Status", "SINGLE_SELECT", &LANES),
    ("Kind", "SINGLE_SELECT", &["Epic", "Task"]),
    ("Area", "SINGLE_SELECT", &[]),
    ("Scheduled", "DATE", &[]),
    ("Order", "NUMBER", &[]),
];

/// Which required fields (and options) a project's field list lacks. Names
/// match case-insensitively, as in `board_set_field`.
pub fn check_fields(fields: &[FieldDef]) -> (Vec<String>, BTreeMap<String, Vec<String>>) {
    let mut missing = Vec::new();
    let mut options = BTreeMap::new();
    for (name, ty, wanted) in REQUIRED_FIELDS {
        let Some(f) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name) && f.data_type.eq_ignore_ascii_case(ty))
        else {
            missing.push(name.to_owned());
            continue;
        };
        let lacking: Vec<String> = wanted
            .iter()
            .filter(|w| !f.options.iter().any(|(_, n)| n.eq_ignore_ascii_case(w)))
            .map(|w| (*w).to_owned())
            .collect();
        if !lacking.is_empty() {
            options.insert(name.to_owned(), lacking);
        }
    }
    (missing, options)
}

/// A Project v2 by owner and number: tried as a user's, then as an
/// organisation's. Returns (node id, title, url) or the GitHub messages.
pub fn resolve_project(
    run: &Runner<'_>,
    owner: &str,
    number: u64,
) -> Result<(String, String, String), String> {
    let mut errors: Vec<String> = Vec::new();
    for kind in ["user", "organization"] {
        let query = format!(
            "query($o: String!, $n: Int!) {{ {kind}(login: $o) {{ projectV2(number: $n) {{ id title url }} }} }}"
        );
        match graphql(run, &query, json!({ "o": owner, "n": number })) {
            Ok((data, errs)) => {
                let project = data
                    .get(kind)
                    .and_then(|o| o.get("projectV2"))
                    .filter(|p| !p.is_null());
                if let Some(p) = project {
                    let field = |k: &str| p.get(k).and_then(str_of).unwrap_or_default();
                    let id = field("id");
                    if !id.is_empty() {
                        return Ok((id, field("title"), field("url")));
                    }
                }
                errors.extend(errs);
            }
            Err(e) => errors.push(e),
        }
    }
    errors.dedup();
    Err(if errors.is_empty() {
        format!("no project {number} found for {owner}")
    } else {
        errors.join("; ")
    })
}

/// `board_configure`: resolve the project, check its fields against the
/// conventions, clear the per-run field cache and the old board.json (it may
/// belong to another project). Missing fields are reported, not an error.
pub fn configure(
    run: &Runner<'_>,
    dir: &Path,
    fields_cache: &Mutex<Option<Vec<FieldDef>>>,
    owner: &str,
    project_number: u64,
    hub_repo: &str,
) -> Result<BoardSetup, String> {
    let owner = owner.trim();
    let hub_repo = hub_repo.trim();
    if !valid_login(owner) {
        return Err(format!("not a GitHub user or organisation: {owner}"));
    }
    if project_number == 0 {
        return Err("the project number starts at 1".into());
    }
    if !valid_repo(hub_repo) {
        return Err(format!("not an owner/name repository: {hub_repo}"));
    }
    let (project_id, title, url) = resolve_project(run, owner, project_number)?;
    let (data, errors) = graphql(run, &fields_query(), json!({ "id": project_id }))?;
    let fields = data
        .pointer("/node/fields")
        .map(parse_fields)
        .ok_or_else(|| {
            errors
                .first()
                .cloned()
                .unwrap_or_else(|| "the project's fields could not be read".into())
        })?;
    let (missing_fields, missing_options) = check_fields(&fields);
    *lock(fields_cache) = None;
    {
        let _g = lock(&CACHE_LOCK);
        match fs::remove_file(dir.join("board.json")) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot remove the old board.json: {e}")),
        }
    }
    Ok(BoardSetup {
        config: BoardConfig {
            owner: owner.to_owned(),
            project_number,
            hub_repo: hub_repo.to_owned(),
            project_id,
            url,
            title,
        },
        missing_fields,
        missing_options,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::cache::write_cache;
    use crate::board::configured;
    use crate::board::gh::GhOut;
    use crate::board::test_support::*;

    #[test]
    fn reads_the_board_config_from_prefs() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |v: Value| fs::write(tmp.path().join("prefs.json"), v.to_string()).unwrap();
        assert_eq!(read_config(tmp.path()), None, "no prefs.json");
        write(json!({ "fontSize": 13, "board": cfg_json() }));
        assert_eq!(read_config(tmp.path()).as_ref(), Some(&*CFG));
        assert_eq!(
            serde_json::to_value(&*CFG).unwrap(),
            cfg_json(),
            "camelCase, same shape as the pref"
        );

        write(json!({ "board": null }));
        assert_eq!(read_config(tmp.path()), None);
        write(json!({ "workspaceRoots": [] }));
        assert_eq!(read_config(tmp.path()), None);
        let bad = [
            ("owner", json!("")),
            ("owner", json!("  ")),
            ("projectNumber", json!(0)),
            ("projectNumber", json!(-3)),
            ("projectNumber", json!(2.5)),
            ("projectNumber", json!("7")),
            ("hubRepo", json!("hub")),
            ("hubRepo", json!("acme/hub/x")),
            ("hubRepo", json!("acme/h b")),
            ("projectId", json!("")),
            ("url", json!(null)),
            ("title", json!(5)),
        ];
        for (k, v) in bad {
            let mut b = cfg_json();
            b[k] = v.clone();
            write(json!({ "board": b }));
            assert_eq!(read_config(tmp.path()), None, "{k} = {v}");
        }
        let mut b = cfg_json();
        b.as_object_mut().unwrap().remove("title");
        write(json!({ "board": b }));
        assert_eq!(read_config(tmp.path()), None, "a missing key");
        fs::write(tmp.path().join("prefs.json"), "{ broken").unwrap();
        assert_eq!(read_config(tmp.path()), None);
    }

    #[test]
    fn without_a_config_the_board_reports_not_configured() {
        let tmp = tempfile::tempdir().unwrap();
        write_cache(tmp.path(), &sample_board()).unwrap();
        let none = cached_for(tmp.path()).unwrap();
        assert_eq!(none, not_configured());
        assert_eq!(none.fetched_at, "");
        assert!(none.items.is_empty());
        assert_eq!(none.error.as_deref(), Some("Board not configured"));
        assert_eq!(configured(tmp.path()), Err("Board not configured".into()));

        fs::write(
            tmp.path().join("prefs.json"),
            json!({ "board": cfg_json() }).to_string(),
        )
        .unwrap();
        assert_eq!(cached_for(tmp.path()), Some(sample_board()));
        assert_eq!(configured(tmp.path()).as_ref(), Ok(&*CFG));
    }

    fn field(name: &str, ty: &str, options: &[&str]) -> FieldDef {
        FieldDef {
            id: format!("F_{name}"),
            name: name.into(),
            data_type: ty.into(),
            options: options
                .iter()
                .map(|o| (format!("o-{o}"), (*o).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn detects_missing_fields_and_options() {
        let (fields, options) = check_fields(&parse_fields(&fields_json(None)));
        assert!(fields.is_empty(), "{fields:?}");
        assert!(options.is_empty(), "{options:?}");

        let defs = vec![
            field("Title", "TITLE", &[]),
            // Lower case names and options still count.
            field(
                "status",
                "SINGLE_SELECT",
                &["backlog", "Ready", "In progress", "Done", "Icebox"],
            ),
            field("Kind", "SINGLE_SELECT", &["Epic"]),
            field("Area", "SINGLE_SELECT", &[]),
            // Scheduled with the wrong type is as good as missing.
            field("Scheduled", "TEXT", &[]),
            field("Target", "DATE", &[]),
        ];
        let (fields, options) = check_fields(&defs);
        assert_eq!(fields, vec!["Scheduled", "Order"]);
        assert_eq!(
            options,
            BTreeMap::from([
                ("Kind".to_owned(), vec!["Task".to_owned()]),
                ("Status".to_owned(), vec!["In review".to_owned()]),
            ])
        );

        let (fields, options) = check_fields(&[]);
        assert_eq!(fields, vec!["Status", "Kind", "Area", "Scheduled", "Order"]);
        assert!(options.is_empty());
    }

    /// A fake GitHub with one user (`acme`, project 7) and one organisation
    /// (`acme-org`, project 2, without an Order field).
    fn owners_fake() -> Fake {
        Fake::new(|args, stdin| {
            assert_eq!(&args[..2], &["api", "graphql"]);
            let body = body_of(stdin);
            let q = body["query"].as_str().unwrap();
            let v = &body["variables"];
            let (o, n) = (v["o"].as_str().unwrap_or(""), v["n"].as_u64().unwrap_or(0));
            if q.contains("user(login: $o)") {
                return match (o, n) {
                    ("acme", 7) => ok(json!({ "data": { "user": { "projectV2": {
                        "id": "PVT_test", "title": "Plans", "url": "https://github.com/users/acme/projects/7" } } } }).to_string()),
                    ("acme", _) => GhOut { ok: false, stdout: json!({ "data": { "user": { "projectV2": null } },
                        "errors": [{ "message": format!("Could not resolve to a ProjectV2 with the number {n}.") }] }).to_string(), stderr: String::new() },
                    _ => GhOut { ok: false, stdout: json!({ "data": { "user": null },
                        "errors": [{ "message": format!("Could not resolve to a User with the login of '{o}'.") }] }).to_string(), stderr: String::new() },
                };
            }
            if q.contains("organization(login: $o)") {
                return match (o, n) {
                    ("acme-org", 2) => ok(json!({ "data": { "organization": { "projectV2": {
                        "id": "PVT_org", "title": "Roadmap", "url": "https://github.com/orgs/acme-org/projects/2" } } } }).to_string()),
                    _ => GhOut { ok: false, stdout: json!({ "data": { "organization": null },
                        "errors": [{ "message": format!("Could not resolve to an Organization with the login of '{o}'.") }] }).to_string(), stderr: String::new() },
                };
            }
            if q.contains("fields(first: 50)") {
                let mut fields = fields_json(None);
                if v["id"] == "PVT_org" {
                    fields["nodes"]
                        .as_array_mut()
                        .unwrap()
                        .retain(|f| f["name"] != "Order");
                }
                return ok(json!({ "data": { "node": { "fields": fields } } }).to_string());
            }
            panic!("unexpected query {q}");
        })
    }

    #[test]
    fn resolves_user_then_organisation_projects() {
        let fake = owners_fake();
        let run = |a: &[&str], s: Option<&str>| fake.run(a, s);
        assert_eq!(
            resolve_project(&run, "acme", 7),
            Ok((
                "PVT_test".into(),
                "Plans".into(),
                "https://github.com/users/acme/projects/7".into()
            ))
        );
        assert_eq!(fake.calls().len(), 1, "a user's project needs one query");

        assert_eq!(
            resolve_project(&run, "acme-org", 2),
            Ok((
                "PVT_org".into(),
                "Roadmap".into(),
                "https://github.com/orgs/acme-org/projects/2".into()
            ))
        );
        assert_eq!(fake.calls().len(), 3, "user first, then organization");

        let e = resolve_project(&run, "nobody", 1).unwrap_err();
        assert_eq!(
            e,
            "Could not resolve to a User with the login of 'nobody'.; Could not resolve to an Organization with the login of 'nobody'."
        );
        let e = resolve_project(&run, "acme", 9).unwrap_err();
        assert!(
            e.starts_with("Could not resolve to a ProjectV2 with the number 9."),
            "{e}"
        );

        let missing = |_: &[&str], _: Option<&str>| -> io::Result<GhOut> {
            Err(io::Error::from(io::ErrorKind::NotFound))
        };
        assert_eq!(
            resolve_project(&missing, "acme", 7),
            Err("gh is not installed (or not on PATH)".into()),
            "the same error twice is said once"
        );
    }

    #[test]
    fn configure_resolves_checks_and_clears_the_caches() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = owners_fake();
        let run = |a: &[&str], s: Option<&str>| fake.run(a, s);
        let cache = Mutex::new(Some(parse_fields(&fields_json(None))));
        write_cache(tmp.path(), &sample_board()).unwrap();

        let setup = configure(&run, tmp.path(), &cache, " acme ", 7, " acme/hub ").unwrap();
        assert_eq!(setup.config, *CFG);
        assert!(setup.missing_fields.is_empty());
        assert!(setup.missing_options.is_empty());
        assert!(
            cache.lock().unwrap().is_none(),
            "the field cache is cleared"
        );
        assert!(
            !tmp.path().join("board.json").exists(),
            "the old board is dropped"
        );
        let json = serde_json::to_value(&setup).unwrap();
        assert_eq!(json["config"], cfg_json());
        assert_eq!(json["missingFields"], json!([]));
        assert_eq!(json["missingOptions"], json!({}));

        // An organisation's project without Order: reported, not an error.
        let setup = configure(&run, tmp.path(), &cache, "acme-org", 2, "acme-org/plans").unwrap();
        assert_eq!(setup.config.project_id, "PVT_org");
        assert_eq!(setup.config.title, "Roadmap");
        assert_eq!(setup.missing_fields, vec!["Order"]);

        // Not found: the gh message.
        let e = configure(&run, tmp.path(), &cache, "acme", 9, "acme/hub").unwrap_err();
        assert!(e.contains("ProjectV2 with the number 9"), "{e}");

        // Bad input never reaches gh.
        let before = fake.calls().len();
        assert!(configure(&run, tmp.path(), &cache, "", 7, "acme/hub").is_err());
        assert!(configure(&run, tmp.path(), &cache, "ac me", 7, "acme/hub").is_err());
        assert!(configure(&run, tmp.path(), &cache, "acme", 0, "acme/hub").is_err());
        assert!(configure(&run, tmp.path(), &cache, "acme", 7, "hub").is_err());
        assert_eq!(fake.calls().len(), before);
    }
}
