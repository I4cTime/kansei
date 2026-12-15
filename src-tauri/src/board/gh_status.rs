//! gh_status.

use serde::Serialize;

use super::gh::{Runner, spawn_error};

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GhStatus {
    pub available: bool,
    pub login: Option<String>,
    pub scopes: Vec<String>,
    pub error: Option<String>,
}

/// Parse `gh auth status` text (stdout and stderr together). Only the login
/// and scopes are kept; the masked token line is ignored.
pub fn parse_auth_status(text: &str, ok: bool) -> GhStatus {
    struct Account {
        login: String,
        active: bool,
        scopes: Vec<String>,
    }
    let mut accounts: Vec<Account> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(i) = t.find("Logged in to github.com account ") {
            let rest = &t[i + "Logged in to github.com account ".len()..];
            if let Some(login) = rest.split_whitespace().next() {
                accounts.push(Account {
                    login: login.to_owned(),
                    active: false,
                    scopes: Vec::new(),
                });
            }
        } else if let Some(acc) = accounts.last_mut() {
            if t.contains("Active account: true") {
                acc.active = true;
            } else if let Some(rest) = t.strip_prefix("- Token scopes:") {
                acc.scopes = rest
                    .split(',')
                    .map(|s| s.trim().trim_matches('\'').trim().to_owned())
                    .filter(|s| !s.is_empty() && s != "none")
                    .collect();
            }
        }
    }
    let chosen = accounts
        .iter()
        .position(|a| a.active)
        .or(if accounts.is_empty() { None } else { Some(0) });
    match chosen {
        Some(i) if ok || accounts[i].active => GhStatus {
            available: true,
            login: Some(accounts[i].login.clone()),
            scopes: accounts[i].scopes.clone(),
            error: None,
        },
        _ => {
            let error = text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && *l != "github.com" && !l.contains("Token:"))
                .map(str::to_owned)
                .unwrap_or_else(|| "gh is not logged in to github.com".into());
            GhStatus {
                available: false,
                login: None,
                scopes: Vec::new(),
                error: Some(error),
            }
        }
    }
}

pub fn status_with(run: &Runner<'_>) -> GhStatus {
    match run(&["auth", "status", "--hostname", "github.com"], None) {
        Ok(out) => parse_auth_status(&format!("{}\n{}", out.stdout, out.stderr), out.ok),
        Err(e) => GhStatus {
            available: false,
            login: None,
            scopes: Vec::new(),
            error: Some(spawn_error(e)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_auth_status() {
        let text = "github.com\n  \u{2713} Logged in to github.com account acme (keyring)\n  - Active account: true\n  - Git operations protocol: https\n  - Token: gho_****\n  - Token scopes: 'gist', 'project', 'read:org', 'repo', 'workflow'\n";
        let s = parse_auth_status(text, true);
        assert_eq!(
            s,
            GhStatus {
                available: true,
                login: Some("acme".into()),
                scopes: vec![
                    "gist".into(),
                    "project".into(),
                    "read:org".into(),
                    "repo".into(),
                    "workflow".into()
                ],
                error: None,
            }
        );
        let s = parse_auth_status(
            "You are not logged into any GitHub hosts. To log in, run: gh auth login\n",
            false,
        );
        assert!(!s.available);
        assert_eq!(
            s.error.as_deref(),
            Some("You are not logged into any GitHub hosts. To log in, run: gh auth login")
        );
        assert!(!serde_json::to_string(&s).unwrap().contains("gho_"));
    }
}
