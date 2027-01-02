//! `kansei canvas-mcp`: the MCP server that gives Claude the canvas tools.
//!
//! JSON-RPC 2.0 over stdio, one message per line, handled in order. stdout
//! carries protocol messages only; anything else goes to stderr. Claude Code
//! starts the server with the session (`--mcp-config`) and ends it by closing
//! stdin, so a bad message is answered and never ends the process.
//!
//! A mistake in a tool's arguments is a tool result with `isError`, which the
//! model reads and can correct; protocol errors are for messages that are not
//! valid requests.

use std::fs;
use std::io::{self, BufRead, BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde::de::{Deserialize, Deserializer, IgnoredAny, SeqAccess, Visitor};
use serde_json::{Map, Value, json};

use super::media;
use super::store::{self, Added, Input, Kind, NewCard, Source};

/// Protocol versions this server speaks, newest first.
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// Names no card kind: the tool list says which ones this build has.
const INSTRUCTIONS: &str = "The user has a canvas pane next to this terminal. Use these tools to \
    show what a terminal cannot draw. Prefer a card over describing a picture in words.";
const NO_CANVAS: &str = "This session is not running inside a Kansei tab, so there is no canvas";
/// The longest message taken: a page of 4 MiB, escaped as JSON, fits.
const MAX_LINE: u64 = 8 * 1024 * 1024;
/// The most messages in one batch.
const MAX_BATCH: usize = 64;
/// The longest string taken as a message's id, which is sent back.
const MAX_ID: usize = 256;
/// Says nothing about the file, not even whether it exists.
const OUTSIDE: &str = "This tool only shows files inside the session's folder or the temp folder. \
    For any other file, ask the user to run: kansei show <path>";
/// A project has more text in it than what it is meant to show, such as `.env`.
const NOT_A_DOCUMENT: &str = "The document tool only shows .md, .markdown and .txt files, and none \
    that is hidden or in a hidden folder (a name that starts with a dot), after links are \
    followed. For any other file, ask the user to run: kansei show --kind document <path>";

/// The same for a page, which may run scripts on what it has in it.
const NOT_A_PAGE: &str = "The page tool only shows .html and .htm files, and none that is hidden or \
    in a hidden folder (a name that starts with a dot), after links are followed. For any other \
    file, ask the user to run: kansei show --kind page <path>";

/// The same rule for audio and video.
const NOT_MEDIA: &str = "The media tool only plays .mp3, .wav, .ogg, .oga, .opus, .flac, .m4a, .aac, \
    .mp4, .m4v, .webm, .mkv and .mov files, and none that is hidden or in a hidden folder (a name \
    that starts with a dot), after links are followed. For any other file, ask the user to run: \
    kansei show <path>";

const PARSE_ERROR: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

/// The tool of a card kind: its description, its arguments without `title`,
/// which every tool has, and the required ones. Written for the model that
/// reads them.
fn tool(kind: Kind) -> (&'static str, Value, &'static [&'static str]) {
    match kind {
        Kind::Image => (
            "Show an image file in the canvas pane next to the terminal: a screenshot, a diagram, \
             a rendered plot, a design. The file is copied, so it may be changed or deleted \
             afterwards. Limits: 32 MiB and 64 megapixels. The user can see and copy the image; \
             nothing comes back to you.",
            json!({
                "path": {
                    "type": "string",
                    "description": "Absolute path of a PNG, JPEG, GIF, WebP, AVIF or SVG file; it has to be inside the session's folder or the temp folder",
                },
            }),
            &["path"],
        ),
        Kind::Chart => (
            "Draw a chart in the canvas pane next to the terminal from data you provide: line, \
             area, bar, scatter or pie. Use it to show numbers that compare or change over time; \
             the app draws it in the user's theme. Limits: 1 to 12 series of at most 5000 points \
             each, and 2 MiB in all. A pie takes exactly one series, with a slice name and a value \
             of 0 or more in each point; with more than 8 slices the smallest are summed as Other. \
             The user can see the chart and copy it as an image or as data; nothing comes back to \
             you.",
            json!({
                "type": {
                    "type": "string",
                    "enum": ["line", "area", "bar", "scatter", "pie"],
                },
                "x": {
                    "type": "object",
                    "description": "The x axis. type is worked out from the data when left out; number \
                        needs a number as every x, time an ISO 8601 date or date-time",
                    "properties": {
                        "label": { "type": "string" },
                        "type": { "type": "string", "enum": ["category", "number", "time"] },
                    },
                    "additionalProperties": false,
                },
                "y": {
                    "type": "object",
                    "description": "The y axis. unit is put after each value; min has to be less than \
                        max",
                    "properties": {
                        "label": { "type": "string" },
                        "unit": { "type": "string" },
                        "min": { "type": "number" },
                        "max": { "type": "number" },
                    },
                    "additionalProperties": false,
                },
                "series": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 12,
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string" },
                            "data": {
                                "type": "array",
                                "maxItems": 5000,
                                "description": "Points as [x, y]. x is a number, a category \
                                    name or an ISO 8601 date or date-time; y is a number, or null \
                                    for a gap (not in a pie)",
                                "items": {
                                    "type": "array",
                                    "minItems": 2,
                                    "maxItems": 2,
                                    "items": { "type": ["string", "number", "null"] },
                                },
                            },
                        },
                        "required": ["name", "data"],
                        "additionalProperties": false,
                    },
                },
                "stacked": {
                    "type": "boolean",
                    "description": "Stack the series (area and bar only)",
                },
                "horizontal": {
                    "type": "boolean",
                    "description": "Draw the bars sideways (bar only)",
                },
            }),
            &["type", "series"],
        ),
        Kind::Document => (
            "Show a markdown document in the canvas pane next to the terminal: a report, a plan, \
             a comparison, anything that reads better with headings and tables than as terminal \
             text. GitHub flavoured markdown, with tables and task lists. Images are not shown and \
             raw HTML is shown as text. Give either markdown or path, not both. Limit: 2 MiB. The \
             user can see the document and copy its text; nothing comes back to you.",
            json!({
                "markdown": { "type": "string", "description": "The markdown text" },
                "path": {
                    "type": "string",
                    "description": "Absolute path of a .md, .markdown or .txt file, instead of markdown; it has to be inside the session's folder or the temp folder and not in a hidden folder",
                },
            }),
            &[],
        ),
        Kind::Page => (
            "Show an HTML page: an interactive demo, a layout mock-up, a visual explanation. Use \
             chart, document or image instead when one of those fits. A card appears in the canvas \
             pane next to the terminal, and the page opens in a window of its own when the user \
             presses \"Open page\", not before. Scripts run, but the page has no network at all, no \
             name lookup, no storage and no sound, so everything must be inline: styles and scripts \
             in the page, images and fonts as data: URLs; no CDN scripts, no web fonts, no fetch. \
             Links, forms, pop-ups, dialogs and clipboard access from script do not work. Give \
             either html or path, not both. Limit: 4 MiB. The user can use the page and copy its \
             source; nothing comes back to you.",
            json!({
                "html": { "type": "string", "description": "The complete HTML document" },
                "path": {
                    "type": "string",
                    "description": "Absolute path of a self-contained .html or .htm file, instead of html; it has to be inside the session's folder or the temp folder and not in a hidden folder",
                },
            }),
            &[],
        ),
        Kind::Media => (
            "Show a player for an audio or video file in the canvas pane next to the terminal: a \
             recording, a rendered clip, generated speech. Nothing plays until the user presses \
             Play. The file is not copied, so it has to stay where it is: when it is moved or \
             deleted the card stops working. Types: mp3, wav, ogg, oga, opus, flac, m4a, aac, \
             mp4, m4v, webm, mkv, mov; which of them play depends on the codecs on the user's \
             system. The user can copy the file's path; nothing comes back to you.",
            json!({
                "path": {
                    "type": "string",
                    "description": "Absolute path of an audio or video file inside the session's \
                        folder or the temp folder, not hidden and not in a hidden folder",
                },
            }),
            &["path"],
        ),
    }
}

