use std::sync::mpsc::{self, Receiver};

use opencode_kernel::{AppOverlays, Feature, KernelBuilder, OverlayRegistration, Slot};
use opencode_ui::{
    dialog::DialogSize,
    palette::{Pal, kit},
    widgets::{self, DialogKind, Fit},
};
use rune::{El, Key, Tx, row, spacer, text};
use rune_kit::ButtonVariant;

use super::{
    Backend, Job, Msg, Outcome, Prefs, Report, load_prefs, route_proxy_clear, route_proxy_set_warp,
    save_prefs, worker::run_job,
};
use crate::{App, pickers::PickerHost as _, rotation_guard};

mod auto_budget;
mod mode;
mod poll;
use mode::{ModeEvent, RouterMode, mode_label, step_mode};

const ID: &str = "dialog.skuycode.skuyrouter";
const TITLE: rune::TextStyle = rune::TextStyle::new(20.0, 560.0).lh(28.0).tracking(-0.4);
/// How often the SkuyRouter watchdog checks that the enabled route still passes a real trace.
const WATCH_MS: i64 = 8_000;
/// First wait between automatic recovery attempts after a failure; doubles up to the cap so a
/// Cloudflare registration rate-limit is not hammered while the free-tier limit stays active.
const AUTO_RETRY_MS: i64 = 60_000;
const AUTO_RETRY_MAX_MS: i64 = 600_000;
/// Minimum gap before a brand-new limit hit triggers another rotation.
const AUTO_MIN_GAP_MS: i64 = 10_000;
/// A rotated route that stays free of limit hits for this long counts as stable and resets the
/// misfire backoff, so a route that cannot escape the limit slows down instead of looping.
const AUTO_STABLE_MS: i64 = 180_000;

enum Phase {
    Idle,
    Busy {
        rx: Receiver<Msg>,
        job: Job,
    },
}

impl Default for Phase {
    fn default() -> Self {
        Phase::Idle
    }
}

/// Explicit state for an engine restart requested by a completed route job. Restarts are
/// deferred while sessions/streams are active instead of interrupting remote work.
#[derive(Default)]
enum PendingRestart {
    #[default]
    None,
    Deferred { message: String },
}

#[derive(Default)]
struct RouterState {
    open: bool,
    loaded: bool,
    prefs: Prefs,
    mode: RouterMode,
    /// Selected tab in the dialog (independent from the active backend).
    tab: Option<Backend>,
    phase: Phase,
    lines: Vec<String>,
    report: Option<Report>,
    /// When the last recovery finished (or started), for the automatic retry interval.
    last_auto_ms: i64,
    /// The free-limit hold the last recovery was for, so a new limit hit is recognised.
    last_hold: Option<Option<i64>>,
    /// The latest hold already counted as a relapse, so one hold is only counted once.
    counted_hold: Option<Option<i64>>,
    /// Whether the last recovery succeeded.
    last_ok: bool,
    /// Consecutive misfires (failed recoveries and limit hits that returned right after a
    /// successful recovery), for the automatic retry backoff.
    auto_failures: u32,
    /// Whether the enabled route passed its last watchdog check (`None` when off or unchecked).
    proxy_alive: Option<bool>,
    /// When the route watchdog last started a check.
    last_watch_ms: i64,
    /// A background liveness check in flight.
    watch_rx: Option<Receiver<bool>>,
    /// Shared IP-rotation cooldown (Cloudflare refused a new registration), refreshed by `poll`.
    cooldown: Option<rotation_guard::Cooldown>,
    last_cooldown_check_ms: i64,
    /// Persistent per-hold automatic recovery budget (attempts, backoff anchor, last error).
    auto_budget: auto_budget::AutoBudget,
    /// A route-driven engine restart waiting for active sessions/streams to settle.
    pending_restart: PendingRestart,
}

