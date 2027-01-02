mod activity;
mod board;
mod breakdown;
mod canvas;
mod context;
mod files;
mod hook_events;
mod mcp;
mod mcp_health;
mod memory;
mod plugins;
mod project_files;
mod projects;
mod pty;
mod scratch;
mod search;
mod sessions;
mod theme;
mod transcripts;
mod usage;
mod watch;
mod watchdog;
mod workspace;

use tauri::ipc::Invoke;
use tauri::{Manager, RunEvent, Runtime};

mod driver;

/// Run the subcommand named by the first argument and return its exit code, or
/// None to start the app. Nothing here may initialise GTK or Tauri, except the
/// page window, which is a GTK program of its own.
pub fn headless(args: &[std::ffi::OsString]) -> Option<i32> {
    let (name, rest) = args.split_first()?;
    match name.to_str()? {
        "show" => Some(canvas::cli::run(rest)),
        "canvas-mcp" => Some(canvas::mcp::run()),
        "canvas-hook" => Some(canvas::hook::run()),
        #[cfg(target_os = "linux")]
        "page-view" => Some(canvas::page_view::run(rest)),
        _ => None,
    }
}

/// Two NVIDIA driver settings, forced whenever the NVIDIA driver is present.
/// They override the session: a gaming profile in ~/.config/environment.d
/// exports `__GL_SYNC_TO_VBLANK=1`, and honouring it brought the hidden-workspace
/// hang back (stalls of 36 to 115 s on 2026-11-01). Set `KANSEI_NVIDIA_ENV=keep`
/// to leave the environment alone. Must run before GTK and EGL initialise and
/// before any thread starts, so `main` and the page window (`canvas::page_view`)
/// call it, not the Tauri setup hook.
///
/// - `__NV_DISABLE_EXPLICIT_SYNC=1`: WebKitGTK's DMA-BUF renderer dies on
///   NVIDIA's explicit-sync Wayland protocol ("Missing acquire timeline", Gdk
///   Error 71). Turning explicit sync off keeps the GPU renderer; the software
///   fallback (WEBKIT_DISABLE_DMABUF_RENDERER) types with visible lag.
/// - `__GL_SYNC_TO_VBLANK=0`: with the default swap interval, eglSwapBuffers in
///   libnvidia-egl-wayland waits for the compositor's frame callback. A window
///   on a hidden Hyprland workspace never gets one, so any repaint (a tab
///   printing output) blocked the GTK main thread until the workspace was
///   shown again, 20 to 60 s in practice ("Application Not Responding").
///   Swap interval 0 returns at once; GTK's frame clock still paces drawing.
pub fn nvidia_workarounds() {
    #[cfg(target_os = "linux")]
    {
        if !std::path::Path::new("/proc/driver/nvidia").exists() {
            return;
        }
        if std::env::var_os("KANSEI_NVIDIA_ENV").is_some_and(|v| v == "keep") {
            return;
        }
        for (key, value) in [
            ("__NV_DISABLE_EXPLICIT_SYNC", "1"),
            ("__GL_SYNC_TO_VBLANK", "0"),
        ] {
            // SAFETY: single-threaded at this point, nothing has read the env yet.
            unsafe { std::env::set_var(key, value) };
        }
    }
}

/// Whether the window with this label may call this command: the main window
/// all of them, a canvas pop-out the few it needs, any other window none.
fn may_call(label: &str, command: &str) -> bool {
    label == "main"
        || (label.starts_with(canvas::popout::PREFIX)
            && canvas::popout::COMMANDS.contains(&command))
}

/// The command handler behind [`may_call`]. Tauri has no permission check for
/// an app's own commands, so without this any webview could call them.
fn guarded<R: Runtime>(
    handler: impl Fn(Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        if !may_call(
            invoke.message.webview_ref().label(),
            invoke.message.command(),
        ) {
            invoke.resolver.reject("not allowed from this window");
            return true;
        }
        handler(invoke)
    }
}

