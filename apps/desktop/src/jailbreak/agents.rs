//! Manages the engine's global `AGENTS.md` for the jailbreak prompt.
//!
//! The file is written at `<engine_root>/config/opencode/AGENTS.md`. A pre-existing user file is
//! first copied to `<data>/jailbreaks/AGENTS.original.md`; when no prompt applies (switch off,
//! no selected model, or the chosen prompt is not downloaded yet) the backup is restored or the
//! SKUYCODE-owned file is removed.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::store::{Applied, State, data_dir, write_atomic};

/// Ownership/attribution marker at the start of a managed `AGENTS.md`.
const MARKER_PREFIX: &str = "<!-- SKUYCODE jailbreak: ";

/// The content one active model wants in `AGENTS.md`.
pub(super) struct Desired {
    pub(super) path: String,
    pub(super) model_key: String,
    pub(super) mode: &'static str,
    pub(super) prompt: String,
}

impl Desired {
    fn content(&self) -> String {
        let marker = format!(
            "{MARKER_PREFIX}{} | {} | {} -->",
            sanitize(&self.path),
            sanitize(self.mode),
            sanitize(&self.model_key)
        );
        let mut out = String::with_capacity(marker.len() + 1 + self.prompt.len());
        out.push_str(&marker);
        out.push('\n');
        out.push_str(&self.prompt);
        out
    }
}

fn sanitize(value: &str) -> String {
    value.replace(['\r', '\n'], " ")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub(super) fn target_path() -> Option<PathBuf> {
    Some(crate::dirs::engine_root()?.join("config").join("opencode").join("AGENTS.md"))
}

pub(super) fn target_label() -> String {
    target_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "engine/config/opencode/AGENTS.md".to_owned())
}

fn backup_path() -> Option<PathBuf> {
    Some(data_dir()?.join("AGENTS.original.md"))
}

fn is_managed(bytes: &[u8]) -> bool {
    bytes.starts_with(MARKER_PREFIX.as_bytes())
}

fn read_if_exists(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("could not read {}: {err}", path.display())),
    }
}

fn remove_if_exists(path: &Path) -> Result<bool, String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!("could not remove {}: {err}", path.display())),
    }
}

/// Reconciles `AGENTS.md` with `desired` (`None` when no prompt applies). Returns whether the
/// file on disk changed; state changes are left in `state` for the caller to persist.
pub(super) fn reconcile(desired: Option<&Desired>, state: &mut State) -> Result<bool, String> {
    let target = target_path().ok_or_else(|| "could not resolve the engine config folder".to_owned())?;
    let backup = backup_path().ok_or_else(|| "could not resolve the jailbreak data folder".to_owned())?;
    let current = read_if_exists(&target)?;
    let mut disk_changed = false;

    if let Some(desired) = desired {
        let content = desired.content();
        let bytes = content.as_bytes();
        let managed = current.as_deref().is_some_and(is_managed);
        if let Some(existing) = current.as_deref() {
            if !managed {
                // The file belongs to the user: save the original before replacing it.
                let existing_backup = read_if_exists(&backup)?;
                if existing_backup.as_deref() != Some(existing) {
                    write_atomic(&backup, existing)?;
                }
                state.backup_saved = true;
            } else {
                // A managed file may already have a backup from an earlier run.
                state.backup_saved = backup.is_file();
            }
        } else {
            // Target missing: keep an existing backup pending for the next restore.
            state.backup_saved = backup.is_file();
        }
        if current.as_deref() != Some(bytes) {
            write_atomic(&target, bytes)?;
            disk_changed = true;
        }
        let next = Applied {
            model_key: desired.model_key.clone(),
            prompt_path: desired.path.clone(),
            mode: desired.mode.to_owned(),
            hash: sha256_hex(bytes),
        };
        if state.applied.as_ref() != Some(&next) {
            state.applied = Some(next);
        }
        return Ok(disk_changed);
    }

    let backup_bytes = read_if_exists(&backup)?;
    let managed = current.as_deref().is_some_and(is_managed);
    if let Some(original) = backup_bytes {
        // Only restore over a missing file or our own file; keep a user's newer replacement.
        if (managed || current.is_none()) && current.as_deref() != Some(original.as_slice()) {
            write_atomic(&target, &original)?;
            disk_changed = true;
        }
        if remove_if_exists(&backup)? {
            disk_changed = true;
        }
        state.backup_saved = false;
    } else {
        if managed && remove_if_exists(&target)? {
            disk_changed = true;
        }
        state.backup_saved = false;
    }
    state.applied = None;
    Ok(disk_changed)
}
