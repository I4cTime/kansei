//! The chart spec (CONTRACT.md "Chart spec"): checked and normalised when a
//! card is added.
//!
//! The same rules in the same order and the same words as `parseChartSpec` in
//! src/canvas/chart/spec.ts, which parses the stored spec again in the pane.
//! The model reads the messages, so each one names the field. Both sides run
//! src/canvas/chart/fixtures/validation.json.

use serde_json::{Map, Number, Value, json};

const CHART_TYPES: [&str; 5] = ["line", "area", "bar", "scatter", "pie"];
const X_TYPES: [&str; 3] = ["category", "number", "time"];
const MAX_SERIES: usize = 12;
/// In each series.
const MAX_POINTS: usize = 5000;

/// The spec in `json` as it is stored: known keys only, in a fixed order, and
/// nothing that is left out or null.
pub fn validate(json: &[u8]) -> Result<String, String> {
    let input = serde_json::from_slice(json).map_err(|e| format!("not valid JSON: {e}"))?;
    normalise(&input).map(|spec| spec.to_string())
}

/// An optional field; null means the same as leaving it out.
fn opt<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    o.get(key).filter(|v| !v.is_null())
}

fn opt_object<'a>(
    o: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a Map<String, Value>>, String> {
    opt(o, key)
        .map(|v| {
            v.as_object()
                .ok_or_else(|| format!("{key} must be an object"))
        })
        .transpose()
}

fn opt_string(o: &Map<String, Value>, key: &str, field: &str) -> Result<Option<Value>, String> {
    match opt(o, key) {
        Some(v) if !v.is_string() => Err(format!("{field} must be a string")),
        v => Ok(v.cloned()),
    }
}

fn opt_number(o: &Map<String, Value>, key: &str, field: &str) -> Result<Option<f64>, String> {
    opt(o, key)
        .map(|v| finite(v).ok_or_else(|| format!("{field} must be a finite number")))
        .transpose()
}

fn opt_bool(o: &Map<String, Value>, key: &str) -> Result<Option<bool>, String> {
    opt(o, key)
        .map(|v| {
            v.as_bool()
                .ok_or_else(|| format!("{key} must be true or false"))
        })
        .transpose()
}