fn refresh_cooldown_state(state: &mut RouterState, wall: i64, force: bool) -> bool {
    let expired = state.cooldown.as_ref().is_some_and(|cd| wall >= cd.until);
    if !force
        && !expired
        && state.last_cooldown_check_ms > 0
        && wall.abs_diff(state.last_cooldown_check_ms) < 1_000
    {
        return false;
    }
    state.last_cooldown_check_ms = wall;
    let next = rotation_guard::active(wall);
    let changed = next != state.cooldown;
    state.cooldown = next;
    changed
}

fn auto_retry_ms(failures: u32) -> i64 {
    let shift = failures.saturating_sub(1).min(4);
    (AUTO_RETRY_MS << shift).min(AUTO_RETRY_MAX_MS)
}

static STATE: Slot<RouterState> = Slot::new();

pub struct RouterFeature;

impl Feature<App> for RouterFeature {
    fn id(&self) -> &'static str {
        "feature.skuycode.router"
    }

    fn register(&self, b: &mut KernelBuilder<App>) {
        b.register_slot(&STATE);
        b.schedule(crate::tick::stage::INGEST_HYDRATE, "skuycode_router.poll", poll::poll);
        b.register_overlay(
            OverlayRegistration::<App>::new(ID)
                .with_render(crate::overlays::layer::ELEVATED_DIALOG, |s, cx| {
                    if !s.kernel.slots.get(&STATE).open {
                        return Vec::new();
                    }
                    let p = &crate::palette::pal(s.dark(cx));
                    let panel = card(s, p).modal_tx(true, |s: &mut App, tx: &mut Tx| {
                        close(s, tx)
                    });
                    widgets::sized_modal(
                        "skuycode-router",
                        p,
                        DialogSize::Large,
                        Fit::Content,
                        widgets::dialog_window(cx, s.effective_zoom()),
                        panel,
                    )
                })
                .with_key(|s, ev, tx| {
                    if s.kernel.slots.get(&STATE).open && ev.key == Key::Escape {
                        close(s, tx);
                        return true;
                    }
                    false
                })
                .with_dismiss(|s, tx| close(s, tx)),
        );
    }
}

fn now_ms(s: &App) -> i64 {
    *s.now_ms
}

/// Collapses control characters and runs of whitespace so CLI output cannot inject line breaks or
/// escape sequences into toasts, tooltips and dialog lines.
pub(super) fn clean_text(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    let mut count = 0usize;
    for ch in text.chars() {
        if ch.is_control() || ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            if count >= max {
                break;
            }
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= max {
            break;
        }
        out.push(ch);
        count += 1;
    }
    out
}

pub(super) fn toast_say(s: &mut App, title: &str, text: &str) {
    crate::status_toast::say(s, title, clean_text(text, 260));
}

pub(super) fn toast_ok(s: &mut App, title: &str, text: &str) {
    crate::status_toast::succeed(s, title, clean_text(text, 260));
}

pub(super) fn toast_fail(s: &mut App, title: &str, text: &str) {
    crate::status_toast::fail(s, title, clean_text(text, 260));
}

fn open(s: &mut App, tx: &mut Tx) {
    s.close_picker(false);
    s.composer.focused = false;
    s.kernel.slots.get_mut(&STATE).open = true;
    AppOverlays::on_overlay_opened(s, ID, None);
    spawn_job(s, Job::Status);
    tx.instant();
}

fn close(s: &mut App, tx: &mut Tx) {
    s.kernel.slots.get_mut(&STATE).open = false;
    AppOverlays::on_overlay_closed(s, ID);
    if crate::auto_focus_composer(tx) && s.has_composer() && !s.settings_open() {
        s.composer.focused = true;
    }
    tx.animated();
}

fn active_backend(state: &RouterState) -> Backend {
    state.tab.unwrap_or(state.prefs.backend)
}

