//! Persistent jailbreak state and the on-disk prompt cache.
//!
//! State lives in `<data>/jailbreaks/state.json`; prompt files live in
//! `<data>/jailbreaks/prompts/<upstream path>`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::catalog::{
    CATALOG, MAX_PROMPT_BYTES, MIN_PROMPT_BYTES, UPSTREAM_SNAPSHOT, prompt,
};

/// What the last reconcile wrote to `AGENTS.md`, kept so the panel and `state.json` can report it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Applied {
    pub(super) model_key: String,
    pub(super) prompt_path: String,
    pub(super) mode: String,
    pub(super) hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct State {
    pub(super) enabled: bool,
    pub(super) assignments: BTreeMap<String, String>,
    pub(super) last_sync_ms: i64,
    pub(super) last_attempt_ms: i64,
    pub(super) last_sync_ok: u32,
    pub(super) last_error: String,
    /// Catalog snapshot marker; a mismatch on load resets sync timestamps and drops stale metadata.
    pub(super) catalog: String,
    pub(super) applied: Option<Applied>,
    pub(super) backup_saved: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            enabled: true,
            assignments: BTreeMap::new(),
            last_sync_ms: 0,
            last_attempt_ms: 0,
            last_sync_ok: 0,
            last_error: String::new(),
            catalog: UPSTREAM_SNAPSHOT.to_owned(),
            applied: None,
            backup_saved: false,
        }
    }
}

impl State {
    fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "assignments": self.assignments,
            "lastSyncMs": self.last_sync_ms,
            "lastAttemptMs": self.last_attempt_ms,
            "lastSyncOk": self.last_sync_ok,
            "lastError": self.last_error,
            "catalog": self.catalog,
            "applied": self.applied.as_ref().map(|applied| json!({
                "modelKey": applied.model_key,
                "promptPath": applied.prompt_path,
                "mode": applied.mode,
                "hash": applied.hash,
            })),
            "backupSaved": self.backup_saved,
        })
    }

    fn from_json(value: &Value) -> State {
        let catalog_changed = value["catalog"].as_str() != Some(UPSTREAM_SNAPSHOT);
        let mut state = State::default();
        if let Some(enabled) = value["enabled"].as_bool() {
            state.enabled = enabled;
        }
        if let Some(map) = value["assignments"].as_object() {
            for (key, path) in map {
                // Only prompts in the current catalog are accepted; old or unknown paths are dropped.
                if let Some(path) = path.as_str()
                    && prompt(path).is_some()
                {
                    state.assignments.insert(key.clone(), path.to_owned());
                }
            }
        }
        state.backup_saved = value["backupSaved"].as_bool().unwrap_or(false);
        if catalog_changed {
            // A new upstream catalog invalidates previous sync metadata; assignments outside it
            // were already dropped above and the remaining first sync starts fresh.
            return state;
        }
        state.last_sync_ms = value["lastSyncMs"].as_i64().unwrap_or(0).max(0);
        state.last_attempt_ms = value["lastAttemptMs"].as_i64().unwrap_or(0).max(0);
        state.last_sync_ok = value["lastSyncOk"].as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32;
        state.last_error = value["lastError"].as_str().unwrap_or("").to_owned();
        if let Some(applied) = value["applied"].as_object() {
            let field = |name: &str| applied.get(name).and_then(Value::as_str).unwrap_or("").to_owned();
            let model_key = field("modelKey");
            let prompt_path = field("promptPath");
            let mode = field("mode");
            let hash = field("hash");
            if !model_key.is_empty()
                && prompt(&prompt_path).is_some()
                && matches!(mode.as_str(), "manual" | "automatic")
                && !hash.is_empty()
            {
                state.applied = Some(Applied { model_key, prompt_path, mode, hash });
            }
        }
        state
    }
}

pub(super) fn data_dir() -> Option<PathBuf> {
    Some(crate::dirs::data()?.join("jailbreaks"))
}

fn state_path() -> Option<PathBuf> {
    Some(data_dir()?.join("state.json"))
}

fn cache_root() -> Option<PathBuf> {
    Some(data_dir()?.join("prompts"))
}

/// Cache location for a catalog path. Rejects path traversal even though callers pass catalog
/// entries (assignments and state files are validated against the catalog on load anyway).
fn cache_path(rel: &str) -> Option<PathBuf> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == ".." || seg.contains('\\') || seg.contains(':'))
    {
        return None;
    }
    cache_root().map(|root| root.join(rel))
}

pub(super) fn cache_exists(rel: &str) -> bool {
    let Some(path) = cache_path(rel) else { return false };
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0 && meta.len() <= MAX_PROMPT_BYTES as u64)
}

/// Reads a cached prompt, enforcing the same size and content checks as a fresh download.
pub(super) fn read_cached(rel: &str) -> Option<String> {
    let path = cache_path(rel)?;
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_PROMPT_BYTES as u64 {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    (text.trim().len() >= MIN_PROMPT_BYTES).then_some(text)
}

/// Atomically writes a file beside its target and replaces the target with a rename.
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or_else(|| format!("invalid file path: {}", path.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|err| format!("could not create {}: {err}", parent.display()))?;
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("file");
    let tmp = parent.join(format!(".{name}.{}.tmp", std::process::id()));
    if let Err(err) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("could not write {}: {err}", path.display()));
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("could not replace {}: {err}", path.display()));
    }
    Ok(())
}

pub(super) fn write_cached(rel: &str, text: &str) -> Result<(), String> {
    let target = cache_path(rel).ok_or_else(|| "invalid cache path".to_owned())?;
    write_atomic(&target, text.as_bytes())
        .map_err(|err| format!("could not store the cached prompt: {err}"))
}

pub(super) fn load_state() -> State {
    let Some(path) = state_path() else { return State::default() };
    let Ok(text) = std::fs::read_to_string(path) else { return State::default() };
    let Ok(value) = serde_json::from_str::<Value>(&text) else { return State::default() };
    State::from_json(&value)
}

pub(super) fn save_state(state: &State) {
    let Some(path) = state_path() else { return };
    let _ = write_atomic(&path, state.to_json().to_string().as_bytes());
}

pub(super) fn cached_count() -> usize {
    CATALOG.iter().filter(|entry| cache_exists(entry.path)).count()
}

pub(super) fn missing_count() -> usize {
    CATALOG.len().saturating_sub(cached_count())
}