/// The argument schema. "Exactly one of" is said in the description and
/// checked in [`new_card`]: the Claude API takes no `oneOf` at the top level.
fn input_schema(kind: Kind) -> Value {
    let (_, mut properties, required) = tool(kind);
    properties["title"] = json!({
        "type": "string",
        "description": "Short title shown above the card, at most 200 characters",
    });
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn tools() -> Vec<Value> {
    store::supported_kinds()
        .map(|kind| {
            json!({
                "name": kind.as_str(),
                "description": tool(kind).0,
                "inputSchema": input_schema(kind),
            })
        })
        .collect()
}

/// A string argument; null counts as left out.
fn text_arg(args: &mut Map<String, Value>, name: &str) -> Result<Option<String>, String> {
    match args.remove(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("{name} must be a string")),
    }
}

/// Canonical dirs the tools may read from: where the session runs and the temp
/// dir. Claude Code asks for nothing before a call (the tools are allowed in
/// settings.json) and its own Read rules do not cover what a server opens.
fn roots(session: Option<PathBuf>, temp: &Path) -> Vec<PathBuf> {
    [session, temp.canonicalize().ok()]
        .into_iter()
        .flatten()
        // Everything is inside that one.
        .filter(|dir| dir != Path::new("/"))
        .collect()
}

/// The canonical dir the session runs in: the server's working dir. An AppImage
/// changes that to a dir of its mount (`$APPDIR`) before it starts the program,
/// and keeps the one it was started in as `$OWD`.
fn session_dir(
    cwd: Option<PathBuf>,
    appdir: Option<PathBuf>,
    owd: Option<PathBuf>,
) -> Option<PathBuf> {
    let cwd = cwd?.canonicalize().ok()?;
    match appdir.and_then(|dir| dir.canonicalize().ok()) {
        Some(mount) if cwd.starts_with(&mount) => owd
            .filter(|dir| dir.is_absolute())?
            .canonicalize()
            .ok()
            .filter(|dir| !dir.starts_with(&mount)),
        _ => Some(cwd),
    }
}

/// The file a `path` argument names. The one place for what a tool may read:
/// only what is inside one of `roots` with every link resolved.
fn file_input(path: String, roots: &[PathBuf]) -> Result<Input, String> {
    let given = Path::new(&path);
    // The server's own directory is not one the model knows.
    if !given.is_absolute() {
        return Err(format!("path must be an absolute path, not {path:?}"));
    }
    let inside = |p: &Path| roots.iter().any(|root| p.starts_with(root));
    match given.canonicalize() {
        Ok(real) if inside(&real) => Ok(Input::File(real)),
        // A missing file inside a root may be called missing. A link that
        // leads nowhere is not missing: where it points may be outside.
        Err(e)
            if e.kind() == io::ErrorKind::NotFound
                && given.file_name().is_some()
                && fs::symlink_metadata(given).is_err()
                && given
                    .parent()
                    .and_then(|dir| dir.canonicalize().ok())
                    .is_some_and(|dir| inside(&dir)) =>
        {
            Err(format!("could not read {path}: {e}"))
        }
        _ => Err(OUTSIDE.into()),
    }
}

/// The file the `path` of a document, a page or a media card names, by a
/// stricter rule: a tool shows what was made to be looked at, not whatever lies
/// in a project. `names` are the endings it may have, `refusal` is the answer for
/// any other file. It looks at the resolved path, so a link with a good name does not help. What is above the root is not
/// asked: a session may well run inside a hidden folder.
fn named_input(
    path: String,
    roots: &[PathBuf],
    names: &[&str],
    refusal: &str,
) -> Result<Input, String> {
    let input = file_input(path, roots)?;
    let allowed = |real: &Path| {
        let named = real
            .extension()
            .is_some_and(|ext| names.iter().any(|e| ext.eq_ignore_ascii_case(e)));
        named
            && roots
                .iter()
                .filter_map(|root| real.strip_prefix(root).ok())
                .any(|below| !super::has_hidden_part(below))
    };
    match &input {
        Input::File(real) if allowed(real) => Ok(input),
        _ => Err(refusal.into()),
    }
}

/// Turn the arguments of a tool call into a card for the store, which checks
/// the content.
fn new_card(
    kind: Kind,
    mut args: Map<String, Value>,
    roots: &[PathBuf],
) -> Result<NewCard, String> {
    let schema = input_schema(kind);
    if let Some(name) = args.keys().find(|k| schema["properties"].get(k).is_none()) {
        return Err(format!("unknown argument {name:?}"));
    }
    let title = text_arg(&mut args, "title")?;
    let mut one_of = |inline: &str, names: &[&str], refusal: &str| {
        let text = text_arg(&mut args, inline)?;
        match (text, text_arg(&mut args, "path")?) {
            (Some(text), None) => Ok(Input::Inline(Box::new(Cursor::new(text)))),
            (None, Some(path)) => named_input(path, roots, names, refusal),
            (Some(_), Some(_)) => Err(format!("give either {inline} or path, not both")),
            (None, None) => Err(format!("{inline} or path is missing")),
        }
    };
    let input = match kind {
        Kind::Image => file_input(
            text_arg(&mut args, "path")?.ok_or("path is missing")?,
            roots,
        )?,
        Kind::Media => named_input(
            text_arg(&mut args, "path")?.ok_or("path is missing")?,
            roots,
            &media::extensions(),
            NOT_MEDIA,
        )?,
        Kind::Document => one_of("markdown", &["md", "markdown", "txt"], NOT_A_DOCUMENT)?,
        Kind::Page => one_of("html", &["html", "htm"], NOT_A_PAGE)?,
        Kind::Chart => Input::Inline(Box::new(Cursor::new(Value::Object(args).to_string()))),
    };
    Ok(NewCard {
        kind,
        title,
        source: Source::Mcp,
        input,
    })
}

