//! Always-on bounded event-loop frame-gap watchdog.
//!
//! Records long intervals between drawn frames so `Export Logs` can report main-thread stalls
//! without disk I/O on the UI thread. The app is event-driven and idles without drawing, so a
//! gap is only counted when it interrupts continuous frames (at least [`HOT_STREAK_MIN`]
//! consecutive draws less than [`HOT_GAP_MS`] apart): ordinary idle pauses and irregular
//! network/stream updates are not stalls. Sleep/wake gaps (longer than [`MAX_RECORDED_MS`]) are
//! ignored. Memory is a fixed ring of [`MAX_RECENT`] entries; steady-state cost is one clock read
//! and one uncontended mutex lock per drawn frame.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use rune::time::Instant;
use serde_json::{Value, json};

/// Gaps at or above this duration are recorded as event-loop stalls.
const STALL_MS: u128 = 200;
/// Gaps above this duration are treated as system sleep/wake or debugger pauses and skipped.
const MAX_RECORDED_MS: u128 = 2_000;
/// Consecutive frames closer than this look like an active animation/scroll/drag sequence.
const HOT_GAP_MS: u128 = 120;
/// Required short frame streak before a later long gap counts as a stall instead of idle.
const HOT_STREAK_MIN: u32 = 4;
/// Retention for recent stalled frame gaps.
const MAX_RECENT: usize = 16;

#[derive(Clone, Copy, Default)]
struct Stall {
    at_uptime_ms: u64,
    gap_ms: u64,
}

struct Monitor {
    last: Option<Instant>,
    hot_streak: u32,
    recent: VecDeque<Stall>,
    total: u64,
    max_gap_ms: u64,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            last: None,
            hot_streak: 0,
            recent: VecDeque::with_capacity(MAX_RECENT),
            total: 0,
            max_gap_ms: 0,
        }
    }
}

fn monitor() -> &'static Mutex<Monitor> {
    static MONITOR: OnceLock<Mutex<Monitor>> = OnceLock::new();
    MONITOR.get_or_init(|| Mutex::new(Monitor::default()))
}

fn started() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

/// Records one drawn frame and notes any stall-worthy gap since the previous frame.
pub(crate) fn on_frame_drawn() {
    let now = Instant::now();
    let Ok(mut state) = monitor().lock() else { return };
    let Some(previous) = state.last.replace(now) else { return };
    let gap = now.saturating_duration_since(previous).as_millis();
    if gap > MAX_RECORDED_MS {
        state.hot_streak = 0;
        return;
    }
    if gap < STALL_MS {
        if gap <= HOT_GAP_MS {
            state.hot_streak = state.hot_streak.saturating_add(1);
        } else {
            state.hot_streak = 0;
        }
        return;
    }
    let active = state.hot_streak >= HOT_STREAK_MIN;
    state.hot_streak = 0;
    if !active {
        return;
    }
    let gap_ms = gap.min(u128::from(u64::MAX)) as u64;
    state.total = state.total.saturating_add(1);
    state.max_gap_ms = state.max_gap_ms.max(gap_ms);
    if state.recent.len() == MAX_RECENT {
        state.recent.pop_front();
    }
    state.recent.push_back(Stall {
        at_uptime_ms: started().elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        gap_ms,
    });
}

/// Snapshot for `Export Logs` (`system.json` / `crash.json`); bounded and UI-thread safe.
pub(crate) fn snapshot() -> Value {
    let Ok(state) = monitor().lock() else {
        return json!({ "enabled": true, "unavailable": true });
    };
    let recent: Vec<Value> = state
        .recent
        .iter()
        .map(|s| json!({ "atUptimeMs": s.at_uptime_ms, "gapMs": s.gap_ms }))
        .collect();
    json!({
        "enabled": true,
        "scope": "continuous-frames",
        "stallThresholdMs": STALL_MS as u64,
        "hotGapMs": HOT_GAP_MS as u64,
        "hotStreakMin": HOT_STREAK_MIN,
        "ignoreAfterMs": MAX_RECORDED_MS as u64,
        "totalStalls": state.total,
        "maxGapMs": state.max_gap_ms,
        "recent": recent,
    })
}