pub fn button(s: &App, p: &Pal) -> El {
    let state = s.kernel.slots.get(&STATE);
    let busy = matches!(state.phase, Phase::Busy { .. });
    let attention = matches!(state.mode, RouterMode::NeedsAttention { .. } | RouterMode::Checking | RouterMode::Enabling | RouterMode::Disabling);
    let label = if busy {
        "SkuyRouter · working…".to_owned()
    } else if attention {
        format!("SkuyRouter · {}", mode_label(&state.mode))
    } else if state.prefs.enabled {
        format!("SkuyRouter · On ({})", state.prefs.backend.label())
    } else {
        "SkuyRouter · Off".to_owned()
    };
    let color = if attention { p.warning } else { p.muted };
    row()
        .key("skuycode-router-button")
        .role("button")
        .label("SkuyRouter")
        .center_y()
        .w_full()
        .px(10.0)
        .h(34.0)
        .radius(8.0)
        .hover(p.hover)
        .child(text(label).font(widgets::BODY_MED).color(color).truncate())
        .child(spacer())
        .child(text("›").font(widgets::BODY).color(p.faint))
        .on_press(|s: &mut App, tx: &mut Tx| open(s, tx))
}

/// Compact SkuyRouter entry for the titlebar (top tabs and narrow rows, where the sidebar
/// footer button is hidden). `true` for the narrow form, which drops the status word.
pub fn titlebar_button(s: &App, p: &Pal, compact: bool) -> El {
    let state = s.kernel.slots.get(&STATE);
    let busy = matches!(state.phase, Phase::Busy { .. });
    let attention = matches!(state.mode, RouterMode::NeedsAttention { .. } | RouterMode::Checking | RouterMode::Enabling | RouterMode::Disabling);
    let (dot, label) = if busy {
        (p.warning, "SkuyRouter · working…")
    } else if attention {
        (p.warning, "SkuyRouter · attention")
    } else if state.prefs.enabled {
        (p.success, "SkuyRouter · On")
    } else {
        (p.faint, "SkuyRouter · Off")
    };
    let label = if compact {
        if busy { "Router…" } else { "Router" }
    } else {
        label
    };
    row()
        .key(if compact { "skuycode-router-titlebar-compact" } else { "skuycode-router-titlebar" })
        .role("button")
        .label("SkuyRouter")
        .center_y()
        .gap(6.0)
        .h(28.0)
        .px(8.0)
        .radius(6.0)
        .hover(p.hover)
        .press_color(p.icon)
        .hover_motion(crate::shell::view::INSTANT, crate::shell::view::INSTANT)
        .help("SkuyRouter")
        .on_press(|s: &mut App, tx: &mut Tx| open(s, tx))
        .child(rune::el().key("dot").size(7.0, 7.0).radius(3.5).fill(dot).a11y_hidden())
        .child(text(label).font(widgets::BODY_MED).color(p.muted).truncate())
}

/// Router slot version folded into the cached `"titlebar"` region inputs so the compact
/// button re-renders when routing state changes.
pub(crate) fn stamp(s: &App) -> u64 {
    s.kernel.slots.version(&STATE)
}

/// Whether a Cloudflare WARP recovery rotation is currently running in the SkuyRouter worker.
pub(crate) fn recovery_running(s: &App) -> bool {
    let state = s.kernel.slots.get(&STATE);
    matches!(&state.phase, Phase::Busy { job: Job::Rotate { .. }, .. })
}

/// Whether SkuyRouter preferences have been hydrated from disk. The free-usage guard waits
/// for this before deciding whether automatic recovery is configured.
pub(crate) fn state_loaded(s: &App) -> bool {
    s.kernel.slots.get(&STATE).loaded
}

/// Whether the free-usage guard may recover automatically through SkuyRouter's Cloudflare
/// WARP-only rotation. Auto-recover is the single switch: routing may be Off when the limit hits
/// (a verified WARP exit turns routing on automatically), and Auto off means no automatic
/// activation. A personal, non-managed Cloudflare WARP client must be available.
pub(crate) fn auto_recover_enabled(s: &App) -> bool {
    let state = s.kernel.slots.get(&STATE);
    state.loaded && state.prefs.auto && super::auto_source_available(&state.prefs)
}