// ---------------------------------------------------------------------------
// Protocol
// ---------------------------------------------------------------------------

/// A JSON-RPC error: code and message.
type RpcError = (i32, String);

fn error_reply(id: Value, (code, message): RpcError) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// The answer to something that is not a request, so has no id to answer to.
fn invalid(why: &str) -> Option<Value> {
    let why = format!("not a valid request: {why}");
    Some(error_reply(Value::Null, (INVALID_REQUEST, why)))
}

/// A number or a short string. JSON-RPC also allows null, MCP does not.
fn valid_id(id: &Value) -> bool {
    match id {
        Value::String(s) => s.len() <= MAX_ID,
        id => id.is_number(),
    }
}

/// The messages of a batch, or None when there are more than [`MAX_BATCH`]:
/// those over it are skipped and not built.
struct Batch(Option<Vec<Value>>);

impl<'de> Deserialize<'de> for Batch {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Messages;
        impl<'de> Visitor<'de> for Messages {
            type Value = Batch;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a batch of messages")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Batch, A::Error> {
                let mut messages = Vec::new();
                while messages.len() < MAX_BATCH {
                    match seq.next_element()? {
                        Some(m) => messages.push(m),
                        None => return Ok(Batch(Some(messages))),
                    }
                }
                let mut over = false;
                while seq.next_element::<IgnoredAny>()?.is_some() {
                    over = true;
                }
                Ok(Batch((!over).then_some(messages)))
            }
        }
        d.deserialize_seq(Messages)
    }
}

struct Server {
    /// The canvas dir, or None outside a Kansei tab.
    canvas: Option<PathBuf>,
    /// See [`roots`].
    roots: Vec<PathBuf>,
    /// The longest line taken, [`MAX_LINE`] outside the tests.
    max_line: u64,
}

impl Server {
    /// Handle one line; None when it needs no answer.
    fn line(&self, line: &[u8]) -> Option<Value> {
        let bad_json = |e: serde_json::Error| {
            Some(error_reply(
                Value::Null,
                (PARSE_ERROR, format!("not valid JSON: {e}")),
            ))
        };
        if !line.trim_ascii_start().starts_with(b"[") {
            return serde_json::from_slice(line).map_or_else(bad_json, |msg| self.message(msg));
        }
        // 2025-03-26 has batches, the other versions do not send them.
        let batch = match serde_json::from_slice(line) {
            Ok(Batch(Some(batch))) if batch.is_empty() => return invalid("an empty batch"),
            Ok(Batch(Some(batch))) => batch,
            Ok(Batch(None)) => {
                return invalid(&format!("a batch may hold at most {MAX_BATCH} messages"));
            }
            Err(e) => return bad_json(e),
        };
        let replies: Vec<Value> = batch.into_iter().filter_map(|m| self.message(m)).collect();
        (!replies.is_empty()).then_some(Value::Array(replies))
    }

    fn message(&self, msg: Value) -> Option<Value> {
        let Value::Object(mut msg) = msg else {
            return invalid("not an object");
        };
        let id = msg.remove("id");
        let method = match msg.remove("method") {
            Some(Value::String(m)) => m,
            // A response; this server asks nothing, so there is no one to tell.
            None if msg.contains_key("result") || msg.contains_key("error") => return None,
            _ => return invalid("no method"),
        };
        // Without an id it is a notification: nothing here acts on one.
        let id = id?;
        if !valid_id(&id) {
            return invalid(&format!(
                "the id must be a number or a string of at most {MAX_ID} bytes"
            ));
        }
        let params = match msg.remove("params") {
            None => Ok(Map::new()),
            Some(Value::Object(p)) => Ok(p),
            Some(_) => Err((INVALID_PARAMS, "params must be an object".to_owned())),
        };
        Some(match params.and_then(|p| self.request(&method, p)) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(e) => error_reply(id, e),
        })
    }

    fn request(&self, method: &str, params: Map<String, Value>) -> Result<Value, RpcError> {
        match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str);
                let version = VERSIONS
                    .into_iter()
                    .find(|v| Some(*v) == asked)
                    .unwrap_or(VERSIONS[0]);
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "kansei-canvas",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": INSTRUCTIONS,
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools() })),
            "tools/call" => self.call(params),
            _ => Err((METHOD_NOT_FOUND, format!("unknown method {method:?}"))),
        }
    }

    fn call(&self, mut params: Map<String, Value>) -> Result<Value, RpcError> {
        let Some(Value::String(name)) = params.remove("name") else {
            return Err((INVALID_PARAMS, "name must be a string".into()));
        };
        let kind = store::supported_kinds()
            .find(|k| k.as_str() == name)
            .ok_or_else(|| (INVALID_PARAMS, format!("unknown tool {name:?}")))?;
        let args = match params.remove("arguments") {
            None => Map::new(),
            Some(Value::Object(args)) => args,
            Some(_) => return Err((INVALID_PARAMS, "arguments must be an object".into())),
        };
        let shown = self
            .canvas
            .as_deref()
            .ok_or_else(|| NO_CANVAS.to_owned())
            .and_then(|canvas| store::add_once(canvas, new_card(kind, args, &self.roots)?));
        let content = |text: String| json!([{ "type": "text", "text": text }]);
        Ok(match shown {
            Ok(Added::New(card)) => json!({
                "content": content(format!("Shown in the canvas (card {}).", card.id)),
            }),
            Ok(Added::Already(id)) => json!({
                "content": content(format!("Already in the canvas (card {id}).")),
            }),
            Err(why) => json!({ "content": content(why), "isError": true }),
        })
    }

    /// Answer messages until the input ends.
    fn serve(&self, mut input: impl BufRead, mut out: impl Write) -> io::Result<()> {
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = (&mut input)
                .take(self.max_line + 1)
                .read_until(b'\n', &mut line)?;
            if n == 0 {
                return Ok(());
            }
            let reply = if n as u64 > self.max_line && !line.ends_with(b"\n") {
                too_long(&line, &mut input)?
            } else if line.trim_ascii().is_empty() {
                None
            } else {
                self.line(&line)
            };
            if let Some(reply) = reply {
                // Compact JSON has no line breaks.
                writeln!(out, "{reply}")?;
                out.flush()?;
            }
        }
    }
}

