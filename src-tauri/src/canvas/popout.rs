//! Pop-out windows: a card in a window of its own.
//!
//! A pop-out is a second webview of this app on the app's own page, which
//! renders just the card (`?popout=<canvasId>/<cardId>`). Its label starts with
//! [`PREFIX`]; `lib.rs` lets such a window call [`COMMANDS`] and nothing else,
//! and only for its own card ([`check_card`]). A page card never gets one
//! ([`super::pages`]).
//!
//! `capabilities/canvas.json` gives it no permission at all: an event listener
//! would hear every terminal, and the main window acts on events. What a
//! pop-out has to know comes over the channel it hands to [`subscribe`].
//!
//! The NVIDIA settings are environment variables of the process, so a pop-out
//! has them like the main window, which has no other settings of its own.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use tauri::ipc::Channel;
use tauri::{
    AppHandle, Config, Manager, Runtime, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};

use super::canvas_dir;
use super::store::{self, Kind};

/// What the label of every pop-out window starts with.
pub const PREFIX: &str = "canvas-";
/// The commands a pop-out may call: they read one card, put one on the
/// clipboard, open a web link, or subscribe to what changes. None changes a
/// file.
pub const COMMANDS: [&str; 9] = [
    "canvas_card",
    "canvas_text",
    "canvas_media_info",
    "canvas_media_url",
    "canvas_path",
    "canvas_copy_image",
    "canvas_copy_png",
    "canvas_open_link",
    "canvas_popout_feed",
];
const MAX_OPEN: usize = 6;
const MAX_LINK_CHARS: usize = 2000;
/// A pop-out opens one link in this time: a script in it could otherwise fill
/// the browser with tabs.
const LINK_PAUSE: Duration = Duration::from_secs(1);
/// A theme message has fewer bytes than this. Tauri hands a channel message
/// below 8192 bytes straight to the page, and lets the page fetch a larger one.
const MAX_THEME_MESSAGE: usize = 6 * 1024;

/// What a pop-out hears over its channel.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PopoutEvent {
    /// The theme of the main window, as the main window gave it.
    Theme { theme: Value },
    /// The canvas of the window gained or lost cards.
    Changed,
}

type Feed = Channel<PopoutEvent>;

struct Popout {
    canvas: String,
    card: String,
    label: String,
    /// None until its page has subscribed.
    feed: Option<Feed>,
    last_link: Option<Instant>,
}

#[derive(Default)]
struct Inner {
    /// The number of the last label; none is used twice.
    last: u64,
    /// Every pop-out, also one that is still being made.
    open: Vec<Popout>,
    /// The last theme the main window applied, as the message for the next
    /// pop-out.
    theme: Option<PopoutEvent>,
    /// The main window is gone, so no window may open any more.
    closing: bool,
}

