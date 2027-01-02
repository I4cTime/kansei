//! Pop-out windows: a card in a window of its own.
//!
//! A pop-out is a second webview of this app on the app's own page, which
//! renders just the card (`?popout=<canvasId>/<cardId>`). Its label starts with
//! [`PREFIX`]; `lib.rs` lets such a window call [`COMMANDS`] and nothing else,
//! and `capabilities/canvas.json` gives it no plugin. A page card never gets
//! one ([`super::pages`]).
//!
//! The NVIDIA settings are environment variables of the process, so a pop-out
//! has them like the main window, which has no other settings of its own.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use tauri::{AppHandle, Manager, Runtime, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use super::canvas_dir;
use super::store::{self, Kind};

/// What the label of every pop-out window starts with.
pub const PREFIX: &str = "canvas-";
/// The commands a pop-out may call: they read one card, put one on the
/// clipboard, or open a web link. None changes a file, and the theme comes from
/// the main window as an event.
pub const COMMANDS: [&str; 8] = [
    "canvas_card",
    "canvas_text",
    "canvas_media_info",
    "canvas_media_url",
    "canvas_path",
    "canvas_copy_image",
    "canvas_copy_png",
    "canvas_open_link",
];
const MAX_OPEN: usize = 6;
const MAX_LINK_CHARS: usize = 2000;

#[derive(Default)]
struct Inner {
    /// The number of the last label; none is used twice.
    last: u64,
    /// Canvas id, card id and label of every pop-out, also of one that is
    /// still being made.
    open: Vec<(String, String, String)>,
    /// The main window is gone, so no window may open any more.
    closing: bool,
}

/// The pop-out windows of the running app.
#[derive(Default)]
pub struct Popouts(Mutex<Inner>);

/// What [`Popouts::claim`] found.
#[derive(Debug, PartialEq, Eq)]
enum Claim {
    /// The label for a new window.
    New(String),
    /// The label of the window the card has.
    Open(String),
}

impl Popouts {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Take a label for the card before its window is made, so two calls at
    /// once cannot make two.
    fn claim(&self, canvas: &str, card: &str) -> Result<Claim, String> {
        let mut inner = self.lock();
        if inner.closing {
            return Err("Kansei is closing".into());
        }
        if let Some((.., label)) = inner.open.iter().find(|(a, b, _)| a == canvas && b == card) {
            return Ok(Claim::Open(label.clone()));
        }
        if inner.open.len() >= MAX_OPEN {
            return Err(format!("Close a pop-out window first: {MAX_OPEN} are open"));
        }
        inner.last += 1;
        let label = format!("{PREFIX}{}", inner.last);
        inner.open.push((canvas.into(), card.into(), label.clone()));
        Ok(Claim::New(label))
    }

    fn forget(&self, label: &str) {
        self.lock().open.retain(|(.., l)| l != label);
    }

    /// Forget the windows of the canvases `gone` names and return their labels.
    fn take(&self, gone: impl Fn(&str) -> bool) -> Vec<String> {
        let taken = |(canvas, ..): &mut (String, String, String)| gone(canvas);
        let taken = self.lock().open.extract_if(.., taken).collect::<Vec<_>>();
        taken.into_iter().map(|(.., label)| label).collect()
    }

    fn has(&self, label: &str) -> bool {
        self.lock().open.iter().any(|(.., l)| l == label)
    }
}

/// Close the pop-outs of the canvases `gone` names.
pub fn close_where<R: Runtime>(app: &AppHandle<R>, gone: impl Fn(&str) -> bool) {
    for label in app.state::<Popouts>().take(gone) {
        // One that is still being made is closed by [`open`].
        if let Some(window) = app.get_webview_window(&label) {
            // Only queues, so this is fine on the main thread.
            let _ = window.destroy();
        }
    }
}