/// One-line automatic recovery budget for diagnostics: persistent attempts for the current hold,
/// the limit and the last recorded failure reason.
pub(super) fn diagnostics_budget_line(s: &App) -> String {
    let state = s.kernel.slots.get(&STATE);
    let hold = crate::free_limit::hold_reset(s);
    let budget = &state.auto_budget;
    if hold.is_some() && budget.hold == auto_budget::hold_key(hold) {
        format!(
            "auto-recover {} · attempts {}/{} for this hold · last error: {}",
            if state.prefs.auto { "on" } else { "off" },
            budget.failures,
            auto_budget::AUTO_MAX_FAILURES,
            if budget.last_error.is_empty() { "none" } else { budget.last_error.as_str() }
        )
    } else {
        format!(
            "auto-recover {} · attempts 0/{} for this hold",
            if state.prefs.auto { "on" } else { "off" },
            auto_budget::AUTO_MAX_FAILURES
        )
    }
}

/// Starts an explicit Cloudflare WARP recovery from the free-usage panel's Retry recovery
/// action, even when automatic recovery is off.
pub(crate) fn try_recovery(s: &mut App) -> Result<(), String> {
    let wall = rotation_guard::now_ms();
    {
        let state = s.kernel.slots.get(&STATE);
        if matches!(state.phase, Phase::Busy { .. }) {
            return Err(
                "SkuyRouter is already working on a route check. Wait for it to finish, then press Retry recovery."
                    .into(),
            );
        }
        if let Some(cd) = rotation_guard::active(wall) {
            return Err(rotation_guard::wait_message(&cd, wall));
        }
    }
    if spawn_job(s, Job::Rotate { auto: true, manual: true }) {
        Ok(())
    } else {
        Err("SkuyRouter could not start the recovery worker. Press Retry recovery again.".into())
    }
}

fn busy(s: &App) -> bool {
    matches!(s.kernel.slots.get(&STATE).phase, Phase::Busy { .. })
}

fn push_line(state: &mut RouterState, line: String) {
    state.lines.push(line);
    if state.lines.len() > 6 {
        let drop = state.lines.len() - 6;
        state.lines.drain(..drop);
    }
}

fn is_deactivate(job: &Job) -> bool {
    matches!(job, Job::Deactivate { .. })
}

