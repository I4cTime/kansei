// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `kansei show ...` and friends run without a window, before anything
    // below touches the environment, GTK or Tauri.
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) = kansei_lib::headless(&args) {
        std::process::exit(code);
    }
    kansei_lib::nvidia_workarounds();
    kansei_lib::run()
}
