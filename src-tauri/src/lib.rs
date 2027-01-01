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

use tauri::{Manager, RunEvent};

mod driver;

/// Run the subcommand named by the first argument and return its exit code, or
/// None to start the app. Nothing here may initialise GTK or Tauri.
pub fn headless(args: &[std::ffi::OsString]) -> Option<i32> {
    let (name, rest) = args.split_first()?;
    match name.to_str()? {
        "show" => Some(canvas::cli::run(rest)),
        "canvas-mcp" => Some(canvas::mcp::run()),
        "canvas-hook" => Some(canvas::hook::run()),
        _ => None,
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
        .invoke_handler(tauri::generate_handler![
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
            watch::watch_configure,
            watch::watch_status,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                watchdog::note("exit");
                app.state::<pty::PtyState>().kill_all();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::headless;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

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
        ] {
            assert_eq!(headless(&os(app)), None, "{app:?}");
        }
        let not_utf8 = OsString::from_vec(b"show\xff".to_vec());
        assert_eq!(headless(std::slice::from_ref(&not_utf8)), None);
        // After show it is an argument like any other.
        assert_eq!(headless(&["show".into(), not_utf8]), Some(2));
    }
}
