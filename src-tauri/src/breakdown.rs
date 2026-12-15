//! Session breakdown (CONTRACT.md "Model breakdown"): which model did the
//! work in one session, as a tree of the main thread and its subagent runs.
//! Computed on demand (the Sessions panel asks when a row is expanded), never
//! indexed.
//!
//! Two transcript layouts carry subagent runs and both are read:
//!
//! - Current Claude Code: each run is its own file,
//!   `<project>/<sessionId>/subagents/agent-<agentId>.jsonl`, every line
//!   `isSidechain: true` with `agentId`, next to `agent-<agentId>.meta.json`
//!   (`agentType`, `description`, `toolUseId`, `spawnDepth`, `parentAgentId`).
//! - Older Claude Code: the runs' lines sit inside the main transcript with
//!   `isSidechain: true`. A run is the chain of sidechain lines linked by
//!   `parentUuid` (or sharing an `agentId` when the line has one); its type and
//!   description come from the main thread's `Agent` / `Task` tool call whose
//!   `prompt` is the run's first user message, else from the next unused call.
//!
//! Turns are counted as in the usage index: one per `message.id`, the last
//! streamed line of an id wins, model `<synthetic>` is not counted, a line
//! without `message.model` counts under `unknown`. An id belongs to the first
//! thread that has it (main first, then the runs in file order). Tool uses are
//! `tool_use` blocks of the thread's assistant lines, one per block id.
//!
//! Transcripts are streamed line by line (no whole-file reads); lines that are
//! not user or assistant lines are dropped from their raw prefix, and serde
//! skips every field it does not need (text, thinking, tool inputs other than
//! an Agent call's, tool results) without keeping it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::de::{self, Deserializer, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::files::{blocking, claude_dir};
use crate::sessions::looks_like_uuid;
use crate::transcripts::{for_each_line, parse_iso_ms};
use crate::usage::{UNKNOWN_MODEL, UsageBucket};

/// Claude Code's placeholder messages (errors, interrupts): no API call, all zeros.
const SYNTHETIC_MODEL: &str = "<synthetic>";
/// Subdirectory levels below `<project>/<sessionId>/` walked for subagent
/// transcripts (the same depth as the shared transcript walk).
const SUBAGENT_DEPTH: usize = 2;
/// Tool names that start a subagent run.
const AGENT_TOOLS: [&str; 2] = ["Agent", "Task"];

// ---------------------------------------------------------------------------
// Shapes
// ---------------------------------------------------------------------------

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThreadKind {
    #[default]
    Main,
    Subagent,
}

/// The main thread or one subagent run.
#[derive(Serialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub kind: ThreadKind,
    /// The run's id (`agent-<id>.jsonl`, or the lines' `agentId`); null for
    /// the main thread and for older runs without one.
    pub agent_id: Option<String>,
    /// `subagent_type` of the run (`general-purpose`, a custom agent's name...).
    pub agent_type: Option<String>,
    /// The short description the run was started with.
    pub description: Option<String>,
    /// The run that started this one, for a nested run.
    pub parent_agent_id: Option<String>,
    /// 0 for the main thread, 1 for a run the main thread started, 2 for a
    /// run started by a run.
    pub depth: u32,
    /// Model id -> tokens.
    pub models: BTreeMap<String, UsageBucket>,
    pub total: UsageBucket,
    pub tool_uses: u64,
    /// Epoch ms of the thread's first line with a timestamp.
    pub start_ts: Option<i64>,
}

#[derive(Serialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionBreakdown {
    pub session_id: String,
    pub main: Thread,
    /// In start order (runs without a timestamp last).
    pub subagents: Vec<Thread>,
    /// main plus every run.
    pub total: UsageBucket,
    /// Transcript files read and their size in bytes.
    pub files: usize,
    pub bytes: u64,
}

