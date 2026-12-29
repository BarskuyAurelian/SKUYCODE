//! Version 2 metadata store (`state.json`) and activity log.
//! Secrets and OAuth tokens never live here; they are kept in the OS keyring.

mod migrate;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::providers::{ProviderId, ProviderSummary};

const STATE_VERSION: u32 = 2;
const MAX_ACTIVITY: usize = 120;

static STATE_LOCK: Mutex<()> = Mutex::new(());

fn default_version() -> u32 {
    STATE_VERSION
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenSet {
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub expires_at_ms: i64,
    #[serde(default)]
    pub scopes: String,
    #[serde(default)]
    pub token_type: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountV2 {
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub auth: String,
    #[serde(default)]
    pub connected_at_ms: i64,
    #[serde(default)]
    pub checked_at_ms: i64,
    /// Read-tool switches only. Missing means enabled (On).
    #[serde(default)]
    pub read_tools: BTreeMap<String, bool>,
    /// Write tools the user chose to auto-approve. Missing means ask every time.
    #[serde(default)]
    pub write_auto_allow: BTreeMap<String, bool>,
    #[serde(default)]
    pub scopes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEntry {
    pub at_ms: i64,
    pub provider: String,
    pub tool: String,
    pub kind: String,
    pub ok: bool,
    #[serde(default)]
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct StateV2 {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub accounts: BTreeMap<String, AccountV2>,
    #[serde(default)]
    pub remote: BTreeMap<String, String>,
    #[serde(default)]
    pub google_client_id: String,
    #[serde(default)]
    pub activity: Vec<ActivityEntry>,
    #[serde(default)]
    pub migrated_from_legacy: bool,
}

impl Default for StateV2 {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            accounts: BTreeMap::new(),
            remote: BTreeMap::new(),
            google_client_id: String::new(),
            activity: Vec::new(),
            migrated_from_legacy: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteSummary {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CuratedMcp {
    pub id: String,
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectorsSnapshot {
    pub version: String,
    pub state_file: String,
    pub providers: Vec<ProviderSummary>,
    pub remote: Vec<RemoteSummary>,
    pub curated: Vec<CuratedMcp>,
    pub activity: Vec<ActivityEntry>,
    pub google_client_configured: bool,
    pub google_client_id: String,
    pub migrated_from_legacy: bool,
    pub mcp_status: String,
    pub github_cli_available: bool,
    pub approval_broker: bool,
}

impl StateV2 {
    /// Loads `state.json`; when absent, imports the legacy Go helper `links.dat` once.
    pub fn load() -> Result<Self, String> {
        let path = paths::state_file()?;
        if !path.exists() {
            if let Some(migrated) = migrate::migrate_legacy()? {
                migrated.save()?;
                return Ok(migrated);
            }
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(&path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        let mut state: Self = serde_json::from_str(&raw).map_err(|e| format!("Connect state is unreadable ({e})."))?;
        state.version = STATE_VERSION;
        Ok(state)
    }

    /// Atomically writes `state.json` with owner-only permissions where supported.
    pub fn save(&self) -> Result<(), String> {
        let dir = paths::state_dir()?;
        paths::secure_dir(&dir)?;
        let path = dir.join("state.json");
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| format!("Could not encode Connect state: {e}"))?;
        write_atomic(&path, &bytes)
    }

    pub fn is_connected(&self, provider: &str) -> bool {
        self.accounts.get(provider).is_some_and(|a| a.connected)
    }

    pub fn read_tool_enabled(&self, provider: &str, tool: &str) -> bool {
        self.accounts
            .get(provider)
            .filter(|a| a.connected)
            .is_some_and(|a| a.read_tools.get(tool).copied().unwrap_or(true))
    }

    pub fn write_tool_auto_allowed(&self, provider: &str, tool: &str) -> bool {
        self.accounts
            .get(provider)
            .filter(|a| a.connected)
            .is_some_and(|a| a.write_auto_allow.get(tool).copied().unwrap_or(false))
    }

    pub fn account(&self, provider: &str) -> Option<&AccountV2> {
        self.accounts.get(provider).filter(|a| a.connected)
    }

    pub fn disconnect(&mut self, provider: &str) {
        self.accounts.remove(provider);
        if ProviderId::parse(provider).is_some_and(ProviderId::is_google)
            && !ProviderId::any_google_connected(self)
        {
            self.google_client_id.clear();
        }
    }

    pub fn push_activity(&mut self, entry: ActivityEntry) {
        self.activity.push(entry);
        if self.activity.len() > MAX_ACTIVITY {
            let drop = self.activity.len() - MAX_ACTIVITY;
            self.activity.drain(0..drop);
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or_else(|| "Connect state path has no parent folder.".to_owned())?;
    let tmp = parent.join(format!(".state-{}-{}.tmp", std::process::id(), now_ms()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("Could not write Connect state: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        drop(std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)));
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        drop(std::fs::remove_file(&tmp));
        format!("Could not replace Connect state: {e}")
    })
}

pub fn now_ms() -> i64 {
    rune::time::system_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Loads, transforms, and saves state under a process lock.
pub fn update<F>(f: F) -> Result<StateV2, String>
where
    F: FnOnce(&mut StateV2),
{
    let _guard = STATE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut state = StateV2::load()?;
    f(&mut state);
    state.save()?;
    Ok(state)
}

/// Reads a fresh state snapshot and builds the modal's data view.
pub fn snapshot() -> Result<ConnectorsSnapshot, String> {
    let state = StateV2::load()?;
    let providers = ProviderSummary::all(&state);
    let remote = state
        .remote
        .iter()
        .map(|(name, url)| RemoteSummary { name: name.clone(), url: url.clone() })
        .collect();
    let curated = crate::cli::CURATED_REMOTE
        .iter()
        .map(|(id, name, url)| CuratedMcp { id: (*id).to_owned(), name: (*name).to_owned(), url: (*url).to_owned() })
        .collect();
    Ok(ConnectorsSnapshot {
        version: crate::VERSION.to_owned(),
        state_file: paths::state_file().map(|p| p.display().to_string()).unwrap_or_default(),
        providers,
        remote,
        curated,
        activity: state.activity.iter().rev().cloned().collect(),
        google_client_configured: crate::keyring::read_google_client().ok().flatten().is_some(),
        google_client_id: state.google_client_id.clone(),
        migrated_from_legacy: state.migrated_from_legacy,
        mcp_status: {
            // Keep the MCP entry pointed at the shipped helper even after updates or moves.
            drop(crate::cli::ensure_registered());
            crate::cli::mcp_list_text()
        },
        github_cli_available: crate::github::gh_available(),
        approval_broker: crate::broker::is_active(),
    })
}
