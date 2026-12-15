//! Fields (ids resolved from names).

use std::path::Path;
use std::sync::Mutex;

use serde_json::{Value, json};

use super::config::BoardConfig;
use super::dates::parse_date;
use super::gh::{Runner, graphql, graphql_strict};
use super::items::{BoardItem, fields_query, item_query, map_item, str_of};

#[derive(Debug, Clone, PartialEq)]
pub struct FieldDef {
    pub id: String,
    pub name: String,
    pub data_type: String,
    /// (id, name) of single-select options.
    pub options: Vec<(String, String)>,
}

pub fn parse_fields(fields: &Value) -> Vec<FieldDef> {
    fields
        .get("nodes")
        .and_then(Value::as_array)
        .map(|nodes| {
            nodes
                .iter()
                .filter_map(|n| {
                    Some(FieldDef {
                        id: n.get("id")?.as_str()?.to_owned(),
                        name: n.get("name")?.as_str()?.to_owned(),
                        data_type: n.get("dataType").and_then(str_of).unwrap_or_default(),
                        options: n
                            .get("options")
                            .and_then(Value::as_array)
                            .map(|o| {
                                o.iter()
                                    .filter_map(|o| {
                                        Some((
                                            o.get("id")?.as_str()?.to_owned(),
                                            o.get("name")?.as_str()?.to_owned(),
                                        ))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn area_options(fields: &[FieldDef]) -> Vec<String> {
    fields
        .iter()
        .find(|f| f.name.eq_ignore_ascii_case("Area"))
        .map(|f| f.options.iter().map(|(_, n)| n.clone()).collect())
        .unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum FieldType {
    Single,
    Date,
    Number,
    Text,
}

/// `board_set_field` keys -> board field name and type.
fn field_spec(key: &str) -> Option<(&'static str, FieldType)> {
    Some(match key {
        "status" => ("Status", FieldType::Single),
        "kind" => ("Kind", FieldType::Single),
        "area" => ("Area", FieldType::Single),
        "scheduled" => ("Scheduled", FieldType::Date),
        "order" => ("Order", FieldType::Number),
        "started" => ("Started", FieldType::Date),
        "target" => ("Target", FieldType::Date),
        "doneWhen" => ("Done when", FieldType::Text),
        "outcome" => ("Outcome", FieldType::Text),
        _ => return None,
    })
}

/// A field write: the field id and the `ProjectV2FieldValue` (None clears).
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub field_id: String,
    pub value: Option<Value>,
}

/// Everything a board operation needs: the gh runner, the app data dir (for
/// board.json), the field list cached for the run and the connected project.
pub struct Ctx<'a> {
    pub gh: &'a Runner<'a>,
    pub dir: &'a Path,
    pub fields: &'a Mutex<Option<Vec<FieldDef>>>,
    /// The connected project (prefs.json `board`).
    pub config: &'a BoardConfig,
}

pub(super) static FIELDS: Mutex<Option<Vec<FieldDef>>> = Mutex::new(None);
/// One board.json read-modify-write at a time.
pub(super) static CACHE_LOCK: Mutex<()> = Mutex::new(());
/// One board fetch at a time (a second caller then finds the fresh cache).
pub(super) static FETCH_LOCK: Mutex<()> = Mutex::new(());
/// One SCHEDULE.md render at a time.
pub(super) static RENDER_LOCK: Mutex<()> = Mutex::new(());

pub(super) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Ctx<'_> {
    pub(super) fn store_fields(&self, f: Vec<FieldDef>) {
        *lock(self.fields) = Some(f);
    }

    /// The cached field list, or a fresh one (`fresh` set) when there is none or `force`.
    fn field_list(&self, force: bool, fresh: &mut bool) -> Result<Vec<FieldDef>, String> {
        if !force && let Some(f) = lock(self.fields).clone() {
            return Ok(f);
        }
        let (data, _) = graphql(
            self.gh,
            &fields_query(),
            json!({ "id": self.config.project_id }),
        )?;
        let fields = data
            .pointer("/node/fields")
            .map(parse_fields)
            .ok_or_else(|| self.config.not_found())?;
        self.store_fields(fields.clone());
        *fresh = true;
        Ok(fields)
    }

    /// Resolve a field key and value to ids. Field and option names are
    /// matched case-insensitively; a miss refetches the field list once.
    fn resolve(&self, key: &str, value: &Value, fresh: &mut bool) -> Result<Resolved, String> {
        let (name, ty) = field_spec(key).ok_or_else(|| format!("unknown board field: {key}"))?;
        let mut defs = self.field_list(false, fresh)?;
        loop {
            let Some(fi) = defs.iter().position(|f| f.name.eq_ignore_ascii_case(name)) else {
                if !*fresh {
                    defs = self.field_list(true, fresh)?;
                    continue;
                }
                return Err(format!("the board has no {name} field"));
            };
            let field = defs[fi].clone();
            let clear = Resolved {
                field_id: field.id.clone(),
                value: None,
            };
            if value.is_null() {
                return Ok(clear);
            }
            let text = value.as_str().map(str::trim);
            let v = match ty {
                FieldType::Single => {
                    let s = text.ok_or_else(|| format!("{name} needs an option name"))?;
                    if s.is_empty() {
                        return Ok(clear);
                    }
                    match field
                        .options
                        .iter()
                        .find(|(_, n)| n.eq_ignore_ascii_case(s))
                    {
                        Some((id, _)) => json!({ "singleSelectOptionId": id }),
                        None if !*fresh => {
                            defs = self.field_list(true, fresh)?;
                            continue;
                        }
                        None => {
                            let names: Vec<&str> =
                                field.options.iter().map(|(_, n)| n.as_str()).collect();
                            return Err(format!(
                                "{name} has no option \"{s}\" (options: {})",
                                names.join(", ")
                            ));
                        }
                    }
                }
                FieldType::Date => {
                    let s = text.ok_or_else(|| format!("{name} needs a YYYY-MM-DD date"))?;
                    if s.is_empty() {
                        return Ok(clear);
                    }
                    parse_date(s).ok_or_else(|| format!("{name}: not a YYYY-MM-DD date: {s}"))?;
                    json!({ "date": s })
                }
                FieldType::Number => {
                    let n = value
                        .as_f64()
                        .or_else(|| text.filter(|s| !s.is_empty()).and_then(|s| s.parse().ok()));
                    match n {
                        Some(n) if n.is_finite() => json!({ "number": n }),
                        _ if text == Some("") => return Ok(clear),
                        _ => return Err(format!("{name} needs a number")),
                    }
                }
                FieldType::Text => {
                    let s = text.ok_or_else(|| format!("{name} needs text"))?;
                    if s.is_empty() {
                        return Ok(clear);
                    }
                    json!({ "text": s })
                }
            };
            return Ok(Resolved {
                field_id: field.id.clone(),
                value: Some(v),
            });
        }
    }

    fn write(&self, item_id: &str, r: &Resolved) -> Result<(), String> {
        let (query, path, vars) = match &r.value {
            Some(v) => (
                "mutation($project: ID!, $item: ID!, $field: ID!, $value: ProjectV2FieldValue!) { \
updateProjectV2ItemFieldValue(input: { projectId: $project, itemId: $item, fieldId: $field, value: $value }) { projectV2Item { id } } }",
                "/updateProjectV2ItemFieldValue/projectV2Item/id",
                json!({ "project": self.config.project_id, "item": item_id, "field": r.field_id, "value": v }),
            ),
            None => (
                "mutation($project: ID!, $item: ID!, $field: ID!) { \
clearProjectV2ItemFieldValue(input: { projectId: $project, itemId: $item, fieldId: $field }) { projectV2Item { id } } }",
                "/clearProjectV2ItemFieldValue/projectV2Item/id",
                json!({ "project": self.config.project_id, "item": item_id, "field": r.field_id }),
            ),
        };
        let data = graphql_strict(self.gh, query, vars)?;
        data.pointer(path)
            .and_then(Value::as_str)
            .map(|_| ())
            .ok_or_else(|| "the board did not confirm the change".to_string())
    }

    /// Resolve and write one field. When a write with cached ids fails, the
    /// field list is fetched again and the write retried once if the ids moved.
    pub(super) fn set_value(&self, item_id: &str, key: &str, value: &Value) -> Result<(), String> {
        let mut fresh = false;
        let r = self.resolve(key, value, &mut fresh)?;
        match self.write(item_id, &r) {
            Ok(()) => Ok(()),
            Err(e) if !fresh => {
                *lock(self.fields) = None;
                let again = self.resolve(key, value, &mut fresh)?;
                if again == r {
                    Err(e)
                } else {
                    self.write(item_id, &again)
                }
            }
            Err(e) => Err(e),
        }
    }

    pub(super) fn fetch_item(&self, item_id: &str) -> Result<BoardItem, String> {
        let (data, _) = graphql(self.gh, &item_query(), json!({ "id": item_id }))?;
        data.get("node")
            .and_then(map_item)
            .ok_or_else(|| format!("board item not found: {item_id}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::gh::GhOut;
    use crate::board::test_support::*;
    use std::sync::Mutex as StdMutex;

    #[test]
    fn resolves_option_names_and_refetches_on_a_miss() {
        let tmp = tempfile::tempdir().unwrap();
        let fetches = StdMutex::new(0);
        let fake = Fake::new(move |_, stdin| {
            let q = body_of(stdin)["query"].as_str().unwrap().to_owned();
            assert!(q.contains("fields(first: 50)"));
            let mut n = fetches.lock().unwrap();
            *n += 1;
            // The second field list has a new Area option.
            let fields = fields_json(if *n >= 2 { Some("kansei") } else { None });
            ok(json!({ "data": { "node": { "fields": fields } } }).to_string())
        });
        let run = |a: &[&str], s: Option<&str>| fake.run(a, s);
        let cache = Mutex::new(None);
        let ctx = Ctx {
            gh: &run,
            dir: tmp.path(),
            fields: &cache,
            config: &CFG,
        };

        let mut fresh = false;
        let r = ctx
            .resolve("status", &json!("in progress"), &mut fresh)
            .unwrap();
        assert_eq!(
            r,
            Resolved {
                field_id: "F_STATUS".into(),
                value: Some(json!({ "singleSelectOptionId": "s-prog" }))
            }
        );
        assert!(fresh);
        assert_eq!(fake.calls().len(), 1);

        // Cached: no new call.
        let mut fresh = false;
        let r = ctx.resolve("kind", &json!("Task"), &mut fresh).unwrap();
        assert_eq!(r.value, Some(json!({ "singleSelectOptionId": "k-task" })));
        assert!(!fresh);
        assert_eq!(fake.calls().len(), 1);

        // A name the cached list lacks: refetched once, then found.
        let mut fresh = false;
        let r = ctx.resolve("area", &json!("Kansei"), &mut fresh).unwrap();
        assert_eq!(r.value, Some(json!({ "singleSelectOptionId": "a-kansei" })));
        assert_eq!(fake.calls().len(), 2);

        // Still missing after a fresh list: an error naming the options.
        let mut fresh = false;
        let e = ctx.resolve("area", &json!("nope"), &mut fresh).unwrap_err();
        assert!(
            e.starts_with("Area has no option \"nope\" (options: q-ring, aibou, kansei)"),
            "{e}"
        );
        assert_eq!(fake.calls().len(), 3);

        // Other types, clears and bad values.
        let mut fresh = false;
        assert_eq!(
            ctx.resolve("scheduled", &Value::Null, &mut fresh).unwrap(),
            Resolved {
                field_id: "F_SCHED".into(),
                value: None
            }
        );
        assert_eq!(
            ctx.resolve("scheduled", &json!("2026-11-03"), &mut fresh)
                .unwrap()
                .value,
            Some(json!({ "date": "2026-11-03" }))
        );
        assert!(
            ctx.resolve("scheduled", &json!("tomorrow"), &mut fresh)
                .is_err()
        );
        assert_eq!(
            ctx.resolve("order", &json!(3), &mut fresh).unwrap().value,
            Some(json!({ "number": 3.0 }))
        );
        assert_eq!(
            ctx.resolve("order", &json!("1.5"), &mut fresh)
                .unwrap()
                .value,
            Some(json!({ "number": 1.5 }))
        );
        assert_eq!(
            ctx.resolve("doneWhen", &json!("  "), &mut fresh)
                .unwrap()
                .value,
            None
        );
        assert_eq!(
            ctx.resolve("doneWhen", &json!("Shipped"), &mut fresh)
                .unwrap()
                .value,
            Some(json!({ "text": "Shipped" }))
        );
        assert_eq!(
            ctx.resolve("status", &json!(""), &mut fresh).unwrap().value,
            None
        );
        assert!(
            ctx.resolve("bogus", &json!("x"), &mut fresh)
                .unwrap_err()
                .contains("unknown board field")
        );
    }

    #[test]
    fn a_failed_write_refreshes_ids_and_retries_once() {
        let tmp = tempfile::tempdir().unwrap();
        let writes = StdMutex::new(Vec::<String>::new());
        let fake = Fake::new(move |_, stdin| {
            let body = body_of(stdin);
            let q = body["query"].as_str().unwrap();
            if q.contains("updateProjectV2ItemFieldValue") {
                let field = body["variables"]["field"].as_str().unwrap().to_owned();
                writes.lock().unwrap().push(field.clone());
                if field == "F_OLD" {
                    return GhOut { ok: false, stdout: json!({ "data": null, "errors": [{ "message": "Could not resolve to a node" }] }).to_string(), stderr: "gh: Could not resolve".into() };
                }
                ok(json!({ "data": { "updateProjectV2ItemFieldValue": { "projectV2Item": { "id": "I" } } } }).to_string())
            } else {
                ok(json!({ "data": { "node": { "fields": fields_json(None) } } }).to_string())
            }
        });
        let run = |a: &[&str], s: Option<&str>| fake.run(a, s);
        // A stale cached list: Status has an old id.
        let mut stale = parse_fields(&fields_json(None));
        stale[1].id = "F_OLD".into();
        let cache = Mutex::new(Some(stale));
        let ctx = Ctx {
            gh: &run,
            dir: tmp.path(),
            fields: &cache,
            config: &CFG,
        };
        ctx.set_value("I", "status", &json!("Ready")).unwrap();
        assert_eq!(
            fake.calls().len(),
            3,
            "failed write, field list, retried write"
        );
    }
}
