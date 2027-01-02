//! The `kcanvas` URI scheme: card content for the webview.
//!
//! `kcanvas://localhost/<canvasId>/<cardId>/asset` answers GET and HEAD with
//! the stored file. Both ids are checked against their rules, so no path from
//! a URL ever reaches the file system; everything else is a 404. So is a card
//! that is not the one of the pop-out window that asks.

use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::thread;

use tauri::http::header::{
    ALLOW, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS,
};
use tauri::http::{HeaderValue, Method, Request, Response, StatusCode};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

use super::popout::Popouts;
use super::store::{self, Kind};
use super::{valid_canvas_id, valid_card_id};

pub const SCHEME: &str = "kcanvas";
/// Assets read at a time: each may take 32 MiB of memory.
const WORKERS: usize = 4;
/// On every asset. An `<img>` ignores it; an SVG opened as
/// a document runs nothing and loads nothing.
const ASSET_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox";

/// What a URL may name below a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Asset,
}

/// A parsed URL path; the ids are valid.
#[derive(Debug, PartialEq, Eq)]
struct Target<'a> {
    canvas: &'a str,
    card: &'a str,
    part: Part,
}

/// Exactly `/<canvasId>/<cardId>/<part>`. The path is not percent-decoded: a
/// valid id never needs escaping, and an escaped one fails the id rule.
fn parse(path: &str) -> Option<Target<'_>> {
    let mut segments = path.strip_prefix('/')?.split('/');
    let (canvas, card) = (segments.next()?, segments.next()?);
    let part = match segments.next()? {
        "asset" => Part::Asset,
        _ => return None,
    };
    (segments.next().is_none() && valid_canvas_id(canvas) && valid_card_id(card))
        .then_some(Target { canvas, card, part })
}

fn plain(status: StatusCode, body: &str) -> Response<Vec<u8>> {
    let mut res = Response::new(body.as_bytes().to_vec());
    *res.status_mut() = status;
    res.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    res
}

fn not_found() -> Response<Vec<u8>> {
    plain(StatusCode::NOT_FOUND, "not found")
}

/// The answer for the webview with this label. A card it may not have is a miss
/// like any other, so nothing says that the card exists.
fn respond(
    popouts: &Popouts,
    label: &str,
    root: &Path,
    req: &Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let head = req.method() == Method::HEAD;
    if !head && req.method() != Method::GET {
        let mut res = plain(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
        res.headers_mut()
            .insert(ALLOW, HeaderValue::from_static("GET, HEAD"));
        return res;
    }
    let own = |t: &Target| popouts.check_card(label, t.canvas, t.card).is_ok();
    let mut res = match parse(req.uri().path()).filter(own) {
        Some(t) => match t.part {
            Part::Asset => asset(&root.join(t.canvas), t.card),
        },
        None => None,
    }
    .unwrap_or_else(not_found);
    if head {
        res.body_mut().clear();
    }
    res
}

/// The stored image under the card's own type, which is an image type and never
/// HTML (`read_card` checks). None when there is none, and for every other kind.
fn asset(canvas: &Path, card: &str) -> Option<Response<Vec<u8>>> {
    let (card, dir) = store::get(canvas, card).ok()?;
    match card.kind {
        Kind::Image => {}
        // The pane reads the first two as text (`canvas_text`). A page would
        // run in this webview, next to the app's commands.
        Kind::Chart | Kind::Document | Kind::Page | Kind::Media => return None,
    }
    let mime = HeaderValue::from_str(&card.mime).ok()?;
    let mut res = Response::new(store::read_asset(&card, &dir).ok()?);
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, mime);
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(ASSET_CSP));
    // A card never changes.
    h.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("max-age=31536000, immutable"),
    );
    Some(res)
}

type Job = Box<dyn FnOnce() + Send>;