/// The rest of the current line, without buffering it.
struct RestOfLine<'a, R> {
    input: &'a mut R,
    done: bool,
}

impl<R: BufRead> Read for RestOfLine<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done {
            return Ok(0);
        }
        let available = self.input.fill_buf()?;
        let max = available.len().min(buf.len());
        let end = available[..max].iter().position(|b| *b == b'\n');
        let n = end.unwrap_or(max);
        buf[..n].copy_from_slice(&available[..n]);
        self.input.consume(n + usize::from(end.is_some()));
        self.done = end.is_some() || n == 0;
        Ok(n)
    }
}

/// The id of a message of any length.
#[derive(Debug, PartialEq)]
enum Id {
    Missing,
    /// Not one that [`valid_id`] accepts.
    Bad,
    Good(Value),
}

/// Find the id of the object in `input`, wherever it stands, keeping one short
/// piece of text at a time. Not a check of the JSON: the message is refused
/// anyway, and the id only says which one.
fn find_id(input: impl BufRead) -> io::Result<Id> {
    /// The text of an id with every byte escaped as `\u00xx`.
    const MAX_TOKEN: usize = 6 * MAX_ID + 2;
    /// The key or value being read, or None once it is too long or not plain.
    fn parsed(token: &Option<Vec<u8>>) -> Option<Value> {
        serde_json::from_slice(token.as_deref()?).ok()
    }

    let (mut id, mut depth) = (Id::Missing, 0u64);
    let (mut in_string, mut escaped, mut is_id) = (false, false, false);
    let mut token = Some(Vec::new());
    for b in input.bytes() {
        let b = b?;
        if in_string {
            in_string = escaped || b != b'"';
            escaped = !escaped && b == b'\\';
        } else {
            match b {
                b' ' | b'\t' | b'\r' | b'\n' => continue,
                b'{' if depth == 0 => {
                    depth = 1;
                    continue;
                }
                // Not an object.
                _ if depth == 0 => return Ok(Id::Missing),
                b':' if depth == 1 => {
                    is_id = parsed(&token).is_some_and(|key| key == "id");
                    token = Some(Vec::new());
                    continue;
                }
                b',' | b'}' if depth == 1 => {
                    if is_id {
                        id = parsed(&token).filter(valid_id).map_or(Id::Bad, Id::Good);
                    }
                    if b == b'}' {
                        return Ok(id);
                    }
                    is_id = false;
                    token = Some(Vec::new());
                    continue;
                }
                b'{' | b'[' => {
                    depth += 1;
                    token = None;
                }
                b'}' | b']' => depth -= 1,
                b'"' => in_string = true,
                _ => {}
            }
        }
        if depth == 1 {
            token = token.filter(|t| t.len() < MAX_TOKEN).map(|mut t| {
                t.push(b);
                t
            });
        }
    }
    // Cut off.
    Ok(Id::Missing)
}

/// Skip a message over the limit, of which `start` has been read, and answer
/// it. Its id may be at the very end.
fn too_long(start: &[u8], input: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut rest = RestOfLine { input, done: false };
    let id = find_id(BufReader::new(start.chain(&mut rest)))?;
    io::copy(&mut rest, &mut io::sink())?;
    log("skipped a message over the 8 MiB limit");
    let id = match id {
        // Maybe a notification, which gets no answer.
        Id::Missing => return Ok(None),
        Id::Bad => Value::Null,
        Id::Good(id) => id,
    };
    let why = "message over the 8 MiB limit".to_owned();
    Ok(Some(error_reply(id, (INVALID_REQUEST, why))))
}

fn log(what: &str) {
    let _ = writeln!(io::stderr(), "kansei canvas-mcp: {what}");
}

