//! Persistent automatic-recovery budget per free-usage hold.
//!
//! The in-app orchestrator is the single automatic recovery path. Attempts for one hold are
//! counted in `router-auto.json` so an app restart cannot reset the budget and a failing exit
//! search stops in `Exhausted` after a bounded number of tries instead of looping forever.

use serde_json::{Value, json};

use super::*;

const FILE: &str = "router-auto.json";
/// Automatic recovery attempts allowed for one hold before the free-usage panel stops in
/// `Exhausted` with the last recorded reason.
pub(super) const AUTO_MAX_FAILURES: u32 = 4;

#[derive(Clone, Debug, Default)]
pub(super) struct AutoBudget {
    pub(super) hold: String,
    pub(super) failures: u32,
    pub(super) last_attempt_at: i64,
    pub(super) last_ok_at: i64,
    pub(super) last_error: String,
}

pub(super) fn hold_key(hold: Option<Option<i64>>) -> String {
    match hold {
        Some(Some(at)) => at.to_string(),
        Some(None) => "unknown".to_owned(),
        None => String::new(),
    }
}

fn path() -> Option<std::path::PathBuf> {
    super::super::prefs_path().map(|path| path.with_file_name(FILE))
}

fn load() -> AutoBudget {
    let Some(path) = path() else { return AutoBudget::default() };
    let Ok(text) = std::fs::read_to_string(path) else { return AutoBudget::default() };
    let Ok(value) = serde_json::from_str::<Value>(&text) else { return AutoBudget::default() };
    AutoBudget {
        hold: value["hold"].as_str().unwrap_or("").to_owned(),
        failures: value["failures"].as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32,
        last_attempt_at: value["lastAttemptAt"].as_i64().unwrap_or(0),
        last_ok_at: value["lastOkAt"].as_i64().unwrap_or(0),
        last_error: value["lastError"].as_str().unwrap_or("").to_owned(),
    }
}

fn save(budget: &AutoBudget) {
    let Some(path) = path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let body = json!({
        "hold": budget.hold,
        "failures": budget.failures,
        "lastAttemptAt": budget.last_attempt_at,
        "lastOkAt": budget.last_ok_at,
        "lastError": budget.last_error,
    });
    let text = body.to_string();
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, &text).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::write(path, text);
}

/// Loads the saved budget for `hold`, resetting the attempt count when the hold changed.
pub(super) fn for_hold(hold: Option<Option<i64>>) -> AutoBudget {
    let mut budget = load();
    let key = hold_key(hold);
    if budget.hold != key {
        budget.hold = key;
        budget.failures = 0;
        budget.last_attempt_at = 0;
        budget.last_error.clear();
    }
    budget
}

/// Counts one automatic recovery attempt for `hold` before its worker starts.
pub(super) fn begin_attempt(hold: Option<Option<i64>>, now: i64) -> AutoBudget {
    let mut budget = for_hold(hold);
    budget.failures = budget.failures.saturating_add(1);
    budget.last_attempt_at = now;
    save(&budget);
    budget
}

/// Clears the hold budget after any verified recovery (automatic or manual).
pub(super) fn complete_ok(now: i64) -> AutoBudget {
    let mut budget = load();
    budget.failures = 0;
    budget.hold.clear();
    budget.last_attempt_at = 0;
    budget.last_ok_at = now;
    budget.last_error.clear();
    save(&budget);
    budget
}

/// Records the failure reason and completion time of an automatic attempt.
pub(super) fn complete_fail(hold: Option<Option<i64>>, now: i64, detail: &str) -> AutoBudget {
    let mut budget = for_hold(hold);
    budget.last_attempt_at = now;
    budget.last_error = clean_text(detail, 280);
    save(&budget);
    budget
}
