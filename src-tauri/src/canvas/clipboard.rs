//! Copying an image: the stored file goes to `wl-copy` or `xclip` on stdin.
//!
//! Both put themselves in the background to serve the clipboard and let the
//! process started here exit, so waiting for it is short and leaves no zombie.

use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;

const TIMEOUT: Duration = Duration::from_secs(10);
/// The largest picture taken from the webview.
const MAX_PNG: usize = 16 * 1024 * 1024;

/// The bytes of a picture the webview sends as base64.
pub fn decode_png(base64: &str) -> Result<Vec<u8>, String> {
    let too_big = || "could not read the image: over the 16 MiB limit".to_owned();
    // Before anything is allocated for it.
    if base64.len() > MAX_PNG.div_ceil(3) * 4 {
        return Err(too_big());
    }
    let png = B64
        .decode(base64)
        .map_err(|e| format!("could not read the image: not valid base64: {e}"))?;
    if png.len() > MAX_PNG {
        return Err(too_big());
    }
    Ok(png)
}

/// The program and its arguments, or None when neither tool can be used.
fn argv(
    mime: &str,
    wayland: bool,
    wl_copy: Option<PathBuf>,
    xclip: Option<PathBuf>,
) -> Option<(PathBuf, Vec<String>)> {
    if let Some(p) = wl_copy.filter(|_| wayland) {
        return Some((p, vec!["--type".into(), mime.into()]));
    }
    xclip.map(|p| {
        let args = ["-selection", "clipboard", "-t", mime];
        (p, args.map(str::to_owned).into())
    })
}

/// Put the open `file` on the clipboard as `mime`. Blocks: call it off the main
/// thread.
pub fn copy_file(mime: &str, file: File) -> Result<(), String> {
    let set = |v: Option<OsString>| v.is_some_and(|v| !v.is_empty());
    let (program, args) = argv(
        mime,
        set(std::env::var_os("WAYLAND_DISPLAY")),
        crate::activity::in_path("wl-copy"),
        crate::activity::in_path("xclip"),
    )
    .ok_or("Copying an image needs wl-clipboard or xclip")?;
    run(&program, &args, file, TIMEOUT)
}

/// Run a clipboard tool with `file` as its stdin (a file, not a pipe, so no
/// write here can block) and wait for the exit of the foreground process.
fn run(program: &Path, args: &[String], file: File, timeout: Duration) -> Result<(), String> {
    let name = program
        .file_name()
        .unwrap_or(program.as_os_str())
        .to_string_lossy();
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(file)
        // The background process keeps these open: a pipe would never end.
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::pty::drop_appimage_vars(|var| {
        cmd.env_remove(var);
    });
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("could not run {name}: {e}"))?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("{name} failed ({status})")),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            res => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match res {
                    Err(e) => format!("could not wait for {name}: {e}"),
                    _ => format!("{name} did not finish"),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn decodes_a_picture_within_the_limit() {
        assert_eq!(decode_png("iVBORw==").unwrap(), b"\x89PNG");
        for bad in [
            "iVBORw",
            "iVBO Rw==",
            "data:image/png;base64,iVBORw==",
            "\u{e9}",
        ] {
            let e = decode_png(bad).unwrap_err();
            assert!(e.starts_with("could not read the image: not valid base64: "));
        }
        let limit = decode_png(&B64.encode(vec![0; MAX_PNG])).unwrap();
        assert_eq!(limit.len(), MAX_PNG);
        // One byte over has the same length in base64; then one that has not.
        for over in [1, 3] {
            assert_eq!(
                decode_png(&B64.encode(vec![0; MAX_PNG + over])).unwrap_err(),
                "could not read the image: over the 16 MiB limit"
            );
        }
    }

    #[test]
    fn picks_wl_copy_on_wayland_then_xclip() {
        let wl = || Some(PathBuf::from("/bin/wl-copy"));
        let x = || Some(PathBuf::from("/bin/xclip"));
        let pick = |wayland, a, b| argv("image/png", wayland, a, b);
        let (p, args) = pick(true, wl(), x()).unwrap();
        assert_eq!(p, Path::new("/bin/wl-copy"));
        assert_eq!(args, ["--type", "image/png"]);
        for (p, args) in [
            pick(false, wl(), x()).unwrap(),
            pick(true, None, x()).unwrap(),
        ] {
            assert_eq!(p, Path::new("/bin/xclip"));
            assert_eq!(args, ["-selection", "clipboard", "-t", "image/png"]);
        }
        assert!(pick(false, wl(), None).is_none());
        assert!(pick(true, None, None).is_none());
    }

    /// `sh` stands in for the tools: the real clipboard is never touched.
    fn sh(script: &str, file: &Path, timeout: Duration) -> Result<(), String> {
        run(
            Path::new("/bin/sh"),
            &["-c".into(), script.into()],
            File::open(file).unwrap(),
            timeout,
        )
    }

    #[test]
    fn feeds_the_file_and_reports_failures() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, out) = (tmp.path().join("in"), tmp.path().join("out"));
        fs::write(&src, b"\x89PNG\0\xff").unwrap();
        let long = Duration::from_secs(10);

        sh(&format!("cat > '{}'", out.display()), &src, long).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"\x89PNG\0\xff");
        // A background process that lives on does not hold the call up.
        let t = Instant::now();
        sh("sleep 3 & exit 0", &src, long).unwrap();
        assert!(t.elapsed() < Duration::from_secs(2));

        assert!(
            sh("exit 1", &src, long)
                .unwrap_err()
                .starts_with("sh failed")
        );
        assert_eq!(
            sh("exec sleep 30", &src, Duration::from_millis(50)).unwrap_err(),
            "sh did not finish"
        );
    }
}