// ---------------------------------------------------------------------------
// Line parsing
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
struct RawUsage {
    input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

/// The input of an Agent / Task call; other tools' inputs keep nothing.
#[derive(Deserialize, Default)]
struct RawInput {
    subagent_type: Option<String>,
    description: Option<String>,
    prompt: Option<String>,
}

#[derive(Deserialize)]
struct RawBlock {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<String>,
    name: Option<String>,
    input: Option<RawInput>,
}

/// `message.content`: a string (a typed prompt) or a list of blocks. Any other
/// shape is ignored.
#[derive(Default)]
enum RawContent {
    #[default]
    None,
    Text(String),
    Blocks(Vec<RawBlock>),
}

impl<'de> Deserialize<'de> for RawContent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = RawContent;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("message content")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<RawContent, E> {
                Ok(RawContent::Text(v.to_owned()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<RawContent, E> {
                Ok(RawContent::Text(v))
            }
            fn visit_unit<E: de::Error>(self) -> Result<RawContent, E> {
                Ok(RawContent::None)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<RawContent, A::Error> {
                let mut out = Vec::new();
                // A block that is not an object (unknown shape) is skipped.
                while let Some(b) = seq.next_element::<MaybeBlock>()? {
                    if let MaybeBlock(Some(b)) = b {
                        out.push(b);
                    }
                }
                Ok(RawContent::Blocks(out))
            }
            fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<RawContent, A::Error> {
                de::IgnoredAny::deserialize(de::value::MapAccessDeserializer::new(map))?;
                Ok(RawContent::None)
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<RawContent, E> {
                Ok(RawContent::None)
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<RawContent, E> {
                Ok(RawContent::None)
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<RawContent, E> {
                Ok(RawContent::None)
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<RawContent, E> {
                Ok(RawContent::None)
            }
        }
        d.deserialize_any(V)
    }
}

/// A content block, or nothing for an element that is not a block object.
struct MaybeBlock(Option<RawBlock>);

impl<'de> Deserialize<'de> for MaybeBlock {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = MaybeBlock;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a content block")
            }
            fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<MaybeBlock, A::Error> {
                RawBlock::deserialize(de::value::MapAccessDeserializer::new(map))
                    .map(|b| MaybeBlock(Some(b)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<MaybeBlock, A::Error> {
                while seq.next_element::<de::IgnoredAny>()?.is_some() {}
                Ok(MaybeBlock(None))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<MaybeBlock, E> {
                Ok(MaybeBlock(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<MaybeBlock, E> {
                Ok(MaybeBlock(None))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<MaybeBlock, E> {
                Ok(MaybeBlock(None))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<MaybeBlock, E> {
                Ok(MaybeBlock(None))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<MaybeBlock, E> {
                Ok(MaybeBlock(None))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<MaybeBlock, E> {
                Ok(MaybeBlock(None))
            }
        }
        d.deserialize_any(V)
    }
}

#[derive(Deserialize)]
struct RawMessage {
    id: Option<String>,
    model: Option<String>,
    usage: Option<RawUsage>,
    #[serde(default)]
    content: RawContent,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    is_sidechain: Option<bool>,
    agent_id: Option<String>,
    uuid: Option<String>,
    parent_uuid: Option<String>,
    timestamp: Option<String>,
    message: Option<RawMessage>,
}

/// An Agent / Task call in a thread.
#[derive(Debug, Clone, PartialEq)]
struct AgentCall {
    id: Option<String>,
    agent_type: Option<String>,
    description: Option<String>,
    prompt: Option<String>,
}

/// What one user or assistant line contributes.
#[derive(Debug, Default)]
struct Line {
    assistant: bool,
    sidechain: bool,
    agent_id: Option<String>,
    uuid: Option<String>,
    parent_uuid: Option<String>,
    ts: Option<i64>,
    msg_id: Option<String>,
    model: Option<String>,
    /// Some for an assistant line with `message.usage`.
    usage: Option<UsageBucket>,
    /// `tool_use` block ids (None for a block without one).
    tool_uses: Vec<Option<String>>,
    agent_calls: Vec<AgentCall>,
    /// A user line's typed text.
    prompt: Option<String>,
}

fn parse_line(raw: &[u8]) -> Option<Line> {
    const TYPE_PREFIX: &[u8] = br#"{"type":""#;
    if let Some(rest) = raw.strip_prefix(TYPE_PREFIX)
        && !rest.starts_with(br#"assistant""#)
        && !rest.starts_with(br#"user""#)
    {
        return None;
    }
    if !raw.starts_with(b"{") {
        return None;
    }
    let l: RawLine = serde_json::from_slice(raw).ok()?;
    let assistant = match l.kind.as_deref() {
        Some("assistant") => true,
        Some("user") => false,
        _ => return None,
    };
    let mut out = Line {
        assistant,
        sidechain: l.is_sidechain.unwrap_or(false),
        agent_id: l.agent_id.filter(|s| !s.is_empty()),
        uuid: l.uuid,
        parent_uuid: l.parent_uuid,
        ts: l.timestamp.as_deref().and_then(parse_iso_ms),
        ..Line::default()
    };
    let Some(m) = l.message else {
        return Some(out);
    };
    if !assistant {
        if let RawContent::Text(t) = m.content {
            out.prompt = Some(t);
        }
        return Some(out);
    }
    out.msg_id = m.id.filter(|s| !s.is_empty());
    out.model = m.model.filter(|s| !s.is_empty());
    out.usage = m.usage.map(|u| UsageBucket {
        turns: 1,
        input: u.input_tokens.unwrap_or(0),
        cache_create: u.cache_creation_input_tokens.unwrap_or(0),
        cache_read: u.cache_read_input_tokens.unwrap_or(0),
        output: u.output_tokens.unwrap_or(0),
    });
    if let RawContent::Blocks(blocks) = m.content {
        for b in blocks {
            if b.kind.as_deref() != Some("tool_use") {
                continue;
            }
            let id = b.id.filter(|s| !s.is_empty());
            if b.name.as_deref().is_some_and(|n| AGENT_TOOLS.contains(&n)) {
                let input = b.input.unwrap_or_default();
                out.agent_calls.push(AgentCall {
                    id: id.clone(),
                    agent_type: input.subagent_type.filter(|s| !s.is_empty()),
                    description: input.description.filter(|s| !s.is_empty()),
                    prompt: input.prompt,
                });
            }
            out.tool_uses.push(id);
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Aggregation
// ---------------------------------------------------------------------------

/// `agent-<id>.meta.json` beside a run's transcript.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct RawMeta {
    agent_type: Option<String>,
    description: Option<String>,
    tool_use_id: Option<String>,
    spawn_depth: Option<u32>,
    parent_agent_id: Option<String>,
}

fn read_meta(transcript: &Path) -> RawMeta {
    let meta = transcript.with_extension("meta.json");
    fs::read(meta)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// A thread being collected.
#[derive(Default)]
struct Acc {
    thread: Thread,
    /// Turns by message id (last line wins).
    turns: HashMap<String, (Option<String>, UsageBucket)>,
    /// Turns without an id.
    anonymous: Vec<(Option<String>, UsageBucket)>,
    tool_ids: HashSet<String>,
    anonymous_tools: u64,
    /// The first user prompt (older sidechain runs).
    root_prompt: Option<String>,
}

impl Acc {
    fn new(kind: ThreadKind) -> Self {
        Acc {
            thread: Thread {
                kind,
                ..Thread::default()
            },
            ..Acc::default()
        }
    }

    fn see_ts(&mut self, ts: Option<i64>) {
        if let Some(ts) = ts
            && self.thread.start_ts.is_none_or(|s| ts < s)
        {
            self.thread.start_ts = Some(ts);
        }
    }

    fn finish(mut self) -> Thread {
        let mut add = |model: Option<String>, u: &UsageBucket| {
            let model = model.unwrap_or_else(|| UNKNOWN_MODEL.to_owned());
            if model == SYNTHETIC_MODEL {
                return;
            }
            self.thread.total.add(u);
            self.thread.models.entry(model).or_default().add(u);
        };
        for (model, u) in self.turns.into_values().chain(self.anonymous) {
            add(model, &u);
        }
        self.thread.tool_uses = self.tool_ids.len() as u64 + self.anonymous_tools;
        self.thread
    }
}

/// Session-wide state: which thread owns each message id.
#[derive(Default)]
struct Owners(HashMap<String, usize>);

fn take_line(acc: &mut Acc, idx: usize, owners: &mut Owners, l: &Line) {
    acc.see_ts(l.ts);
    if !l.assistant {
        if acc.root_prompt.is_none() {
            acc.root_prompt.clone_from(&l.prompt);
        }
        return;
    }
    if let Some(id) = &l.msg_id {
        let owner = *owners.0.entry(id.clone()).or_insert(idx);
        if owner != idx {
            return;
        }
    }
    if let Some(u) = l.usage {
        match &l.msg_id {
            Some(id) => {
                acc.turns.insert(id.clone(), (l.model.clone(), u));
            }
            None => acc.anonymous.push((l.model.clone(), u)),
        }
    }
    for t in &l.tool_uses {
        match t {
            Some(id) => {
                acc.tool_ids.insert(id.clone());
            }
            None => acc.anonymous_tools += 1,
        }
    }
}

/// The breakdown of one session from its main transcript(s) and the run
/// transcripts found beside them (`(path, is_run_file)`, main files first).
pub fn breakdown(session_id: &str, paths: &[(PathBuf, bool)]) -> SessionBreakdown {
    let mut owners = Owners::default();
    let mut main = Acc::new(ThreadKind::Main);
    // Index 0 is main; runs follow.
    let mut runs: Vec<Acc> = Vec::new();
    // Older layout: sidechain uuid -> run index, agentId -> run index.
    let mut run_of_uuid: HashMap<String, usize> = HashMap::new();
    let mut run_of_agent: HashMap<String, usize> = HashMap::new();
    let mut calls: Vec<AgentCall> = Vec::new();
    let mut files = 0;
    let mut bytes = 0;

    for (path, run_file) in paths {
        let Ok(meta) = fs::symlink_metadata(path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        files += 1;
        bytes += meta.len();
        if *run_file {
            let m = read_meta(path);
            let stem = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".jsonl"))
                .unwrap_or_default();
            let mut acc = Acc::new(ThreadKind::Subagent);
            acc.thread.agent_id = Some(stem.strip_prefix("agent-").unwrap_or(stem).to_owned());
            acc.thread.agent_type = m.agent_type.filter(|s| !s.is_empty());
            acc.thread.description = m.description.filter(|s| !s.is_empty());
            acc.thread.parent_agent_id = m.parent_agent_id.filter(|s| !s.is_empty());
            acc.thread.depth = m.spawn_depth.unwrap_or(1).max(1);
            // Missing meta fields come from the call that started the run.
            if let Some(tu) = &m.tool_use_id
                && let Some(c) = calls.iter().find(|c| c.id.as_ref() == Some(tu))
            {
                if acc.thread.agent_type.is_none() {
                    acc.thread.agent_type.clone_from(&c.agent_type);
                }
                if acc.thread.description.is_none() {
                    acc.thread.description.clone_from(&c.description);
                }
            }
            let idx = runs.len() + 1;
            let mut first_agent: Option<String> = None;
            for_each_line(path, |raw| {
                let Some(l) = parse_line(raw) else {
                    return;
                };
                if first_agent.is_none() {
                    first_agent.clone_from(&l.agent_id);
                }
                take_line(&mut acc, idx, &mut owners, &l);
            });
            if stem.is_empty()
                && let Some(a) = first_agent
            {
                acc.thread.agent_id = Some(a);
            }
            runs.push(acc);
            continue;
        }
        for_each_line(path, |raw| {
            let Some(l) = parse_line(raw) else {
                return;
            };
            if !l.sidechain {
                calls.extend(l.agent_calls.iter().cloned());
                take_line(&mut main, 0, &mut owners, &l);
                return;
            }
            // A sidechain line inside the main transcript: find or start its run.
            let found = l
                .agent_id
                .as_ref()
                .and_then(|a| run_of_agent.get(a).copied())
                .or_else(|| {
                    l.parent_uuid
                        .as_ref()
                        .and_then(|p| run_of_uuid.get(p).copied())
                });
            let r = match found {
                Some(r) => r,
                None => {
                    let mut acc = Acc::new(ThreadKind::Subagent);
                    acc.thread.depth = 1;
                    acc.thread.agent_id.clone_from(&l.agent_id);
                    runs.push(acc);
                    runs.len() - 1
                }
            };
            if let Some(a) = &l.agent_id {
                run_of_agent.entry(a.clone()).or_insert(r);
            }
            if let Some(u) = &l.uuid {
                run_of_uuid.insert(u.clone(), r);
            }
            take_line(&mut runs[r], r + 1, &mut owners, &l);
        });
    }

    // Older runs (no meta) take their type and description from the main
    // thread's calls: the call whose prompt is the run's first prompt, else
    // the next call not taken, in order.
    let mut used = vec![false; calls.len()];
    for acc in runs.iter_mut() {
        if acc.thread.agent_type.is_some() || acc.thread.description.is_some() {
            continue;
        }
        let by_prompt = acc.root_prompt.as_deref().and_then(|p| {
            calls
                .iter()
                .enumerate()
                .position(|(i, c)| !used[i] && c.prompt.as_deref().map(str::trim) == Some(p.trim()))
        });
        let Some(i) = by_prompt.or_else(|| used.iter().position(|u| !u)) else {
            continue;
        };
        used[i] = true;
        acc.thread.agent_type.clone_from(&calls[i].agent_type);
        acc.thread.description.clone_from(&calls[i].description);
    }

    let main = main.finish();
    let mut subagents: Vec<Thread> = runs.into_iter().map(Acc::finish).collect();
    subagents.sort_by(|a, b| {
        let key = |t: &Thread| (t.start_ts.is_none(), t.start_ts.unwrap_or(0));
        key(a)
            .cmp(&key(b))
            .then_with(|| a.agent_id.cmp(&b.agent_id))
    });
    let mut total = main.total;
    for s in &subagents {
        total.add(&s.total);
    }
    SessionBreakdown {
        session_id: session_id.to_owned(),
        main,
        subagents,
        total,
        files,
        bytes,
    }
}

/// `*.jsonl` below `dir`, `depth` levels deep, symlinks not followed, sorted.
fn walk_jsonl(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else {
            continue;
        };
        let p = e.path();
        if ft.is_dir() {
            if depth > 0 {
                walk_jsonl(&p, depth - 1, out);
            }
        } else if ft.is_file() && p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
            out.push(p);
        }
    }
}

/// A session's transcripts under `projects`: every
/// `<projects>/<encoded>/<id>.jsonl` (the same id under two project dirs is
/// one session), then the `*.jsonl` below `<projects>/<encoded>/<id>/` of each.
/// Symlinks are not followed, as in the indexes.
pub fn session_paths(projects: &Path, session_id: &str) -> Vec<(PathBuf, bool)> {
    let mut mains = Vec::new();
    let mut runs = Vec::new();
    let Ok(rd) = fs::read_dir(projects) else {
        return mains;
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    dirs.sort();
    for dir in dirs {
        let main = dir.join(format!("{session_id}.jsonl"));
        if !fs::symlink_metadata(&main).is_ok_and(|m| m.is_file()) {
            continue;
        }
        mains.push((main, false));
        let mut files = Vec::new();
        walk_jsonl(&dir.join(session_id), SUBAGENT_DEPTH, &mut files);
        files.sort();
        runs.extend(files.into_iter().map(|p| (p, true)));
    }
    mains.extend(runs);
    mains
}

#[tauri::command]
pub async fn session_breakdown(session_id: String) -> Result<SessionBreakdown, String> {
    if !looks_like_uuid(&session_id) {
        return Err("not a session id".into());
    }
    blocking(move || {
        let paths = session_paths(&claude_dir()?.join("projects"), &session_id);
        if paths.is_empty() {
            return Err("this session has no transcript".into());
        }
        Ok(breakdown(&session_id, &paths))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "cccccccc-0000-4000-8000-000000000003";

    /// An assistant line as Claude Code writes it; `extra` goes before `type`.
    fn asst(
        id: &str,
        model: Option<&str>,
        ts: &str,
        out: u64,
        blocks: &str,
        extra: &str,
    ) -> String {
        let model = model.map_or(String::new(), |m| format!(r#""model":"{m}","#));
        format!(
            r#"{{"parentUuid":"p","isSidechain":false,{extra}"message":{{{model}"id":"{id}","type":"message","role":"assistant","content":[{blocks}],"usage":{{"input_tokens":1,"cache_creation_input_tokens":2,"cache_read_input_tokens":3,"output_tokens":{out},"service_tier":"standard","future_field":{{"x":1}}}}}},"type":"assistant","uuid":"u-{id}","timestamp":"{ts}"}}"#
        )
    }

    fn tool(id: &str, name: &str) -> String {
        format!(
            r#"{{"type":"tool_use","id":"{id}","name":"{name}","input":{{"command":"ls","content":"long"}}}}"#
        )
    }

    fn agent_call(id: &str, kind: &str, desc: &str, prompt: &str) -> String {
        format!(
            r#"{{"type":"tool_use","id":"{id}","name":"Agent","input":{{"subagent_type":"{kind}","description":"{desc}","prompt":"{prompt}","model":"sonnet"}}}}"#
        )
    }

    fn user(uuid: &str, parent: Option<&str>, sidechain: bool, ts: &str, content: &str) -> String {
        let parent = parent.map_or("null".to_owned(), |p| format!(r#""{p}""#));
        format!(
            r#"{{"parentUuid":{parent},"isSidechain":{sidechain},"type":"user","message":{{"role":"user","content":{content}}},"uuid":"{uuid}","timestamp":"{ts}"}}"#
        )
    }

    fn write(path: &Path, lines: &[String]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, lines.join("\n") + "\n").unwrap();
    }

    fn b(turns: u64, out: u64) -> UsageBucket {
        UsageBucket {
            turns,
            input: turns,
            cache_create: 2 * turns,
            cache_read: 3 * turns,
            output: out,
        }
    }

    struct Fx {
        _tmp: tempfile::TempDir,
        projects: PathBuf,
    }

    fn fx() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join("projects");
        fs::create_dir_all(&projects).unwrap();
        Fx {
            projects,
            _tmp: tmp,
        }
    }

    fn main_path(f: &Fx) -> PathBuf {
        f.projects.join("-work-alpha").join(format!("{S}.jsonl"))
    }

    fn run(f: &Fx) -> SessionBreakdown {
        breakdown(S, &session_paths(&f.projects, S))
    }

    #[test]
    fn main_only() {
        let f = fx();
        write(
            &main_path(&f),
            &[
                r#"{"type":"permission-mode","mode":"x"}"#.to_owned(),
                user("u1", None, false, "2026-12-14T10:00:00Z", r#""hello""#),
                // Two streamed lines of one message, each with one block.
                asst(
                    "m1",
                    Some("claude-fable-5-2"),
                    "2026-12-14T10:00:01Z",
                    5,
                    "",
                    "",
                ),
                asst(
                    "m1",
                    Some("claude-fable-5-2"),
                    "2026-12-14T10:00:02Z",
                    40,
                    &tool("t1", "Bash"),
                    "",
                ),
                asst(
                    "m2",
                    Some("claude-fable-5-2"),
                    "2026-12-14T10:00:03Z",
                    7,
                    &tool("t2", "Read"),
                    "",
                ),
                asst("m3", Some("<synthetic>"), "2026-12-14T10:00:04Z", 0, "", ""),
            ],
        );
        let r = run(&f);
        assert_eq!((r.files, r.subagents.len()), (1, 0));
        assert_eq!(r.main.kind, ThreadKind::Main);
        assert_eq!(r.main.depth, 0);
        assert_eq!(r.main.models.len(), 1);
        assert_eq!(r.main.models["claude-fable-5-2"], b(2, 47));
        assert_eq!(r.main.total, b(2, 47));
        assert_eq!(r.total, b(2, 47));
        assert_eq!(r.main.tool_uses, 2);
        assert_eq!(r.main.start_ts, parse_iso_ms("2026-12-14T10:00:00Z"));

        let json = serde_json::to_value(&r).unwrap();
        for key in ["sessionId", "main", "subagents", "total", "files", "bytes"] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
        for key in [
            "kind",
            "agentId",
            "agentType",
            "description",
            "parentAgentId",
            "depth",
            "models",
            "total",
            "toolUses",
            "startTs",
        ] {
            assert!(json["main"].get(key).is_some(), "missing main.{key}");
        }
        assert_eq!(json["main"]["kind"], "main");
    }

    #[test]
    fn separate_file_subagents_with_meta() {
        let f = fx();
        write(
            &main_path(&f),
            &[
                user("u1", None, false, "2026-12-14T10:00:00Z", r#""go""#),
                asst(
                    "m1",
                    Some("claude-fable-5-2"),
                    "2026-12-14T10:00:01Z",
                    10,
                    &format!(
                        "{},{}",
                        agent_call("call-b", "Explore", "Find files", "p-b"),
                        agent_call("call-a", "general-purpose", "Read docs", "p-a")
                    ),
                    "",
                ),
            ],
        );
        let dir = f.projects.join("-work-alpha").join(S).join("subagents");
        // Run b starts later but sorts by name first: start order must win.
        let side = r#""isSidechain":true,"agentId":"bbb","#;
        let mut sb = asst(
            "s1",
            Some("claude-sonnet-5-5"),
            "2026-12-14T10:05:00Z",
            30,
            &tool("t9", "Grep"),
            side,
        );
        sb = sb.replace(r#""isSidechain":false,"#, "");
        write(&dir.join("agent-bbb.jsonl"), &[sb]);
        fs::write(
            dir.join("agent-bbb.meta.json"),
            r#"{"agentType":"Explore","description":"Find files","toolUseId":"call-b","spawnDepth":1,"model":"sonnet","unknownKey":[1]}"#,
        )
        .unwrap();
        let sa = asst(
            "s2",
            Some("claude-haiku-9-1"),
            "2026-12-14T10:01:00Z",
            20,
            &format!("{},{}", tool("t7", "Read"), tool("t8", "Read")),
            r#""agentId":"aaa","#,
        );
        write(&dir.join("agent-aaa.jsonl"), &[sa]);
        // No type or description in the meta: taken from the call it names.
        fs::write(dir.join("agent-aaa.meta.json"), r#"{"toolUseId":"call-a"}"#).unwrap();
        // A nested run started by aaa.
        let sc = asst(
            "s3",
            Some("claude-haiku-9-1"),
            "2026-12-14T10:02:00Z",
            1,
            "",
            r#""agentId":"ccc","#,
        );
        write(&dir.join("agent-ccc.jsonl"), &[sc]);
        fs::write(
            dir.join("agent-ccc.meta.json"),
            r#"{"agentType":"web-fetch","description":"Fetch","spawnDepth":2,"parentAgentId":"aaa"}"#,
        )
        .unwrap();
        // Not transcripts: ignored.
        fs::create_dir_all(dir.join("model-calls")).unwrap();
        fs::write(dir.join("model-calls").join("calls.jsonl.record"), "x").unwrap();

        let r = run(&f);
        assert_eq!(r.files, 4);
        let ids: Vec<_> = r
            .subagents
            .iter()
            .map(|t| t.agent_id.as_deref().unwrap())
            .collect();
        assert_eq!(ids, vec!["aaa", "ccc", "bbb"]);
        let a = &r.subagents[0];
        assert_eq!(a.kind, ThreadKind::Subagent);
        assert_eq!(
            (a.agent_type.as_deref(), a.description.as_deref()),
            (Some("general-purpose"), Some("Read docs"))
        );
        assert_eq!((a.depth, a.tool_uses), (1, 2));
        assert_eq!(a.models["claude-haiku-9-1"], b(1, 20));
        let c = &r.subagents[1];
        assert_eq!((c.depth, c.parent_agent_id.as_deref()), (2, Some("aaa")));
        let bb = &r.subagents[2];
        assert_eq!(
            (
                bb.agent_type.as_deref(),
                bb.description.as_deref(),
                bb.tool_uses
            ),
            (Some("Explore"), Some("Find files"), 1)
        );
        assert_eq!(bb.models["claude-sonnet-5-5"], b(1, 30));
        // The main thread's Agent calls are its tool uses.
        assert_eq!(r.main.tool_uses, 2);
        assert_eq!(r.total.output, 10 + 20 + 1 + 30);
        assert_eq!(r.total.turns, 4);
    }

    #[test]
    fn sidechain_runs_inside_the_main_transcript() {
        let f = fx();
        let side = |l: String| l.replace(r#""isSidechain":false"#, r#""isSidechain":true"#);
        // Older shape: no agentId, runs chained by parentUuid, roots have parentUuid null.
        let s_asst = |id: &str, parent: &str, ts: &str, out: u64, model: &str| {
            side(asst(
                id,
                Some(model),
                ts,
                out,
                &tool(&format!("tool-{id}"), "Read"),
                "",
            ))
            .replace(
                r#""parentUuid":"p""#,
                &format!(r#""parentUuid":"{parent}""#),
            )
        };
        write(
            &main_path(&f),
            &[
                user("u0", None, false, "2026-12-14T09:00:00Z", r#""plan""#),
                asst(
                    "m1",
                    Some("claude-fable-5-2"),
                    "2026-12-14T09:00:01Z",
                    9,
                    &format!(
                        "{},{}",
                        agent_call("c1", "general-purpose", "First job", "do one"),
                        agent_call("c2", "docs-writer", "Second job", "do two")
                    ),
                    "",
                ),
                // Run 2 starts first in the file; its prompt matches the second call.
                user("r2-root", None, true, "2026-12-14T09:01:00Z", r#""do two""#),
                user("r1-root", None, true, "2026-12-14T09:01:30Z", r#""do one""#),
                s_asst(
                    "x1",
                    "r1-root",
                    "2026-12-14T09:02:00Z",
                    11,
                    "claude-sonnet-5-5",
                ),
                s_asst(
                    "x2",
                    "r2-root",
                    "2026-12-14T09:02:10Z",
                    22,
                    "claude-opus-5-5",
                ),
                // Continues run 2 through the uuid of x2's line.
                s_asst("x3", "u-x2", "2026-12-14T09:02:20Z", 3, "claude-opus-5-5"),
                asst(
                    "m2",
                    Some("claude-fable-5-2"),
                    "2026-12-14T09:03:00Z",
                    4,
                    "",
                    "",
                ),
            ],
        );
        let r = run(&f);
        assert_eq!(r.subagents.len(), 2);
        let (first, second) = (&r.subagents[0], &r.subagents[1]);
        assert_eq!(
            (first.agent_type.as_deref(), first.description.as_deref()),
            (Some("docs-writer"), Some("Second job"))
        );
        assert_eq!(first.models["claude-opus-5-5"], b(2, 25));
        assert_eq!(first.tool_uses, 2);
        assert_eq!(first.start_ts, parse_iso_ms("2026-12-14T09:01:00Z"));
        assert_eq!(
            (second.agent_type.as_deref(), second.description.as_deref()),
            (Some("general-purpose"), Some("First job"))
        );
        assert_eq!(second.models["claude-sonnet-5-5"], b(1, 11));
        assert_eq!(r.main.total, b(2, 13));
        assert_eq!(r.main.tool_uses, 2);
        assert!(first.agent_id.is_none());

        // Lines that do carry agentId group by it.
        let f2 = fx();
        let tagged = |id: &str, agent: &str, parent: &str| {
            side(asst(
                id,
                Some("claude-haiku-9-1"),
                "2026-12-14T09:00:00Z",
                1,
                "",
                &format!(r#""agentId":"{agent}","#),
            ))
            .replace(
                r#""parentUuid":"p""#,
                &format!(r#""parentUuid":"{parent}""#),
            )
        };
        write(
            &main_path(&f2),
            &[
                tagged("y1", "A1", "nope"),
                tagged("y2", "A2", "nope"),
                tagged("y3", "A1", "nope2"),
            ],
        );
        let r = run(&f2);
        assert_eq!(r.subagents.len(), 2);
        assert_eq!(r.subagents[0].agent_id.as_deref(), Some("A1"));
        assert_eq!(r.subagents[0].total.turns, 2);
        // Unmatched runs without calls keep no type.
        assert!(r.subagents[0].agent_type.is_none());
    }

    #[test]
    fn a_message_without_usage_an_unknown_model_and_malformed_lines() {
        let f = fx();
        let no_usage = r#"{"parentUuid":"p","isSidechain":false,"message":{"model":"claude-fable-5-2","id":"m0","role":"assistant","content":[{"type":"tool_use","id":"t0","name":"Bash","input":{}}]},"type":"assistant","timestamp":"2026-12-14T10:00:00Z"}"#;
        let no_model = asst("m1", None, "2026-12-14T10:00:01Z", 6, "", "");
        let odd_content = r#"{"parentUuid":"p","message":{"id":"m2","model":"claude-new-9-9-20270101","usage":{"output_tokens":2},"content":[42,"text",{"type":"text","text":"hi"},null]},"type":"assistant","timestamp":"2026-12-14T10:00:02Z"}"#;
        write(
            &main_path(&f),
            &[
                no_usage.to_owned(),
                no_model,
                odd_content.to_owned(),
                "{not json".to_owned(),
                r#"{"type":"assistant","message":"#.to_owned(),
                "[1,2,3]".to_owned(),
                r#"{"type":"user","message":{"content":{"weird":true}},"timestamp":"2026-12-14T10:00:03Z"}"#.to_owned(),
                String::new(),
            ],
        );
        let r = run(&f);
        // No usage: no turn, but its tool use counts.
        assert_eq!(r.main.tool_uses, 1);
        assert_eq!(r.main.total.turns, 2);
        assert_eq!(r.main.models[UNKNOWN_MODEL], b(1, 6));
        // An unknown model id is kept as it is.
        assert_eq!(r.main.models["claude-new-9-9-20270101"].output, 2);
        assert!(!r.main.models.contains_key("claude-fable-5-2"));
        assert_eq!(r.main.start_ts, parse_iso_ms("2026-12-14T10:00:00Z"));
    }

    #[test]
    fn ids_belong_to_the_first_thread_and_sessions_are_found_across_dirs() {
        let f = fx();
        write(
            &main_path(&f),
            &[asst(
                "m1",
                Some("claude-fable-5-2"),
                "2026-12-14T10:00:00Z",
                5,
                "",
                "",
            )],
        );
        // The same session id under a renamed project dir, plus a run copying m1.
        let other = f.projects.join("-work-renamed").join(format!("{S}.jsonl"));
        write(
            &other,
            &[asst(
                "m2",
                Some("claude-fable-5-2"),
                "2026-12-14T11:00:00Z",
                1,
                "",
                "",
            )],
        );
        let run_file = f
            .projects
            .join("-work-renamed")
            .join(S)
            .join("subagents")
            .join("agent-z.jsonl");
        write(
            &run_file,
            &[
                asst(
                    "m1",
                    Some("claude-fable-5-2"),
                    "2026-12-14T10:00:00Z",
                    99,
                    "",
                    "",
                ),
                asst(
                    "s1",
                    Some("claude-sonnet-5-5"),
                    "2026-12-14T11:01:00Z",
                    8,
                    "",
                    "",
                ),
            ],
        );
        let paths = session_paths(&f.projects, S);
        assert_eq!(paths.iter().filter(|(_, run)| !run).count(), 2);
        assert!(paths[2].1);
        let r = breakdown(S, &paths);
        assert_eq!(r.main.total, b(2, 6));
        assert_eq!(r.subagents.len(), 1);
        assert_eq!(r.subagents[0].total, b(1, 8));
        assert_eq!(r.subagents[0].depth, 1);
        // Another session's id finds nothing.
        assert!(session_paths(&f.projects, "dddddddd-0000-4000-8000-000000000004").is_empty());
    }
}
