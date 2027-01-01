//! The `kcanvas` URI scheme: card content for the webview.
//!
//! `kcanvas://localhost/<canvasId>/<cardId>/asset` answers GET and HEAD with
//! the stored file. Both ids are checked against their rules, so no path from
//! a URL ever reaches the file system; everything else is a 404.

use std::fs;
use std::path::Path;

use tauri::http::header::{ALLOW, CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use tauri::http::{HeaderValue, Method, Request, Response, StatusCode};
use tauri::{Runtime, UriSchemeContext, UriSchemeResponder};

use super::store::{self, Kind};
use super::{valid_canvas_id, valid_card_id};

pub const SCHEME: &str = "kcanvas";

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
    match card.kind {
        Kind::Image => {}
        // A page needs its CSP before it may be served; the others come with
        // their own stages.
        Kind::Chart | Kind::Document | Kind::Page | Kind::Media => return None,
    }
    let mime = HeaderValue::from_str(&card.mime).ok()?;
    let mut res = Response::new(fs::read(dir.join("asset")).ok()?);
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, mime);
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    // A card never changes.
    h.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("max-age=31536000, immutable"),
    );
    Some(res)
}

/// The scheme handler. WebKitGTK calls it on the GTK main thread, so the file
/// is read on a worker.
pub fn handle<R: Runtime>(
    _ctx: UriSchemeContext<'_, R>,
    req: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    tauri::async_runtime::spawn_blocking(move || {
        responder.respond(match super::root() {
            Ok(root) => respond(&root, &req),
            Err(_) => not_found(),
        });
    });
}

#[cfg(test)]
mod tests {
    use super::super::store::tests::{PNG, inline};
    use super::*;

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
            ("image/png", "image/png\\r\\nX-Evil: 1"),
            ("\"kind\":\"image\"", "\"kind\":\"page\""),
        ] {
            fs::write(&json, good.replace(from, to)).unwrap();
            let res = respond(tmp.path(), &request(Method::GET, &uri));
            assert_eq!(res.status(), 404, "{to}");
        }
    }
}
