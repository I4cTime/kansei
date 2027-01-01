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

use std::io::{self, BufRead, BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::store::{self, Input, Kind, NewCard, Source};

/// Protocol versions this server speaks, newest first.
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const INSTRUCTIONS: &str = "The user has a canvas pane next to this terminal. Use these tools to \
    show what a terminal cannot draw: charts, images, HTML pages, rendered documents, audio and \
    video. Prefer a card over describing a picture in words.";
const NO_CANVAS: &str = "This session is not running inside a Kansei tab, so there is no canvas";
/// The longest message taken: a page of 4 MiB, escaped as JSON, fits.
const MAX_LINE: u64 = 8 * 1024 * 1024;

const PARSE_ERROR: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

/// The tool of a card kind: its description and its arguments without `title`,
/// which every tool has. Written for the model that reads them.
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
                    "description": "Absolute path of a PNG, JPEG, GIF, WebP, AVIF or SVG file",
                },
            }),
            &["path"],
        ),
        Kind::Chart => (
            "Draw a chart in the canvas pane next to the terminal from data you provide: line, \
             area, bar, scatter or pie. Use it to show numbers that compare or change over time; \
             the app draws it in the user's theme. Limits: 1 to 12 series of at most 5000 points \
             each; a pie takes exactly one series with values of 0 or more. The user can see the \
             chart and copy it as an image or as data; nothing comes back to you.",
            json!({
                "type": {
                    "type": "string",
                    "enum": ["line", "area", "bar", "scatter", "pie"],
                },
                "x": {
                    "type": "object",
                    "description": "The x axis. type is worked out from the data when left out",
                    "properties": {
                        "label": { "type": "string" },
                        "type": { "type": "string", "enum": ["category", "number", "time"] },
                    },
                    "additionalProperties": false,
                },
                "y": {
                    "type": "object",
                    "description": "The y axis. unit is put after each value",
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
                                    name or an ISO 8601 date; y is a number, or null for a gap",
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
            "Show a rendered markdown document in the canvas pane next to the terminal: a report, \
             a plan, a comparison table, anything that reads better with headings and tables than \
             as terminal text. GitHub flavoured markdown; raw HTML and images in it are not \
             shown. Pass exactly one of markdown or path. Limit: 2 MiB. The user can see and copy \
             the document; nothing comes back to you.",
            json!({
                "markdown": { "type": "string", "description": "The markdown text" },
                "path": {
                    "type": "string",
                    "description": "Absolute path of a markdown file, instead of markdown",
                },
            }),
            &[],
        ),
        Kind::Page => (
            "Show an HTML page in the canvas pane next to the terminal: an interactive demo, a \
             layout mock-up, a visual explanation. The page must be self-contained, because it \
             has no network: no CDN scripts, no web fonts, no remote images and no fetch. Inline \
             all CSS and JavaScript and embed images as data: URLs. Pass exactly one of html or \
             path. Limit: 4 MiB. The user can see the page, use it and copy its source; nothing \
             comes back to you.",
            json!({
                "html": { "type": "string", "description": "The complete HTML document" },
                "path": {
                    "type": "string",
                    "description": "Absolute path of a self-contained HTML file, instead of html",
                },
            }),
            &[],
        ),
        Kind::Media => (
            "Play an audio or video file in the canvas pane next to the terminal. The file is not \
             copied, so it has to stay where it is. Types: mp3, wav, ogg, oga, opus, flac, m4a, \
             aac, mp4, m4v, webm, mkv, mov. The user can play it and copy its path; nothing comes \
             back to you.",
            json!({
                "path": {
                    "type": "string",
                    "description": "Absolute path of an audio or video file",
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

fn file_input(path: String) -> Result<Input, String> {
    // The server's own directory is not one the model knows.
    if !Path::new(&path).is_absolute() {
        return Err(format!("path must be an absolute path, not {path:?}"));
    }
    Ok(Input::File(path.into()))
}

/// Turn the arguments of a tool call into a card for the store, which checks
/// the content.
fn new_card(kind: Kind, mut args: Map<String, Value>) -> Result<NewCard, String> {
    let schema = input_schema(kind);
    if let Some(name) = args.keys().find(|k| schema["properties"].get(k).is_none()) {
        return Err(format!("unknown argument {name:?}"));
    }
    let title = text_arg(&mut args, "title")?;
    let mut one_of = |inline: &str| {
        let text = text_arg(&mut args, inline)?;
        match (text, text_arg(&mut args, "path")?) {
            (Some(text), None) => Ok(Input::Inline(Box::new(Cursor::new(text)))),
            (None, Some(path)) => file_input(path),
            _ => Err(format!("pass exactly one of {inline} and path")),
        }
    };
    let input = match kind {
        Kind::Image | Kind::Media => {
            file_input(text_arg(&mut args, "path")?.ok_or("path is missing")?)?
        }
        Kind::Document => one_of("markdown")?,
        Kind::Page => one_of("html")?,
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

/// JSON-RPC also allows null, MCP does not.
fn valid_id(id: &Value) -> bool {
    id.is_string() || id.is_number()
}

struct Server {
    /// The canvas dir, or None outside a Kansei tab.
    canvas: Option<PathBuf>,
}

impl Server {
    /// Handle one line; None when it needs no answer.
    fn line(&self, line: &[u8]) -> Option<Value> {
        match serde_json::from_slice(line) {
            Ok(Value::Array(batch)) if !batch.is_empty() => {
                // 2025-03-26 has batches, the other versions do not send them.
                let replies: Vec<Value> =
                    batch.into_iter().filter_map(|m| self.message(m)).collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            Ok(msg) => self.message(msg),
            Err(e) => Some(error_reply(
                Value::Null,
                (PARSE_ERROR, format!("not valid JSON: {e}")),
            )),
        }
    }

    fn message(&self, msg: Value) -> Option<Value> {
        let invalid = |why: &str| {
            let why = format!("not a valid request: {why}");
            Some(error_reply(Value::Null, (INVALID_REQUEST, why)))
        };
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
            return invalid("the id must be a string or a number");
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
            .and_then(|canvas| store::add(canvas, new_card(kind, args)?));
        let content = |text: String| json!([{ "type": "text", "text": text }]);
        Ok(match shown {
            Ok(card) => json!({
                "content": content(format!("Shown in the canvas (card {}).", card.id)),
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
                .take(MAX_LINE + 1)
                .read_until(b'\n', &mut line)?;
            if n == 0 {
                return Ok(());
            }
            let reply = if n as u64 > MAX_LINE && !line.ends_with(b"\n") {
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

/// Skip a message over the limit, of which `start` has been read. Its id may
/// be at the very end, so the whole line goes through a parser that keeps
/// nothing else.
fn too_long(start: &[u8], input: &mut impl BufRead) -> io::Result<Option<Value>> {
    #[derive(Deserialize)]
    struct Envelope {
        id: Option<Value>,
    }
    let mut rest = RestOfLine { input, done: false };
    let found: Result<Envelope, _> =
        serde_json::from_reader(BufReader::new(start.chain(&mut rest)));
    // The parser stops early on bad JSON.
    io::copy(&mut rest, &mut io::sink())?;
    log("skipped a message over the 8 MiB limit");
    Ok(found
        .ok()
        .and_then(|e| e.id)
        .filter(valid_id)
        .map(|id| error_reply(id, (INVALID_REQUEST, "message over the 8 MiB limit".into()))))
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
    let server = Server {
        canvas: canvas.ok(),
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
    use std::fs;

    fn server(canvas: &Path) -> Server {
        Server {
            canvas: Some(canvas.to_owned()),
        }
    }

    const NOWHERE: Server = Server { canvas: None };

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
        assert!(
            text.ends_with("audio and video. Prefer a card over describing a picture in words.")
        );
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
        assert_eq!(names, ["image"]);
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
        assert!(tool(Kind::Page).0.contains("no CDN scripts"));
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

        call(&server, "image", json!({ "path": png, "title": null }));
        assert_eq!(store::list(&canvas).unwrap().0[0].title, "a.png");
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
    fn no_canvas_is_a_tool_error() {
        let (text, failed) = call(&NOWHERE, "image", json!({ "path": "/a.png" }));
        assert!(failed);
        assert_eq!(text, NO_CANVAS);
    }

    #[test]
    fn arguments_become_cards_for_every_kind() {
        let make = |kind, args: Value| match args {
            Value::Object(args) => new_card(kind, args),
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
            (Kind::Document, json!({ "path": "/a.md" })),
            (Kind::Page, json!({ "path": "/a.html", "html": null })),
            (Kind::Media, json!({ "path": "/a.mp3" })),
        ] {
            let card = make(kind, args).unwrap();
            assert!(matches!(card.input, Input::File(_)));
        }
        for (kind, args) in [
            (Kind::Document, json!({})),
            (Kind::Document, json!({ "markdown": "a", "path": "/a.md" })),
            (Kind::Page, json!({ "path": "a.html" })),
            (Kind::Media, json!({})),
        ] {
            assert!(make(kind, args).is_err());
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
            // Known to this file, but not supported yet.
            (
                request("tools/call", json!({ "name": "chart" })),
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
        ] {
            let reply = ask(&NOWHERE, msg.clone());
            assert_eq!(error_code(&reply), i64::from(code), "{msg}");
        }
        let reply = ask(&NOWHERE, json!({ "id": "a", "method": "ping" }));
        assert_eq!((&reply["id"], &reply["result"]), (&json!("a"), &json!({})));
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
        let filler = "x".repeat(MAX_LINE as usize);
        let ping = r#"{"id":"next","method":"ping"}"#;
        // Clients put the id first or last.
        for (long, id) in [
            (format!(r#"{{"id":5,"params":"{filler}"}}"#), Some(5)),
            (
                format!(r#"{{"params":{{"id":1,"a":"{filler}"}},"id":6}}"#),
                Some(6),
            ),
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
        let fits = format!(
            "{head}{}\"}}}}\n",
            "x".repeat(MAX_LINE as usize - head.len() - 3)
        );
        assert_eq!(fits.len() as u64, MAX_LINE + 1);
        assert_eq!(exchange(&NOWHERE, fits.as_bytes())[0]["result"], json!({}));
    }
}
