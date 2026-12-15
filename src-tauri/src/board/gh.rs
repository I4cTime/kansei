//! gh runner.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::files::home_dir;

/// A gh call that takes longer than this is killed.
const GH_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default)]
pub struct GhOut {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs `gh <args>` with optional stdin. Production: [`real_gh`]; tests pass
/// their own function.
pub type Runner<'a> = dyn Fn(&[&str], Option<&str>) -> io::Result<GhOut> + Sync + 'a;

fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

/// `gh` on PATH, else the usual install spots (the desktop session's PATH may
/// lack mise and ~/.local/bin), else plain "gh" (spawn then reports NotFound).
fn gh_program() -> PathBuf {
    static GH: LazyLock<PathBuf> = LazyLock::new(|| {
        if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                let c = dir.join("gh");
                if is_executable(&c) {
                    return c;
                }
            }
        }
        if let Ok(home) = home_dir() {
            for rel in [".local/bin/gh", ".local/share/mise/shims/gh"] {
                let c = home.join(rel);
                if is_executable(&c) {
                    return c;
                }
            }
        }
        for c in ["/usr/local/bin/gh", "/usr/bin/gh"] {
            if is_executable(Path::new(c)) {
                return PathBuf::from(c);
            }
        }
        PathBuf::from("gh")
    });
    GH.clone()
}

/// The `gh` command line with GITHUB_TOKEN removed and prompts disabled.
pub fn gh_command(program: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(program);
    c.args(args)
        .env_remove("GITHUB_TOKEN")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

/// Spawn gh (GITHUB_TOKEN removed), feed stdin, wait up to GH_TIMEOUT.
pub fn real_gh(args: &[&str], stdin: Option<&str>) -> io::Result<GhOut> {
    let mut cmd = gh_command(&gh_program(), args);
    if stdin.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd.spawn()?;
    let feeder = stdin.and_then(|input| {
        let mut pipe = child.stdin.take()?;
        let input = input.to_owned();
        Some(std::thread::spawn(move || {
            // A gh that exits early closes the pipe; its status and stderr say why.
            let _ = pipe.write_all(input.as_bytes());
        }))
    });
    let mut out = child.stdout.take().expect("stdout is piped");
    let mut err = child.stderr.take().expect("stderr is piped");
    let read_out = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = out.read_to_end(&mut v);
        v
    });
    let read_err = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = err.read_to_end(&mut v);
        v
    });
    let deadline = Instant::now() + GH_TIMEOUT;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("gh did not answer within {} s", GH_TIMEOUT.as_secs()),
            ));
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    if let Some(f) = feeder {
        let _ = f.join();
    }
    let stdout = String::from_utf8_lossy(&read_out.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&read_err.join().unwrap_or_default()).into_owned();
    Ok(GhOut {
        ok: status.success(),
        stdout,
        stderr,
    })
}

pub(super) fn spawn_error(e: io::Error) -> String {
    if e.kind() == io::ErrorKind::NotFound {
        "gh is not installed (or not on PATH)".into()
    } else {
        format!("could not run gh: {e}")
    }
}

fn failure_text(out: &GhOut) -> String {
    let t = out.stderr.trim();
    let t = if t.is_empty() { out.stdout.trim() } else { t };
    let t = t.strip_prefix("gh: ").unwrap_or(t);
    if t.is_empty() {
        "gh exited with an error".into()
    } else {
        t.lines().take(6).collect::<Vec<_>>().join(" ")
    }
}

/// Run gh; stdout on success, the error text otherwise.
pub(super) fn gh(run: &Runner<'_>, args: &[&str], stdin: Option<&str>) -> Result<String, String> {
    let out = run(args, stdin).map_err(spawn_error)?;
    if out.ok {
        Ok(out.stdout)
    } else {
        Err(failure_text(&out))
    }
}

/// `gh api graphql` with a JSON body on stdin. Returns `data` (when present,
/// even next to errors) and the error messages.
pub(super) fn graphql(
    run: &Runner<'_>,
    query: &str,
    variables: Value,
) -> Result<(Value, Vec<String>), String> {
    let body = json!({ "query": query, "variables": variables }).to_string();
    let out = run(&["api", "graphql", "--input", "-"], Some(&body)).map_err(spawn_error)?;
    let parsed: Option<Value> = serde_json::from_str(out.stdout.trim()).ok();
    let errors: Vec<String> = parsed
        .as_ref()
        .and_then(|v| v.get("errors"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|e| {
                    e.get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("GraphQL error")
                        .to_owned()
                })
                .collect()
        })
        .unwrap_or_default();
    match parsed
        .as_ref()
        .and_then(|v| v.get("data"))
        .filter(|d| !d.is_null())
    {
        Some(data) => Ok((data.clone(), errors)),
        None if !errors.is_empty() => Err(errors.join("; ")),
        None if !out.ok => Err(failure_text(&out)),
        None => Err("gh api graphql returned no data".into()),
    }
}

/// Like [`graphql`], but any error message fails the call (mutations).
pub(super) fn graphql_strict(
    run: &Runner<'_>,
    query: &str,
    variables: Value,
) -> Result<Value, String> {
    let (data, errors) = graphql(run, query, variables)?;
    if errors.is_empty() {
        Ok(data)
    } else {
        Err(errors.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gh_children_lose_github_token() {
        let cmd = gh_command(Path::new("gh"), &["auth", "status"]);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(
            envs.contains(&(std::ffi::OsStr::new("GITHUB_TOKEN"), None)),
            "{envs:?}"
        );
        assert!(envs.contains(&(
            std::ffi::OsStr::new("GH_PROMPT_DISABLED"),
            Some(std::ffi::OsStr::new("1"))
        )));
    }
}