/// A queue served by `n` threads, so a pane full of images neither reads them
/// all at once nor parks a thread for each one that waits.
fn worker_queue(n: usize) -> mpsc::Sender<Job> {
    let (tx, rx) = mpsc::channel::<Job>();
    let rx = Arc::new(Mutex::new(rx));
    for i in 0..n {
        let rx = rx.clone();
        let spawned = thread::Builder::new()
            .name(format!("kcanvas-{i}"))
            .spawn(move || {
                loop {
                    // The lock is released before the job runs.
                    let job = rx.lock().unwrap_or_else(|p| p.into_inner()).recv();
                    let Ok(job) = job else { break };
                    job();
                }
            });
        if let Err(e) = spawned {
            crate::watchdog::note(&format!("canvas: could not start a reader: {e}"));
        }
    }
    tx
}

/// The scheme handler. WebKitGTK calls it on the GTK main thread, so the file
/// is read, and the answer given, on a worker.
pub fn handle<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    req: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    static QUEUE: LazyLock<mpsc::Sender<Job>> = LazyLock::new(|| worker_queue(WORKERS));
    // wry looks the label up for every request; it is empty when the webview is
    // gone, and then nothing is served.
    let (app, label) = (ctx.app_handle().clone(), ctx.webview_label().to_owned());
    let job = Box::new(move || {
        responder.respond(match super::root() {
            Ok(root) => respond(&app.state::<Popouts>(), &label, &root, &req),
            Err(_) => not_found(),
        });
    });
    if let Err(unsent) = QUEUE.send(job) {
        // No worker could be started: late is better than never.
        (unsent.0)();
    }
}

#[cfg(test)]
mod tests {
    use super::super::media::tests::MP4;
    use super::super::popout;
    use super::super::store::tests::{
        CHART, PNG, SVG, each_hostile_file, in_time, inline, media_file, of_kind,
    };
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tauri::test::{mock_builder, mock_context, noop_assets};

    const CARD: &str = "1798675200000-0a1b2c3d";

    fn request(method: Method, uri: &str) -> Request<Vec<u8>> {
        Request::builder()
            .method(method)
            .uri(uri)
            .body(Vec::new())
            .unwrap()
    }

    /// What the main window gets.
    fn respond(root: &Path, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
        super::respond(&Popouts::default(), "main", root, req)
    }

    #[test]
    fn a_pop_out_gets_its_own_card_only() {
        let tmp = tempfile::tempdir().unwrap();
        let add = |canvas: &str| {
            let card = store::add(&tmp.path().join(canvas), inline(PNG)).unwrap();
            (canvas.to_owned(), card.id)
        };
        let (own, sibling, other) = (add("tab-1"), add("tab-1"), add("tab-2"));
        let mixed = ("tab-2".to_owned(), own.1.clone());
        let missing = ("tab-1".to_owned(), CARD.to_owned());
        let app = mock_builder()
            .manage(Popouts::default())
            .build(mock_context(noop_assets()))
            .unwrap();
        for (canvas, card) in [&own, &other] {
            popout::open(app.handle(), tmp.path(), canvas, card).unwrap();
        }
        let popouts = app.state::<Popouts>();
        let get = |label: &str, method: Method, (canvas, card): &(String, String)| {
            let uri = format!("kcanvas://localhost/{canvas}/{card}/asset");
            super::respond(&popouts, label, tmp.path(), &request(method, &uri))
        };

        for (label, card) in [("canvas-1", &own), ("canvas-2", &other)] {
            let res = get(label, Method::GET, card);
            assert_eq!((res.status().as_u16(), &res.body()[..]), (200, PNG));
            assert_eq!(get(label, Method::HEAD, card).status(), 200);
        }
        for card in [&own, &sibling, &other] {
            assert_eq!(get("main", Method::GET, card).body(), PNG);
        }

        // A refusal is, to the last header, the answer for a card that is not
        // there.
        let refused = |label: &str, card: &(String, String)| {
            for method in [Method::GET, Method::HEAD] {
                let (res, miss) = (
                    get(label, method.clone(), card),
                    get("main", method, &missing),
                );
                assert_eq!(res.status(), 404, "{label} {card:?}");
                assert_eq!(res.headers(), miss.headers());
                assert_eq!(res.body(), miss.body());
            }
        };
        for card in [&sibling, &other, &mixed, &missing] {
            refused("canvas-1", card);
        }
        refused("canvas-2", &own);
        for label in ["", "page", "Main", "canvas-", "canvas-9"] {
            refused(label, &own);
        }
    }

