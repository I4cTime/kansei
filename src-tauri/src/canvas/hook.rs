//! `kansei canvas-hook`: a `PostToolUse` hook that shows the images Claude
//! reads.
//!
//! A hook's output and exit code can reach the model, so this prints nothing
//! and always succeeds: whatever is wrong, no card appears and that is all.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};

use super::store::{self, Added, CanvasCard, Input, Kind, NewCard, Source};

/// The hook input carries what the tool returned, an image as base64. Claude
/// Code scales images down first (the largest seen was about 0.7 MB), so a
/// Read stays well below this; only the tool name and the path are used.
const MAX_INPUT: u64 = 16 * 1024 * 1024;
const MAX_PREFS: u64 = 1024 * 1024;

/// The fields used here; the rest is ignored.
#[derive(Deserialize)]
struct HookInput {
    hook_event_name: String,
    tool_name: String,
    tool_input: ReadInput,
}

#[derive(Deserialize)]
struct ReadInput {
    file_path: PathBuf,
}

/// `canvasAutoImages` in prefs.json, on by default and so without the file. A
/// file that cannot be made sense of counts as off: it may say so.
fn auto_images(data_dir: &Path) -> bool {
    match store::read_file(&data_dir.join("prefs.json"), MAX_PREFS) {
        Ok(json) => serde_json::from_slice::<Map<String, Value>>(&json)
            .is_ok_and(|prefs| prefs.get("canvasAutoImages") != Some(&Value::Bool(false))),
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

/// The file an input asks to show.
fn read_file_path(mut input: impl Read) -> Option<PathBuf> {
    let mut json = Vec::new();
    (&mut input)
        .take(MAX_INPUT + 1)
        .read_to_end(&mut json)
        .ok()?;
    if json.len() as u64 > MAX_INPUT {
        // Taken in to the end, or the writer would see a broken pipe.
        let _ = io::copy(&mut input, &mut io::sink());
        return None;
    }
    let hook: HookInput = serde_json::from_slice(&json).ok()?;
    let path = hook.tool_input.file_path;
    (hook.hook_event_name == "PostToolUse" && hook.tool_name == "Read" && path.is_absolute())
        .then_some(path)
}

/// Add a card when the input is a Read of an image not in the canvas yet. An
/// SVG is none: Read returns its text, and [`store`] refuses it here.
fn handle(input: impl Read, data_dir: &Path, canvas: Option<OsString>) -> Option<CanvasCard> {
    let path = read_file_path(input)?;
    let canvas = super::canvas_from_env(&super::root_under(data_dir), canvas).ok()?;
    if !auto_images(data_dir) {
        return None;
    }
    let new = NewCard {
        kind: Kind::Image,
        title: None,
        source: Source::Hook,
        input: Input::File(path),
    };
    match store::add_once(&canvas, new) {
        Ok(Added::New(card)) => Some(card),
        Ok(Added::Already(_)) | Err(_) => None,
    }
}

/// Run the hook on stdin; always 0.
pub fn run() -> i32 {
    if let Ok(data_dir) = crate::files::app_data_dir() {
        let _ = handle(io::stdin().lock(), &data_dir, std::env::var_os(super::ENV));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::super::store::tests::{PNG, SVG, fifo, in_time};
    use super::*;
    use serde_json::json;
    use std::fs;

    struct Tab {
        tmp: tempfile::TempDir,
    }

    impl Tab {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            fs::write(tmp.path().join("a.png"), PNG).unwrap();
            Self { tmp }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.tmp.path().join(name)
        }

        fn canvas(&self) -> PathBuf {
            self.path("canvas/tab-1")
        }

        fn run(&self, input: &str) -> Option<CanvasCard> {
            let canvas = Some(self.canvas().into_os_string());
            handle(input.as_bytes(), self.tmp.path(), canvas)
        }

        fn read(&self, path: &Path) -> Option<CanvasCard> {
            self.run(&payload("PostToolUse", "Read", path))
        }

        fn cards(&self) -> usize {
            store::list(&self.canvas()).unwrap().0.len()
        }
    }

    /// The documented input of a PostToolUse hook.
    fn payload(event: &str, tool: &str, path: &Path) -> String {
        json!({
            "session_id": "abc123",
            "transcript_path": "/home/me/.claude/projects/x/abc123.jsonl",
            "cwd": "/home/me",
            "permission_mode": "default",
            "hook_event_name": event,
            "tool_name": tool,
            "tool_input": { "file_path": path },
            "tool_response": { "type": "image", "file": { "base64": "AAAA" } },
            "tool_use_id": "toolu_01ABC123",
            "duration_ms": 12,
        })
        .to_string()
    }

    #[test]
    fn shows_an_image_claude_read_once() {
        let tab = Tab::new();
        let card = tab.read(&tab.path("a.png")).unwrap();
        assert_eq!((card.title.as_str(), card.source), ("a.png", Source::Hook));
        // The same content again, also under another name, is not shown.
        fs::copy(tab.path("a.png"), tab.path("b.png")).unwrap();
        assert!(tab.read(&tab.path("a.png")).is_none());
        assert!(tab.read(&tab.path("b.png")).is_none());
        assert_eq!(tab.cards(), 1);
        // Changed content is, and so is a card the user deleted.
        fs::write(tab.path("b.png"), [PNG, b"!"].concat()).unwrap();
        assert!(tab.read(&tab.path("b.png")).is_some());
        store::delete(&tab.canvas(), &card.id).unwrap();
        assert!(tab.read(&tab.path("a.png")).is_some());
        assert_eq!(tab.cards(), 2);
    }

    #[test]
    fn everything_else_is_ignored() {
        let tab = Tab::new();
        let png = tab.path("a.png");
        fs::write(tab.path("a.txt"), "text").unwrap();
        fs::write(tab.path("a.svg"), SVG).unwrap();
        fifo(&tab.path("fifo"));
        for input in [
            payload("PreToolUse", "Read", &png),
            payload("PostToolUse", "Write", &png),
            payload("PostToolUse", "Read", Path::new("a.png")),
            payload("PostToolUse", "Read", &tab.path("a.txt")),
            payload("PostToolUse", "Read", &tab.path("a.svg")),
            payload("PostToolUse", "Read", &tab.path("nope.png")),
            payload("PostToolUse", "Read", tab.tmp.path()),
            r#"{"hook_event_name":"PostToolUse","tool_name":"Read"}"#.into(),
            r#"{"hook_event_name":"PostToolUse","tool_name":"Read","tool_input":{"file_path":7}}"#
                .into(),
            "not json".into(),
            String::new(),
        ] {
            assert!(tab.run(&input).is_none(), "{input}");
        }
        assert!(!tab.canvas().exists());

        // Neither blocks nor shows anything.
        let (data, canvas) = (tab.tmp.path().to_owned(), tab.canvas().into_os_string());
        let input = payload("PostToolUse", "Read", &tab.path("fifo"));
        assert!(in_time(move || handle(
            input.as_bytes(),
            &data,
            Some(canvas)
        )
        .is_none()));

        // No canvas, or one that is not ours.
        let input = payload("PostToolUse", "Read", &png);
        for canvas in [None, Some(tab.path("elsewhere").into_os_string())] {
            assert!(handle(input.as_bytes(), tab.tmp.path(), canvas).is_none());
        }
        assert!(!tab.path("elsewhere").exists());
    }

    #[test]
    fn an_over_long_input_is_taken_in_and_ignored() {
        let tab = Tab::new();
        let mut input = payload("PostToolUse", "Read", &tab.path("a.png"));
        let pad = MAX_INPUT as usize - input.len();
        input.push_str(&" ".repeat(pad + 1));
        let mut reader = input.as_bytes();
        assert!(read_file_path(&mut reader).is_none());
        assert!(reader.is_empty());
        input.pop();
        assert!(read_file_path(input.as_bytes()).is_some());
    }

    #[test]
    fn the_pref_turns_it_off() {
        let tab = Tab::new();
        for (prefs, on) in [
            (r#"{"canvasAutoImages":false}"#, false),
            (r#"{"canvasAutoImages":true}"#, true),
            (r#"{"canvas":false}"#, true),
            ("{ broken", false),
            ("[]", false),
            ("", false),
        ] {
            fs::write(tab.path("prefs.json"), prefs).unwrap();
            assert_eq!(auto_images(tab.tmp.path()), on, "{prefs}");
        }
        let prefs = tab.path("prefs.json");
        // Over the cap; sparse, so nothing that size is written.
        let f = fs::File::create(&prefs).unwrap();
        f.set_len(MAX_PREFS + 1).unwrap();
        assert!(!auto_images(tab.tmp.path()));
        // Not a file that can be read.
        fs::remove_file(&prefs).unwrap();
        fs::create_dir(&prefs).unwrap();
        assert!(!auto_images(tab.tmp.path()));
        fs::remove_dir(&prefs).unwrap();
        assert!(auto_images(tab.tmp.path()));
        fs::write(tab.path("prefs.json"), r#"{"canvasAutoImages":false}"#).unwrap();
        assert!(tab.read(&tab.path("a.png")).is_none());
        fs::remove_file(tab.path("prefs.json")).unwrap();
        assert!(tab.read(&tab.path("a.png")).is_some());
    }
}