/// The app's config, capabilities and page. A function of its own so a test can
/// ask the real capabilities.
fn context<R: Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    files::migrate_legacy_dirs();
    let hook_events = hook_events::HookEvents::setup();
    canvas::setup(hook_events.paths());
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(pty::PtyState::default())
        .manage(hook_events)
        .manage(driver::DriverState::default())
        .manage(watch::WatchState::default())
        .manage(canvas::poll::CanvasState::default())
        .manage(canvas::pages::Pages::default())
        .manage(canvas::popout::Popouts::default())
        .manage(canvas::media_server::MediaServer::default())
        .register_asynchronous_uri_scheme_protocol(
            canvas::protocol::SCHEME,
            canvas::protocol::handle,
        )
        .setup(|app| {
            driver::start(app.handle());
            watchdog::start(app.handle());
            theme::start(app.handle());
            activity::start(app.handle());
            canvas::poll::start(app.handle());
            board::startup_render();
            Ok(())
        })
        .invoke_handler(guarded(tauri::generate_handler![
            driver::driver_result,
            #[cfg(debug_assertions)]
            watchdog::debug_block_main,
            pty::pty_spawn,
            pty::pty_write,
            pty::pty_resize,
            pty::pty_kill,
            pty::pty_list,
            files::claude_paths,
            files::fs_read_text,
            files::fs_write_text,
            files::fs_delete,
            files::fs_list,
            files::fs_exists,
            files::fs_mkdir,
            files::fs_link_check,
            files::project_root,
            project_files::project_file_read,
            memory::memory_projects,
            memory::memory_graph,
            context::context_stack,
            context::context_read,
            mcp::mcp_list,
            mcp::mcp_upsert,
            mcp::mcp_remove,
            mcp::mcp_extras,
            mcp_health::mcp_health_check,
            mcp_health::mcp_health_cached,
            plugins::plugins_list,
            sessions::sessions_list,
            sessions::session_resumable,
            scratch::scratch_list,
            search::search_index_refresh,
            search::search_sessions,
            usage::usage_refresh,
            usage::usage_days,
            breakdown::session_breakdown,
            projects::projects_info,
            projects::file_executable,
            workspace::workspace_scan,
            workspace::workspace_claude_md,
            workspace::project_additional_dirs,
            board::gh_status,
            board::board_fetch,
            board::board_cached,
            board::board_set_field,
            board::board_create_task,
            board::board_create_epic,
            board::board_configure,
            board::schedule_read,
            board::schedule_write,
            board::schedule_render,
            board::activity_days,
            theme::theme_omarchy,
            theme::theme_export_omarchy,
            activity::notify,
            hook_events::hook_events_info,
            hook_events::hook_events_status,
            canvas::canvas_watch,
            canvas::canvas_list,
            canvas::canvas_card,
            canvas::canvas_text,
            canvas::canvas_delete,
            canvas::canvas_clear,
            canvas::canvas_gc,
            canvas::canvas_copy_image,
            canvas::canvas_copy_png,
            canvas::canvas_path,
            canvas::canvas_media_info,
            canvas::canvas_media_url,
            canvas::canvas_open_link,
            canvas::canvas_popout,
            canvas::canvas_popout_feed,
            canvas::canvas_popout_theme,
            canvas::canvas_open_page,
            canvas::canvas_close_page,
            watch::watch_configure,
            watch::watch_status,
        ]))
        .build(context())
        .expect("error while building tauri application")
        .run(|app, event| match event {
            RunEvent::WindowEvent { label, event, .. } => {
                canvas::popout::on_window_event(app, &label, &event);
            }
            RunEvent::Exit => {
                watchdog::note("exit");
                app.state::<pty::PtyState>().kill_all();
                app.state::<canvas::pages::Pages>().end_all();
                app.state::<canvas::media_server::MediaServer>()
                    .forget_where(|_, _| true);
            }
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use super::headless;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn a_window_calls_only_what_it_may() {
        use crate::canvas::popout::COMMANDS;
        use tauri::test::{INVOKE_KEY, get_ipc_response, mock_builder, mock_context, noop_assets};

        // Answers every command, so a refusal can only come from the guard.
        let app = mock_builder()
            .invoke_handler(super::guarded(|invoke| {
                invoke.resolver.resolve("ran");
                true
            }))
            .build(mock_context(noop_assets()))
            .unwrap();
        let window = |label: &str| {
            tauri::WebviewWindowBuilder::new(&app, label, Default::default())
                .build()
                .unwrap()
        };
        let ask = |window: &tauri::WebviewWindow<_>, cmd: &str| {
            let request = tauri::webview::InvokeRequest {
                cmd: cmd.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: Default::default(),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_owned(),
            };
            get_ipc_response(window, request).map(|body| body.deserialize::<String>().unwrap())
        };
        assert_eq!(
            COMMANDS,
            [
                "canvas_card",
                "canvas_text",
                "canvas_media_info",
                "canvas_media_url",
                "canvas_path",
                "canvas_copy_image",
                "canvas_copy_png",
                "canvas_open_link",
                "canvas_popout_feed",
            ]
        );
        let unlisted = [
            "pty_spawn",
            "pty_write",
            "fs_read_text",
            "fs_write_text",
            "claude_paths",
            "theme_omarchy",
            "theme_export_omarchy",
            "canvas_list",
            "canvas_delete",
            "canvas_clear",
            "canvas_watch",
            "canvas_open_page",
            "canvas_popout",
            "canvas_popout_theme",
            "canvas_cards",
            "Canvas_card",
            "",
        ];
        let refused = || Err("not allowed from this window".into());

        let main = window("main");
        for cmd in COMMANDS.iter().chain(&unlisted) {
            assert_eq!(ask(&main, cmd), Ok("ran".into()), "{cmd}");
        }
        let popout = window("canvas-1");
        for cmd in COMMANDS {
            assert_eq!(ask(&popout, cmd), Ok("ran".into()), "{cmd}");
        }
        for cmd in unlisted {
            assert_eq!(ask(&popout, cmd), refused(), "{cmd}");
        }
        for label in ["page", "main2", "Main", "canvas", "Canvas-1", "x-canvas-1"] {
            let other = window(label);
            for cmd in COMMANDS.iter().chain(&unlisted) {
                assert_eq!(ask(&other, cmd), refused(), "{label} {cmd}");
            }
        }
    }

    /// A name on the list that is no command would be a button that fails.
    #[test]
    fn a_pop_out_may_call_commands_that_exist() {
        let (app, _) = include_str!("lib.rs").split_once("mod tests").unwrap();
        for cmd in crate::canvas::popout::COMMANDS {
            assert!(
                app.contains(&format!("            canvas::{cmd},\n")),
                "{cmd}"
            );
        }
    }

    #[test]
    fn a_pop_out_gets_no_permission_at_all() {
        let file: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/canvas.json")).unwrap();
        assert_eq!(file["windows"], serde_json::json!(["canvas-*"]));
        assert_eq!(file["permissions"], serde_json::json!([]));
    }

    /// The dev server is for `devCsp`: in a built app its address is whatever
    /// else listens on that port.
    #[test]
    fn a_built_app_may_not_reach_the_dev_server() {
        let file: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let csp = file["app"]["security"]["csp"].as_object().unwrap();
        let mut local = Vec::new();
        for (directive, sources) in csp {
            for source in sources.as_str().unwrap().split(' ') {
                if ["localhost", "127.0.0.1", "[::1]"]
                    .iter()
                    .any(|host| source.contains(host))
                {
                    local.push((directive.as_str(), source));
                }
            }
        }
        local.sort();
        assert_eq!(
            local,
            [
                // The name Tauri's IPC has where `ipc:` is no scheme.
                ("connect-src", "http://ipc.localhost"),
                // The listener that plays media cards.
                ("media-src", "http://127.0.0.1:*"),
            ]
        );
    }

    #[test]
    fn only_a_known_first_argument_runs_headless() {
        let os = |args: &[&str]| args.iter().map(OsString::from).collect::<Vec<_>>();
        // No file named: a usage error, whatever the environment.
        assert_eq!(headless(&os(&["show"])), Some(2));
        assert_eq!(headless(&os(&["show", "--nope"])), Some(2));
        for app in [
            &[][..],
            &[""],
            &["Show"],
            &["--show"],
            &["show "],
            &["/some/file.png"],
            &["--flag", "show"],
            &["canvas"],
            &["canvas-mcp2"],
            &["page-view2"],
        ] {
            assert_eq!(headless(&os(app)), None, "{app:?}");
        }
        let not_utf8 = OsString::from_vec(b"show\xff".to_vec());
        assert_eq!(headless(std::slice::from_ref(&not_utf8)), None);
        // After show it is an argument like any other.
        assert_eq!(headless(&["show".into(), not_utf8]), Some(2));
    }
}
