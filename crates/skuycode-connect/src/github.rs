//! GitHub authentication: a stored personal access token from the OS keyring, or the bundled/PATH
//! GitHub CLI (`gh auth token`) when the account uses CLI sign-in.

use std::process::{Command, Stdio};

use serde_json::Value;

use crate::providers::ProviderId;
use crate::state::{self, AccountV2, StateV2, TokenSet};
use crate::{cli, http, keyring};

pub const API: &str = "https://api.github.com";

const STRIPPED_ENV: &[&str] = &[
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_HOST",
    "GH_DEBUG",
    "GH_BROWSER",
    "BROWSER",
    "GH_CONFIG_DIR",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
    "OPENCODE_SERVER_PASSWORD",
    "OPENCODE_SERVER_URL",
];

fn gh_command() -> Command {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let name = if cfg!(windows) { "gh.exe" } else { "gh" };
        candidates.push(dir.join(name));
        if let Some(parent) = dir.parent() {
            candidates.push(parent.join("SKUYCODE").join(name));
        }
    }
    let program = candidates.into_iter().find(|p| p.is_file()).unwrap_or_else(|| {
        std::path::PathBuf::from(if cfg!(windows) { "gh.exe" } else { "gh" })
    });
    let mut cmd = Command::new(program);
    for key in STRIPPED_ENV {
        cmd.env_remove(key);
    }
    cmd.env("GH_NO_UPDATE_NOTIFIER", "1").env("NO_COLOR", "1");
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

pub fn gh_available() -> bool {
    let mut cmd = gh_command();
    cmd.args(["auth", "token", "--hostname", "github.com"]);
    cmd.output().is_ok_and(|out| out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty())
}

pub fn gh_token() -> Result<String, String> {
    let mut cmd = gh_command();
    cmd.args(["auth", "token", "--hostname", "github.com"]);
    let output = cmd
        .output()
        .map_err(|_| "GitHub CLI (gh) is not available. Paste a personal access token instead.".to_owned())?;
    if !output.status.success() {
        return Err("Sign in with GitHub CLI or paste a personal access token.".to_owned());
    }
    let token = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if token.is_empty() {
        return Err("Sign in with GitHub CLI or paste a personal access token.".to_owned());
    }
    Ok(token)
}

pub fn verify_token(token: &str) -> Result<String, String> {
    let auth = format!("Bearer {token}");
    let url = format!("{API}/user");
    let headers = [
        ("Authorization", auth.as_str()),
        ("Accept", "application/vnd.github+json"),
        ("X-GitHub-Api-Version", "2022-11-28"),
        ("User-Agent", "SKUYCODE-Connect"),
    ];
    let resp = http::request("GET", &url, &headers, None)?;
    if resp.status == 401 || resp.status == 403 {
        return Err("GitHub rejected this token. Check that it is valid and has not expired.".to_owned());
    }
    let resp = http::ensure_ok(resp, "GitHub")?;
    let user: Value = resp.json().map_err(|_| "Could not verify your GitHub account.".to_owned())?;
    let login = user.get("login").and_then(Value::as_str).unwrap_or("").to_owned();
    if login.is_empty() {
        return Err("Could not verify your GitHub account.".to_owned());
    }
    Ok(login)
}

/// Connects GitHub with a pasted PAT, or falls back to the active GitHub CLI account.
pub fn connect(raw_token: Option<&str>) -> Result<String, String> {
    let raw = raw_token.map(str::trim).filter(|s| !s.is_empty());
    let (login, auth, stored) = match raw {
        Some(token) => {
            if token.len() > 512 || token.chars().any(|c| c.is_control()) {
                return Err("Paste a single GitHub personal access token.".to_owned());
            }
            let login = verify_token(token)?;
            (login, "pat", Some(token.to_owned()))
        }
        None => {
            let token = gh_token()?;
            let login = verify_token(&token)?;
            (login, "gh", None)
        }
    };
    match stored {
        Some(token) => {
            keyring::write_token(
                "github",
                &TokenSet {
                    access_token: token,
                    token_type: "pat".to_owned(),
                    ..TokenSet::default()
                },
            )?;
        }
        None => {
            drop(keyring::delete_token("github"));
        }
    };
    let label = login.clone();
    state::update(|s| {
        s.accounts.insert(
            "github".to_owned(),
            AccountV2 {
                connected: true,
                label: label.clone(),
                auth: auth.to_owned(),
                connected_at_ms: state::now_ms(),
                checked_at_ms: 0,
                read_tools: Default::default(),
                write_auto_allow: Default::default(),
                scopes: vec!["GitHub token account".to_owned()],
            },
        );
    })?;
    drop(cli::ensure_registered());
    Ok(login)
}

/// Resolves the current GitHub token for a connected account and verifies its login is unchanged.
pub fn token_for(state: &StateV2) -> Result<String, String> {
    let account = state.account(ProviderId::Github.id()).ok_or_else(|| "Connect this account first.".to_owned())?;
    let stored = keyring::read_token("github")?.map(|t| t.access_token).filter(|t| !t.is_empty());
    let token = if account.auth == "gh" || (account.auth.is_empty() && stored.is_none()) {
        gh_token()?
    } else {
        stored.ok_or_else(|| "Reconnect GitHub in Connectors.".to_owned())?
    };
    let login = verify_token(&token)?;
    if !account.label.is_empty() && account.label != login {
        return Err("GitHub account changed. Reconnect in SKUYCODE.".to_owned());
    }
    Ok(token)
}

pub fn headers(token: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Authorization", format!("Bearer {token}")),
        ("Accept", "application/vnd.github+json".to_owned()),
        ("X-GitHub-Api-Version", "2022-11-28".to_owned()),
        ("User-Agent", "SKUYCODE-Connect".to_owned()),
    ]
}
