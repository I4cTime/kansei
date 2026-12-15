//! Installed Claude Code plugins (CONTRACT.md "Plugins"). Read only.
//!
//! Sources, all under `home` so tests use temp dirs:
//! - `~/.claude/plugins/installed_plugins.json`: `{ version, plugins: { "<name>@<marketplace>": [install, ...] } }`
//!   where an install is `{ scope, installPath, version, projectPath?, installedAt?, lastUpdated? }`.
//! - `~/.claude/plugins/known_marketplaces.json`: `{ <name>: { source, installLocation, lastUpdated, autoUpdate? } }`.
//! - each install's `.claude-plugin/plugin.json` (optional), else the plugin's
//!   entry in `<installLocation>/.claude-plugin/marketplace.json`, and the
//!   standard layout (skills/, commands/, agents/, hooks/hooks.json, .mcp.json,
//!   .lsp.json, output-styles/, workflows/, themes/, monitors/monitors.json, bin/).
//! - `enabledPlugins` in the user, project, local and managed settings files.
//!
//! Plugin contents are read only below `~/.claude/plugins` (as written and with
//! symlinks resolved), and a component path never leaves its plugin root, the
//! rule Claude Code itself applies. Nothing here writes: the enabled switch is
//! written by the front end through the settings writer.

use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::files::{Access, allowed, blocking, home_dir};

/// JSON files bigger than this are not parsed (the official marketplace.json is ~200 KB).
const MAX_JSON: u64 = 8 * 1024 * 1024;
/// Bytes read from the head of a Markdown file for its frontmatter.
const MAX_HEAD: u64 = 16 * 1024;
/// At most this many items per component kind (a runaway directory stays bounded).
const MAX_ITEMS: usize = 500;
/// Managed settings on Linux (code.claude.com/docs/en/settings).
pub const MANAGED_SETTINGS: &str = "/etc/claude-code/managed-settings.json";
/// Plugin ids with these origins are not marketplace installs.
const SPECIAL_ORIGINS: [&str; 3] = ["inline", "skills-dir", "synced"];

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SettingScope {
    User,
    Project,
    Local,
    Managed,
}

/// `enabledPlugins[id]` per settings source; null when the source does not mention the id.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EnabledStates {
    user: Option<bool>,
    project: Option<bool>,
    local: Option<bool>,
    managed: Option<bool>,
}

