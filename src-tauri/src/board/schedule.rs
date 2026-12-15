//! Schedule (schedule.json).

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::dates::{format_date, parse_date, weekday};
use crate::files::atomic_write;

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct DayPlan {
    pub area: Option<String>,
    pub note: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Rhythm {
    pub mon: DayPlan,
    pub tue: DayPlan,
    pub wed: DayPlan,
    pub thu: DayPlan,
    pub fri: DayPlan,
    pub sat: DayPlan,
    pub sun: DayPlan,
}

impl Rhythm {
    /// 0 = Monday.
    pub fn day(&self, wd: usize) -> &DayPlan {
        match wd {
            0 => &self.mon,
            1 => &self.tue,
            2 => &self.wed,
            3 => &self.thu,
            4 => &self.fri,
            5 => &self.sat,
            _ => &self.sun,
        }
    }

    fn days_mut(&mut self) -> [&mut DayPlan; 7] {
        [
            &mut self.mon,
            &mut self.tue,
            &mut self.wed,
            &mut self.thu,
            &mut self.fri,
            &mut self.sat,
            &mut self.sun,
        ]
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Schedule {
    pub rhythm: Rhythm,
    /// "YYYY-MM-DD" -> plan; an override wins over the rhythm for that day.
    pub overrides: BTreeMap<String, DayPlan>,
}

fn clean_plan(p: &mut DayPlan) {
    p.area = p
        .area
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    p.note = p.note.split_whitespace().collect::<Vec<_>>().join(" ");
}

/// Trim areas and notes (notes become one line), drop overrides whose key is
/// not a date.
pub fn sanitize_schedule(mut s: Schedule) -> Schedule {
    for d in s.rhythm.days_mut() {
        clean_plan(d);
    }
    s.overrides.retain(|k, _| parse_date(k).is_some());
    for p in s.overrides.values_mut() {
        clean_plan(p);
    }
    s
}

impl Schedule {
    /// The plan for a day: (area, override note, from the rhythm?).
    pub fn plan(&self, day: i64) -> (Option<&str>, Option<&str>, bool) {
        match self.overrides.get(&format_date(day)) {
            Some(o) => (
                o.area.as_deref(),
                Some(o.note.as_str()).filter(|n| !n.is_empty()),
                false,
            ),
            None => (self.rhythm.day(weekday(day)).area.as_deref(), None, true),
        }
    }
}

pub fn read_schedule(dir: &Path) -> Result<Schedule, String> {
    match fs::read_to_string(dir.join("schedule.json")) {
        Ok(t) if t.trim().is_empty() => Ok(Schedule::default()),
        Ok(t) => serde_json::from_str::<Schedule>(&t)
            .map(sanitize_schedule)
            .map_err(|e| format!("cannot parse schedule.json: {e}")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Schedule::default()),
        Err(e) => Err(format!("cannot read schedule.json: {e}")),
    }
}

pub fn write_schedule(dir: &Path, s: Schedule) -> Result<Schedule, String> {
    let s = sanitize_schedule(s);
    let mut text = serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?;
    text.push('\n');
    atomic_write(&dir.join("schedule.json"), text.as_bytes(), Some(0o644))
        .map_err(|e| format!("cannot write schedule.json: {e}"))?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::test_support::*;

    #[test]
    fn schedule_round_trip_and_sanitize() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(read_schedule(tmp.path()).unwrap(), Schedule::default());
        let mut s = sample_schedule();
        s.rhythm.tue = plan(Some("  "), "  two\n lines ");
        s.overrides.insert("not a date".into(), plan(Some("x"), ""));
        let saved = write_schedule(tmp.path(), s).unwrap();
        assert_eq!(saved.rhythm.tue, plan(None, "two lines"));
        assert!(!saved.overrides.contains_key("not a date"));
        assert_eq!(read_schedule(tmp.path()).unwrap(), saved);
        // An override wins (also one that clears the area).
        assert_eq!(saved.plan(d("2026-10-28")), (None, None, false));
        assert_eq!(saved.plan(d("2026-11-04")), (Some("shiori"), None, true));
        fs::write(tmp.path().join("schedule.json"), "{ broken").unwrap();
        assert!(read_schedule(tmp.path()).is_err());
        fs::write(
            tmp.path().join("schedule.json"),
            r#"{"rhythm":{"fri":{"area":"cryo"}}}"#,
        )
        .unwrap();
        assert_eq!(
            read_schedule(tmp.path()).unwrap().rhythm.fri,
            plan(Some("cryo"), "")
        );
    }
}