/// The pop-out windows of the running app.
#[derive(Default)]
pub struct Popouts {
    inner: Mutex<Inner>,
    /// Held while messages are chosen and sent, so every window gets them in
    /// one order. Always taken before `inner`, which is free again by the time
    /// of the send: a send can wait for the main thread, and the main thread
    /// takes `inner` in [`on_window_event`]. So never take this one there.
    sending: Mutex<()>,
}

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
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Send what `choose` takes out of the state, in the order of the calls.
    fn send<T>(&self, choose: impl FnOnce(&mut Inner) -> (Vec<Feed>, Option<PopoutEvent>, T)) -> T {
        let _turn = self.sending.lock().unwrap_or_else(|p| p.into_inner());
        let (feeds, event, rest) = choose(&mut self.lock());
        if let Some(event) = event {
            for feed in feeds {
                // Fails only for a window that is going away.
                let _ = feed.send(event.clone());
            }
        }
        rest
    }

    /// Take a label for the card before its window is made, so two calls at
    /// once cannot make two.
    fn claim(&self, canvas: &str, card: &str) -> Result<Claim, String> {
        let mut inner = self.lock();
        if inner.closing {
            return Err("Kansei is closing".into());
        }
        let has_card = |p: &&Popout| p.canvas == canvas && p.card == card;
        if let Some(popout) = inner.open.iter().find(has_card) {
            return Ok(Claim::Open(popout.label.clone()));
        }
        if inner.open.len() >= MAX_OPEN {
            return Err(format!("Close a pop-out window first: {MAX_OPEN} are open"));
        }
        inner.last += 1;
        let label = format!("{PREFIX}{}", inner.last);
        inner.open.push(Popout {
            canvas: canvas.into(),
            card: card.into(),
            label: label.clone(),
            feed: None,
            last_link: None,
        });
        Ok(Claim::New(label))
    }

    fn forget(&self, label: &str) {
        self.take(|p| p.label == label);
    }

    /// Forget the windows `gone` names and return their labels. Their channels
    /// end here, which runs a script in the window, so not under the lock.
    fn take(&self, gone: impl Fn(&Popout) -> bool) -> Vec<String> {
        let taken = self
            .lock()
            .open
            .extract_if(.., |p| gone(p))
            .collect::<Vec<_>>();
        taken.into_iter().map(|p| p.label).collect()
    }

    fn has(&self, label: &str) -> bool {
        self.lock().open.iter().any(|p| p.label == label)
    }

    /// Whether the window with this label may ask for this card: the main
    /// window for any, a pop-out for the one it was opened for.
    pub fn check_card(&self, label: &str, canvas: &str, card: &str) -> Result<(), String> {
        let own = |p: &Popout| p.label == label && p.canvas == canvas && p.card == card;
        if label == "main" || self.lock().open.iter().any(own) {
            Ok(())
        } else {
            Err("not this window's card".into())
        }
    }

    /// Whether the window with this label may open a link `now`; if so, its
    /// pause starts.
    fn take_link(&self, label: &str, now: Instant) -> Result<(), String> {
        if label == "main" {
            return Ok(());
        }
        let mut inner = self.lock();
        let popout = find(&mut inner.open, label)?;
        if popout
            .last_link
            .is_some_and(|last| now.duration_since(last) < LINK_PAUSE)
        {
            return Err("Wait a moment before opening another link".into());
        }
        popout.last_link = Some(now);
        Ok(())
    }

    fn subscribe(&self, label: &str, feed: Feed) -> Result<(), String> {
        // The channel this one replaces, or this one when it is refused, is
        // dropped out here: that runs a script in the window too.
        let replaced = self.send(|inner| match find(&mut inner.open, label) {
            Ok(popout) => {
                let old = popout.feed.replace(feed.clone());
                (vec![feed.clone()], inner.theme.clone(), Ok(old))
            }
            Err(e) => (Vec::new(), None, Err(e)),
        });
        replaced.map(drop)
    }

    /// Keep the theme for later pop-outs and send it to the open ones.
    pub fn set_theme(&self, theme: Value) -> Result<(), String> {
        let event = PopoutEvent::Theme { theme };
        let message = serde_json::to_vec(&event).map_err(|e| format!("bad theme: {e}"))?;
        if message.len() >= MAX_THEME_MESSAGE {
            return Err("theme too large".into());
        }
        self.send(|inner| {
            inner.theme = Some(event.clone());
            let feeds = inner.open.iter().filter_map(|p| p.feed.clone());
            (feeds.collect(), Some(event), ())
        });
        Ok(())
    }

    /// Tell the pop-outs of a canvas that it changed.
    pub fn changed(&self, canvas: &str) {
        self.send(|inner| {
            let of_canvas = inner.open.iter().filter(|p| p.canvas == canvas);
            let feeds = of_canvas.filter_map(|p| p.feed.clone());
            (feeds.collect(), Some(PopoutEvent::Changed), ())
        });
    }
}

fn find<'a>(open: &'a mut [Popout], label: &str) -> Result<&'a mut Popout, String> {
    open.iter_mut()
        .find(|p| p.label == label)
        .ok_or_else(|| "not a pop-out window".into())
}

/// Refuse a command that names another card than the one of the pop-out that
/// calls it. Every command in [`COMMANDS`] that names a card starts with this.
pub fn check_card<R: Runtime>(
    window: &WebviewWindow<R>,
    canvas: &str,
    card: &str,
) -> Result<(), String> {
    window
        .state::<Popouts>()
        .check_card(window.label(), canvas, card)
}

/// Send this window the theme, now and when it changes, and word of every
/// change of its canvas. A second call replaces the first.
pub fn subscribe<R: Runtime>(
    window: &WebviewWindow<R>,
    feed: Channel<PopoutEvent>,
) -> Result<(), String> {
    window.state::<Popouts>().subscribe(window.label(), feed)
}

