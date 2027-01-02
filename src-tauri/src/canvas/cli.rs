//! `kansei show [--kind <kind>] [--title <text>] <path | ->`: add a card to
//! the canvas of the tab it runs in.
//!
//! Runs without GTK or Tauri. Exit codes: 0 with the card id on stdout, 1 for
//! a rejected card, 2 for a usage error or when there is no canvas; messages
//! are one line on stderr.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::store::{self, Input, Kind, NewCard, Source};

const USAGE: &str = "usage: kansei show [--kind <kind>] [--title <text>] <path | ->";

#[derive(Debug, PartialEq, Eq)]
struct Show {
    kind: Kind,
    title: Option<String>,
    /// None reads stdin.
    path: Option<PathBuf>,
}

/// The kind a file name's extension stands for, in any letter case.
fn kind_of(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" => Kind::Image,
        "html" | "htm" => Kind::Page,
        "md" | "markdown" | "txt" => Kind::Document,
        "json" => Kind::Chart,
        "mp3" | "wav" | "ogg" | "oga" | "opus" | "flac" | "m4a" | "aac" => Kind::Media,
        "mp4" | "m4v" | "webm" | "mkv" | "mov" => Kind::Media,
        _ => return None,
    })
}

fn parse_kind(s: &OsStr) -> Result<Kind, String> {
    Kind::ALL
        .into_iter()
        .find(|k| s == k.as_str())
        .ok_or_else(|| {
            format!(
                "unknown kind {:?}: use {}",
                s.to_string_lossy(),
                store::supported_kinds()
                    .map(Kind::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
}

/// Parse what follows `show`. `--` ends the options, for a file whose name
/// starts with a dash.
fn parse(args: &[OsString]) -> Result<Show, String> {
    let (mut kind, mut title, mut target) = (None, None, None);
    let mut options = true;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .ok_or_else(|| format!("{} needs a value; {USAGE}", arg.to_string_lossy()))
        };
        match arg.to_str() {
            Some("--") if options => options = false,
            Some("--kind") if options => kind = Some(parse_kind(value()?)?),
            Some("--title") if options => title = Some(value()?.to_string_lossy().into_owned()),
            Some(s) if options && s.starts_with('-') && s != "-" => {
                return Err(format!("unknown option {s}; {USAGE}"));
            }
            _ if target.is_some() => return Err(format!("only one file at a time; {USAGE}")),
            _ => target = Some((arg, options && arg == "-")),
        }
    }
    let Some((target, stdin)) = target.filter(|(t, _)| !t.is_empty()) else {
        return Err(USAGE.into());
    };
    if stdin {
        return match kind {
            Some(Kind::Media) => Err("media needs a file, not stdin".into()),
            Some(kind) => Ok(Show {
                kind,
                title,
                path: None,
            }),
            None => Err("reading stdin needs --kind".into()),
        };
    }
    let path = PathBuf::from(target);
    let kind = kind.or_else(|| kind_of(&path)).ok_or_else(|| {
        format!(
            "cannot tell the kind of {} from its name: pass --kind",
            path.display()
        )
    })?;
    Ok(Show {
        kind,
        title,
        path: Some(path),
    })
}

/// The exit code and what to print: the id for 0, else the message.
fn show(
    args: &[OsString],
    root: Result<PathBuf, String>,
    canvas: Option<OsString>,
) -> (i32, String) {
    let target = parse(args).and_then(|s| Ok((s, super::canvas_from_env(&root?, canvas)?)));
    let (show, canvas) = match target {
        Ok(t) => t,
        Err(e) => return (2, e),
    };
    let new = NewCard {
        kind: show.kind,
        title: show.title,
        source: Source::Cli,
        input: match show.path {
            Some(p) => Input::File(p),
            None => Input::Inline(Box::new(io::stdin())),
        },
    };
    match store::add(&canvas, new) {
        Ok(card) => (0, card.id),
        Err(e) => (1, e),
    }
}

/// Run `kansei show` with the arguments after `show`; returns the exit code.
pub fn run(args: &[OsString]) -> i32 {
    let (code, text) = show(args, super::root(), std::env::var_os(super::ENV));
    // Not println!: it panics when the reader is gone, and the card is stored.
    let _ = if code == 0 {
        writeln!(io::stdout(), "{text}")
    } else {
        writeln!(io::stderr(), "kansei: {}", text.replace(['\n', '\r'], " "))
    };
    code
}

#[cfg(test)]
mod tests {
    use super::super::store::tests::{CHART, PNG};
    use super::*;
    use std::fs;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(Into::into).collect()
    }

    fn ok(args: &[&str]) -> (Kind, Option<String>, Option<PathBuf>) {
        let s = parse(&os(args)).unwrap();
        (s.kind, s.title, s.path)
    }

    fn err(args: &[&str]) -> String {
        parse(&os(args)).unwrap_err()
    }

    #[test]
    fn infers_the_kind_from_the_extension() {
        for (kind, exts) in [
            (Kind::Image, "png jpg jpeg gif webp avif svg PNG"),
            (Kind::Page, "html htm"),
            (Kind::Document, "md markdown txt TXT"),
            (Kind::Chart, "json"),
            (Kind::Media, "mp3 wav ogg oga opus flac m4a aac"),
            (Kind::Media, "mp4 m4v webm mkv mov"),
        ] {
            for ext in exts.split(' ') {
                assert_eq!(ok(&[&format!("a/b.{ext}")]).0, kind, "{ext}");
            }
        }
        for name in ["a/b.csv", "png", ".png", "a.png/b"] {
            assert!(err(&[name]).contains("pass --kind"), "{name}");
        }
        assert_eq!(ok(&["--kind", "image", "b.csv"]).0, Kind::Image);
        assert_eq!(ok(&["--kind", "document", "b.html"]).0, Kind::Document);
    }

    #[test]
    fn parses_options_in_any_order() {
        let want = (Kind::Page, Some("My page".into()), Some("x".into()));
        assert_eq!(ok(&["--kind", "page", "--title", "My page", "x"]), want);
        assert_eq!(ok(&["x", "--title", "My page", "--kind", "page"]), want);
        assert_eq!(ok(&["--", "-a.png"]).2, Some("-a.png".into()));
        assert_eq!(ok(&["--title", "--kind", "a.png"]).1, Some("--kind".into()));
        // stdin, and a file called "-".
        assert_eq!(ok(&["--kind", "image", "-"]).2, None);
        for kind in [Kind::Chart, Kind::Document, Kind::Page] {
            assert_eq!(ok(&["--kind", kind.as_str(), "-"]), (kind, None, None));
        }
        assert_eq!(ok(&["--kind", "image", "--", "-"]).2, Some("-".into()));
    }

    #[test]
    fn usage_errors() {
        assert_eq!(err(&[]), USAGE);
        assert_eq!(err(&[""]), USAGE);
        assert_eq!(err(&["--title", "x"]), USAGE);
        assert!(err(&["--kind"]).starts_with("--kind needs a value"));
        assert!(err(&["a.png", "--title"]).starts_with("--title needs a value"));
        assert_eq!(
            err(&["--kind", "picture", "a"]),
            "unknown kind \"picture\": use image, chart, document, page, media"
        );
        assert!(err(&["--help"]).starts_with("unknown option --help"));
        assert!(err(&["a.png", "b.png"]).starts_with("only one file"));
        assert_eq!(err(&["-"]), "reading stdin needs --kind");
        assert_eq!(
            err(&["--kind", "media", "-"]),
            "media needs a file, not stdin"
        );
    }

    #[test]
    fn shows_documents_and_pages() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("canvas");
        let canvas = root.join("tab-1");
        let go = |args: &[&str]| {
            let env = Some(canvas.clone().into_os_string());
            show(&os(args), Ok(root.clone()), env)
        };
        let file = |name: &str, content: &[u8]| {
            let path = base.join(name);
            fs::write(&path, content).unwrap();
            path.to_str().unwrap().to_owned()
        };
        let notes = file("notes.md", b"# Notes");
        let plain = file("plain.TXT", b"<script>x</script>");
        // The user runs this, so the rule for the tool's path does not hold.
        let hidden = file(".notes", b"a");
        let html = file("report.html", b"<h1>Report</h1>");
        for (args, title, kind, mime) in [
            (&[&*notes][..], "notes.md", "document", "text/markdown"),
            (&[&plain], "plain.TXT", "document", "text/markdown"),
            (
                &["--kind", "document", &hidden],
                ".notes",
                "document",
                "text/markdown",
            ),
            (&[&html], "report.html", "page", "text/html"),
            (
                &["--title", "T", "--kind", "page", &notes],
                "T",
                "page",
                "text/html",
            ),
        ] {
            let (code, id) = go(args);
            assert_eq!(code, 0, "{id}");
            let json = canvas.join("cards").join(&id).join("card.json");
            let json: serde_json::Value = serde_json::from_slice(&fs::read(json).unwrap()).unwrap();
            assert_eq!(json["kind"], kind);
            assert_eq!(json["title"], title);
            assert_eq!(json["mime"], format!("{mime}; charset=utf-8"));
            assert!(json.get("render").is_none());
            assert_eq!(json["origin"], *args.last().unwrap());
            assert!(json["sha256"].is_null());
        }

        // Sparse, so nothing that size is written.
        let big = base.join("big.md");
        let f = fs::File::create(&big).unwrap();
        f.set_len(Kind::Document.cap() + 1).unwrap();
        let big = big.to_str().unwrap();
        let bad = file("bad.md", b"\xff\xfea");
        let big_page = base.join("big.htm");
        let f = fs::File::create(&big_page).unwrap();
        f.set_len(Kind::Page.cap() + 1).unwrap();
        let big_page = big_page.to_str().unwrap();
        let bad_page = file("bad.html", b"<p>\0");
        for (args, want) in [
            (
                &[big][..],
                &*format!("could not read {big}: over the 2 MiB limit"),
            ),
            (
                &[&bad],
                "not text: a document has to be UTF-8 without NUL bytes",
            ),
            (
                &[big_page],
                &*format!("could not read {big_page}: over the 4 MiB limit"),
            ),
            (
                &[&bad_page],
                "not text: a page has to be UTF-8 without NUL bytes",
            ),
        ] {
            assert_eq!(go(args), (1, want.to_owned()));
        }
        assert_eq!(store::list(&canvas).unwrap().0.len(), 5);
    }

    #[test]
    fn exit_codes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("canvas");
        let canvas = root.join("tab-1");
        let png = tmp.path().join("a.png");
        fs::write(&png, PNG).unwrap();
        let env = || Some(canvas.clone().into_os_string());
        let go = |p: &Path, env| show(&[p.into()], Ok(root.clone()), env);

        let (code, id) = go(&png, env());
        assert_eq!(code, 0);
        let (cards, _) = store::list(&canvas).unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!((&cards[0].id, cards[0].source), (&id, Source::Cli));

        let clip = tmp.path().join("a.webm");
        fs::write(&clip, b"<!doctype html>").unwrap();
        let refused = "this is not an audio or video file the canvas plays";
        assert_eq!(go(&clip, env()), (1, refused.into()));
        assert_eq!(go(&tmp.path().join("nope.mp3"), env()).0, 1);
        assert_eq!(go(&tmp.path().join("nope.png"), env()).0, 1);
        assert_eq!(
            go(&png, None),
            (
                2,
                "Not inside a Kansei tab: KANSEI_CANVAS is not set".into()
            )
        );
        assert_eq!(go(&png, Some(tmp.path().into())).0, 2);
        assert_eq!(show(&[], Ok(root.clone()), env()).0, 2);
        assert_eq!(store::list(&canvas).unwrap().0.len(), 1);

        fs::write(&clip, b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81").unwrap();
        let (code, id) = go(&clip, env());
        assert_eq!(code, 0);
        let (card, _) = store::get(&canvas, &id).unwrap();
        assert_eq!((card.kind, &*card.mime), (Kind::Media, "video/webm"));
        // The kind does not replace the extension.
        let args = ["--kind".into(), "media".into(), png.clone().into()];
        assert_eq!(show(&args, Ok(root.clone()), env()), (1, refused.into()));

        let json = tmp.path().join("a.json");
        fs::write(&json, CHART).unwrap();
        let (code, id) = go(&json, env());
        assert_eq!(code, 0);
        let (card, _) = store::get(&canvas, &id).unwrap();
        assert_eq!((card.kind, card.title.as_str()), (Kind::Chart, "a.json"));
        fs::write(&json, r#"{"type":"donut"}"#).unwrap();
        assert_eq!(
            go(&json, env()),
            (
                1,
                "type must be one of line, area, bar, scatter, pie".into()
            )
        );
        assert_eq!(store::list(&canvas).unwrap().0.len(), 3);
    }
}