fn spawn_job(s: &mut App, job: Job) -> bool {
    if busy(s) {
        return false;
    }
    if matches!(job, Job::Rotate { .. }) {
        let wall = rotation_guard::now_ms();
        if let Some(cd) = rotation_guard::active(wall) {
            let message = rotation_guard::wait_message(&cd, wall);
            {
                let state = s.kernel.slots.get_mut(&STATE);
                state.cooldown = Some(cd);
                state.last_cooldown_check_ms = wall;
                push_line(state, message.clone());
            }
            if matches!(job, Job::Rotate { auto: false, .. }) {
                toast_say(s, "SkuyRouter", &message);
            }
            return false;
        }
    }
    let prefs = s.kernel.slots.get(&STATE).prefs.clone();
    let (tx, rx) = mpsc::channel::<Msg>();
    let waker = (*s.waker).clone();
    let job_for_thread = job.clone();
    let spawn = std::thread::Builder::new().name("skuycode-router".into()).spawn(move || {
        let step_tx = tx.clone();
        let step_waker = waker.clone();
        let step = move |msg: Msg| {
            let _ = step_tx.send(msg);
            if let Some(w) = &step_waker {
                w();
            }
        };
        match job_for_thread {
            Job::Rotate { auto, manual } => {
                let outcome = run_job(Job::Rotate { auto, manual }, prefs, &step);
                step(Msg::Done(Box::new(outcome)));
            }
            other => {
                let outcome = run_job(other, prefs, &step);
                step(Msg::Done(Box::new(outcome)));
            }
        }
    });
    match spawn {
        Ok(_) => {
            let at = now_ms(s);
            let hold = crate::free_limit::hold_reset(s);
            let state = s.kernel.slots.get_mut(&STATE);
            if matches!(job, Job::Deactivate { .. }) {
                step_mode(state, ModeEvent::DisableStarted);
            } else if matches!(job, Job::Enable | Job::Install) {
                step_mode(state, ModeEvent::EnableStarted);
            } else if matches!(job, Job::Rotate { .. })
                || (matches!(job, Job::Status | Job::Repair) && state.prefs.enabled)
            {
                // A WARP recovery also runs while routing is Off (Auto-recover turns it on
                // only after a verified exit), so show Checking while its worker is busy.
                step_mode(state, ModeEvent::CheckStarted);
            }
            let clears_limit = matches!(job, Job::Rotate { .. });
            state.phase = Phase::Busy { rx, job };
            state.watch_rx = None;
            state.lines.clear();
            if clears_limit {
                state.last_auto_ms = at;
                state.last_hold = hold;
            }
            true
        }
        Err(err) => {
            let summary = format!("Could not start the SkuyRouter worker: {err}");
            let rotate = matches!(job, Job::Rotate { .. });
            let auto_rotate = matches!(job, Job::Rotate { auto: true, .. });
            let manual_rotate = matches!(job, Job::Rotate { manual: true, .. });
            let hold = crate::free_limit::hold_reset(s);
            let now = now_ms(s);
            let mut save = false;
            let mut mark_failed = rotate;
            {
                let state = s.kernel.slots.get_mut(&STATE);
                push_line(state, summary.clone());
                if rotate {
                    if state.prefs.enabled {
                        save = set_attention(state, Some(summary.clone()));
                    }
                    step_mode(state, ModeEvent::Failed { reason: summary.clone() });
                    state.last_auto_ms = now;
                    state.last_ok = false;
                    state.auto_failures = state.auto_failures.saturating_add(1);
                    if auto_rotate && !manual_rotate {
                        let _ = auto_budget::begin_attempt(hold, now);
                        let budget = auto_budget::complete_fail(hold, now, &summary);
                        let exhausted = budget.failures >= auto_budget::AUTO_MAX_FAILURES
                            || !state.prefs.auto;
                        state.auto_budget = budget;
                        mark_failed = exhausted;
                    }
                }
            }
            if rotate {
                if save {
                    save_prefs(&s.kernel.slots.get(&STATE).prefs);
                }
                if mark_failed {
                    crate::free_limit::recovery_failed(s, &summary);
                }
                if !auto_rotate || manual_rotate {
                    toast_fail(s, "SkuyRouter", &summary);
                }
            }
            false
        }
    }
}

fn clear_free_limit(s: &mut App) {
    crate::free_limit::clear(s);
}

fn restart_engine_now() -> bool {
    crate::servers::sidecar::restart_service()
}

/// Explicit user restart from the SkuyRouter dialog. Still respects active work so a manual
/// route tweak cannot silently cut an in-flight session; the caller sees `false` and no restart
/// is queued unless it came from a route job.
fn restart_engine(s: &App) -> bool {
    if crate::keep_awake::has_active_work(s) {
        return false;
    }
    restart_engine_now()
}

fn report_alive(outcome_ok: bool, enable_routing: bool, report: Option<&Report>) -> Option<bool> {
    if outcome_ok && enable_routing {
        return Some(true);
    }
    report.map(|r| if r.backend == "warp" { r.tunnel_ok } else { r.connected })
}

fn set_attention(state: &mut RouterState, next: Option<String>) -> bool {
    if state.prefs.needs_attention == next {
        return false;
    }
    state.prefs.needs_attention = next;
    true
}

mod ui;
use ui::card;
