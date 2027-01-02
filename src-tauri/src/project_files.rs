//! Text files of a tab's project, read only (CONTRACT.md "Terminal links").
//!
//! A link in a terminal may name any file of the project the tab runs in. The
//! editor sheet shows those without editing them: this is a rule of its own
//! beside the allowlist in `files.rs`, and nothing here writes.

use std::io::{self, ErrorKind};
use std::path::Path;

use crate::canvas;
use crate::files::{WORKTREES, blocking, is_project_root};

/// Refuse to show bigger files than this.
const MAX_BYTES: u64 = 2 * 1024 * 1024;

/// Endings of key stores and of files that hold variables with secrets. They
/// count anywhere after the first dot, so a `server.key.bak` is one too.
const SECRET_ENDINGS: [&str; 15] = [
    "env", "htpasswd", "jks", "kdbx", "key", "keystore", "ovpn", "p12", "p8", "pem", "pfx", "pk8",
    "ppk", "tfstate", "tfvars",
];

/// Names that hold secrets whatever follows the first dot.
const SECRET_NAMES: [&str; 3] = ["htpasswd", "netrc", "pgpass"];

/// SSH keys, `id_ed25519_work` and the like too, whatever follows.
const SSH_KEYS: [&str; 4] = ["id_dsa", "id_ecdsa", "id_ed25519", "id_rsa"];

/// Names that hold secrets unless the file is source code (`secrets.rs`), also
/// with more behind a `-` or `_` (`credentials-prod.json`).
const SECRET_UNLESS_CODE: [&str; 11] = [
    "client_secret",
    "credential",
    "credentials",
    "deploy_key",
    "env",
    "kubeconfig",
    "secret",
    "secrets",
    "service-account",
    "service_account",
    "token",
];

/// The signing settings of an Android project.
const SECRET_PROPERTIES: [&str; 2] = ["key.properties", "keystore.properties"];

const CODE_ENDINGS: [&str; 20] = [
    "c", "cpp", "cs", "css", "d", "go", "h", "html", "java", "js", "jsx", "kt", "mjs", "php", "py",
    "rb", "rs", "swift", "ts", "tsx",
];

/// A file name that says it holds secrets, without a leading dot. Short on
/// purpose: hidden names are refused before this is asked.
fn secret_like(name: &str) -> bool {
    let name = name.to_lowercase();
    // What editors and copies leave behind: `server.key~`.
    let name = name.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '~' | '.'));
    let mut parts = name.split('.');
    let stem = parts.next().unwrap_or_default();
    let endings: Vec<&str> = parts.collect();
    let stem_is = |words: &[&str]| {
        words.iter().any(|word| {
            stem.strip_prefix(word)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['_', '-']))
        })
    };
    SECRET_NAMES.contains(&stem)
        || stem_is(&SSH_KEYS)
        || endings.iter().any(|e| SECRET_ENDINGS.contains(e))
        || SECRET_PROPERTIES.iter().any(|p| name.starts_with(p))
        || name.contains("firebase-adminsdk")
        || (stem_is(&SECRET_UNLESS_CODE)
            && !endings.last().is_some_and(|e| CODE_ENDINGS.contains(e)))
}

fn named(path: &Path, test: fn(&str) -> bool) -> bool {
    path.file_name()
        .is_some_and(|name| test(&name.to_string_lossy()))
}

/// Where tools that install skills for several agents put them; they link each
/// one into `.claude/skills/`.
const SHARED_SKILLS: &str = ".agents/skills";

/// A link in a project's Claude configuration may be read when it leads to
/// `rel`, a resolved path below the project's root outside that configuration:
/// a `CLAUDE.md` is often a link to `AGENTS.md`. What the link is called says
/// nothing, so a hidden file or one named like a secret stays closed.
pub fn link_target_ok(rel: &Path) -> bool {
    let shown = rel.strip_prefix(SHARED_SKILLS).unwrap_or(rel);
    !canvas::has_hidden_part(shown) && !named(shown, secret_like)
}

/// `below` without `.claude/worktrees/<name>/`, where Claude Code keeps the
/// worktrees of a project: a file in one counts as a file of a project of its
/// own. Any other path as it is, a file right in `worktrees` included.
fn in_worktree(below: &Path) -> &Path {
    let Ok(rest) = below.strip_prefix(WORKTREES) else {
        return below;
    };
    let mut parts = rest.components();
    match parts.next() {
        Some(name) if !canvas::has_hidden_part(name.as_ref()) => match parts.as_path() {
            file if file.as_os_str().is_empty() => below,
            file => file,
        },
        _ => below,
    }
}