/// Show a card in a window of its own, or bring the one it has to the front.
pub fn open<R: Runtime>(
    app: &AppHandle<R>,
    root: &Path,
    canvas_id: &str,
    card_id: &str,
) -> Result<(), String> {
    let (card, _) = store::get(&canvas_dir(root, canvas_id)?, card_id)?;
    if card.kind == Kind::Page {
        return Err("a page opens in a window of its own: use Open page".into());
    }
    let popouts = app.state::<Popouts>();
    let label = match popouts.claim(canvas_id, card_id)? {
        Claim::New(label) => label,
        Claim::Open(label) => {
            // None while another call is still making it.
            return app.get_webview_window(&label).map_or(Ok(()), |window| {
                window
                    .unminimize()
                    .and_then(|()| window.set_focus())
                    .map_err(|e| format!("could not show the window: {e}"))
            });
        }
    };
    // The ids have no character that means something in a URL.
    let url = format!("index.html?popout={canvas_id}%2F{card_id}");
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .title(format!(
            "{} - Kansei",
            store::plain_title(&card.title, card.kind)
        ))
        .inner_size(900.0, 700.0)
        .build()
        .map_err(|e| {
            popouts.forget(&label);
            format!("could not open the window: {e}")
        })?;
    // Its tab or the main window went away meanwhile and did not see it.
    if !popouts.has(&label) {
        let _ = window.destroy();
    }
    Ok(())
}

/// Follow the windows of the app: forget a pop-out that is gone, and take all
/// of them down with the main window. Tauri ends the app with its last window,
/// so a pop-out left open would keep it, and every pty, alive unseen.
pub fn on_window_event<R: Runtime>(app: &AppHandle<R>, label: &str, event: &WindowEvent) {
    let popouts = app.state::<Popouts>();
    match event {
        WindowEvent::Destroyed if label.starts_with(PREFIX) => popouts.forget(label),
        // First when the close is asked for, so the main window is the last
        // one; then when it is gone, which also happens without the asking.
        WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed if label == "main" => {
            popouts.lock().closing |= matches!(event, WindowEvent::Destroyed);
            close_where(app, |_| true);
        }
        _ => {}
    }
}

/// A link that may leave for the browser, as it is opened.
fn checked_link(link: &str) -> Result<Url, String> {
    if link.chars().count() > MAX_LINK_CHARS {
        return Err(format!(
            "the link is longer than {MAX_LINK_CHARS} characters"
        ));
    }
    let url = Url::parse(link).map_err(|_| "this is not a web link")?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only http and https links can be opened".into());
    }
    // `https://bank.example@evil.example` reads as another site.
    if !url.username().is_empty() || url.password().is_some() {
        return Err("a link with a user name in it is not opened".into());
    }
    Ok(url)
}

/// Open a web link in the user's browser.
pub fn open_link(link: &str) -> Result<(), String> {
    let url = checked_link(link)?;
    tauri_plugin_opener::open_url(url.as_str(), None::<&str>)
        .map_err(|e| format!("could not open the browser: {e}"))
}