/// Close the pop-outs of the canvases `gone` names.
pub fn close_where<R: Runtime>(app: &AppHandle<R>, gone: impl Fn(&str) -> bool) {
    for label in app.state::<Popouts>().take(|p| gone(&p.canvas)) {
        // One that is still being made is closed by [`open`].
        if let Some(window) = app.get_webview_window(&label) {
            // Only queues, so this is fine on the main thread.
            let _ = window.destroy();
        }
    }
}

/// The address of the app's own page: what Tauri resolves `WebviewUrl::App`
/// against, which it does not give out.
fn app_url(config: &Config) -> Option<Url> {
    let dev = config.build.dev_url.clone().filter(|_| tauri::is_dev());
    dev.or_else(|| Url::parse("tauri://localhost").ok())
}

/// Whether a pop-out may go to `to`: only to the address it was opened with,
/// so it can reload. The fragment may differ. The same page without the query,
/// or with another, would be the whole app or another card.
fn may_navigate(own: &Url, to: &Url) -> bool {
    let whole = |url: &Url| {
        let mut url = url.clone();
        url.set_fragment(None);
        url
    };
    whole(own) == whole(to)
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
    // The ids have no character that means something in a URL.
    let url = format!("index.html?popout={canvas_id}%2F{card_id}");
    let own = app_url(app.config())
        .and_then(|app| app.join(&url).ok())
        .ok_or("the app has no address")?;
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
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .title(format!(
            "{} - Kansei",
            store::plain_title(&card.title, card.kind)
        ))
        .inner_size(900.0, 700.0)
        .on_navigation(move |to| may_navigate(&own, to))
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
pub fn open_link<R: Runtime>(window: &WebviewWindow<R>, link: &str) -> Result<(), String> {
    let url = checked_link(link)?;
    window
        .state::<Popouts>()
        .take_link(window.label(), Instant::now())?;
    tauri_plugin_opener::open_url(url.as_str(), None::<&str>)
        .map_err(|e| format!("could not open the browser: {e}"))
}

#[cfg(test)]
mod tests {
    use super::super::store::tests::{PNG, inline, of_kind};
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use tauri::ipc::{CallbackFn, InvokeBody, InvokeResponseBody};
    use tauri::test::{
        INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
    };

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

    /// A channel and the messages that went into it.
    fn feed() -> (Channel<PopoutEvent>, Arc<Mutex<Vec<String>>>) {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = heard.clone();
        let channel = Channel::new(move |body| {
            let InvokeResponseBody::Json(json) = body else {
                panic!("not JSON")
            };
            sink.lock().unwrap().push(json);
            Ok(())
        });
        (channel, heard)
    }

    fn drain(heard: &Mutex<Vec<String>>) -> Vec<String> {
        std::mem::take(&mut heard.lock().unwrap())
    }

    /// What the page gets when it invokes a command.
    fn ask(
        window: &WebviewWindow<MockRuntime>,
        cmd: &str,
        args: Value,
    ) -> Result<InvokeResponseBody, Value> {
        let request = tauri::webview::InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: window.url().unwrap(),
            body: InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_owned(),
        };
        get_ipc_response(window, request)
    }

    #[test]
    fn a_feed_gets_the_theme_and_the_changes_of_its_canvas() {
        const CHANGED: &str = r#"{"kind":"changed"}"#;
        let theme = |n: u32| format!(r#"{{"kind":"theme","theme":{{"n":{n}}}}}"#);
        let app = app();
        let app = app.handle();
        let popouts = app.state::<Popouts>();
        popouts.claim("a", CARD).unwrap();
        popouts.claim("b", CARD).unwrap();

        // No theme is known yet, so the first word is the first theme.
        let (a, heard_a) = feed();
        popouts.subscribe("canvas-1", a).unwrap();
        assert!(drain(&heard_a).is_empty());
        popouts.set_theme(json!({ "n": 1 })).unwrap();
        assert_eq!(drain(&heard_a), [theme(1)]);

        // One that comes later gets it at once, and only its own canvas.
        let (b, heard_b) = feed();
        popouts.subscribe("canvas-2", b).unwrap();
        assert_eq!(drain(&heard_b), [theme(1)]);
        super::super::emit_changed(app, "a");
        super::super::emit_changed(app, "c");
        assert_eq!(drain(&heard_a), [CHANGED]);
        assert!(drain(&heard_b).is_empty());

        // A second feed of a window replaces the first.
        let (again, heard_again) = feed();
        popouts.subscribe("canvas-1", again).unwrap();
        popouts.set_theme(json!({ "n": 2 })).unwrap();
        assert_eq!(drain(&heard_again), [theme(1), theme(2)]);
        assert!(drain(&heard_a).is_empty());
        assert_eq!(drain(&heard_b), [theme(2)]);

        // The channel goes with the window: only the test holds the list.
        assert_eq!(Arc::strong_count(&heard_b), 2);
        on_window_event(app, "canvas-2", &WindowEvent::Destroyed);
        assert_eq!(Arc::strong_count(&heard_b), 1);

        for label in ["main", "canvas-2", "canvas-9"] {
            assert_eq!(
                popouts.subscribe(label, feed().0),
                Err("not a pop-out window".into())
            );
        }
    }

    /// A send may wait for the main thread, which takes the same lock when a
    /// window goes. So may the end of a channel.
    #[test]
    fn nothing_is_sent_or_dropped_under_the_lock() {
        struct Probe(Arc<Popouts>, Arc<Mutex<Vec<bool>>>);
        impl Probe {
            fn look(&self) {
                let free = self.0.inner.try_lock().is_ok();
                self.1.lock().unwrap().push(free);
            }
        }
        impl Drop for Probe {
            fn drop(&mut self) {
                self.look();
            }
        }
        let popouts = Arc::new(Popouts::default());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let feed = || {
            let probe = Probe(popouts.clone(), seen.clone());
            Channel::new(move |_| {
                probe.look();
                Ok(())
            })
        };
        popouts.claim("a", CARD).unwrap();
        popouts.subscribe("canvas-1", feed()).unwrap();
        popouts.set_theme(json!(1)).unwrap();
        popouts.changed("a");
        // The stored theme is sent, then the first channel ends.
        popouts.subscribe("canvas-1", feed()).unwrap();
        // One that is refused ends at once, the last one with its window.
        assert!(popouts.subscribe("canvas-9", feed()).is_err());
        popouts.forget("canvas-1");
        assert_eq!(*seen.lock().unwrap(), [true; 6]);
    }

    #[test]
    fn every_window_gets_the_themes_in_one_order() {
        let popouts = Popouts::default();
        popouts.claim("a", CARD).unwrap();
        popouts.claim("b", CARD).unwrap();
        let (first, all) = feed();
        popouts.subscribe("canvas-1", first).unwrap();
        popouts.set_theme(json!("start")).unwrap();
        // The second window subscribes again and again meanwhile.
        let late = std::thread::scope(|s| {
            for thread in 0..4 {
                let popouts = &popouts;
                s.spawn(move || {
                    for n in 0..100 {
                        popouts.set_theme(json!([thread, n])).unwrap();
                    }
                });
            }
            let again = || {
                let (channel, heard) = feed();
                popouts.subscribe("canvas-2", channel).unwrap();
                heard
            };
            (0..50).map(|_| again()).collect::<Vec<_>>()
        });
        let all = drain(&all);
        assert_eq!(all.len(), 401);
        for heard in &late {
            // Each heard one stretch of what the first window heard, from the
            // theme of that moment on.
            let heard = drain(heard);
            let from = all.iter().position(|t| *t == heard[0]).unwrap();
            assert_eq!(heard, all[from..from + heard.len()]);
        }
        // The one that stayed ended on the theme that was kept.
        let (last, heard) = feed();
        popouts.subscribe("canvas-2", last).unwrap();
        assert_eq!(drain(&heard), all[400..]);
    }

    #[test]
    fn the_largest_theme_still_goes_inline() {
        let popouts = Popouts::default();
        popouts.claim("a", CARD).unwrap();
        let (channel, heard) = feed();
        popouts.subscribe("canvas-1", channel).unwrap();
        let around = r#"{"kind":"theme","theme":""}"#.len();
        let of = |message: usize| Value::String("a".repeat(message - around));

        popouts.set_theme(of(MAX_THEME_MESSAGE - 1)).unwrap();
        for large in [MAX_THEME_MESSAGE, 64 * 1024] {
            assert_eq!(popouts.set_theme(of(large)), Err("theme too large".into()));
        }
        // Counted as sent: each of these is two bytes there.
        let quotes = Value::String("\"".repeat(MAX_THEME_MESSAGE / 2));
        assert_eq!(popouts.set_theme(quotes), Err("theme too large".into()));

        // The refused ones were neither sent nor kept.
        let (late, heard_late) = feed();
        popouts.subscribe("canvas-1", late).unwrap();
        for heard in [heard, heard_late] {
            let sizes: Vec<_> = drain(&heard).iter().map(String::len).collect();
            assert_eq!(sizes, [MAX_THEME_MESSAGE - 1]);
            // Tauri's own limit for a message it does not let the page fetch.
            assert!(sizes[0] < 8192);
        }
    }

    #[test]
    fn a_card_command_is_for_the_windows_own_card() {
        const OTHER: &str = "1798675200001-0a1b2c3d";
        // No canvas can have this id, so a command that gets past the check
        // ends at the id and never looks at the real data dir.
        const NO_CANVAS: &str = "no/canvas";
        let app = mock_builder()
            .manage(Popouts::default())
            .manage(super::super::media_server::MediaServer::default())
            .invoke_handler(crate::guarded(tauri::generate_handler![
                crate::canvas::canvas_card,
                crate::canvas::canvas_text,
                crate::canvas::canvas_media_info,
                crate::canvas::canvas_media_url,
                crate::canvas::canvas_path,
                crate::canvas::canvas_copy_image,
                crate::canvas::canvas_copy_png,
            ]))
            .build(mock_context(noop_assets()))
            .unwrap();
        let window = |label: &str| {
            WebviewWindowBuilder::new(&app, label, Default::default())
                .build()
                .unwrap()
        };
        let popouts = app.state::<Popouts>();
        popouts.claim(NO_CANVAS, CARD).unwrap();
        popouts.claim("tab-2", OTHER).unwrap();
        let (main, popout, unknown) = (window("main"), window("canvas-1"), window("canvas-9"));

        let card_commands = COMMANDS
            .iter()
            .filter(|c| !matches!(**c, "canvas_open_link" | "canvas_popout_feed"));
        let mut seen = 0;
        for cmd in card_commands {
            seen += 1;
            let ask = |window, canvas: &str, card: &str| {
                let args = json!({ "canvasId": canvas, "cardId": card, "pngBase64": "" });
                let answer = ask(window, cmd, args).map(|_| ());
                answer.unwrap_err().as_str().unwrap().to_owned()
            };
            let refused = "not this window's card";
            for (canvas, card) in [("tab-2", OTHER), (NO_CANVAS, OTHER), ("tab-2", CARD)] {
                assert_eq!(ask(&popout, canvas, card), refused, "{cmd}");
            }
            assert_eq!(ask(&unknown, NO_CANVAS, CARD), refused, "{cmd}");
            for window in [&popout, &main] {
                let answer = ask(window, NO_CANVAS, CARD);
                assert!(answer.starts_with("canvasId must be"), "{cmd}: {answer}");
            }
            assert!(ask(&main, NO_CANVAS, OTHER).starts_with("canvasId must be"));
        }
        assert_eq!(seen, 7);
    }

    #[test]
    fn a_pop_out_opens_one_link_a_second() {
        let popouts = Popouts::default();
        popouts.claim("a", CARD).unwrap();
        popouts.claim("b", CARD).unwrap();
        let start = Instant::now();
        let at = |label: &str, ms: u64| popouts.take_link(label, start + Duration::from_millis(ms));
        let wait = || Err("Wait a moment before opening another link".into());
        assert_eq!(at("canvas-1", 0), Ok(()));
        assert_eq!(at("canvas-1", 0), wait());
        assert_eq!(at("canvas-1", 999), wait());
        // Each window has its own pause, and one that was refused adds none.
        assert_eq!(at("canvas-2", 999), Ok(()));
        assert_eq!(at("canvas-1", 1000), Ok(()));
        assert_eq!(at("canvas-1", 1001), wait());
        for _ in 0..10 {
            assert_eq!(at("main", 0), Ok(()));
        }
        assert!(at("canvas-9", 0).is_err());
    }

    #[test]
    fn a_pop_out_stays_on_the_apps_page() {
        let url = |s: &str| Url::parse(s).unwrap();
        const OWN: &str = "/index.html?popout=a%2Fb";
        let [build, dev] = ["tauri://localhost", "http://localhost:1420"].map(|app| {
            let own = url(&format!("{app}{OWN}"));
            let may = |to: &str| may_navigate(&own, &url(&format!("{app}{to}")));
            assert!(may(OWN));
            assert!(may(&format!("{OWN}#part")));
            for to in [
                "",
                "/",
                "/#part",
                "/index.html",
                "/index.html?",
                "/index.html#?popout=a%2Fb",
                "/index.html?popout=a%2Fc",
                "/index.html?popout=a%2Fb&x=1",
                "/?popout=a%2Fb",
                "/other.html?popout=a%2Fb",
            ] {
                assert!(!may(to), "{app}{to}");
            }
            // One that has a fragment already may drop it.
            assert!(may_navigate(&url(&format!("{own}#part")), &own));
            own
        });
        for to in [
            "https://example.com",
            "https://localhost:1420",
            "http://localhost",
            "http://localhost:1421",
            "http://127.0.0.1:1420",
            "http://127.0.0.1:40000/m/0123",
            "http://localhost:1420@example.com",
            "http://localhost.example.com:1420",
            "tauri://example.com",
            "kcanvas://localhost/a",
            "file:///etc/passwd",
            "data:text/html,x",
            "javascript:alert(1)",
            "blob:http://localhost:1420/0a1b",
            "about:blank",
        ] {
            // Also when it has the path and the query.
            for to in [to.to_owned(), format!("{to}{OWN}")] {
                let to = url(&to);
                assert!(!may_navigate(&build, &to), "{to}");
                assert!(!may_navigate(&dev, &to), "{to}");
            }
        }
        assert!(!may_navigate(&build, &dev) && !may_navigate(&dev, &build));
    }

    /// With the capabilities the app is built with: nothing of Tauri's own
    /// answers a pop-out, its commands and its channel do.
    #[test]
    fn a_pop_out_has_its_commands_and_its_channel_and_nothing_else() {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = heard.clone();
        let app = mock_builder()
            .manage(Popouts::default())
            .invoke_handler(crate::guarded(tauri::generate_handler![
                crate::canvas::canvas_popout_feed,
                crate::canvas::canvas_popout_theme,
            ]))
            .channel_interceptor(move |webview, id, _, body| {
                let InvokeResponseBody::Json(json) = body else {
                    panic!("not JSON")
                };
                let message = (webview.label().to_owned(), id.0, json.clone());
                sink.lock().unwrap().push(message);
                true
            })
            .build(crate::context())
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let card = store::add(&tmp.path().join("tab-1"), inline(PNG)).unwrap();
        open(app.handle(), tmp.path(), "tab-1", &card.id).unwrap();
        let popout = app.get_webview_window("canvas-1").unwrap();
        let main = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        // `open` works out the address the window may stay on by itself: it must
        // be the one Tauri gave it, or the page would never load.
        let page = format!("index.html?popout=tab-1%2F{}", card.id);
        let own = app_url(app.config()).unwrap().join(&page).unwrap();
        assert_eq!(popout.url().unwrap(), own);

        let listen = json!({ "event": "pty:data", "target": { "kind": "Any" }, "handler": 3 });
        for (cmd, args) in [
            ("plugin:event|listen", listen.clone()),
            ("plugin:event|emit", json!({ "event": "x", "payload": 1 })),
            ("plugin:window|close", json!({})),
            ("plugin:webview|get_all_webviews", json!({})),
            ("plugin:app|version", json!({})),
        ] {
            let why = ask(&popout, cmd, args).map(|_| ()).unwrap_err();
            assert!(
                why.as_str().unwrap().contains("not allowed"),
                "{cmd}: {why}"
            );
        }
        assert!(ask(&main, "plugin:event|listen", listen).is_ok());

        let on_event = || json!({ "onEvent": "__CHANNEL__:7" });
        let theme = json!({ "theme": { "n": 1 } });
        assert!(ask(&main, "canvas_popout_theme", theme.clone()).is_ok());
        assert!(ask(&popout, "canvas_popout_feed", on_event()).is_ok());
        assert_eq!(
            *heard.lock().unwrap(),
            [(
                "canvas-1".to_owned(),
                7,
                r#"{"kind":"theme","theme":{"n":1}}"#.to_owned()
            )]
        );
        let why = |window, cmd, args| ask(window, cmd, args).map(|_| ()).unwrap_err();
        assert_eq!(
            why(&main, "canvas_popout_feed", on_event()),
            "not a pop-out window"
        );
        assert_eq!(
            why(&popout, "canvas_popout_theme", theme),
            "not allowed from this window"
        );
        // How a page fetches a large message needs no permission: this is the
        // answer of the command itself.
        assert_eq!(
            why(&popout, "plugin:__TAURI_CHANNEL__|fetch", json!({})),
            "missing channel id header"
        );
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