/// The bytes of the file at `real`, a path without links: one that took the
/// file's place since it was resolved is refused.
fn read_resolved(real: &Path) -> io::Result<Vec<u8>> {
    canvas::read_plain_file(real, MAX_BYTES)
}

/// The text of `path` when it is a file the sheet may show for a tab that runs
/// in `folder`, else why not. The rule looks at the path with every link
/// resolved; the name the link was given has to pass as well.
fn read_in(folder: &Path, path: &str) -> Result<String, &'static str> {
    let given = Path::new(path);
    if path.contains('\0') || !given.is_absolute() {
        return Err("not an absolute path");
    }
    let root = folder
        .canonicalize()
        .map_err(|_| "no project folder")
        // Everything is inside that one.
        .and_then(|dir| match dir.parent() {
            Some(_) => Ok(dir),
            None => Err("no project folder"),
        })?;
    let real = given.canonicalize().map_err(|_| "cannot be read")?;
    let below = real
        .strip_prefix(&root)
        .map_err(|_| "outside the project folder")?;
    if canvas::has_hidden_part(in_worktree(below)) || named(given, |n| n.starts_with('.')) {
        return Err("hidden");
    }
    if named(&real, secret_like) || named(given, secret_like) {
        return Err("may hold secrets");
    }
    let bytes = read_resolved(&real).map_err(|e| match e.kind() {
        ErrorKind::FileTooLarge => "too large",
        ErrorKind::InvalidInput => "not a regular file",
        _ => "cannot be read",
    })?;
    canvas::plain_text(bytes).ok_or("not a text file")
}

/// [`read_in`] for a tab's working directory as the front end names it: only a
/// folder a terminal was started in, or another known project root, counts.
pub fn read(cwd: &str, path: &str) -> Result<String, &'static str> {
    let folder = Path::new(cwd);
    if !folder.is_absolute() || !is_project_root(folder) {
        return Err("no project folder");
    }
    read_in(folder, path)
}