#[cfg(test)]
mod tests {
    use super::super::store::tests::{PNG, inline, of_kind};
    use super::*;
    use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};

    const CARD: &str = "1798675200000-0a1b2c3d";

    fn app() -> tauri::App<MockRuntime> {
        mock_builder()
            .manage(Popouts::default())
            .build(mock_context(noop_assets()))
            .unwrap()
    }

    fn labels(app: &AppHandle<MockRuntime>) -> Vec<String> {
        let mut all: Vec<_> = app.webview_windows().into_keys().collect();
        all.sort();
        all
    }

    #[test]
    fn a_card_has_one_window_and_six_are_the_most() {
        let popouts = Popouts::default();
        let new = |n: u32| Ok(Claim::New(format!("canvas-{n}")));
        assert_eq!(popouts.claim("a", CARD), new(1));
        assert_eq!(popouts.claim("a", CARD), Ok(Claim::Open("canvas-1".into())));
        for n in 2..=6 {
            assert_eq!(popouts.claim(&format!("tab-{n}"), CARD), new(n));
        }
        assert_eq!(
            popouts.claim("b", CARD),
            Err("Close a pop-out window first: 6 are open".into())
        );
        // One that is open can still be asked for.
        assert!(popouts.claim("a", CARD).is_ok());
        popouts.forget("canvas-1");
        assert_eq!(popouts.claim("a", CARD), new(7));
    }

    #[test]
    fn opens_every_kind_but_a_page() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("tab-1");
        let image = store::add(&canvas, inline(PNG)).unwrap();
        let text = store::add(&canvas, of_kind(Kind::Document, b"# a")).unwrap();
        let page = store::add(&canvas, of_kind(Kind::Page, b"<p>")).unwrap();
        let app = app();
        let app = app.handle();
        let go = |id: &str| open(app, tmp.path(), "tab-1", id);

        assert_eq!(go(&image.id), Ok(()));
        assert_eq!(go(&image.id), Ok(()));
        assert_eq!(go(&text.id), Ok(()));
        assert_eq!(labels(app), ["canvas-1", "canvas-2"]);
        let window = app.get_webview_window("canvas-1").unwrap();
        assert_eq!(
            window.url().unwrap().query(),
            Some(&*format!("popout=tab-1%2F{}", image.id))
        );

        assert!(go(&page.id).unwrap_err().contains("Open page"));
        assert_eq!(go(CARD).unwrap_err(), "This card was deleted");
        assert_eq!(go("../x").unwrap_err(), "bad card id");
        assert!(open(app, tmp.path(), "../x", &image.id).is_err());
        assert_eq!(labels(app).len(), 2);
    }

    #[test]
    fn the_main_window_takes_the_pop_outs_with_it() {
        let app = app();
        let app = app.handle();
        let popouts = app.state::<Popouts>();
        popouts.claim("a", CARD).unwrap();
        popouts.claim("b", CARD).unwrap();
        on_window_event(app, "canvas-1", &WindowEvent::Focused(true));
        assert_eq!(popouts.lock().open.len(), 2);
        on_window_event(app, "canvas-1", &WindowEvent::Destroyed);
        assert_eq!(popouts.lock().open.len(), 1);
        // A pop-out that closes takes nothing with it.
        assert!(!popouts.lock().closing);

        on_window_event(app, "main", &WindowEvent::Destroyed);
        assert_eq!(popouts.claim("c", CARD), Err("Kansei is closing".into()));
    }

    #[test]
    fn closing_main_destroys_every_pop_out() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("tab-1");
        let app = app();
        let app = app.handle();
        WebviewWindowBuilder::new(app, "main", Default::default())
            .build()
            .unwrap();
        let card = store::add(&canvas, inline(PNG)).unwrap();
        let go = || open(app, tmp.path(), "tab-1", &card.id);
        go().unwrap();
        assert_eq!(labels(app), ["canvas-1", "main"]);
        // The mock runtime sends no events and keeps the window, so what shows
        // is that the pop-out was given up.
        on_window_event(app, "main", &WindowEvent::Destroyed);
        assert!(app.state::<Popouts>().lock().open.is_empty());
        assert_eq!(go(), Err("Kansei is closing".into()));
    }

    #[test]
    fn a_closed_tab_takes_its_pop_outs_with_it() {
        let app = app();
        let app = app.handle();
        let popouts = app.state::<Popouts>();
        for (canvas, n) in [("a", 1), ("b", 2), ("a", 3)] {
            let card = format!("{n}");
            popouts.claim(canvas, &card).unwrap();
        }
        close_where(app, |canvas| canvas == "a");
        assert!(popouts.has("canvas-2"));
        assert!(!popouts.has("canvas-1") && !popouts.has("canvas-3"));
        assert_eq!(popouts.claim("a", "1"), Ok(Claim::New("canvas-4".into())));
    }

    #[test]
    fn only_plain_web_links_are_opened() {
        for (link, as_opened) in [
            ("https://example.com", "https://example.com/"),
            ("HTTP://Example.com/a?b=c#d", "http://example.com/a?b=c#d"),
            ("https://example.com/@user", "https://example.com/@user"),
            ("https://example.com/a b", "https://example.com/a%20b"),
        ] {
            assert_eq!(checked_link(link).unwrap().as_str(), as_opened);
        }
        let long = |n: usize| format!("https://example.com/{}", "a".repeat(n - 20));
        assert!(checked_link(&long(2000)).is_ok());
        for bad in [
            "",
            "example.com",
            "/etc/passwd",
            "--help",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,x",
            "mailto:a@example.com",
            "ssh://example.com",
            "kcanvas://localhost/a",
            "https://",
            "https://user@example.com",
            "https://user:word@example.com",
            "https://:word@example.com",
            "https:\\\\good.example@example.com",
            &long(2001),
        ] {
            assert!(checked_link(bad).is_err(), "{bad}");
        }
    }
}