/// Run the server on stdio until stdin ends; returns the exit code.
pub fn run() -> i32 {
    let canvas = super::root().and_then(|r| {
        // The same check as `kansei show`.
        super::canvas_from_env(&r, std::env::var_os(super::ENV))
    });
    if let Err(why) = &canvas {
        log(why);
    }
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    let session = session_dir(std::env::current_dir().ok(), var("APPDIR"), var("OWD"));
    let server = Server {
        canvas: canvas.ok(),
        roots: roots(session, &std::env::temp_dir()),
        max_line: MAX_LINE,
    };
    match server.serve(io::stdin().lock(), io::stdout().lock()) {
        Ok(()) => 0,
        // The client went away without closing stdin first.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => 0,
        Err(e) => {
            log(&e.to_string());
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::store::tests::PNG;
    use super::*;
    use std::os::unix::fs::symlink;

    /// A server for `canvas` whose session runs in the dir above it.
    fn server(canvas: &Path) -> Server {
        Server {
            canvas: Some(canvas.to_owned()),
            roots: vec![canvas.parent().unwrap().canonicalize().unwrap()],
            ..NOWHERE
        }
    }

    const NOWHERE: Server = Server {
        canvas: None,
        roots: Vec::new(),
        max_line: 64 * 1024,
    };

    /// Feed `input` to the server and parse every line it writes.
    fn exchange(server: &Server, input: &[u8]) -> Vec<Value> {
        let mut out = Vec::new();
        server.serve(input, &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.is_empty() || out.ends_with('\n'));
        out.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn ask(server: &Server, msg: Value) -> Value {
        let mut replies = exchange(server, format!("{msg}\n").as_bytes());
        assert_eq!(replies.len(), 1);
        let reply = replies.remove(0);
        assert_eq!(reply["jsonrpc"], "2.0");
        reply
    }

    fn request(method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params })
    }

    /// Call a tool; the text and whether it is an error result.
    fn call(server: &Server, name: &str, args: Value) -> (String, bool) {
        let params = json!({ "name": name, "arguments": args });
        let reply = ask(server, request("tools/call", params));
        assert_eq!(reply["id"], 7);
        let result = &reply["result"];
        assert_eq!(result["content"].as_array().unwrap().len(), 1);
        assert_eq!(result["content"][0]["type"], "text");
        let text = result["content"][0]["text"].as_str().unwrap().to_owned();
        (text, result["isError"] == true)
    }

    fn error_code(reply: &Value) -> i64 {
        assert!(reply.get("result").is_none());
        reply["error"]["code"].as_i64().unwrap()
    }

    #[test]
    fn initialize_agrees_on_a_version() {
        let init = |params: Value| ask(&NOWHERE, request("initialize", params))["result"].clone();
        for v in VERSIONS {
            assert_eq!(init(json!({ "protocolVersion": v }))["protocolVersion"], v);
        }
        for params in [
            json!({ "protocolVersion": "2099-01-01", "capabilities": {} }),
            json!({ "protocolVersion": 3 }),
            json!({}),
        ] {
            assert_eq!(init(params)["protocolVersion"], "2025-06-18");
        }
        let result = init(json!({}));
        assert_eq!(result["capabilities"], json!({ "tools": {} }));
        assert_eq!(
            result["serverInfo"],
            json!({ "name": "kansei-canvas", "version": env!("CARGO_PKG_VERSION") })
        );
        let text = result["instructions"].as_str().unwrap();
        assert!(text.starts_with("The user has a canvas pane next to this terminal. Use these"));
        assert!(text.ends_with("draw. Prefer a card over describing a picture in words."));
        assert!(!text.contains("  "));
    }

    #[test]
    fn lists_only_the_tools_that_work() {
        let list = ask(&NOWHERE, request("tools/list", json!({})))["result"]["tools"].clone();
        let names: Vec<&str> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["image", "chart", "document", "page", "media"]);
        assert_eq!(list[0]["inputSchema"]["required"], json!(["path"]));
        assert_eq!(list[0]["inputSchema"]["additionalProperties"], false);
    }

    #[test]
    fn every_kind_has_a_sound_description_and_schema() {
        for kind in Kind::ALL {
            let (description, _, required) = tool(kind);
            assert!(description.ends_with("nothing comes back to you."));
            assert!(!description.contains("  "), "{description}");
            // Claude Code cuts a description at 2048 characters before v2.1.296.
            assert!(description.len() < 2048);
            let schema = input_schema(kind);
            assert_eq!(schema["type"], "object");
            assert_eq!(schema["additionalProperties"], false);
            assert_eq!(schema["properties"]["title"]["type"], "string");
            for r in required {
                assert!(schema["properties"].get(r).is_some(), "{r}");
            }
            for key in ["oneOf", "anyOf", "allOf"] {
                assert!(schema.get(key).is_none());
            }
        }
        let (page, ..) = tool(Kind::Page);
        assert!(page.contains("\"Open page\"") && page.contains("no network at all"));
    }

    #[test]
    fn shows_an_image() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        let png = tmp.path().join("a.png");
        fs::write(&png, PNG).unwrap();
        let server = server(&canvas);

        let (text, failed) = call(&server, "image", json!({ "path": png, "title": "Hi" }));
        assert!(!failed);
        let (cards, _) = store::list(&canvas).unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(text, format!("Shown in the canvas (card {}).", cards[0].id));
        assert_eq!(cards[0].title, "Hi");
        assert_eq!(cards[0].source, Source::Mcp);

        // The same content is shown once.
        let (text, failed) = call(&server, "image", json!({ "path": png, "title": "Again" }));
        assert!(!failed);
        let id = &cards[0].id;
        assert_eq!(text, format!("Already in the canvas (card {id})."));
        assert_eq!(store::list(&canvas).unwrap().0, cards);

        fs::write(&png, [PNG, b"!"].concat()).unwrap();
        call(&server, "image", json!({ "path": png, "title": null }));
        assert_eq!(store::list(&canvas).unwrap().0[0].title, "a.png");
    }

    #[test]
    fn draws_a_chart_or_says_why_not() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        let server = server(&canvas);
        let chart = |args: Value| call(&server, "chart", args);

        let series = json!([{ "name": "s", "data": [["a", 1], ["b", 2.5]] }]);
        let args = json!({ "title": "Sales", "type": "bar", "series": series, "stacked": null });
        let (text, failed) = chart(args);
        assert!(!failed, "{text}");
        let (cards, _) = store::list(&canvas).unwrap();
        assert_eq!(text, format!("Shown in the canvas (card {}).", cards[0].id));
        assert_eq!((cards[0].kind, cards[0].source), (Kind::Chart, Source::Mcp));
        assert_eq!(cards[0].title, "Sales");
        assert_eq!(
            store::text(&canvas, &cards[0].id).unwrap(),
            r#"{"type":"bar","series":[{"name":"s","data":[["a",1],["b",2.5]]}]}"#
        );

        for (args, want) in [
            (
                json!({}),
                "type must be one of line, area, bar, scatter, pie",
            ),
            (
                json!({ "type": "line", "series": [{ "name": "s", "data": [["a", "1"]] }] }),
                "series[0].data[0][1] must be a finite number or null",
            ),
            (
                json!({ "type": "bar", "series": series, "path": "/a.json" }),
                "unknown argument \"path\"",
            ),
        ] {
            assert_eq!(chart(args), (want.to_owned(), true));
        }
        assert_eq!(store::list(&canvas).unwrap().0.len(), 1);
    }

    #[test]
    fn shows_documents() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        let server = server(&canvas);
        let md = tmp.path().join("a.md");
        fs::write(&md, "# file").unwrap();
        for (args, title, content) in [
            (json!({ "markdown": "# a", "title": "T" }), "T", "# a"),
            (
                json!({ "markdown": "<p>", "path": null }),
                "document",
                "<p>",
            ),
            (json!({ "path": md }), "a.md", "# file"),
        ] {
            let (text, failed) = call(&server, "document", args);
            assert!(!failed, "{text}");
            let card = store::list(&canvas).unwrap().0.remove(0);
            assert_eq!(text, format!("Shown in the canvas (card {}).", card.id));
            assert_eq!((card.kind, card.title.as_str()), (Kind::Document, title));
            assert_eq!(card.render, None);
            assert_eq!(store::text(&canvas, &card.id).unwrap(), content);
        }

        for (args, want) in [
            (
                json!({ "markdown": "a", "path": md }),
                "give either markdown or path, not both",
            ),
            (json!({}), "markdown or path is missing"),
            (json!({ "markdown": null }), "markdown or path is missing"),
            (json!({ "markdown": 1 }), "markdown must be a string"),
            (json!({ "html": "a" }), "unknown argument \"html\""),
            (
                json!({ "markdown": "a\0" }),
                "not text: a document has to be UTF-8 without NUL bytes",
            ),
            (json!({ "path": "/etc/passwd" }), OUTSIDE),
        ] {
            assert_eq!(call(&server, "document", args), (want.to_owned(), true));
        }
        // Over the cap, and over the line limit of the other tests.
        let server = Server {
            max_line: MAX_LINE,
            ..server
        };
        let long = "x".repeat(Kind::Document.cap() as usize + 1);
        assert_eq!(
            call(&server, "document", json!({ "markdown": long })),
            (
                "could not read the content: over the 2 MiB limit".to_owned(),
                true
            )
        );
        assert_eq!(store::list(&canvas).unwrap().0.len(), 3);
    }

    #[test]
    fn shows_pages() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        let server = server(&canvas);
        let file = |name: &str| {
            let path = tmp.path().join(name);
            fs::write(&path, "<p>file").unwrap();
            path
        };
        let html = file("a.html");
        for (args, title, content) in [
            (json!({ "html": "<p>a", "title": "T" }), "T", "<p>a"),
            (json!({ "path": html, "html": null }), "a.html", "<p>file"),
            (json!({ "path": file("B.HTM") }), "B.HTM", "<p>file"),
        ] {
            let (text, failed) = call(&server, "page", args);
            assert!(!failed, "{text}");
            let card = store::list(&canvas).unwrap().0.remove(0);
            assert_eq!(text, format!("Shown in the canvas (card {}).", card.id));
            assert_eq!((card.kind, card.title.as_str()), (Kind::Page, title));
            assert_eq!(card.render, None);
            assert_eq!(store::text(&canvas, &card.id).unwrap(), content);
        }

        symlink(file(".env"), tmp.path().join("env.html")).unwrap();
        for (args, want) in [
            (
                json!({ "html": "a", "path": html }),
                "give either html or path, not both",
            ),
            (json!({}), "html or path is missing"),
            (json!({ "html": 1 }), "html must be a string"),
            (json!({ "markdown": "a" }), "unknown argument \"markdown\""),
            (
                json!({ "html": "a\0" }),
                "not text: a page has to be UTF-8 without NUL bytes",
            ),
            (json!({ "path": "/etc/passwd" }), OUTSIDE),
            (json!({ "path": file("a.md") }), NOT_A_PAGE),
            (json!({ "path": file("a.html.bak") }), NOT_A_PAGE),
            (json!({ "path": file(".a.html") }), NOT_A_PAGE),
            (json!({ "path": tmp.path().join("env.html") }), NOT_A_PAGE),
        ] {
            assert_eq!(call(&server, "page", args), (want.to_owned(), true));
        }
        // A page is no document.
        assert_eq!(
            call(&server, "document", json!({ "path": html })),
            (NOT_A_DOCUMENT.to_owned(), true)
        );
        // A page of the largest size fits in a message.
        let server = Server {
            max_line: MAX_LINE,
            ..server
        };
        let size = Kind::Page.cap() as usize;
        let (text, failed) = call(&server, "page", json!({ "html": "x\n".repeat(size / 2) }));
        assert!(!failed, "{text}");
        assert_eq!(
            call(&server, "page", json!({ "html": "x".repeat(size + 1) })),
            (
                "could not read the content: over the 4 MiB limit".to_owned(),
                true
            )
        );
        assert_eq!(store::list(&canvas).unwrap().0.len(), 4);
    }

    #[test]
    fn a_document_path_is_a_visible_text_file() {
        let tmp = tempfile::tempdir().unwrap();
        // The root itself may be in a hidden folder.
        let root = tmp.path().canonicalize().unwrap().join(".cache/work");
        for dir in ["docs", ".git", "docs/.private/sub", "a.md"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let secret = "TOP-SECRET";
        for file in [
            "a.md/b.txt",
            "docs/a.md",
            "docs/b.MarkDown",
            "docs/c.TXT",
            "docs/d.e.md",
            "docs/f.env",
            "docs/md",
            "docs/g.md.bak",
            "docs/h.html",
            ".env",
            ".env.md",
            ".md",
            ".git/a.md",
            "docs/.private/sub/a.txt",
        ] {
            fs::write(root.join(file), secret).unwrap();
        }
        // The name of a link counts for nothing.
        symlink(root.join(".env"), root.join("docs/env.md")).unwrap();
        symlink(root.join(".git"), root.join("docs/git")).unwrap();
        symlink(root.join("docs/a.md"), root.join(".link")).unwrap();
        let roots = [root.clone()];
        let open = |path: &str| {
            let path = root.join(path).to_str().unwrap().to_owned();
            let args = Map::from_iter([("path".to_owned(), Value::String(path))]);
            new_card(Kind::Document, args, &roots).map(|card| match card.input {
                Input::File(p) => p,
                Input::Inline(_) => unreachable!(),
            })
        };
        for (path, real) in [
            ("docs/a.md", "docs/a.md"),
            ("docs/b.MarkDown", "docs/b.MarkDown"),
            ("docs/c.TXT", "docs/c.TXT"),
            ("docs/d.e.md", "docs/d.e.md"),
            ("a.md/b.txt", "a.md/b.txt"),
            (".git/../docs/a.md", "docs/a.md"),
            (".link", "docs/a.md"),
        ] {
            assert_eq!(open(path), Ok(root.join(real)), "{path}");
        }
        for path in [
            "docs/f.env",
            "docs/md",
            "docs/g.md.bak",
            "docs/h.html",
            "docs",
            ".env",
            ".env.md",
            ".md",
            ".git/a.md",
            "docs/.private/sub/a.txt",
            "docs/env.md",
            "docs/git/a.md",
        ] {
            assert_eq!(open(path), Err(NOT_A_DOCUMENT.into()), "{path}");
        }

        // A hidden folder that is a root of its own is allowed.
        let open = |roots: &[PathBuf]| {
            let path = root.join(".git/a.md").to_str().unwrap().to_owned();
            named_input(path, roots, &["md"], "no").is_ok()
        };
        assert!(!open(&roots));
        assert!(open(&[root.clone(), root.join(".git")]));
    }

    #[test]
    fn a_rejected_image_is_a_tool_error() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        let txt = tmp.path().join("a.png");
        fs::write(&txt, "plain text").unwrap();
        let missing = tmp.path().join("nope.png");
        for (args, want) in [
            (json!({ "path": txt }), "not an image Kansei can show"),
            (json!({ "path": missing }), "could not read"),
            (
                json!({ "path": "shots/a.png" }),
                "path must be an absolute path, not \"shots/a.png\"",
            ),
            (
                json!({ "path": "~/a.png" }),
                "path must be an absolute path",
            ),
            (json!({}), "path is missing"),
            (json!({ "path": 3 }), "path must be a string"),
            (
                json!({ "path": txt, "title": [] }),
                "title must be a string",
            ),
            (
                json!({ "path": txt, "alt": "x" }),
                "unknown argument \"alt\"",
            ),
        ] {
            let (text, failed) = call(&server(&canvas), "image", args);
            assert!(failed, "{text}");
            assert!(text.starts_with(want), "{text}");
        }
        assert!(!canvas.exists());
    }

    #[test]
    fn only_files_inside_the_roots_are_read() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        for dir in ["work/sub", "work-2", "temp"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        for file in [
            "work/a.png",
            "work/sub/b.png",
            "temp/c.png",
            "work-2/d.png",
            "e.png",
        ] {
            fs::write(base.join(file), PNG).unwrap();
        }
        // Links into a root, out of it, and to nothing outside.
        symlink(base.join("work"), base.join("way-in")).unwrap();
        symlink(base.join("e.png"), base.join("work/out.png")).unwrap();
        symlink(base.join("work-2"), base.join("work/dir-out")).unwrap();
        symlink(base.join("gone.png"), base.join("work/dangling.png")).unwrap();
        let roots = roots(Some(base.join("work")), &base.join("temp"));
        let open = |path: &str| {
            file_input(format!("{}/{path}", base.display()), &roots).map(|input| match input {
                Input::File(p) => p,
                Input::Inline(_) => unreachable!(),
            })
        };

        for (path, real) in [
            ("work/a.png", "work/a.png"),
            ("work/sub/../sub/b.png", "work/sub/b.png"),
            ("temp/c.png", "temp/c.png"),
            ("way-in/a.png", "work/a.png"),
        ] {
            assert_eq!(open(path), Ok(base.join(real)));
        }
        for path in [
            "e.png",
            "work/../e.png",
            "work-2/d.png",
            "work/out.png",
            "work/dir-out/d.png",
            "work/dir-out/gone.png",
            "work/dangling.png",
            "gone.png",
            "gone/gone.png",
            "work/../gone.png",
            "work/gone/../../e.png",
            "work/a.png/x",
            "work/nope/..",
        ] {
            assert_eq!(open(path), Err(OUTSIDE.into()), "{path}");
        }
        assert_eq!(file_input("/".into(), &roots).err(), Some(OUTSIDE.into()));
        let missing = open("work/nope.png").unwrap_err();
        assert!(missing.starts_with("could not read "), "{missing}");
        assert!(missing.contains("No such file"), "{missing}");
        // No roots, no files.
        let path = base.join("work/a.png").to_str().unwrap().to_owned();
        assert_eq!(file_input(path, &[]).err(), Some(OUTSIDE.into()));
    }

    #[test]
    fn the_roots_are_the_session_dir_and_the_temp_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let (work, usr) = (base.join("work"), base.join("mount/usr"));
        fs::create_dir(&work).unwrap();
        fs::create_dir_all(&usr).unwrap();
        symlink(&work, base.join("link")).unwrap();
        let some = |p: &Path| Some(p.to_path_buf());

        let link = base.join("link");
        assert_eq!(session_dir(some(&link), None, None), some(&work));
        assert_eq!(session_dir(None, None, some(&work)), None);
        assert_eq!(session_dir(some(&base.join("gone")), None, None), None);
        // From an AppImage; the variables of another one change nothing.
        let mount = some(&base.join("mount"));
        let dir = |cwd: &Path, owd| session_dir(some(cwd), mount.clone(), owd);
        assert_eq!(dir(&usr, some(&link)), some(&work));
        assert_eq!(dir(&work, some(&base)), some(&work));
        for owd in [None, some(&usr), some(Path::new("work"))] {
            assert_eq!(dir(&usr, owd), None);
        }

        let all = roots(some(&work), &link);
        assert_eq!(all, [work.clone(), work.clone()]);
        // `/` would allow everything.
        assert!(roots(some(Path::new("/")), Path::new("/")).is_empty());
        assert_eq!(roots(None, &base), [base]);
    }

    #[test]
    fn no_canvas_is_a_tool_error() {
        let (text, failed) = call(&NOWHERE, "image", json!({ "path": "/a.png" }));
        assert!(failed);
        assert_eq!(text, NO_CANVAS);
    }

    #[test]
    fn arguments_become_cards_for_every_kind() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = [tmp.path().canonicalize().unwrap()];
        let file = tmp.path().join("a.md");
        fs::write(&file, "a").unwrap();
        let make = |kind, args: Value| match args {
            Value::Object(args) => new_card(kind, args, &roots),
            _ => unreachable!(),
        };
        let inline = |kind, args| match make(kind, args).unwrap().input {
            Input::Inline(mut r) => {
                let mut s = String::new();
                r.read_to_string(&mut s).unwrap();
                s
            }
            Input::File(p) => panic!("{p:?}"),
        };
        assert_eq!(inline(Kind::Document, json!({ "markdown": "# a" })), "# a");
        assert_eq!(inline(Kind::Page, json!({ "html": "<p>" })), "<p>");
        // The chart spec is the arguments without the title.
        assert_eq!(
            inline(
                Kind::Chart,
                json!({ "type": "bar", "title": "T", "series": [] })
            ),
            r#"{"type":"bar","series":[]}"#
        );
        for (kind, args) in [
            (Kind::Document, json!({ "path": file })),
            (Kind::Document, json!({ "path": file, "markdown": null })),
        ] {
            let card = make(kind, args).unwrap();
            assert!(matches!(card.input, Input::File(_)));
        }
        for (kind, args) in [
            (Kind::Document, json!({})),
            (Kind::Document, json!({ "markdown": "a", "path": file })),
            (Kind::Document, json!({ "path": "a.md" })),
            (Kind::Page, json!({ "path": file })),
            (Kind::Media, json!({})),
            (Kind::Media, json!({ "path": file })),
            (Kind::Document, json!({ "path": "/etc/passwd" })),
            (Kind::Media, json!({ "path": "/etc/passwd" })),
        ] {
            assert!(make(kind, args).is_err());
        }
    }

    #[test]
    fn the_media_tool_takes_a_media_file_in_plain_sight() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::create_dir(root.join(".cache")).unwrap();
        for name in ["a.MP4", "a.txt", ".b.mp3", ".cache/c.ogg"] {
            fs::write(root.join(name), "x").unwrap();
        }
        std::os::unix::fs::symlink(root.join("a.txt"), root.join("link.mp4")).unwrap();
        let roots = [root.clone()];
        let make = |name: &str| {
            let args = json!({ "path": root.join(name) });
            let Value::Object(args) = args else { panic!() };
            new_card(Kind::Media, args, &roots).map(|_| ())
        };
        assert_eq!(make("a.MP4"), Ok(()));
        for name in ["a.txt", ".b.mp3", ".cache/c.ogg", "link.mp4"] {
            assert_eq!(make(name), Err(NOT_MEDIA.into()), "{name}");
        }
        for ext in media::extensions() {
            assert!(NOT_MEDIA.contains(&format!(".{ext}")));
            assert!(tool(Kind::Media).0.contains(ext));
        }
    }

    #[test]
    fn bad_requests_get_their_codes() {
        for (msg, code) in [
            (request("resources/list", json!({})), METHOD_NOT_FOUND),
            (request("ping", json!([1])), INVALID_PARAMS),
            (request("tools/call", json!({})), INVALID_PARAMS),
            (
                request("tools/call", json!({ "name": "nope" })),
                INVALID_PARAMS,
            ),
            (
                request("tools/call", json!({ "name": "image", "arguments": [] })),
                INVALID_PARAMS,
            ),
            (json!({ "id": null, "method": "ping" }), INVALID_REQUEST),
            (json!({ "id": {}, "method": "ping" }), INVALID_REQUEST),
            (json!({ "id": 1 }), INVALID_REQUEST),
            (json!({ "id": 1, "method": 2 }), INVALID_REQUEST),
            (json!("ping"), INVALID_REQUEST),
            (json!([]), INVALID_REQUEST),
            (
                json!({ "id": "x".repeat(MAX_ID + 1), "method": "ping" }),
                INVALID_REQUEST,
            ),
        ] {
            let reply = ask(&NOWHERE, msg.clone());
            assert_eq!(error_code(&reply), i64::from(code), "{msg}");
            if code == INVALID_REQUEST {
                assert_eq!(reply["id"], Value::Null, "{msg}");
            }
        }
        let reply = ask(&NOWHERE, json!({ "id": "a", "method": "ping" }));
        assert_eq!((&reply["id"], &reply["result"]), (&json!("a"), &json!({})));
        let id = json!("x".repeat(MAX_ID));
        assert_eq!(
            ask(&NOWHERE, json!({ "id": id, "method": "ping" }))["id"],
            id
        );
    }

    #[test]
    fn a_batch_has_a_limit() {
        let batch = |n: usize| ask_raw(&vec![json!({ "id": 1, "method": "ping" }); n]);
        fn ask_raw(batch: &[Value]) -> Value {
            let mut replies = exchange(&NOWHERE, format!(" {}\n", json!(batch)).as_bytes());
            assert_eq!(replies.len(), 1);
            replies.remove(0)
        }
        assert_eq!(batch(MAX_BATCH).as_array().unwrap().len(), MAX_BATCH);
        let reply = batch(MAX_BATCH + 1);
        assert_eq!(error_code(&reply), i64::from(INVALID_REQUEST));
        assert_eq!(reply["id"], Value::Null);
        assert_eq!(
            reply["error"]["message"],
            "not a valid request: a batch may hold at most 64 messages"
        );
    }

    #[test]
    fn notifications_and_responses_get_no_answer() {
        let input = [
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/made-up","params":[]}"#,
            r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"image"}}"#,
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
            r#"[{"jsonrpc":"2.0","method":"notifications/initialized"}]"#,
            "",
            "  \r",
        ]
        .join("\n");
        assert!(exchange(&NOWHERE, input.as_bytes()).is_empty());
    }

    #[test]
    fn a_bad_line_does_not_end_the_session() {
        let input = b"{ nope\n\xff\xfe\n[{\"id\":1,\"method\":\"ping\"},{\"id\":2,\"method\":\"ping\"}]\n{\"id\":3,\"method\":\"ping\"}";
        let replies = exchange(&NOWHERE, input);
        assert_eq!(replies.len(), 4);
        for bad in &replies[..2] {
            assert_eq!(error_code(bad), i64::from(PARSE_ERROR));
            assert_eq!(bad["id"], Value::Null);
        }
        assert_eq!(replies[2].as_array().unwrap().len(), 2);
        // The last line counts without its line break.
        assert_eq!(replies[3]["id"], 3);
        assert!(exchange(&NOWHERE, b"").is_empty());
    }

    #[test]
    fn an_over_long_line_is_skipped_and_answered() {
        let max = NOWHERE.max_line as usize;
        let filler = "x".repeat(max);
        let ping = r#"{"id":"next","method":"ping"}"#;
        // Clients put the id first or last.
        for (long, id) in [
            (format!(r#"{{"id":5,"params":"{filler}"}}"#), Some(json!(5))),
            (
                format!(r#"{{"params":{{"id":1,"a":"{filler}"}},"id":"six"}}"#),
                Some(json!("six")),
            ),
            (format!(r#"{{"id":"{filler}"}}"#), Some(Value::Null)),
            (format!(r#"{{"params":"{filler}"}}"#), None),
            (format!(r#"nonsense {filler}"#), None),
        ] {
            let replies = exchange(&NOWHERE, format!("{long}\n{ping}\n").as_bytes());
            assert_eq!(replies.len(), 1 + usize::from(id.is_some()));
            if let Some(id) = id {
                assert_eq!(replies[0]["id"], id);
                assert_eq!(error_code(&replies[0]), i64::from(INVALID_REQUEST));
            }
            assert_eq!(replies.last().unwrap()["id"], "next");
        }
        // Cut off by the end of the input.
        assert!(exchange(&NOWHERE, filler.repeat(2).as_bytes()).is_empty());
        // At the limit a line is still taken.
        let head = r#"{"id":1,"method":"ping","params":{"a":""#;
        let fits = format!("{head}{}\"}}}}\n", "x".repeat(max - head.len() - 3));
        assert_eq!(fits.len(), max + 1);
        assert_eq!(exchange(&NOWHERE, fits.as_bytes())[0]["result"], json!({}));
    }

    #[test]
    fn finds_the_id_of_a_message() {
        let good = |v: Value| Id::Good(v);
        let (long, limit) = ("x".repeat(MAX_ID + 1), "x".repeat(MAX_ID));
        let escaped = "\\u0061".repeat(MAX_ID);
        for (json, id) in [
            (r#" { "id" : 7 , "a" : 1 }"#, good(json!(7))),
            (r#"{"a":"\"}{\\","id":"b\"c"}"#, good(json!("b\"c"))),
            (r#"{"a":[{"id":1},"]"],"id":-2.5}"#, good(json!(-2.5))),
            (r#"{"\u0069d":1}"#, good(json!(1))),
            (r#"{"a":"id","b":{"id":3}}"#, Id::Missing),
            (r#"{"a":"id"}"#, Id::Missing),
            (r#"{"id":null}"#, Id::Bad),
            (r#"{"id":true}"#, Id::Bad),
            (r#"{"id":{"id":1}}"#, Id::Bad),
            (r#"{"id":[1]}"#, Id::Bad),
            (r#"{"id":}"#, Id::Bad),
            (r#"{"id":1"#, Id::Missing),
            (r#"[{"id":1}]"#, Id::Missing),
            ("", Id::Missing),
            (&format!(r#"{{"id":"{limit}"}}"#), good(json!(limit))),
            (&format!(r#"{{"id":"{long}"}}"#), Id::Bad),
            (
                &format!(r#"{{"id":"{escaped}"}}"#),
                good(json!("a".repeat(MAX_ID))),
            ),
            (
                &format!(r#"{{"{}":1,"id":2}}"#, long.repeat(20)),
                good(json!(2)),
            ),
        ] {
            assert_eq!(find_id(json.as_bytes()).unwrap(), id, "{json}");
        }
    }
}
