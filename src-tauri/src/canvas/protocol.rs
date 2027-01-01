//! The `kcanvas` URI scheme: card content for the webview.
//!
//! `kcanvas://localhost/<canvasId>/<cardId>/asset` answers GET and HEAD with
//! the stored file. Both ids are checked against their rules, so no path from
//! a URL ever reaches the file system; everything else is a 404.

use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::thread;

use tauri::http::header::{
    ALLOW, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS,
};
use tauri::http::{HeaderValue, Method, Request, Response, StatusCode};
use tauri::{Runtime, UriSchemeContext, UriSchemeResponder};

use super::store::{self, Kind, Render};
use super::{page, valid_canvas_id, valid_card_id};

pub const SCHEME: &str = "kcanvas";
/// Assets read at a time: each may take 32 MiB of memory.
const WORKERS: usize = 4;
/// On every asset that is not a page. An `<img>` ignores it; an SVG opened as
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

fn respond(root: &Path, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let head = req.method() == Method::HEAD;
    if !head && req.method() != Method::GET {
        let mut res = plain(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
        res.headers_mut()
            .insert(ALLOW, HeaderValue::from_static("GET, HEAD"));
        return res;
    }
    let mut res = match parse(req.uri().path()) {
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

/// The stored file under the card's own type. None when there is none.
fn asset(canvas: &Path, card: &str) -> Option<Response<Vec<u8>>> {
    let (card, dir) = store::get(canvas, card).ok()?;
    let csp = match card.kind {
        Kind::Image => ASSET_CSP,
        // The card alone decides whether scripts run, not the request.
        Kind::Page => page::policy(card.render == Some(Render::Auto)),
        // The pane reads the first two as text (`canvas_text`).
        Kind::Chart | Kind::Document | Kind::Media => return None,
    };
    let mime = HeaderValue::from_str(&card.mime).ok()?;
    let mut res = Response::new(store::read_asset(&card, &dir).ok()?);
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, mime);
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(csp));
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
    _ctx: UriSchemeContext<'_, R>,
    req: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    static QUEUE: LazyLock<mpsc::Sender<Job>> = LazyLock::new(|| worker_queue(WORKERS));
    let job = Box::new(move || {
        responder.respond(match super::root() {
            Ok(root) => respond(&root, &req),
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
    use super::super::store::tests::{
        CHART, PNG, SVG, each_hostile_file, in_time, inline, of_kind,
    };
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    const CARD: &str = "1798675200000-0a1b2c3d";

    fn request(method: Method, uri: &str) -> Request<Vec<u8>> {
        Request::builder()
            .method(method)
            .uri(uri)
            .body(Vec::new())
            .unwrap()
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
    fn a_page_is_served_with_the_policy_of_its_card() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("tab-1");
        let add = |html: &str| store::add(&canvas, of_kind(Kind::Page, html.as_bytes())).unwrap();
        for (card, policy) in [
            (add("<p>x</p>"), page::STATIC_PAGE_CSP),
            (add("<script>x</script>"), page::PAGE_CSP),
        ] {
            let uri = format!("kcanvas://localhost/tab-1/{}/asset", card.id);
            // Nothing in the request changes the policy.
            for (method, query) in [
                (Method::GET, ""),
                (Method::HEAD, ""),
                (Method::GET, "?render=ask"),
                (Method::GET, "?render=auto"),
            ] {
                let head = method == Method::HEAD;
                let res = respond(tmp.path(), &request(method, &format!("{uri}{query}")));
                assert_eq!(res.status(), 200);
                let h = res.headers();
                assert_eq!(h["content-security-policy"], policy);
                assert_eq!(h.get_all("content-security-policy").iter().count(), 1);
                assert_eq!(h["content-type"], "text/html; charset=utf-8");
                assert_eq!(h["x-content-type-options"], "nosniff");
                assert_eq!(h["cache-control"], "max-age=31536000, immutable");
                let body = std::str::from_utf8(res.body()).unwrap();
                assert_eq!(body.contains(&format!("content=\"{policy}\"")), !head);
            }
        }

        // A card changed to "auto" gets the policy without scripts.
        let card = add("<script>x</script>");
        let uri = format!("kcanvas://localhost/tab-1/{}/asset", card.id);
        let json = canvas.join("cards").join(&card.id).join("card.json");
        let good = fs::read_to_string(&json).unwrap();
        fs::write(&json, good.replace("\"ask\"", "\"auto\"")).unwrap();
        let res = respond(tmp.path(), &request(Method::GET, &uri));
        assert_eq!(
            res.headers()["content-security-policy"],
            page::STATIC_PAGE_CSP
        );
        // Another type is not served.
        fs::write(&json, good.replace("text/html", "text/xml")).unwrap();
        let res = respond(tmp.path(), &request(Method::GET, &uri));
        assert_eq!(res.status(), 404);
    }

    #[test]
    fn charts_and_documents_are_not_served() {
        let tmp = tempfile::tempdir().unwrap();
        for (kind, content) in [(Kind::Chart, CHART), (Kind::Document, "# a")] {
            let new = of_kind(kind, content.as_bytes());
            let card = store::add(&tmp.path().join("tab-1"), new).unwrap();
            let uri = format!("kcanvas://localhost/tab-1/{}/asset", card.id);
            let res = respond(tmp.path(), &request(Method::GET, &uri));
            assert_eq!(res.status(), 404);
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
