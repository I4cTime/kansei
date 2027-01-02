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

/// The command handler for the app's own window only. Tauri has no permission
/// check for an app's own commands, so without this any other webview could
/// call them.
fn main_window_only<R: Runtime>(
    handler: impl Fn(Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        if invoke.message.webview_ref().label() != "main" {
            invoke.resolver.reject("not allowed from this window");
            return true;
        }
        handler(invoke)
    }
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
        .invoke_handler(main_window_only(tauri::generate_handler![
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
            canvas::canvas_text,
            canvas::canvas_delete,
            canvas::canvas_clear,
            canvas::canvas_gc,
            canvas::canvas_copy_image,
            canvas::canvas_copy_png,
            canvas::canvas_path,
            canvas::canvas_open_page,
            canvas::canvas_close_page,
            watch::watch_configure,
            watch::watch_status,
        ]))
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                watchdog::note("exit");
                app.state::<pty::PtyState>().kill_all();
                app.state::<canvas::pages::Pages>().end_all();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::headless;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    #[tauri::command]
    fn ping() -> &'static str {
        "pong"
    }

    #[test]
    fn commands_are_for_the_main_window() {
        use tauri::test::{INVOKE_KEY, get_ipc_response, mock_builder, mock_context, noop_assets};

        let app = mock_builder()
            .invoke_handler(super::main_window_only(tauri::generate_handler![ping]))
            .build(mock_context(noop_assets()))
            .unwrap();
        let ask = |label: &str| {
            let window = tauri::WebviewWindowBuilder::new(&app, label, Default::default())
                .build()
                .unwrap();
            let request = tauri::webview::InvokeRequest {
                cmd: "ping".into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: Default::default(),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_owned(),
            };
            get_ipc_response(&window, request).map(|body| body.deserialize::<String>().unwrap())
        };
        assert_eq!(ask("main"), Ok("pong".into()));
        for label in ["page", "main2", "Main"] {
            assert_eq!(ask(label), Err("not allowed from this window".into()));
        }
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