    #[test]
    fn parses_only_a_card_asset() {
        assert_eq!(
            parse(&format!("/tab-1/{CARD}/asset")),
            Some(Target {
                canvas: "tab-1",
                card: CARD,
                part: Part::Asset
            })
        );
        for bad in [
            String::new(),
            "/".into(),
            "/tab-1".into(),
            format!("/tab-1/{CARD}"),
            format!("/tab-1/{CARD}/"),
            format!("/tab-1/{CARD}/asset/"),
            format!("/tab-1/{CARD}/asset/x"),
            format!("/tab-1/{CARD}/card.json"),
            format!("/tab-1/{CARD}/media"),
            format!("//tab-1/{CARD}/asset"),
            format!("tab-1/{CARD}/asset"),
            format!("/../{CARD}/asset"),
            format!("/%2e%2e/{CARD}/asset"),
            format!("/tab%2F1/{CARD}/asset"),
            "/tab-1/../asset".into(),
            "/tab-1/cards/asset".into(),
            format!("/tab-1/.tmp-{CARD}/asset"),
        ] {
            assert_eq!(parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn serves_an_image_with_its_headers() {
        let tmp = tempfile::tempdir().unwrap();
        let card = store::add(&tmp.path().join("tab-1"), inline(PNG)).unwrap();
        let uri = format!("kcanvas://localhost/tab-1/{}/asset", card.id);

        let res = respond(tmp.path(), &request(Method::GET, &uri));
        assert_eq!(res.status(), 200);
        assert_eq!(res.body(), PNG);
        assert_eq!(res.headers()["content-type"], "image/png");
        assert_eq!(res.headers()["x-content-type-options"], "nosniff");
        assert_eq!(
            res.headers()["cache-control"],
            "max-age=31536000, immutable"
        );

        let res = respond(tmp.path(), &request(Method::HEAD, &uri));
        assert_eq!(res.status(), 200);
        assert!(res.body().is_empty());
        assert_eq!(res.headers()["content-type"], "image/png");

        for method in [Method::POST, Method::PUT, Method::DELETE, Method::OPTIONS] {
            let res = respond(tmp.path(), &request(method, &uri));
            assert_eq!(res.status(), 405);
            assert_eq!(res.headers()["allow"], "GET, HEAD");
        }
        store::delete(&tmp.path().join("tab-1"), &card.id).unwrap();
        let res = respond(tmp.path(), &request(Method::GET, &uri));
        assert_eq!(res.status(), 404);
    }

    #[test]
    fn a_hostile_card_json_is_not_served() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("tab-1");
        let card = store::add(&canvas, inline(PNG)).unwrap();
        let json = canvas.join("cards").join(&card.id).join("card.json");
        let uri = format!("kcanvas://localhost/tab-1/{}/asset", card.id);
        let good = fs::read_to_string(&json).unwrap();
        for (from, to) in [
            ("image/png", "text/html"),
            ("image/png", "image/png\\r\\nX-Evil: 1"),
            ("\"kind\":\"image\"", "\"kind\":\"page\""),
        ] {
            fs::write(&json, good.replace(from, to)).unwrap();
            let res = respond(tmp.path(), &request(Method::GET, &uri));
            assert_eq!(res.status(), 404, "{to}");
        }
    }

    #[test]
    fn an_svg_is_served_inert() {
        let tmp = tempfile::tempdir().unwrap();
        let card = store::add(&tmp.path().join("tab-1"), inline(SVG.as_bytes())).unwrap();
        let uri = format!("kcanvas://localhost/tab-1/{}/asset", card.id);
        for method in [Method::GET, Method::HEAD] {
            let res = respond(tmp.path(), &request(method, &uri));
            assert_eq!(res.headers()["content-type"], "image/svg+xml");
            assert_eq!(
                res.headers()["content-security-policy"],
                "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox"
            );
        }
    }

    #[test]
    fn only_images_are_served_and_never_html() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("tab-1");
        let refused = |id: &str, what: &str| {
            let uri = |part: &str| format!("kcanvas://localhost/tab-1/{id}/{part}");
            for (method, uri) in [
                (Method::GET, uri("asset")),
                (Method::HEAD, uri("asset")),
                (Method::GET, uri("media")),
                (Method::HEAD, uri("media")),
            ] {
                let res = respond(tmp.path(), &request(method, &uri));
                assert_eq!(res.status(), 404, "{what}");
                let mime = res.headers().get("content-type");
                assert!(mime.is_none_or(|m| m != "text/html"), "{what}");
                assert!(!res.body().starts_with(b"<"), "{what}");
            }
        };
        for (kind, content) in [(Kind::Chart, CHART), (Kind::Document, "<p># a</p>")] {
            let card = store::add(&canvas, of_kind(kind, content.as_bytes())).unwrap();
            refused(&card.id, kind.as_str());
        }

        // Media has a listener of its own (`media_server`), and one planted as
        // an asset is no image either.
        let clip = tmp.path().join("clip.mp4");
        fs::write(&clip, MP4).unwrap();
        let card = store::add(&canvas, media_file(&clip)).unwrap();
        refused(&card.id, "media");
        fs::write(canvas.join("cards").join(&card.id).join("asset"), PNG).unwrap();
        refused(&card.id, "media with an asset");

        // Written by hand, or by a build that had pages.
        let card = store::add(&canvas, of_kind(Kind::Document, b"<p>x</p>")).unwrap();
        let file = canvas.join("cards").join(&card.id).join("card.json");
        let good: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        for kind in Kind::ALL {
            for mime in ["text/html", "text/html; charset=utf-8", "image/png"] {
                for render in ["auto", "ask"] {
                    if kind == Kind::Image && mime == "image/png" {
                        continue;
                    }
                    let mut json = good.clone();
                    json["kind"] = kind.as_str().into();
                    json["mime"] = mime.into();
                    json["render"] = render.into();
                    fs::write(&file, json.to_string()).unwrap();
                    refused(&card.id, &json.to_string());
                }
            }
        }
    }

    #[test]
    fn links_and_special_files_are_not_served() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("tab-1");
        let card = store::add(&canvas, inline(PNG)).unwrap();
        let dir = canvas.join("cards").join(&card.id);
        let uri = format!("kcanvas://localhost/tab-1/{}/asset", card.id);
        let status = || {
            let (root, uri) = (tmp.path().to_path_buf(), uri.clone());
            in_time(move || respond(&root, &request(Method::GET, &uri)).status())
        };
        assert_eq!(status(), 200);
        for name in ["asset", "card.json"] {
            let (file, good) = (dir.join(name), tmp.path().join(name));
            fs::copy(&file, &good).unwrap();
            each_hostile_file(&file, &good, Kind::Image.cap(), |what| {
                assert_eq!(status(), 404, "{name}: {what}");
            });
            fs::copy(&good, &file).unwrap();
            assert_eq!(status(), 200);
        }
        // The card dir, then cards/, moved away and linked back.
        for (i, p) in [dir, canvas.join("cards")].iter().enumerate() {
            let away = tmp.path().join(format!("away-{i}"));
            fs::rename(p, &away).unwrap();
            std::os::unix::fs::symlink(&away, p).unwrap();
            assert_eq!(status(), 404);
            fs::remove_file(p).unwrap();
            fs::rename(&away, p).unwrap();
            assert_eq!(status(), 200);
        }
    }

    #[test]
    fn the_queue_runs_everything_at_most_four_at_a_time() {
        let queue = worker_queue(WORKERS);
        let (tx, rx) = mpsc::channel();
        let running = Arc::new(AtomicUsize::new(0));
        for _ in 0..16 {
            let (tx, running) = (tx.clone(), running.clone());
            let job: Job = Box::new(move || {
                let n = running.fetch_add(1, Ordering::SeqCst) + 1;
                thread::sleep(Duration::from_millis(20));
                running.fetch_sub(1, Ordering::SeqCst);
                tx.send(n).unwrap();
            });
            assert!(queue.send(job).is_ok());
        }
        let most = (0..16)
            .map(|_| rx.recv_timeout(Duration::from_secs(10)).unwrap())
            .max()
            .unwrap();
        // Side by side, never more than four; a busy machine may do fewer.
        assert!((2..=WORKERS).contains(&most), "{most}");
    }
}