#[tauri::command]
pub async fn project_file_read(cwd: String, path: String) -> Result<String, String> {
    blocking(move || read(&cwd, &path).map_err(|why| format!("cannot show {path}: {why}"))).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::register_project_root;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    /// A project in a hidden folder (what is above the root is not asked), and
    /// a folder beside it whose name starts the same.
    fn project() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap().join(".cache");
        let root = base.join("app");
        for dir in ["app/src", "app/.git", "app/docs/.private/sub", "app-two"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        (tmp, root)
    }

    fn open(root: &Path, rel: &str) -> Result<String, &'static str> {
        read_in(root, root.join(rel).to_str().unwrap())
    }

    #[test]
    fn a_visible_text_file_of_the_project_is_read() {
        let (_tmp, root) = project();
        fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        fs::write(root.join("Makefile"), "").unwrap();
        fs::write(root.join("bom.txt"), b"\xef\xbb\xbfhi").unwrap();
        symlink(root.join("src"), root.join("link")).unwrap();
        for (rel, text) in [
            ("src/main.rs", "fn main() {}"),
            ("src/../src/main.rs", "fn main() {}"),
            ("link/main.rs", "fn main() {}"),
            ("Makefile", ""),
            ("bom.txt", "hi"),
        ] {
            assert_eq!(open(&root, rel).as_deref(), Ok(text), "{rel}");
        }
        // The folder itself may be reached through a link.
        let alias = root.with_file_name("alias");
        symlink(&root, &alias).unwrap();
        assert!(open(&alias, "src/main.rs").is_ok());
        assert!(read_in(&alias, root.join("src/main.rs").to_str().unwrap()).is_ok());
    }

    #[test]
    fn everything_else_is_refused() {
        let (_tmp, root) = project();
        let outside = root.with_file_name("app-two").join("a.txt");
        for file in [
            outside.clone(),
            root.join(".env"),
            root.join(".git/config"),
            root.join("docs/.private/sub/a.txt"),
            root.join("server.key"),
            root.join("plain.txt"),
        ] {
            fs::write(file, "TOP-SECRET").unwrap();
        }
        fs::write(root.join("nul.txt"), b"a\0b").unwrap();
        fs::write(root.join("latin1.txt"), b"caf\xe9").unwrap();
        // Past the first 8 KiB, where a sample would not see it.
        let mut late = vec![b'a'; 20_000];
        late.push(0);
        fs::write(root.join("late.txt"), late).unwrap();
        for (link, to) in [
            ("escape.txt", outside.clone()),
            ("up", root.with_file_name("app-two")),
            ("env.txt", root.join(".env")),
            ("git", root.join(".git")),
            ("cert.txt", root.join("server.key")),
            (".shown", root.join("plain.txt")),
            ("id_rsa", root.join("plain.txt")),
            ("dangling.txt", root.join("nope")),
            ("null.txt", "/dev/null".into()),
        ] {
            symlink(to, root.join(link)).unwrap();
        }
        for (rel, why) in [
            ("../app-two/a.txt", "outside the project folder"),
            ("escape.txt", "outside the project folder"),
            ("up/a.txt", "outside the project folder"),
            ("null.txt", "outside the project folder"),
            (".env", "hidden"),
            ("env.txt", "hidden"),
            (".git/config", "hidden"),
            ("git/config", "hidden"),
            ("docs/.private/sub/a.txt", "hidden"),
            (".shown", "hidden"),
            ("server.key", "may hold secrets"),
            ("cert.txt", "may hold secrets"),
            ("id_rsa", "may hold secrets"),
            ("nul.txt", "not a text file"),
            ("latin1.txt", "not a text file"),
            ("late.txt", "not a text file"),
            ("src", "not a regular file"),
            ("", "not a regular file"),
            ("dangling.txt", "cannot be read"),
            ("missing.txt", "cannot be read"),
        ] {
            assert_eq!(open(&root, rel), Err(why), "{rel}");
        }
        for path in ["plain.txt", "", "~/plain.txt"] {
            assert_eq!(read_in(&root, path), Err("not an absolute path"), "{path}");
        }
    }

    #[test]
    fn a_worktree_counts_as_a_project() {
        let (_tmp, root) = project();
        let trees = root.join(".claude/worktrees");
        let outside = root.with_file_name("app-two");
        for dir in [
            "x/src",
            "x/.git",
            "x/.claude/worktrees/y",
            ".hidden",
            "../other",
            "../other/worktrees/x",
        ] {
            fs::create_dir_all(trees.join(dir)).unwrap();
        }
        for file in [
            trees.join("x/src/a.rs"),
            trees.join("x/b.rs"),
            trees.join("x/.env"),
            trees.join("x/.git/config"),
            trees.join("x/.claude/worktrees/y/a.rs"),
            trees.join("x/server.key"),
            trees.join("x/secrets.yaml"),
            trees.join(".hidden/a.rs"),
            trees.join("a.rs"),
            root.join(".claude/other/a.rs"),
            root.join(".claude/other/worktrees/x/a.rs"),
            root.join(".claude/a.rs"),
            outside.join("a.rs"),
        ] {
            fs::write(file, "text").unwrap();
        }
        fs::create_dir_all(root.join("src/.claude/worktrees/x")).unwrap();
        fs::write(root.join("src/.claude/worktrees/x/a.rs"), "text").unwrap();
        fs::write(trees.join("x/nul.rs"), b"a\0b").unwrap();
        fs::write(trees.join("x/big.rs"), vec![b'a'; MAX_BYTES as usize + 1]).unwrap();
        symlink(&outside, trees.join("away")).unwrap();
        symlink(outside.join("a.rs"), trees.join("x/away.rs")).unwrap();
        symlink(root.join(".git"), trees.join("git")).unwrap();
        fs::write(root.join(".git/a.rs"), "text").unwrap();

        for rel in ["x/src/a.rs", "x/b.rs"] {
            let rel = format!(".claude/worktrees/{rel}");
            assert_eq!(open(&root, &rel).as_deref(), Ok("text"), "{rel}");
        }
        for (rel, why) in [
            (".claude/worktrees/x/.env", "hidden"),
            (".claude/worktrees/x/.git/config", "hidden"),
            (".claude/worktrees/x/.claude/worktrees/y/a.rs", "hidden"),
            (".claude/worktrees/.hidden/a.rs", "hidden"),
            (".claude/worktrees/a.rs", "hidden"),
            (".claude/worktrees/git/a.rs", "hidden"),
            (".claude/worktrees/x/../../a.rs", "hidden"),
            (".claude/worktrees/x", "hidden"),
            (".claude/other/a.rs", "hidden"),
            (".claude/other/worktrees/x/a.rs", "hidden"),
            (".claude/a.rs", "hidden"),
            ("src/.claude/worktrees/x/a.rs", "hidden"),
            (".claude/worktrees/x/server.key", "may hold secrets"),
            (".claude/worktrees/x/secrets.yaml", "may hold secrets"),
            (".claude/worktrees/x/src", "not a regular file"),
            (".claude/worktrees/x/nul.rs", "not a text file"),
            (".claude/worktrees/x/big.rs", "too large"),
            (".claude/worktrees/away/a.rs", "outside the project folder"),
            (".claude/worktrees/x/away.rs", "outside the project folder"),
        ] {
            assert_eq!(open(&root, rel), Err(why), "{rel}");
        }
    }

    #[test]
    fn the_size_limit_is_two_mib() {
        let (_tmp, root) = project();
        let text = |len: usize| fs::write(root.join("a.txt"), vec![b'a'; len]).unwrap();
        text(MAX_BYTES as usize);
        assert_eq!(
            open(&root, "a.txt").map(|t| t.len()),
            Ok(MAX_BYTES as usize)
        );
        text(MAX_BYTES as usize + 1);
        assert_eq!(open(&root, "a.txt"), Err("too large"));
    }

    #[test]
    fn a_link_in_place_of_the_resolved_file_is_refused() {
        let (_tmp, root) = project();
        fs::write(root.join("a.txt"), "hi").unwrap();
        symlink(root.join("a.txt"), root.join("b.txt")).unwrap();
        assert_eq!(read_resolved(&root.join("a.txt")).unwrap(), b"hi");
        assert!(read_resolved(&root.join("b.txt")).is_err());
        // By its own name a link is fine: it is resolved first.
        assert!(open(&root, "b.txt").is_ok());
    }

    #[test]
    fn a_fifo_or_socket_does_not_block() {
        let (_tmp, root) = project();
        let fifo = root.join("pipe.txt");
        let name = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let _socket = std::os::unix::net::UnixListener::bind(root.join("sock.txt")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send((open(&root, "pipe.txt"), open(&root, "sock.txt")));
        });
        let (fifo, socket) = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the read blocked");
        assert_eq!(fifo, Err("not a regular file"));
        assert!(socket.is_err());
    }

    #[test]
    fn a_folder_has_to_be_a_known_one() {
        let (_tmp, root) = project();
        fs::write(root.join("a.txt"), "hi").unwrap();
        let cwd = root.to_str().unwrap();
        let file = root.join("a.txt");
        let file = file.to_str().unwrap();
        assert_eq!(read(cwd, file), Err("no project folder"));
        register_project_root(&root);
        assert_eq!(read(cwd, file).as_deref(), Ok("hi"));
        for cwd in ["", ".", "/definitely/not/here/kansei"] {
            assert_eq!(read(cwd, file), Err("no project folder"), "{cwd:?}");
        }
        // Everything is inside /, so it is no project.
        assert_eq!(read_in(Path::new("/"), file), Err("no project folder"));
    }

    #[test]
    fn secret_like_names() {
        for name in [
            "id_rsa",
            "id_ed25519.pub",
            "ID_RSA.old",
            "server.key",
            "server.key.bak",
            "cert.PEM",
            "store.p12",
            "prod.env",
            "prod.env.local",
            "env",
            "env.production",
            "terraform.tfstate.backup",
            "credentials",
            "Credentials.json",
            "secrets.yaml",
            "secret.txt",
            "client_secret.json",
            "service-account.json",
            "token",
            "netrc",
            "server.key~",
            "server.key ",
            "server.key. ~",
            "credentials~",
            "id_rsa.pub",
            "id_ed25519_work",
            "id_rsa-old",
            "id_ecdsa_sk",
            "client_secret_12-ab.apps.googleusercontent.com.json",
            "credentials-prod.json",
            "secrets-prod.yaml",
            "service-account-prod.json",
            "service_account_prod.json",
            "token-usage.md",
            "AuthKey_AB12.p8",
            "key.pk8",
            "terraform.tfvars",
            "prod.auto.tfvars.json",
            "office.ovpn",
            "kubeconfig",
            "kubeconfig-prod.yaml",
            "deploy_key",
            "deploy_key.pub",
            "key.properties",
            "keystore.properties",
            "keystore.properties.bak",
            "app-firebase-adminsdk-x1-ab.json",
        ] {
            assert!(secret_like(name), "{name}");
        }
        for name in [
            "main.rs",
            "secrets.rs",
            "credentials.test.ts",
            "env.d.ts",
            "vite-env.d.ts",
            "environment.md",
            "keyboard.ts",
            "key.ts",
            "tokens.json",
            "token_utils.rs",
            "secrets-store.ts",
            "kubeconfig.go",
            "secretary.md",
            "environment-prod.json",
            "id_rsabc.txt",
            "gradle.properties",
            "monkey.properties",
            "firebase.json",
            "notes~",
            "Makefile",
            "",
        ] {
            assert!(!secret_like(name), "{name}");
        }
    }
}
