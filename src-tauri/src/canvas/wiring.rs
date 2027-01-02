//! The files a Claude tab is started with (CONTRACT.md "Session wiring").
//!
//! Written into `<appData>/canvas/` at every start, because they name this
//! binary: a dev instance's tabs then run the dev binary. The front end passes
//! them with `--mcp-config` and `--settings`; the user's own files are not
//! touched.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::{Value, json};

use super::store;
use crate::hook_events::{self, sh_quote};

/// The server's name, and so the middle of `mcp__kansei_canvas__<tool>`. Not a
/// plain `canvas`: a server of the user's own with that name would be covered
/// by the permission rules below.
const SERVER: &str = "kansei_canvas";
const FILES: [&str; 3] = ["mcp.json", "settings.json", "settings-hooks.json"];

fn mcp_config(exe: &str) -> Value {
    json!({ "mcpServers": { SERVER: { "command": exe, "args": ["canvas-mcp"] } } })
}

/// The entry `key` of an object, made by `new` when it is missing or of
/// another type than `is` accepts.
fn entry<'a>(v: &'a mut Value, key: &str, is: fn(&Value) -> bool, new: Value) -> &'a mut Value {
    let slot = &mut v[key];
    if !is(slot) {
        *slot = new;
    }
    slot
}

/// Add the canvas's permission rules, one per tool, and image hook to `settings`, an object,
/// after whatever it holds already.
fn add_canvas(mut settings: Value, exe: &str) -> Value {
    let mut append = |outer: &str, list: &str, item: Value| {
        let outer = entry(&mut settings, outer, Value::is_object, json!({}));
        if let Value::Array(items) = entry(outer, list, Value::is_array, json!([])) {
            items.push(item);
        }
    };
    for kind in store::supported_kinds() {
        let tool = format!("mcp__{SERVER}__{}", kind.as_str());
        append("permissions", "allow", json!(tool));
    }
    append(
        "hooks",
        "PostToolUse",
        json!({
            "matcher": "Read",
            "hooks": [{
                "type": "command",
                // Run by `sh -c`.
                "command": format!("{} canvas-hook", sh_quote(exe)),
                "async": true,
                "timeout": 10,
            }],
        }),
    );
    settings
}

/// Write the three files, readable by the user only. Without the hook events
/// (their setup failed) `settings-hooks.json` holds the canvas part alone.
pub fn write(root: &Path, exe: &Path, hooks: Option<&hook_events::Paths>) -> io::Result<()> {
    let exe = exe.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("the path of the program is not UTF-8: {}", exe.display()),
        )
    })?;
    let events = hooks.map_or(json!({}), |p| hook_events::settings(&p.script));
    let contents = [
        mcp_config(exe),
        add_canvas(json!({}), exe),
        add_canvas(events, exe),
    ];
    for (name, content) in FILES.into_iter().zip(contents) {
        let path = root.join(name);
        crate::files::atomic_write(&path, format!("{content:#}\n").as_bytes(), Some(0o600))?;
        // An existing file keeps its mode through the rename.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Remove the three files, as many as possible; the last failure otherwise.
pub fn remove(root: &Path) -> io::Result<()> {
    let mut res = Ok(());
    for name in FILES {
        match fs::remove_file(root.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => res = Err(e),
            _ => {}
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Every tool there is, by its exact name.
    const ALLOWED: [&str; 5] = [
        "mcp__kansei_canvas__image",
        "mcp__kansei_canvas__chart",
        "mcp__kansei_canvas__document",
        "mcp__kansei_canvas__page",
        "mcp__kansei_canvas__media",
    ];

    fn canvas_group(exe: &str) -> Value {
        json!({
            "matcher": "Read",
            "hooks": [{
                "type": "command",
                "command": format!("'{exe}' canvas-hook"),
                "async": true,
                "timeout": 10,
            }],
        })
    }

    #[test]
    fn writes_the_three_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("canvas");
        fs::create_dir(&root).unwrap();
        // A file from an older start, with a looser mode.
        fs::write(root.join("mcp.json"), "old").unwrap();
        fs::set_permissions(root.join("mcp.json"), fs::Permissions::from_mode(0o644)).unwrap();
        let hooks = hook_events::Paths::under(tmp.path());
        write(&root, Path::new("/opt/kansei"), Some(&hooks)).unwrap();

        let read = |name: &str| -> Value {
            let path = root.join(name);
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{name}");
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
        };
        assert_eq!(
            read("mcp.json"),
            json!({ "mcpServers": {
                "kansei_canvas": { "command": "/opt/kansei", "args": ["canvas-mcp"] }
            } })
        );
        assert_eq!(
            read("settings.json"),
            json!({
                "permissions": { "allow": ALLOWED },
                "hooks": { "PostToolUse": [canvas_group("/opt/kansei")] },
            })
        );

        // Everything the hook events file has, and the two additions.
        let mut merged = read("settings-hooks.json");
        let events = hook_events::settings(&hooks.script);
        assert_eq!(merged["permissions"], json!({ "allow": ALLOWED }));
        let post = merged["hooks"]["PostToolUse"].as_array_mut().unwrap();
        assert_eq!(post.pop(), Some(canvas_group("/opt/kansei")));
        assert_eq!(merged["hooks"], events["hooks"]);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 3);

        // Without the hook events the merged file is the plain one.
        write(&root, Path::new("/opt/kansei"), None).unwrap();
        assert_eq!(read("settings-hooks.json"), read("settings.json"));
    }

    #[test]
    fn appends_to_what_is_there() {
        let group = canvas_group("/k");
        let post = |hooks: Value| {
            add_canvas(json!({ "hooks": hooks }), "/k")["hooks"]["PostToolUse"].clone()
        };
        let other = json!({ "matcher": "Bash", "hooks": [] });
        assert_eq!(
            post(json!({ "PostToolUse": [other] })),
            json!([other, group])
        );
        assert_eq!(post(json!({ "Stop": [] })), json!([group]));
        let allow = add_canvas(json!({ "permissions": { "allow": ["Read"] } }), "/k");
        assert_eq!(
            allow["permissions"]["allow"],
            json!([
                "Read", ALLOWED[0], ALLOWED[1], ALLOWED[2], ALLOWED[3], ALLOWED[4]
            ])
        );
    }

    #[test]
    fn the_hook_command_survives_an_awkward_path() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("it's $HOME; `a` \"b\"\\").join("kansei");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, "#!/bin/sh\nprintf '%s|%s' \"$#\" \"$1\"\n").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
        let settings = add_canvas(json!({}), exe.to_str().unwrap());
        let command = settings["hooks"]["PostToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        // As Claude Code runs it.
        let out = Command::new("sh").args(["-c", command]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "1|canvas-hook");
        assert!(out.status.success());
    }

    #[test]
    fn a_path_that_is_not_utf8_is_an_error() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = tempfile::tempdir().unwrap();
        let exe = Path::new(std::ffi::OsStr::from_bytes(b"/opt/\xff/kansei"));
        assert!(write(tmp.path(), exe, None).is_err());
    }
}
