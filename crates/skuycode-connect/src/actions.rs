//! High-level account actions shared by the native modal and CLI.

use crate::providers::ProviderId;
use crate::state::{self, AccountV2, ActivityEntry, StateV2};
use crate::{apis, cli, github, keyring, oauth, tools};

pub fn record(provider: &str, tool: &str, kind: &str, ok: bool, detail: &str) {
    let detail: String = detail.chars().filter(|c| !c.is_control()).take(200).collect();
    let entry = ActivityEntry {
        at_ms: state::now_ms(),
        provider: provider.to_owned(),
        tool: tool.to_owned(),
        kind: kind.to_owned(),
        ok,
        detail,
    };
    drop(state::update(|s| s.push_activity(entry)));
}

pub fn connect_github(raw_token: Option<&str>) -> Result<String, String> {
    let login = github::connect(raw_token)?;
    let detail = match raw_token.map(str::trim).filter(|s| !s.is_empty()) {
        Some(_) => "Connected with a personal access token",
        None => "Connected with GitHub CLI",
    };
    record("github", "connect", "account", true, detail);
    Ok(login)
}

pub fn connect_token(provider_id: &str, token: &str) -> Result<String, String> {
    let provider = ProviderId::parse(provider_id).ok_or_else(|| "Unknown provider.".to_owned())?;
    if provider.is_google() || provider == ProviderId::Github {
        return Err("Use the sign-in flow for this provider.".to_owned());
    }
    let name = apis::connect_token(provider, token)?;
    record(provider.id(), "connect", "account", true, "Token saved to the OS keyring");
    Ok(name)
}

pub fn disconnect(provider_id: &str) -> Result<StateV2, String> {
    let provider = ProviderId::parse(provider_id).ok_or_else(|| "Unknown provider.".to_owned())?;
    let id = provider.id().to_owned();
    keyring::delete_token(&id).ok();
    let updated = state::update(|s| s.disconnect(&id))?;
    if provider.is_google() && !ProviderId::any_google_connected(&updated) {
        keyring::delete_google_client().ok();
    }
    record(&id, "disconnect", "account", true, "Disconnected locally");
    Ok(updated)
}

pub fn set_read_tool(provider_id: &str, tool: &str, enabled: bool) -> Result<StateV2, String> {
    let provider = ProviderId::parse(provider_id).ok_or_else(|| "Unknown provider.".to_owned())?;
    let spec = tools::find(tool).ok_or_else(|| "Unknown tool.".to_owned())?;
    if spec.provider != provider || spec.is_write() {
        return Err("Only read tools have switches.".to_owned());
    }
    let id = provider.id().to_owned();
    let tool_name = spec.name.to_owned();
    state::update(|s| {
        if let Some(account) = s.accounts.get_mut(&id).filter(|a| a.connected) {
            account.read_tools.insert(tool_name.clone(), enabled);
        }
    })
    .and_then(|state| {
        if state.is_connected(&id) {
            Ok(state)
        } else {
            Err("Connect this account first.".to_owned())
        }
    })
}

pub fn set_write_auto_allow(provider_id: &str, tool: &str, enabled: bool) -> Result<StateV2, String> {
    let provider = ProviderId::parse(provider_id).ok_or_else(|| "Unknown provider.".to_owned())?;
    let spec = tools::find(tool).ok_or_else(|| "Unknown tool.".to_owned())?;
    if spec.provider != provider || !spec.is_write() {
        return Err("Only write tools have automatic approval.".to_owned());
    }
    let id = provider.id().to_owned();
    let tool_name = spec.name.to_owned();
    state::update(|s| {
        if let Some(account) = s.accounts.get_mut(&id).filter(|a| a.connected) {
            if enabled {
                account.write_auto_allow.insert(tool_name.clone(), true);
            } else {
                account.write_auto_allow.remove(&tool_name);
            }
        }
    })
    .and_then(|state| {
        if state.is_connected(&id) {
            Ok(state)
        } else {
            Err("Connect this account first.".to_owned())
        }
    })
}

pub fn set_all_writes_auto_allow(provider_id: &str, enabled: bool) -> Result<StateV2, String> {
    let provider = ProviderId::parse(provider_id).ok_or_else(|| "Unknown provider.".to_owned())?;
    let names: Vec<String> = tools::for_provider(provider)
        .filter(|spec| spec.is_write())
        .map(|spec| spec.name.to_owned())
        .collect();
    let id = provider.id().to_owned();
    state::update(|s| {
        if let Some(account) = s.accounts.get_mut(&id).filter(|a| a.connected) {
            for name in &names {
                if enabled {
                    account.write_auto_allow.insert(name.clone(), true);
                } else {
                    account.write_auto_allow.remove(name);
                }
            }
        }
    })
    .and_then(|state| {
        if state.is_connected(&id) {
            Ok(state)
        } else {
            Err("Connect this account first.".to_owned())
        }
    })
}

pub fn check(provider_id: &str) -> Result<StateV2, String> {
    let provider = ProviderId::parse(provider_id).ok_or_else(|| "Unknown provider.".to_owned())?;
    let state = StateV2::load()?;
    match apis::check_access(&state, provider) {
        Ok(()) => {
            record(provider.id(), "check", "account", true, "Access verified");
            state::update(|s| {
                if let Some(account) = s.accounts.get_mut(provider.id()) {
                    account.checked_at_ms = state::now_ms();
                }
            })
        }
        Err(err) => {
            record(provider.id(), "check", "account", false, &err);
            Err(err)
        }
    }
}

pub fn clear_activity() -> Result<StateV2, String> {
    state::update(|s| s.activity.clear())
}

pub fn google_begin(provider_id: &str, raw_client_json: Option<&str>) -> Result<oauth::PendingGoogle, String> {
    let provider = ProviderId::parse(provider_id).ok_or_else(|| "Unknown provider.".to_owned())?;
    if !provider.is_google() {
        return Err("This provider does not use Google sign-in.".to_owned());
    }
    oauth::begin_google(provider, raw_client_json)
}

pub fn google_finish(pending: oauth::PendingGoogle) -> Result<(), String> {
    let provider = pending.provider;
    let result = oauth::wait_google(pending);
    match &result {
        Ok(()) => record(provider.id(), "connect", "account", true, "Connected with Google OAuth"),
        Err(err) => record(provider.id(), "connect", "account", false, err),
    }
    result
}

pub fn remote_add(app: &str, url: &str) -> Result<(), String> {
    cli::add_remote(app, url)?;
    record(app, "remote_add", "remote", true, "Added to global OpenCode MCP settings");
    Ok(())
}

pub fn remote_auth(app: &str) -> Result<String, String> {
    let result = cli::remote_auth(app);
    let detail = match &result {
        Ok(_) => "Sign-in requested",
        Err(err) => err.as_str(),
    };
    record(app, "remote_auth", "remote", result.is_ok(), detail);
    result
}

pub fn remote_logout(app: &str) -> Result<String, String> {
    cli::remote_logout(app)
}

/// Rebuilds the provider list after account changes for the modal.
pub fn empty_account() -> AccountV2 {
    AccountV2::default()
}