fn one_of(v: Option<&Value>, list: &[&'static str], field: &str) -> Result<&'static str, String> {
    list.iter()
        .find(|s| v.is_some_and(|v| v == **s))
        .copied()
        .ok_or_else(|| format!("{field} must be one of {}", list.join(", ")))
}

/// A number as the pane will have it, a double.
fn finite(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

/// A whole number without the `.0` Rust would write, as JavaScript does.
fn number(n: f64) -> Value {
    const EXACT: f64 = 9_007_199_254_740_992.0;
    if n.fract() == 0.0 && n.abs() < EXACT {
        Value::from(n as i64)
    } else {
        Number::from_f64(n).map_or(Value::Null, Value::Number)
    }
}

/// An object of the entries that are there, None when there is none.
fn compact<const N: usize>(entries: [(&str, Option<Value>); N]) -> Option<Value> {
    let o: Map<String, Value> = entries
        .into_iter()
        .filter_map(|(k, v)| Some((k.to_owned(), v?)))
        .collect();
    (!o.is_empty()).then_some(Value::Object(o))
}

fn normalise(input: &Value) -> Result<Value, String> {
    let input = input.as_object().ok_or("chart must be an object")?;
    let kind = one_of(input.get("type"), &CHART_TYPES, "type")?;

    let (mut x, mut x_type) = (None, None);
    if let Some(o) = opt_object(input, "x")? {
        let label = opt_string(o, "label", "x.label")?;
        x_type = opt(o, "type")
            .map(|v| one_of(Some(v), &X_TYPES, "x.type"))
            .transpose()?;
        x = compact([("label", label), ("type", x_type.map(Value::from))]);
    }

    let mut y = None;
    if let Some(o) = opt_object(input, "y")? {
        let label = opt_string(o, "label", "y.label")?;
        let unit = opt_string(o, "unit", "y.unit")?;
        let min = opt_number(o, "min", "y.min")?;
        let max = opt_number(o, "max", "y.max")?;
        if let (Some(min), Some(max)) = (min, max)
            && min >= max
        {
            return Err("y.min must be less than y.max".into());
        }
        y = compact([
            ("label", label),
            ("unit", unit),
            ("min", min.map(number)),
            ("max", max.map(number)),
        ]);
    }

    let stacked = opt_bool(input, "stacked")?;
    if stacked == Some(true) && kind != "bar" && kind != "area" {
        return Err(format!(
            "stacked must be false or left out for type {kind} (only bar and area stack)"
        ));
    }
    let horizontal = opt_bool(input, "horizontal")?;
    if horizontal == Some(true) && kind != "bar" {
        return Err(format!(
            "horizontal must be false or left out for type {kind} (only bar can be horizontal)"
        ));
    }

    let series = input
        .get("series")
        .and_then(Value::as_array)
        .ok_or("series must be an array")?;
    let count = series.len();
    if !(1..=MAX_SERIES).contains(&count) {
        return Err(format!(
            "series must have 1 to {MAX_SERIES} entries, got {count}"
        ));
    }
    if kind == "pie" && count != 1 {
        return Err(format!(
            "series must have exactly 1 entry for type pie, got {count}"
        ));
    }
    let series: Vec<Value> = series
        .iter()
        .enumerate()
        .map(|(i, s)| one_series(s, &format!("series[{i}]"), kind, x_type))
        .collect::<Result<_, _>>()?;

    Ok(compact([
        ("type", Some(kind.into())),
        ("x", x),
        ("y", y),
        ("series", Some(series.into())),
        ("stacked", stacked.map(Value::from)),
        ("horizontal", horizontal.map(Value::from)),
    ])
    .unwrap_or_default())
}

fn one_series(s: &Value, at: &str, kind: &str, x_type: Option<&str>) -> Result<Value, String> {
    let s = s
        .as_object()
        .ok_or_else(|| format!("{at} must be an object"))?;
    let name = s
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{at}.name must be a string"))?;
    let data = s
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{at}.data must be an array"))?;
    if data.len() > MAX_POINTS {
        return Err(format!(
            "{at}.data must have at most {MAX_POINTS} points, got {}",
            data.len()
        ));
    }
    let data: Vec<Value> = data
        .iter()
        .enumerate()
        .map(|(j, p)| point(p, kind, x_type).map_err(|why| format!("{at}.data[{j}]{why}")))
        .collect::<Result<_, _>>()?;
    Ok(json!({ "name": name, "data": data }))
}

/// One point; an error goes on from the point's own name.
fn point(p: &Value, kind: &str, x_type: Option<&str>) -> Result<Value, &'static str> {
    let Some([px, py]) = p.as_array().map(Vec::as_slice) else {
        return Err(" must be an [x, y] pair");
    };
    let x = match (px, finite(px)) {
        (Value::String(_), _) => px.clone(),
        (_, Some(n)) => number(n),
        _ => return Err("[0] must be a string or a finite number"),
    };
    match x_type {
        Some("number") if !px.is_number() => {
            return Err("[0] must be a finite number when x.type is number");
        }
        Some("time") if !px.as_str().is_some_and(is_iso_time) => {
            return Err("[0] must be an ISO 8601 date or date-time string when x.type is time");
        }
        _ => {}
    }
    let y = match finite(py) {
        Some(n) if kind != "pie" || n >= 0.0 => number(n),
        _ if kind == "pie" => {
            return Err("[1] must be a finite number of 0 or more for type pie");
        }
        _ if py.is_null() => Value::Null,
        _ => return Err("[1] must be a finite number or null"),
    };
    Ok(json!([x, y]))
}

/// True for what `parseIsoTime` reads: a date that exists, or one with a time
/// `T09:30[:15[.250]]` and then maybe `Z` or an offset.
fn is_iso_time(s: &str) -> bool {
    iso_time(s.as_bytes()).is_some()
}

fn iso_time(s: &[u8]) -> Option<()> {
    /// Exactly `n` digits off the front.
    fn digits(s: &[u8], n: usize) -> Option<(u32, &[u8])> {
        let (d, rest) = s.split_at_checked(n)?;
        let all = d.iter().all(u8::is_ascii_digit);
        let value = d.iter().fold(0, |v, b| v * 10 + u32::from(b & 15));
        all.then_some((value, rest))
    }
    fn hour_minute(s: &[u8]) -> Option<&[u8]> {
        let (hour, s) = digits(s, 2)?;
        let (minute, s) = digits(s.strip_prefix(b":")?, 2)?;
        (hour < 24 && minute < 60).then_some(s)
    }

    let (year, s) = digits(s, 4)?;
    let (month, s) = digits(s.strip_prefix(b"-")?, 2)?;
    let (day, s) = digits(s.strip_prefix(b"-")?, 2)?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1..=days).contains(&day) {
        return None;
    }
    if s.is_empty() {
        return Some(());
    }

    let mut s = hour_minute(s.strip_prefix(b"T")?)?;
    if let Some(rest) = s.strip_prefix(b":") {
        let (second, rest) = digits(rest, 2)?;
        if second > 59 {
            return None;
        }
        s = rest;
        if let Some(rest) = s.strip_prefix(b".") {
            let n = rest.iter().take_while(|b| b.is_ascii_digit()).count();
            if !(1..=9).contains(&n) {
                return None;
            }
            s = &rest[n..];
        }
    }
    let s = match s {
        [] | b"Z" => return Some(()),
        [b'+' | b'-', rest @ ..] => hour_minute(rest)?,
        _ => return None,
    };
    s.is_empty().then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(input: &Value) -> Result<String, String> {
        validate(input.to_string().as_bytes())
    }

    /// A line chart of one series, with `more` laid over it.
    fn one(data: Value, more: Value) -> Value {
        let mut spec = json!({ "type": "line", "series": [{ "name": "a", "data": data }] });
        for (k, v) in more.as_object().unwrap() {
            spec[k] = v.clone();
        }
        spec
    }

    #[test]
    fn stores_known_keys_in_a_fixed_order() {
        let input = r#"{"horizontal":null,"stacked":true,"title":"x","series":[{"data":
            [["a",1.0],["b",null],[2.50,-0.0],[1e3,12345678901234567890]],"color":"red","name":"s\u00e9"}],
            "y":{"max":10,"min":0,"unit":"ms","label":null,"z":1},
            "x":{"type":null,"label":"Day"},"type":"area"}"#;
        assert_eq!(
            validate(input.as_bytes()).unwrap(),
            "{\"type\":\"area\",\"x\":{\"label\":\"Day\"},\"y\":{\"unit\":\"ms\",\"min\":0,\"max\":10},\
             \"series\":[{\"name\":\"s\u{e9}\",\"data\":[[\"a\",1],[\"b\",null],[2.5,0],\
             [1000,1.2345678901234567e+19]]}],\"stacked\":true}"
        );
        // Axes with nothing in them go; a flag that is off stays. What is
        // stored is accepted again as it is.
        let more = json!({ "x": { "a": 1 }, "y": {}, "stacked": false });
        let stored = check(&one(json!([]), more)).unwrap();
        let want = r#"{"type":"line","series":[{"name":"a","data":[]}],"stacked":false}"#;
        assert_eq!(stored, want);
        assert_eq!(validate(stored.as_bytes()).unwrap(), want);
    }

    #[test]
    fn accepts_the_limits() {
        let points: Vec<_> = (0..MAX_POINTS).map(|i| json!([i, i])).collect();
        let series = vec![json!({ "name": "", "data": points }); MAX_SERIES];
        assert!(check(&json!({ "type": "line", "series": series })).is_ok());
        let bar = json!({ "type": "bar", "stacked": true, "horizontal": true });
        assert!(check(&one(json!([[1, 2]]), bar)).is_ok());
        assert!(
            check(&one(
                json!([["a", 0], ["b", -0.0]]),
                json!({ "type": "pie" })
            ))
            .is_ok()
        );
    }

    #[test]
    fn errors_name_the_field() {
        let series = |series: Value| json!({ "type": "line", "series": series });
        let empty = json!({ "name": "a", "data": [] });
        for (input, want) in [
            (json!([1]), "chart must be an object"),
            (json!(null), "chart must be an object"),
            (
                json!({}),
                "type must be one of line, area, bar, scatter, pie",
            ),
            (
                json!({ "type": "donut" }),
                "type must be one of line, area, bar, scatter, pie",
            ),
            (one(json!([]), json!({ "x": "Day" })), "x must be an object"),
            (
                one(json!([]), json!({ "x": { "label": 1 } })),
                "x.label must be a string",
            ),
            (
                one(json!([]), json!({ "x": { "type": "date" } })),
                "x.type must be one of category, number, time",
            ),
            (one(json!([]), json!({ "y": [] })), "y must be an object"),
            (
                one(json!([]), json!({ "y": { "label": {} } })),
                "y.label must be a string",
            ),
            (
                one(json!([]), json!({ "y": { "unit": 5 } })),
                "y.unit must be a string",
            ),
            (
                one(json!([]), json!({ "y": { "min": "0" } })),
                "y.min must be a finite number",
            ),
            (
                one(json!([]), json!({ "y": { "max": true } })),
                "y.max must be a finite number",
            ),
            (
                one(json!([]), json!({ "y": { "min": 2, "max": 2.0 } })),
                "y.min must be less than y.max",
            ),
            (
                one(json!([]), json!({ "stacked": "yes" })),
                "stacked must be true or false",
            ),
            (
                one(json!([]), json!({ "horizontal": 1 })),
                "horizontal must be true or false",
            ),
            (
                one(json!([]), json!({ "stacked": true })),
                "stacked must be false or left out for type line (only bar and area stack)",
            ),
            (
                one(json!([]), json!({ "type": "area", "horizontal": true })),
                "horizontal must be false or left out for type area (only bar can be horizontal)",
            ),
            (json!({ "type": "line" }), "series must be an array"),
            (series(json!([])), "series must have 1 to 12 entries, got 0"),
            (
                series(json!(vec![empty.clone(); 13])),
                "series must have 1 to 12 entries, got 13",
            ),
            (
                json!({ "type": "pie", "series": [empty, empty] }),
                "series must have exactly 1 entry for type pie, got 2",
            ),
            (series(json!([3])), "series[0] must be an object"),
            (
                series(json!([{ "data": [] }])),
                "series[0].name must be a string",
            ),
            (
                series(json!([empty, { "name": "b" }])),
                "series[1].data must be an array",
            ),
            (
                one(json!(vec![json!([1, 1]); 5001]), json!({})),
                "series[0].data must have at most 5000 points, got 5001",
            ),
            (
                one(json!([[1, 1], 5]), json!({})),
                "series[0].data[1] must be an [x, y] pair",
            ),
            (
                one(json!([[1, 1, 1]]), json!({})),
                "series[0].data[0] must be an [x, y] pair",
            ),
            (
                one(json!([[null, 1]]), json!({})),
                "series[0].data[0][0] must be a string or a finite number",
            ),
            (
                one(json!([["a", 1], ["b", "2"]]), json!({})),
                "series[0].data[1][1] must be a finite number or null",
            ),
            (
                one(json!([["1", 1]]), json!({ "x": { "type": "number" } })),
                "series[0].data[0][0] must be a finite number when x.type is number",
            ),
            (
                one(json!([["today", 1]]), json!({ "x": { "type": "time" } })),
                "series[0].data[0][0] must be an ISO 8601 date or date-time string when x.type is time",
            ),
            (
                one(json!([[1767225600, 1]]), json!({ "x": { "type": "time" } })),
                "series[0].data[0][0] must be an ISO 8601 date or date-time string when x.type is time",
            ),
            (
                one(json!([["a", 1], ["b", -1]]), json!({ "type": "pie" })),
                "series[0].data[1][1] must be a finite number of 0 or more for type pie",
            ),
            (
                one(json!([["a", null]]), json!({ "type": "pie" })),
                "series[0].data[0][1] must be a finite number of 0 or more for type pie",
            ),
            // Several mistakes: the first in the order of spec.ts.
            (
                json!({ "type": "line", "stacked": true, "y": { "min": "a" }, "x": 1 }),
                "x must be an object",
            ),
            (
                one(json!([[null, "b"]]), json!({ "x": { "type": "number" } })),
                "series[0].data[0][0] must be a string or a finite number",
            ),
        ] {
            assert_eq!(check(&input), Err(want.to_owned()));
        }
        for bad in [
            &b"{"[..],
            b"",
            b"\xff",
            b"{\"type\":\"line\"} x",
            b"[1e999]",
        ] {
            assert!(validate(bad).unwrap_err().starts_with("not valid JSON: "));
        }
        // Too deep for the parser, which has its own limit.
        assert!(validate("[".repeat(100_000).as_bytes()).is_err());
    }

    /// The cases the front end runs against `parseChartSpec`.
    #[test]
    fn agrees_with_the_shared_fixture() {
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../../src/canvas/chart/fixtures/validation.json"
        ))
        .unwrap();
        assert!(!cases.is_empty());
        for case in &cases {
            let got = check(&case["input"]).map(|_| ());
            let want = match case["error"].as_str() {
                Some(e) => Err(e.to_owned()),
                None => {
                    assert_eq!(case["ok"], true, "{}", case["name"]);
                    Ok(())
                }
            };
            assert_eq!(got, want, "{}", case["name"]);
        }
    }

    #[test]
    fn iso_times() {
        for ok in [
            "2026-03-05",
            "2028-02-29",
            "2000-02-29",
            "0000-02-29",
            "2026-12-31T23:59",
            "2026-03-05T14:30Z",
            "2026-03-05T14:30:15",
            "2026-03-05T14:30:15.25Z",
            "2026-03-05T14:30:15.123456789+02:00",
            "2026-03-05T14:30-23:59",
        ] {
            assert!(is_iso_time(ok), "{ok}");
        }
        for bad in [
            "",
            "2026",
            "2026-01",
            "20260101",
            "2026-02-29",
            "1900-02-29",
            "2026-04-31",
            "2026-13-01",
            "2026-00-10",
            "2026-01-00",
            "2026-01-32",
            "2026-1-1",
            "2026-01-01T",
            "2026-01-01T10",
            "2026-01-01T24:00",
            "2026-01-01T10:60",
            "2026-01-01T10:00:60",
            "2026-01-01T10:00:00.",
            "2026-01-01T10:00:00.1234567890",
            "2026-01-01T10:00.5",
            "2026-01-01T10:00z",
            "2026-01-01T10:00+25:00",
            "2026-01-01T10:00+02",
            "2026-01-01T10:00+0200",
            "2026-01-01T10:00+02:00Z",
            "2026-01-01 10:00",
            "2026-01-01Z",
            " 2026-01-01",
            "2026-01-01\n",
            "+2026-01-01",
            "\u{662}\u{660}\u{662}\u{666}-01-01",
        ] {
            assert!(!is_iso_time(bad), "{bad}");
        }
    }
}