impl EnabledStates {
    /// The highest-precedence source that sets the id (managed > local > project > user).
    fn decided(&self) -> Option<(SettingScope, bool)> {
        [
            (SettingScope::Managed, self.managed),
            (SettingScope::Local, self.local),
            (SettingScope::Project, self.project),
            (SettingScope::User, self.user),
        ]
        .into_iter()
        .find_map(|(s, v)| v.map(|v| (s, v)))
    }
    fn any(&self) -> bool {
        self.decided().is_some()
    }
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Install {
    scope: Option<String>,
    project_path: Option<String>,
    version: Option<String>,
    install_path: Option<String>,
    installed_at: Option<String>,
    last_updated: Option<String>,
}

/// One contributed item. `path` is null for inline definitions (a command with `content`).
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    name: String,
    description: Option<String>,
    path: Option<String>,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Contents {
    skills: Vec<Item>,
    commands: Vec<Item>,
    agents: Vec<Item>,
    /// Hook event names, in file order, deduplicated.
    hooks: Vec<String>,
    mcp_servers: Vec<String>,
    lsp_servers: Vec<String>,
    output_styles: Vec<Item>,
    workflows: Vec<Item>,
    themes: Vec<Item>,
    monitors: Vec<String>,
    bin: Vec<String>,
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ManifestSource {
    /// `.claude-plugin/plugin.json`
    Plugin,
    /// The plugin's entry in its marketplace's `marketplace.json` (no plugin.json).
    Marketplace,
    None,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plugin {
    /// `name@marketplace`, the key in installed_plugins.json and enabledPlugins.
    id: String,
    name: String,
    marketplace: Option<String>,
    /// What components are namespaced under (`/namespace:skill`): the manifest name, else `name`.
    namespace: String,
    display_name: Option<String>,
    /// From the install the contents were read from.
    version: Option<String>,
    install_path: Option<String>,
    scope: Option<String>,
    project_path: Option<String>,
    installs: Vec<Install>,
    description: Option<String>,
    author: Option<String>,
    homepage: Option<String>,
    license: Option<String>,
    /// The plugin.json that was read, when there is one.
    manifest_path: Option<String>,
    manifest_source: ManifestSource,
    default_enabled: bool,
    /// Effective state: the deciding source's value, else `default_enabled`.
    enabled: bool,
    /// The source that decides `enabled`; null when nothing sets it (the default applies).
    enabled_by: Option<SettingScope>,
    states: EnabledStates,
    contents: Contents,
    /// Malformed or missing files, paths that escape the plugin, ignored folders.
    notes: Vec<String>,
}

/// A plugin id enabled in some settings file with no install record.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MissingPlugin {
    id: String,
    name: String,
    marketplace: Option<String>,
    states: EnabledStates,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Marketplace {
    name: String,
    /// `github`, `git`, `url`, `directory`, `file`, `npm`, `settings`, ...
    source_type: Option<String>,
    /// Repo, url, path or package, whichever the source has.
    source: Option<String>,
    install_location: Option<String>,
    last_updated: Option<String>,
    auto_update: Option<bool>,
    /// Settings files whose `extraKnownMarketplaces` declare it.
    declared_in: Vec<SettingScope>,
    /// False when only declared in settings (not fetched yet).
    known: bool,
    /// Installed plugins from this marketplace.
    installed: usize,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SettingsFiles {
    user: String,
    project: Option<String>,
    local: Option<String>,
    managed: String,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginsReport {
    plugins: Vec<Plugin>,
    missing: Vec<MissingPlugin>,
    marketplaces: Vec<Marketplace>,
    installed_file: String,
    settings: SettingsFiles,
    /// File-level problems (an unreadable installed_plugins.json, a malformed settings file).
    notes: Vec<String>,
}

// ---------------------------------------------------------------------------
// Small readers
// ---------------------------------------------------------------------------

enum Json {
    Missing,
    Bad(String),
    Ok(Value),
}

fn read_json(path: &Path) -> Json {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Json::Missing,
        Err(e) => return Json::Bad(format!("cannot read {}: {e}", path.display())),
    };
    if !meta.is_file() {
        return Json::Bad(format!("{} is not a file", path.display()));
    }
    if meta.len() > MAX_JSON {
        return Json::Bad(format!("{} is too large to read", path.display()));
    }
    match fs::read_to_string(path) {
        Ok(t) if t.trim().is_empty() => Json::Ok(Value::Object(Map::new())),
        Ok(t) => match serde_json::from_str(&t) {
            Ok(v) => Json::Ok(v),
            Err(e) => Json::Bad(format!("{} is not valid JSON: {e}", path.display())),
        },
        Err(e) => Json::Bad(format!("cannot read {}: {e}", path.display())),
    }
}

/// A JSON object file; problems go to `notes`, missing files are silent.
fn read_object(path: &Path, notes: &mut Vec<String>) -> Option<Map<String, Value>> {
    match read_json(path) {
        Json::Missing => None,
        Json::Bad(e) => {
            notes.push(e);
            None
        }
        Json::Ok(Value::Object(m)) => Some(m),
        Json::Ok(_) => {
            notes.push(format!("{} is not a JSON object", path.display()));
            None
        }
    }
}

fn s(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

fn lossy(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `name` and `description` from a Markdown file's leading `---` block.
fn frontmatter(path: &Path) -> (Option<String>, Option<String>) {
    let Ok(f) = fs::File::open(path) else {
        return (None, None);
    };
    let mut buf = Vec::new();
    if f.take(MAX_HEAD).read_to_end(&mut buf).is_err() {
        return (None, None);
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }
    let block: Vec<&str> = lines.take_while(|l| l.trim() != "---").collect();
    let field = |key: &str| -> Option<String> {
        let idx = block.iter().position(|l| {
            l.strip_prefix(key)
                .and_then(|r| r.strip_prefix(':'))
                .is_some()
        })?;
        let raw = block[idx][key.len() + 1..].trim();
        let value = if raw.is_empty() || raw.starts_with('>') || raw.starts_with('|') {
            // Block scalar or a value on the following indented lines.
            block[idx + 1..]
                .iter()
                .take_while(|l| l.starts_with(' ') || l.starts_with('\t') || l.trim().is_empty())
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            if let Some(q @ ('"' | '\'')) = raw.chars().next()
                && raw.len() >= 2
                && raw.ends_with(q)
            {
                raw[1..raw.len() - 1].to_string()
            } else {
                raw.to_string()
            }
        };
        Some(value).filter(|v| !v.is_empty())
    };
    (field("name"), field("description"))
}

// ---------------------------------------------------------------------------
// Paths inside a plugin
// ---------------------------------------------------------------------------

/// A plugin root that may be read: absolute, no `..`, inside `plugins` as
/// written and with symlinks resolved. Returns (as written, canonical).
fn plugin_root(plugins: &Path, c_plugins: &Path, install_path: &str) -> Option<(PathBuf, PathBuf)> {
    let p = Path::new(install_path);
    if !p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    if !p.starts_with(plugins) {
        return None;
    }
    let c = p.canonicalize().ok()?;
    (c.starts_with(c_plugins) && c.is_dir()).then(|| (p.to_path_buf(), c))
}

struct Root<'a> {
    dir: &'a Path,
    canonical: &'a Path,
}

impl Root<'_> {
    /// A manifest component path (`./x`, or `.` where allowed) that exists and
    /// stays inside the root. Problems are noted with the docs' wording.
    fn resolve(&self, key: &str, rel: &str, notes: &mut Vec<String>) -> Option<PathBuf> {
        let rel = rel.trim();
        if rel.contains('\\') || Path::new(rel).is_absolute() {
            notes.push(format!("{key} path escapes plugin directory: {rel}"));
            return None;
        }
        let inner = if rel == "." || rel == "./" {
            ""
        } else if let Some(r) = rel.strip_prefix("./") {
            r
        } else {
            rel
        };
        if Path::new(inner)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            notes.push(format!("{key} path escapes plugin directory: {rel}"));
            return None;
        }
        let p = self.dir.join(inner);
        match p.canonicalize() {
            Ok(c) if c.starts_with(self.canonical) => Some(p),
            Ok(_) => {
                notes.push(format!("{key} path escapes plugin directory: {rel}"));
                None
            }
            Err(_) => {
                notes.push(format!("{key} path not found: {rel}"));
                None
            }
        }
    }

    /// A default location (`skills`, `.mcp.json`) when it exists inside the root.
    fn default(&self, rel: &str) -> Option<PathBuf> {
        let p = self.dir.join(rel);
        let c = p.canonicalize().ok()?;
        c.starts_with(self.canonical).then_some(p)
    }

    fn inside(&self, p: &Path) -> bool {
        p.canonicalize()
            .map(|c| c.starts_with(self.canonical))
            .unwrap_or(false)
    }
}

/// Strings of a "path, or array of paths" value.
fn path_list(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Sorted directory entries; unreadable directories give nothing.
fn entries(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    out.sort();
    out
}

fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension().and_then(|e| e.to_str()) == Some(ext)
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn push_item(out: &mut Vec<Item>, item: Item) {
    if out.len() < MAX_ITEMS
        && !out.iter().any(|i| {
            i.path.is_some() && i.path == item.path || i.name == item.name && i.path.is_none()
        })
    {
        out.push(item);
    }
}

fn push_name(out: &mut Vec<String>, name: &str) {
    let n = name.trim();
    if !n.is_empty() && out.len() < MAX_ITEMS && !out.iter().any(|x| x == n) {
        out.push(n.to_string());
    }
}

/// A Markdown item named by its frontmatter `name`, else `fallback`.
fn md_item(path: &Path, fallback: String) -> Item {
    let (name, description) = frontmatter(path);
    Item {
        name: name.unwrap_or(fallback),
        description,
        path: Some(lossy(path)),
    }
}

/// A command file: named after the file (its frontmatter has no `name`).
fn command_item(path: &Path) -> Item {
    Item {
        name: stem(path),
        description: frontmatter(path).1,
        path: Some(lossy(path)),
    }
}

/// A plain file item (workflows, themes, styles without frontmatter).
fn file_item(path: &Path) -> Item {
    if has_ext(path, "md") {
        return md_item(path, stem(path));
    }
    Item {
        name: stem(path),
        description: None,
        path: Some(lossy(path)),
    }
}

/// Files with extension `ext` in `p` (a file itself, or a flat directory).
fn files_in(root: &Root, p: &Path, ext: &str) -> Vec<PathBuf> {
    if p.is_file() {
        return if has_ext(p, ext) {
            vec![p.to_path_buf()]
        } else {
            Vec::new()
        };
    }
    entries(p)
        .into_iter()
        .filter(|f| f.is_file() && has_ext(f, ext) && root.inside(f))
        .collect()
}

/// `.md` files below `dir`, recursively (agents: subfolders are part of the name).
fn md_tree(root: &Root, dir: &Path, prefix: &str, out: &mut Vec<Item>, depth: usize) {
    if depth > 4 {
        return;
    }
    for e in entries(dir) {
        if !root.inside(&e) {
            continue;
        }
        if e.is_dir() {
            let name = e
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            md_tree(root, &e, &format!("{prefix}{name}/"), out, depth + 1);
        } else if has_ext(&e, "md") {
            push_item(out, md_item(&e, format!("{prefix}{}", stem(&e))));
        }
    }
}

/// Skills in `dir`: the folder itself when it holds SKILL.md, else each
/// `<name>/SKILL.md` below it.
fn skills_in(root: &Root, dir: &Path, out: &mut Vec<Item>) {
    let own = dir.join("SKILL.md");
    if own.is_file() && root.inside(&own) {
        let fallback = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        push_item(out, md_item(&own, fallback));
        return;
    }
    for e in entries(dir) {
        let f = e.join("SKILL.md");
        if e.is_dir() && f.is_file() && root.inside(&f) {
            let fallback = e
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            push_item(out, md_item(&f, fallback));
        }
    }
}

/// Server names of an MCP or LSP config value: an inline map, or a file
/// holding the map (optionally wrapped in `wrapper`).
fn config_names(v: &Map<String, Value>, wrapper: &str) -> Vec<String> {
    let map = match v.get(wrapper) {
        Some(Value::Object(m)) => m,
        _ => v,
    };
    map.iter()
        .filter(|(_, c)| c.is_object())
        .map(|(k, _)| k.clone())
        .collect()
}

/// Hook event names of a hooks value: `{ "hooks": { Event: [...] } }` for a file,
/// the event map itself inline.
fn hook_events(map: &Map<String, Value>) -> Vec<String> {
    map.iter()
        .filter(|(_, v)| v.is_array() || v.is_object())
        .map(|(k, _)| k.clone())
        .collect()
}

// ---------------------------------------------------------------------------
// Contents
// ---------------------------------------------------------------------------

/// The manifest keys that replace a default folder, with that folder.
const REPLACING: [(&str, &str); 4] = [
    ("commands", "commands"),
    ("agents", "agents"),
    ("outputStyles", "output-styles"),
    ("workflows", "workflows"),
];

/// What the plugin at `root` contributes. `name` names a root-level SKILL.md.
fn contents_of(
    root: &Root,
    name: &str,
    manifest: &Map<String, Value>,
    notes: &mut Vec<String>,
) -> Contents {
    let mut c = Contents::default();
    let experimental = manifest.get("experimental").and_then(Value::as_object);

    // Skills: the default skills/ plus the manifest's (adds), or a root SKILL.md.
    let skills_dir = root.default("skills");
    if let Some(d) = &skills_dir {
        skills_in(root, d, &mut c.skills);
    }
    if let Some(v) = manifest.get("skills") {
        for rel in path_list(v) {
            if let Some(p) = root.resolve("skills", &rel, notes) {
                skills_in(root, &p, &mut c.skills);
            }
        }
    } else if skills_dir.is_none()
        && let Some(f) = root.default("SKILL.md")
    {
        push_item(&mut c.skills, md_item(&f, name.to_string()));
    }

    // Commands: manifest replaces commands/ (paths or an object map).
    match manifest.get("commands") {
        Some(Value::Object(map)) => {
            for (name, entry) in map {
                let desc = entry
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let path = entry
                    .get("source")
                    .and_then(Value::as_str)
                    .and_then(|rel| root.resolve("commands", rel, notes));
                let fm_desc = path.as_deref().and_then(|p| frontmatter(p).1);
                push_item(
                    &mut c.commands,
                    Item {
                        name: name.clone(),
                        description: desc.or(fm_desc),
                        path: path.as_deref().map(lossy),
                    },
                );
            }
        }
        Some(v) => {
            for rel in path_list(v) {
                if let Some(p) = root.resolve("commands", &rel, notes) {
                    for f in files_in(root, &p, "md") {
                        push_item(&mut c.commands, command_item(&f));
                    }
                }
            }
        }
        None => {
            if let Some(d) = root.default("commands") {
                for f in files_in(root, &d, "md") {
                    push_item(&mut c.commands, command_item(&f));
                }
            }
        }
    }
    // Agents: manifest replaces agents/ (files only).
    match manifest.get("agents") {
        Some(v) => {
            for rel in path_list(v) {
                if let Some(p) = root.resolve("agents", &rel, notes) {
                    if p.is_file() && has_ext(&p, "md") {
                        push_item(&mut c.agents, md_item(&p, stem(&p)));
                    } else {
                        notes.push(format!("agents entry is not a .md file: {rel}"));
                    }
                }
            }
        }
        None => {
            if let Some(d) = root.default("agents") {
                md_tree(root, &d, "", &mut c.agents, 0);
            }
        }
    }

    // Hooks: hooks/hooks.json merged with the manifest's files and inline maps.
    let hook_file = |p: &Path, rel: &str, c: &mut Contents, notes: &mut Vec<String>| {
        if let Some(m) = read_object(p, notes) {
            match m.get("hooks") {
                Some(Value::Object(events)) => {
                    for e in hook_events(events) {
                        push_name(&mut c.hooks, &e);
                    }
                }
                _ => notes.push(format!("hooks file has no \"hooks\" key: {rel}")),
            }
        }
    };
    if let Some(p) = root.default("hooks/hooks.json") {
        hook_file(&p, "./hooks/hooks.json", &mut c, notes);
    }
    let hook_values: Vec<&Value> = match manifest.get("hooks") {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(v) => vec![v],
        None => Vec::new(),
    };
    for v in hook_values {
        match v {
            Value::String(rel) => {
                if let Some(p) = root.resolve("hooks", rel, notes) {
                    hook_file(&p, rel, &mut c, notes);
                }
            }
            Value::Object(events) => {
                for e in hook_events(events) {
                    push_name(&mut c.hooks, &e);
                }
            }
            _ => {}
        }
    }

    // MCP and LSP servers: the default file, then the manifest's (merge by name).
    let servers = |default: &str,
                   key: &str,
                   wrapper: &str,
                   out: &mut Vec<String>,
                   notes: &mut Vec<String>| {
        if let Some(p) = root.default(default)
            && let Some(m) = read_object(&p, notes)
        {
            for n in config_names(&m, wrapper) {
                push_name(out, &n);
            }
        }
        let values: Vec<&Value> = match manifest.get(key) {
            Some(Value::Array(a)) => a.iter().collect(),
            Some(v) => vec![v],
            None => Vec::new(),
        };
        for v in values {
            match v {
                Value::String(rel) if rel.ends_with(".mcpb") || rel.ends_with(".dxt") => {
                    let name = rel.rsplit('/').next().unwrap_or(rel);
                    push_name(out, &format!("{} (bundle)", stem(Path::new(name))));
                }
                Value::String(rel) => {
                    if let Some(p) = root.resolve(key, rel, notes)
                        && let Some(m) = read_object(&p, notes)
                    {
                        for n in config_names(&m, wrapper) {
                            push_name(out, &n);
                        }
                    }
                }
                Value::Object(m) => {
                    for n in config_names(m, wrapper) {
                        push_name(out, &n);
                    }
                }
                _ => {}
            }
        }
    };
    servers(
        ".mcp.json",
        "mcpServers",
        "mcpServers",
        &mut c.mcp_servers,
        notes,
    );
    servers(
        ".lsp.json",
        "lspServers",
        "lspServers",
        &mut c.lsp_servers,
        notes,
    );

    // Output styles and workflows: manifest replaces the default folder.
    for (key, folder, ext, out) in [
        ("outputStyles", "output-styles", "md", &mut c.output_styles),
        ("workflows", "workflows", "js", &mut c.workflows),
    ] {
        match manifest.get(key) {
            Some(v) => {
                for rel in path_list(v) {
                    if let Some(p) = root.resolve(key, &rel, notes) {
                        for f in files_in(root, &p, ext) {
                            push_item(out, file_item(&f));
                        }
                    }
                }
            }
            None => {
                if let Some(d) = root.default(folder) {
                    for f in files_in(root, &d, ext) {
                        push_item(out, file_item(&f));
                    }
                }
            }
        }
    }

    // Themes: experimental.themes (or a top-level themes) replaces themes/.
    match experimental
        .and_then(|e| e.get("themes"))
        .or(manifest.get("themes"))
    {
        Some(v) => {
            for rel in path_list(v) {
                if let Some(p) = root.resolve("themes", &rel, notes) {
                    for f in files_in(root, &p, "json") {
                        push_item(&mut c.themes, file_item(&f));
                    }
                }
            }
        }
        None => {
            if let Some(d) = root.default("themes") {
                for f in files_in(root, &d, "json") {
                    push_item(&mut c.themes, file_item(&f));
                }
            }
        }
    }

    // Monitors: experimental.monitors (or top-level monitors), else monitors/monitors.json.
    let monitor_names = |arr: &Value, out: &mut Vec<String>| {
        if let Value::Array(a) = arr {
            for m in a {
                if let Some(n) = m.get("name").and_then(Value::as_str) {
                    push_name(out, n);
                }
            }
        }
    };
    let monitors_file =
        |p: &Path, out: &mut Vec<String>, notes: &mut Vec<String>| match read_json(p) {
            Json::Ok(v) => monitor_names(&v, out),
            Json::Bad(e) => notes.push(e),
            Json::Missing => {}
        };
    match experimental
        .and_then(|e| e.get("monitors"))
        .or(manifest.get("monitors"))
    {
        Some(Value::String(rel)) => {
            if let Some(p) = root.resolve("monitors", rel, notes) {
                monitors_file(&p, &mut c.monitors, notes);
            }
        }
        Some(v @ Value::Array(_)) => monitor_names(v, &mut c.monitors),
        _ => {
            if let Some(p) = root.default("monitors/monitors.json") {
                monitors_file(&p, &mut c.monitors, notes);
            }
        }
    }

    // Executables: bin/ is on the Bash tool's PATH while the plugin is enabled.
    if let Some(d) = root.default("bin") {
        for f in entries(&d) {
            if f.is_file()
                && let Some(n) = f.file_name()
            {
                push_name(&mut c.bin, &n.to_string_lossy());
            }
        }
    }

    // A manifest key that replaces a default folder which also exists.
    for (key, folder) in REPLACING {
        if let Some(v) = manifest.get(key)
            && root.default(folder).is_some_and(|d| d.is_dir())
        {
            let inside = !v.is_object()
                && path_list(v).iter().any(|rel| {
                    let r = rel.trim_start_matches("./");
                    r == folder || r.starts_with(&format!("{folder}/"))
                });
            if !inside {
                notes.push(format!(
                    "Default {folder}/ folder is ignored because the manifest sets \"{key}\""
                ));
            }
        }
    }
    c
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

struct SettingsSource {
    scope: SettingScope,
    map: Option<Map<String, Value>>,
}

impl SettingsSource {
    fn load(scope: SettingScope, path: Option<&Path>, notes: &mut Vec<String>) -> Self {
        Self {
            scope,
            map: path.and_then(|p| read_object(p, notes)),
        }
    }
    fn enabled(&self) -> Option<&Map<String, Value>> {
        self.map.as_ref()?.get("enabledPlugins")?.as_object()
    }
    fn value(&self, id: &str) -> Option<bool> {
        self.enabled()?.get(id)?.as_bool()
    }
}

fn states_of(sources: &[SettingsSource], id: &str) -> EnabledStates {
    let mut st = EnabledStates::default();
    for src in sources {
        let v = src.value(id);
        match src.scope {
            SettingScope::User => st.user = v,
            SettingScope::Project => st.project = v,
            SettingScope::Local => st.local = v,
            SettingScope::Managed => st.managed = v,
        }
    }
    st
}

fn split_id(id: &str) -> (String, Option<String>) {
    match id.rsplit_once('@') {
        Some((n, m)) if !n.is_empty() && !m.is_empty() => (n.to_string(), Some(m.to_string())),
        _ => (id.to_string(), None),
    }
}

// ---------------------------------------------------------------------------
// Marketplaces
// ---------------------------------------------------------------------------

fn source_of(src: Option<&Value>) -> (Option<String>, Option<String>) {
    let Some(Value::Object(o)) = src else {
        return (None, s(src));
    };
    let kind = s(o.get("source"));
    let where_ = ["repo", "url", "path", "package"]
        .into_iter()
        .find_map(|k| s(o.get(k)));
    (kind, where_)
}

/// The plugin's entry in `<installLocation>/.claude-plugin/marketplace.json`.
fn marketplace_entry(
    known: &Map<String, Value>,
    marketplace: &str,
    name: &str,
    cache: &mut Vec<(String, Option<Map<String, Value>>)>,
) -> Option<Map<String, Value>> {
    let doc = match cache.iter().find(|(m, _)| m == marketplace) {
        Some((_, d)) => d.clone(),
        None => {
            let d = known
                .get(marketplace)
                .and_then(|m| s(m.get("installLocation")))
                .filter(|l| Path::new(l).is_absolute())
                .and_then(|l| {
                    let mut ignored = Vec::new();
                    read_object(
                        &Path::new(&l).join(".claude-plugin/marketplace.json"),
                        &mut ignored,
                    )
                });
            cache.push((marketplace.to_string(), d.clone()));
            d
        }
    }?;
    doc.get("plugins")?
        .as_array()?
        .iter()
        .filter_map(Value::as_object)
        .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
        .cloned()
}

fn author_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(_) => s(v),
        Value::Object(o) => s(o.get("name")),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// The report
// ---------------------------------------------------------------------------

/// Everything the Plugins panel shows, read from `home` (and `project`'s
/// `.claude/settings.json` / `settings.local.json`, and `managed`). Never writes.
pub fn list_at(home: &Path, project: Option<&Path>, managed: &Path) -> PluginsReport {
    let mut notes = Vec::new();
    let claude = home.join(".claude");
    let plugins_dir = claude.join("plugins");
    let installed_file = plugins_dir.join("installed_plugins.json");
    let user_settings = claude.join("settings.json");
    let project_settings = project.map(|p| p.join(".claude/settings.json"));
    let local_settings = project.map(|p| p.join(".claude/settings.local.json"));

    let sources = [
        SettingsSource::load(SettingScope::User, Some(&user_settings), &mut notes),
        SettingsSource::load(
            SettingScope::Project,
            project_settings.as_deref(),
            &mut notes,
        ),
        SettingsSource::load(SettingScope::Local, local_settings.as_deref(), &mut notes),
        SettingsSource::load(SettingScope::Managed, Some(managed), &mut notes),
    ];
    let known =
        read_object(&plugins_dir.join("known_marketplaces.json"), &mut notes).unwrap_or_default();
    let installed = read_object(&installed_file, &mut notes);
    let c_plugins = plugins_dir.canonicalize().ok();
    let project_str = project.map(|p| lossy(p).trim_end_matches('/').to_string());

    let mut plugins = Vec::new();
    let mut entry_cache = Vec::new();
    let empty = Map::new();
    let records = match installed.as_ref().map(|m| m.get("plugins")) {
        Some(Some(Value::Object(p))) => p,
        Some(Some(_)) => {
            notes.push(format!(
                "\"plugins\" in {} is not an object",
                installed_file.display()
            ));
            &empty
        }
        _ => &empty,
    };
    for (id, raw) in records {
        let (name, marketplace) = split_id(id);
        let mut pnotes = Vec::new();
        let installs: Vec<Install> = match raw {
            Value::Array(a) => a.iter().collect::<Vec<_>>(),
            Value::Object(_) => vec![raw],
            _ => Vec::new(),
        }
        .into_iter()
        .filter_map(Value::as_object)
        .map(|i| Install {
            scope: s(i.get("scope")),
            project_path: s(i.get("projectPath")),
            version: s(i.get("version")),
            install_path: s(i.get("installPath")),
            installed_at: s(i.get("installedAt")),
            last_updated: s(i.get("lastUpdated")),
        })
        .collect();
        if installs.is_empty() {
            pnotes.push("No install record in installed_plugins.json".to_string());
        }
        // The install whose files are shown: this project's, else the user one, else the first.
        let here = |i: &&Install| {
            project_str.is_some()
                && i.project_path.as_deref().map(|p| p.trim_end_matches('/'))
                    == project_str.as_deref()
        };
        let primary = installs
            .iter()
            .find(here)
            .or_else(|| installs.iter().find(|i| i.scope.as_deref() == Some("user")))
            .or(installs.first())
            .cloned();

        let entry = marketplace
            .as_deref()
            .and_then(|m| marketplace_entry(&known, m, &name, &mut entry_cache));
        // A relative-path plugin of a marketplace added from a local path loads in
        // place from the marketplace folder, not from the cached copy listed here.
        if let (Some(e), Some(m)) = (&entry, marketplace.as_deref().and_then(|m| known.get(m)))
            && let (Some(kind), _) = source_of(m.get("source"))
            && (kind == "directory" || kind == "file")
            && let (Some(rel), Some(loc)) = (s(e.get("source")), s(m.get("installLocation")))
            && rel.starts_with("./")
        {
            pnotes.push(format!(
                "Claude Code loads this plugin in place from {}; the files listed are the copy made at install",
                Path::new(&loc).join(rel.trim_start_matches("./")).display()
            ));
        }

        let root = primary.as_ref().and_then(|i| i.install_path.as_deref()).and_then(|ip| {
            let r = c_plugins.as_deref().and_then(|cp| plugin_root(&plugins_dir, cp, ip));
            if r.is_none() {
                pnotes.push(format!(
                    "Install path {ip} is missing or outside ~/.claude/plugins; its files are not read"
                ));
            }
            r
        });

        let mut manifest_source = ManifestSource::None;
        let mut manifest_path = None;
        let mut manifest: Map<String, Value> = Map::new();
        if let Some((dir, canonical)) = &root {
            let root = Root { dir, canonical };
            let mf = dir.join(".claude-plugin/plugin.json");
            let mut absent = true;
            if root.inside(&mf) {
                absent = false;
                match read_json(&mf) {
                    Json::Ok(Value::Object(m)) => {
                        manifest = m;
                        manifest_source = ManifestSource::Plugin;
                        manifest_path = Some(lossy(&mf));
                    }
                    Json::Ok(_) => pnotes.push("plugin.json is not a JSON object".into()),
                    Json::Bad(e) => pnotes.push(e.replace(&lossy(&mf), "plugin.json")),
                    Json::Missing => absent = true,
                }
            }
            if manifest_source == ManifestSource::None {
                if let Some(e) = &entry {
                    manifest = e.clone();
                    manifest_source = ManifestSource::Marketplace;
                } else if absent {
                    pnotes.push("No plugin.json; components come from the standard layout".into());
                }
            }
        } else if let Some(e) = &entry {
            manifest = e.clone();
            manifest_source = ManifestSource::Marketplace;
        }

        let contents = match &root {
            Some((dir, canonical)) => {
                contents_of(&Root { dir, canonical }, &name, &manifest, &mut pnotes)
            }
            None => Contents::default(),
        };

        // Display fields: the entry's displayName and defaultEnabled win; others fill gaps.
        let pick =
            |k: &str| s(manifest.get(k)).or_else(|| entry.as_ref().and_then(|e| s(e.get(k))));
        let default_enabled = entry
            .as_ref()
            .and_then(|e| e.get("defaultEnabled"))
            .or(manifest.get("defaultEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let display_name = entry
            .as_ref()
            .and_then(|e| s(e.get("displayName")))
            .or_else(|| s(manifest.get("displayName")));
        let states = states_of(&sources, id);
        let decided = states.decided();
        for src in &sources {
            if let Some(v) = src.enabled().and_then(|m| m.get(id.as_str()))
                && !v.is_boolean()
            {
                pnotes.push(format!(
                    "enabledPlugins value in {:?} settings is not true or false",
                    src.scope
                ));
            }
        }

        plugins.push(Plugin {
            id: id.clone(),
            namespace: s(manifest.get("name")).unwrap_or_else(|| name.clone()),
            name,
            marketplace,
            display_name,
            version: primary
                .as_ref()
                .and_then(|i| i.version.clone())
                .or_else(|| pick("version")),
            install_path: primary.as_ref().and_then(|i| i.install_path.clone()),
            scope: primary.as_ref().and_then(|i| i.scope.clone()),
            project_path: primary.as_ref().and_then(|i| i.project_path.clone()),
            installs,
            description: pick("description"),
            author: author_of(manifest.get("author"))
                .or_else(|| entry.as_ref().and_then(|e| author_of(e.get("author")))),
            homepage: pick("homepage"),
            license: pick("license"),
            manifest_path,
            manifest_source,
            default_enabled,
            enabled: decided.map(|(_, v)| v).unwrap_or(default_enabled),
            enabled_by: decided.map(|(s, _)| s),
            states,
            contents,
            notes: pnotes,
        });
    }

    // Ids enabled somewhere that have no install record.
    let mut missing: Vec<MissingPlugin> = Vec::new();
    for src in &sources {
        for (id, v) in src.enabled().into_iter().flatten() {
            let (name, marketplace) = split_id(id);
            if v.as_bool() != Some(true)
                || records.contains_key(id)
                || marketplace
                    .as_deref()
                    .is_some_and(|m| SPECIAL_ORIGINS.contains(&m))
                || missing.iter().any(|m| &m.id == id)
            {
                continue;
            }
            let states = states_of(&sources, id);
            if states.any() {
                missing.push(MissingPlugin {
                    id: id.clone(),
                    name,
                    marketplace,
                    states,
                });
            }
        }
    }

    // Marketplaces: known_marketplaces.json, then ones only declared in settings.
    let mut marketplaces: Vec<Marketplace> = known
        .iter()
        .map(|(name, m)| {
            let (source_type, source) = source_of(m.get("source"));
            Marketplace {
                name: name.clone(),
                source_type,
                source,
                install_location: s(m.get("installLocation")),
                last_updated: s(m.get("lastUpdated")),
                auto_update: m.get("autoUpdate").and_then(Value::as_bool),
                declared_in: Vec::new(),
                known: true,
                installed: 0,
            }
        })
        .collect();
    for src in &sources {
        let declared = src
            .map
            .as_ref()
            .and_then(|m| m.get("extraKnownMarketplaces"))
            .and_then(Value::as_object);
        for (name, decl) in declared.into_iter().flatten() {
            match marketplaces.iter_mut().find(|m| &m.name == name) {
                Some(m) => m.declared_in.push(src.scope),
                None => {
                    let (source_type, source) = source_of(decl.get("source"));
                    marketplaces.push(Marketplace {
                        name: name.clone(),
                        source_type,
                        source,
                        install_location: None,
                        last_updated: None,
                        auto_update: decl.get("autoUpdate").and_then(Value::as_bool),
                        declared_in: vec![src.scope],
                        known: false,
                        installed: 0,
                    });
                }
            }
        }
    }
    for m in &mut marketplaces {
        m.installed = plugins
            .iter()
            .filter(|p| p.marketplace.as_deref() == Some(m.name.as_str()))
            .count();
    }

    PluginsReport {
        plugins,
        missing,
        marketplaces,
        installed_file: lossy(&installed_file),
        settings: SettingsFiles {
            user: lossy(&user_settings),
            project: project_settings.as_deref().map(lossy),
            local: local_settings.as_deref().map(lossy),
            managed: lossy(managed),
        },
        notes,
    }
}

/// `plugins_list({ project? })`: `project` is the active project's root; its
/// settings files are read through the files allowlist.
#[tauri::command]
pub async fn plugins_list(project: Option<String>) -> Result<PluginsReport, String> {
    blocking(move || {
        let root = match project.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) => {
                let probe = Path::new(p).join(".claude").join("settings.json");
                allowed(&probe.to_string_lossy(), Access::Read)?;
                Some(PathBuf::from(p))
            }
            None => None,
        };
        Ok(list_at(
            &home_dir()?,
            root.as_deref(),
            Path::new(MANAGED_SETTINGS),
        ))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn md(name: &str, desc: &str) -> String {
        format!("---\nname: {name}\ndescription: \"{desc}\"\n---\n\nBody\n")
    }

    /// A fake home: a full plugin (manifest + every default folder), a plugin
    /// whose manifest replaces folders and declares inline servers, one with a
    /// malformed manifest, one with no manifest but a marketplace entry, and
    /// one installed outside ~/.claude/plugins.
    fn home() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_path_buf();
        let plugins = home.join(".claude/plugins");
        let cache = plugins.join("cache/mk");

        // full@mk: everything in its default place.
        let full = cache.join("full/1.0.0");
        write(
            &full.join(".claude-plugin/plugin.json"),
            r#"{ "name": "full", "displayName": "Full Kit", "version": "1.0.0", "description": "Has it all",
                 "author": { "name": "Ada" }, "homepage": "https://example.com", "license": "MIT" }"#,
        );
        write(
            &full.join("skills/deploy/SKILL.md"),
            &md("deploy", "Deploy things"),
        );
        write(&full.join("skills/notes.txt"), "not a skill");
        write(
            &full.join("commands/status.md"),
            "---\ndescription: Show status\n---\n",
        );
        write(&full.join("commands/readme.txt"), "ignored");
        write(&full.join("agents/reviewer.md"), &md("reviewer", "Reviews"));
        write(&full.join("agents/team/lead.md"), "no frontmatter");
        write(
            &full.join("hooks/hooks.json"),
            r#"{ "hooks": { "SessionStart": [], "PostToolUse": [{ "matcher": "Edit", "hooks": [] }] } }"#,
        );
        write(
            &full.join(".mcp.json"),
            r#"{ "mcpServers": { "api": { "command": "x" } } }"#,
        );
        write(
            &full.join(".lsp.json"),
            r#"{ "go": { "command": "gopls", "extensionToLanguage": { ".go": "go" } } }"#,
        );
        write(
            &full.join("output-styles/terse.md"),
            &md("Terse", "Short answers"),
        );
        write(&full.join("workflows/audit.js"), "export default {}");
        write(&full.join("themes/dark.json"), "{}");
        write(
            &full.join("monitors/monitors.json"),
            r#"[{ "name": "deploy-status", "command": "x", "description": "d" }]"#,
        );
        write(&full.join("bin/tool"), "#!/bin/sh");

        // custom@mk: manifest replaces commands/agents and declares inline servers.
        let custom = cache.join("custom/abcdef1234567890");
        write(
            &custom.join(".claude-plugin/plugin.json"),
            r#"{ "name": "custom-ns",
                 "skills": ["./extra/"],
                 "commands": { "about": { "content": "Explain", "description": "About it" },
                               "run": { "source": "./cmds/run.md" } },
                 "agents": ["./ag/one.md", "../escape.md", "./ag/missing.md"],
                 "hooks": ["./config/hooks.json", { "PreToolUse": [] }],
                 "mcpServers": [{ "inline-srv": { "command": "y" } }, "./server.mcpb"],
                 "lspServers": { "rust": { "command": "ra", "extensionToLanguage": { ".rs": "rust" } } },
                 "experimental": { "monitors": [{ "name": "watch", "command": "w", "description": "d" }] } }"#,
        );
        write(
            &custom.join("extra/SKILL.md"),
            &md("extra-skill", "One folder skill"),
        );
        write(
            &custom.join("cmds/run.md"),
            "---\ndescription: Run it\n---\n",
        );
        write(
            &custom.join("commands/ignored.md"),
            "ignored, manifest replaces commands/",
        );
        write(&custom.join("ag/one.md"), &md("one", "First"));
        write(
            &custom.join("config/hooks.json"),
            r#"{ "hooks": { "Stop": [] } }"#,
        );
        write(&custom.join("server.mcpb"), "zip");
        write(
            &custom.join("skills/base/SKILL.md"),
            &md("base", "Still scanned: skills adds"),
        );

        // broken@mk: plugin.json is not JSON, still listed from its layout.
        let broken = cache.join("broken/0.1.0");
        write(&broken.join(".claude-plugin/plugin.json"), "{ nope");
        write(&broken.join("commands/fix.md"), "# fix");

        // lsp@mk: no plugin.json, the marketplace entry is the manifest.
        let lsp = cache.join("lsp/1.0.0");
        write(&lsp.join("README.md"), "readme");

        // Marketplace clone with entries for lsp and full.
        let mk = plugins.join("marketplaces/mk");
        write(
            &mk.join(".claude-plugin/marketplace.json"),
            r#"{ "name": "mk", "plugins": [
                 { "name": "lsp", "description": "Rust LSP", "author": { "name": "Anthropic" }, "strict": false,
                   "lspServers": { "rust-analyzer": { "command": "rust-analyzer", "extensionToLanguage": { ".rs": "rust" } } } },
                 { "name": "full", "displayName": "Full (entry)", "defaultEnabled": false } ] }"#,
        );
        write(
            &plugins.join("known_marketplaces.json"),
            &format!(
                r#"{{ "mk": {{ "source": {{ "source": "github", "repo": "me/mk" }}, "installLocation": "{}",
                     "lastUpdated": "2026-12-01T00:00:00Z", "autoUpdate": true }},
                   "local-mk": {{ "source": {{ "source": "directory", "path": "/src/local-mk" }}, "installLocation": "/src/local-mk" }} }}"#,
                mk.display()
            ),
        );

        let outside = home.join("elsewhere/plugin");
        write(
            &outside.join(".claude-plugin/plugin.json"),
            r#"{ "name": "outside" }"#,
        );

        let installed = format!(
            r#"{{ "version": 2, "plugins": {{
  "full@mk": [ {{ "scope": "user", "installPath": "{}", "version": "1.0.0" }} ],
  "custom@mk": [ {{ "scope": "project", "projectPath": "/proj/other", "installPath": "{}", "version": "abcdef1234567890" }} ],
  "broken@mk": [ {{ "scope": "user", "installPath": "{}", "version": "0.1.0" }} ],
  "lsp@mk": [ {{ "scope": "user", "installPath": "{}", "version": "1.0.0" }} ],
  "outside@local-mk": [ {{ "scope": "user", "installPath": "{}" }} ]
}} }}"#,
            full.display(),
            custom.display(),
            broken.display(),
            lsp.display(),
            outside.display()
        );
        write(&plugins.join("installed_plugins.json"), &installed);
        write(
            &home.join(".claude/settings.json"),
            r#"{ "theme": "dark", "enabledPlugins": { "full@mk": true, "broken@mk": false, "ghost@mk": true, "me@inline": true },
                 "extraKnownMarketplaces": { "mk": { "source": { "source": "github", "repo": "me/mk" } },
                                             "declared": { "source": { "source": "git", "url": "https://git.example/d.git" } } } }"#,
        );
        (tmp, home)
    }

    fn find<'a>(r: &'a PluginsReport, id: &str) -> &'a Plugin {
        r.plugins.iter().find(|p| p.id == id).unwrap()
    }

    fn names(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.name.as_str()).collect()
    }

    #[test]
    fn lists_every_install_with_its_contents() {
        let (_t, home) = home();
        let r = list_at(&home, None, &home.join("no-managed.json"));
        assert_eq!(
            r.plugins.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            [
                "full@mk",
                "custom@mk",
                "broken@mk",
                "lsp@mk",
                "outside@local-mk"
            ]
        );
        let full = find(&r, "full@mk");
        assert_eq!(full.name, "full");
        assert_eq!(full.marketplace.as_deref(), Some("mk"));
        assert_eq!(full.manifest_source, ManifestSource::Plugin);
        assert_eq!(full.display_name.as_deref(), Some("Full (entry)"));
        assert_eq!(full.description.as_deref(), Some("Has it all"));
        assert_eq!(full.author.as_deref(), Some("Ada"));
        assert_eq!(full.license.as_deref(), Some("MIT"));
        let c = &full.contents;
        assert_eq!(names(&c.skills), ["deploy"]);
        assert_eq!(c.skills[0].description.as_deref(), Some("Deploy things"));
        assert_eq!(names(&c.commands), ["status"]);
        assert_eq!(c.commands[0].description.as_deref(), Some("Show status"));
        assert_eq!(names(&c.agents), ["reviewer", "team/lead"]);
        assert_eq!(c.hooks, ["SessionStart", "PostToolUse"]);
        assert_eq!(c.mcp_servers, ["api"]);
        assert_eq!(c.lsp_servers, ["go"]);
        assert_eq!(names(&c.output_styles), ["Terse"]);
        assert_eq!(names(&c.workflows), ["audit"]);
        assert_eq!(names(&c.themes), ["dark"]);
        assert_eq!(c.monitors, ["deploy-status"]);
        assert_eq!(c.bin, ["tool"]);
        assert!(full.notes.is_empty(), "{:?}", full.notes);
    }

    #[test]
    fn manifest_keys_replace_add_and_merge() {
        let (_t, home) = home();
        let r = list_at(&home, None, &home.join("none"));
        let p = find(&r, "custom@mk");
        assert_eq!(p.namespace, "custom-ns");
        let c = &p.contents;
        // skills adds to skills/; commands and agents replace their folders.
        assert_eq!(names(&c.skills), ["base", "extra-skill"]);
        assert_eq!(names(&c.commands), ["about", "run"]);
        assert_eq!(c.commands[0].path, None);
        assert_eq!(c.commands[0].description.as_deref(), Some("About it"));
        assert_eq!(c.commands[1].description.as_deref(), Some("Run it"));
        assert_eq!(names(&c.agents), ["one"]);
        assert_eq!(c.hooks, ["Stop", "PreToolUse"]);
        assert_eq!(c.mcp_servers, ["inline-srv", "server (bundle)"]);
        assert_eq!(c.lsp_servers, ["rust"]);
        assert_eq!(c.monitors, ["watch"]);
        assert!(
            p.notes
                .contains(&"agents path escapes plugin directory: ../escape.md".to_string()),
            "{:?}",
            p.notes
        );
        assert!(
            p.notes
                .contains(&"agents path not found: ./ag/missing.md".to_string())
        );
        assert!(
            p.notes
                .iter()
                .any(|n| n.starts_with("Default commands/ folder is ignored"))
        );
        assert_eq!(p.scope.as_deref(), Some("project"));
        assert_eq!(p.project_path.as_deref(), Some("/proj/other"));
    }

    #[test]
    fn tolerates_malformed_and_missing_manifests() {
        let (_t, home) = home();
        let r = list_at(&home, None, &home.join("none"));
        let broken = find(&r, "broken@mk");
        assert_eq!(broken.manifest_source, ManifestSource::None);
        assert!(
            broken
                .notes
                .iter()
                .any(|n| n.starts_with("plugin.json is not valid JSON")),
            "{:?}",
            broken.notes
        );
        assert_eq!(names(&broken.contents.commands), ["fix"]);

        let lsp = find(&r, "lsp@mk");
        assert_eq!(lsp.manifest_source, ManifestSource::Marketplace);
        assert_eq!(lsp.description.as_deref(), Some("Rust LSP"));
        assert_eq!(lsp.author.as_deref(), Some("Anthropic"));
        assert_eq!(lsp.contents.lsp_servers, ["rust-analyzer"]);

        let outside = find(&r, "outside@local-mk");
        assert_eq!(outside.manifest_source, ManifestSource::None);
        assert!(outside.notes[0].contains("outside ~/.claude/plugins"));
        assert_eq!(outside.contents, Contents::default());
    }

    #[test]
    fn enabled_state_follows_precedence() {
        let (_t, home) = home();
        let proj = home.join("proj");
        write(
            &proj.join(".claude/settings.json"),
            r#"{ "enabledPlugins": { "lsp@mk": false, "full@mk": false } }"#,
        );
        write(
            &proj.join(".claude/settings.local.json"),
            r#"{ "enabledPlugins": { "full@mk": true } }"#,
        );
        let managed = home.join("managed.json");
        write(&managed, r#"{ "enabledPlugins": { "broken@mk": true } }"#);
        let r = list_at(&home, Some(&proj), &managed);

        let full = find(&r, "full@mk");
        assert_eq!(
            full.states,
            EnabledStates {
                user: Some(true),
                project: Some(false),
                local: Some(true),
                managed: None
            }
        );
        assert_eq!(
            (full.enabled, full.enabled_by),
            (true, Some(SettingScope::Local))
        );
        assert!(
            !full.default_enabled,
            "the marketplace entry's defaultEnabled wins"
        );

        let lsp = find(&r, "lsp@mk");
        assert_eq!(
            (lsp.enabled, lsp.enabled_by),
            (false, Some(SettingScope::Project))
        );
        let broken = find(&r, "broken@mk");
        assert_eq!(
            (broken.enabled, broken.enabled_by),
            (true, Some(SettingScope::Managed))
        );
        // Nothing sets it: the default (true) applies.
        let custom = find(&r, "custom@mk");
        assert_eq!((custom.enabled, custom.enabled_by), (true, None));
        assert_eq!(
            r.settings.local.as_deref(),
            Some(lossy(&proj.join(".claude/settings.local.json")).as_str())
        );
    }

    #[test]
    fn missing_ids_and_marketplaces() {
        let (_t, home) = home();
        let r = list_at(&home, None, &home.join("none"));
        assert_eq!(
            r.missing.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["ghost@mk"]
        );

        let mk = r.marketplaces.iter().find(|m| m.name == "mk").unwrap();
        assert_eq!(mk.source_type.as_deref(), Some("github"));
        assert_eq!(mk.source.as_deref(), Some("me/mk"));
        assert_eq!(mk.auto_update, Some(true));
        assert_eq!(mk.declared_in, [SettingScope::User]);
        assert_eq!(mk.installed, 4);
        let local = r
            .marketplaces
            .iter()
            .find(|m| m.name == "local-mk")
            .unwrap();
        assert_eq!(
            (local.source_type.as_deref(), local.source.as_deref()),
            (Some("directory"), Some("/src/local-mk"))
        );
        assert_eq!(local.installed, 1);
        let declared = r
            .marketplaces
            .iter()
            .find(|m| m.name == "declared")
            .unwrap();
        assert!(!declared.known);
        assert_eq!(
            declared.source.as_deref(),
            Some("https://git.example/d.git")
        );
    }

    #[test]
    fn primary_install_prefers_this_project() {
        let (_t, home) = home();
        let plugins = home.join(".claude/plugins");
        let a = plugins.join("cache/mk/dup/1");
        let b = plugins.join("cache/mk/dup/2");
        write(&a.join("commands/a.md"), "a");
        write(&b.join("commands/b.md"), "b");
        write(
            &plugins.join("installed_plugins.json"),
            &format!(
                r#"{{ "version": 2, "plugins": {{ "dup@mk": [
                  {{ "scope": "user", "installPath": "{}", "version": "1" }},
                  {{ "scope": "local", "projectPath": "/work/app", "installPath": "{}", "version": "2" }} ] }} }}"#,
                a.display(),
                b.display()
            ),
        );
        let r = list_at(&home, None, &home.join("none"));
        assert_eq!(names(&r.plugins[0].contents.commands), ["a"]);
        assert_eq!(r.plugins[0].installs.len(), 2);
        let r = list_at(&home, Some(Path::new("/work/app")), &home.join("none"));
        assert_eq!(names(&r.plugins[0].contents.commands), ["b"]);
        assert_eq!(r.plugins[0].version.as_deref(), Some("2"));
    }

    #[test]
    fn unreadable_files_are_notes_not_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        write(
            &home.join(".claude/plugins/installed_plugins.json"),
            "[1, 2",
        );
        write(&home.join(".claude/settings.json"), "{ bad");
        let r = list_at(home, None, &home.join("none"));
        assert!(r.plugins.is_empty());
        assert_eq!(r.notes.len(), 2, "{:?}", r.notes);
        // No plugins dir at all.
        let empty = tempfile::tempdir().unwrap();
        let r = list_at(empty.path(), None, &empty.path().join("none"));
        assert!(r.plugins.is_empty() && r.marketplaces.is_empty() && r.notes.is_empty());
    }

    #[test]
    fn local_marketplace_plugin_notes_in_place_loading() {
        let (_t, home) = home();
        let plugins = home.join(".claude/plugins");
        let src = home.join("src/dev-mk");
        write(
            &src.join(".claude-plugin/marketplace.json"),
            r#"{ "name": "dev-mk", "plugins": [ { "name": "dev", "source": "./plugin" } ] }"#,
        );
        let cached = plugins.join("cache/dev-mk/dev/0.1.0");
        write(
            &cached.join(".claude-plugin/plugin.json"),
            r#"{ "name": "dev" }"#,
        );
        write(
            &plugins.join("known_marketplaces.json"),
            &format!(
                r#"{{ "dev-mk": {{ "source": {{ "source": "directory", "path": "{0}" }}, "installLocation": "{0}" }} }}"#,
                src.display()
            ),
        );
        write(
            &plugins.join("installed_plugins.json"),
            &format!(
                r#"{{ "version": 2, "plugins": {{ "dev@dev-mk": [ {{ "scope": "user", "installPath": "{}" }} ] }} }}"#,
                cached.display()
            ),
        );
        let r = list_at(&home, None, &home.join("none"));
        let note = &r.plugins[0].notes[0];
        assert!(
            note.contains(&format!("in place from {}", src.join("plugin").display())),
            "{note}"
        );
    }

    #[test]
    fn frontmatter_forms() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a.md");
        write(
            &p,
            "---\nname: 'quoted'\ndescription: >\n  folded line one\n  and two\nmodel: x\n---\nbody",
        );
        assert_eq!(
            frontmatter(&p),
            (
                Some("quoted".into()),
                Some("folded line one and two".into())
            )
        );
        write(&p, "no frontmatter\nname: x");
        assert_eq!(frontmatter(&p), (None, None));
    }

    #[test]
    fn symlink_out_of_the_plugin_is_refused() {
        let (_t, home) = home();
        let full = home.join(".claude/plugins/cache/mk/full/1.0.0");
        let secret = home.join("secret");
        write(&secret.join("SKILL.md"), &md("leak", "outside"));
        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret, full.join("skills/leak")).unwrap();
        let r = list_at(&home, None, &home.join("none"));
        assert_eq!(names(&find(&r, "full@mk").contents.skills), ["deploy"]);
    }
}
