use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use opencode_kernel::{AppOverlays, Feature, KernelBuilder, OverlayRegistration, Slot};
use opencode_ui::{
    dialog::DialogSize,
    palette::{Pal, kit},
    widgets::{self, DialogKind, Fit},
};
use rune::{El, Key, TextEdit, Tx, row, spacer, text};
use rune_kit::{ButtonVariant, TextInput};

use super::{Backend, Job, Msg, Prefs, Report, load_prefs, save_prefs, worker::run_job};
use crate::{App, pickers::PickerHost as _, rotation_guard};

const ID: &str = "dialog.skuycode.egress";
const TITLE: rune::TextStyle = rune::TextStyle::new(20.0, 560.0).lh(28.0).tracking(-0.4);
/// How often the Egress watchdog checks that the enabled route is still reachable.
const WATCH_MS: i64 = 8_000;
/// First wait between automatic rotation attempts after a failure; doubles up to the cap so a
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
        clears_limit: bool,
        /// The in-flight rotation was started automatically because a free-tier hold was active.
        auto_rotate: bool,
        deactivate: bool,
    },
}

impl Default for Phase {
    fn default() -> Self {
        Phase::Idle
    }
}

#[derive(Default)]
struct RouterState {
    open: bool,
    loaded: bool,
    prefs: Prefs,
    phase: Phase,
    lines: Vec<String>,
    report: Option<Report>,
    /// When the last rotation finished (or started), for the automatic retry interval.
    last_auto_ms: i64,
    /// The free-limit hold the last rotation was for, so a new limit hit is recognised.
    last_hold: Option<Option<i64>>,
    /// The latest hold already counted as a relapse, so one hold is only counted once.
    counted_hold: Option<Option<i64>>,
    /// Whether the last rotation succeeded.
    last_ok: bool,
    /// Consecutive misfires (failed rotations and limit hits that returned right after a
    /// successful rotation), for the automatic retry backoff.
    auto_failures: u32,
    /// Whether the enabled route was reachable on the last watchdog check.
    /// `None` when routing is off or nothing has been checked yet.
    proxy_alive: Option<bool>,
    /// When the route watchdog last started a check.
    last_watch_ms: i64,
    /// A background liveness check in flight.
    watch_rx: Option<Receiver<bool>>,
    proxy_edit: TextEdit,
    tor_port_edit: TextEdit,
    wg_edit: TextEdit,
    /// Shared IP-rotation cooldown (Cloudflare refused a new registration), refreshed by `poll`.
    cooldown: Option<rotation_guard::Cooldown>,
    last_cooldown_check_ms: i64,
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

pub struct EgressFeature;

impl Feature<App> for EgressFeature {
    fn id(&self) -> &'static str {
        "feature.skuycode.egress"
    }

    fn register(&self, b: &mut KernelBuilder<App>) {
        b.register_slot(&STATE);
        b.schedule(crate::tick::stage::INGEST_HYDRATE, "skuycode_egress.poll", poll);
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
                        "skuycode-egress",
                        p,
                        DialogSize::Normal,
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

pub fn button(s: &App, p: &Pal) -> El {
    let state = s.kernel.slots.get(&STATE);
    let busy = matches!(state.phase, Phase::Busy { .. });
    let checking = state.prefs.enabled && state.proxy_alive == Some(false);
    let label = if busy {
        "Egress router · working…".to_owned()
    } else if checking {
        "Egress router · Check".to_owned()
    } else if state.prefs.enabled {
        format!("Egress router · On ({})", state.prefs.backend.label())
    } else {
        "Egress router · Off".to_owned()
    };
    let color = if checking { p.warning } else { p.muted };
    row()
        .key("skuycode-egress-button")
        .role("button")
        .label("Egress router")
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

/// Compact Egress router entry for the titlebar (top tabs and narrow rows, where the sidebar
/// footer button is hidden). `true` for the narrow form, which drops the status word.
pub fn titlebar_button(s: &App, p: &Pal, compact: bool) -> El {
    let state = s.kernel.slots.get(&STATE);
    let busy = matches!(state.phase, Phase::Busy { .. });
    let checking = state.prefs.enabled && state.proxy_alive == Some(false);
    let (dot, label) = if busy {
        (p.warning, "Egress · working…")
    } else if checking {
        (p.warning, "Egress · Check")
    } else if state.prefs.enabled {
        (p.success, "Egress · On")
    } else {
        (p.faint, "Egress · Off")
    };
    let label = if compact {
        if busy { "Egress…" } else { "Egress" }
    } else {
        label
    };
    row()
        .key(if compact { "skuycode-egress-titlebar-compact" } else { "skuycode-egress-titlebar" })
        .role("button")
        .label("Egress router")
        .center_y()
        .gap(6.0)
        .h(28.0)
        .px(8.0)
        .radius(6.0)
        .hover(p.hover)
        .press_color(p.icon)
        .hover_motion(crate::shell::view::INSTANT, crate::shell::view::INSTANT)
        .help("Egress router")
        .on_press(|s: &mut App, tx: &mut Tx| open(s, tx))
        .child(rune::el().key("dot").size(7.0, 7.0).radius(3.5).fill(dot).a11y_hidden())
        .child(text(label).font(widgets::BODY_MED).color(p.muted).truncate())
}

/// Router slot version folded into the cached `"titlebar"` region inputs so the compact
/// button re-renders when routing state changes.
pub(crate) fn stamp(s: &App) -> u64 {
    s.kernel.slots.version(&STATE)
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
            if matches!(job, Job::Rotate { auto: false }) {
                crate::status_toast::say(s, "Egress router", &message);
            }
            return false;
        }
    }
    let clears_limit = matches!(job, Job::Rotate { .. });
    let auto_rotate = matches!(job, Job::Rotate { auto: true });
    let deactivate = matches!(job, Job::Deactivate { .. });
    let prefs = s.kernel.slots.get(&STATE).prefs.clone();
    let (tx, rx) = mpsc::channel::<Msg>();
    let waker = (*s.waker).clone();
    let spawn = std::thread::Builder::new().name("skuycode-egress".into()).spawn(move || {
        let step_tx = tx.clone();
        let step_waker = waker.clone();
        let step = move |msg: Msg| {
            let _ = step_tx.send(msg);
            if let Some(w) = &step_waker {
                w();
            }
        };
        let outcome = run_job(job, prefs, &step);
        step(Msg::Done(Box::new(outcome)));
    });
    match spawn {
        Ok(_) => {
            let at = now_ms(s);
            let hold = crate::free_limit::hold_reset(s);
            let state = s.kernel.slots.get_mut(&STATE);
            state.phase = Phase::Busy { rx, clears_limit, auto_rotate, deactivate };
            state.watch_rx = None;
            state.lines.clear();
            if clears_limit {
                state.last_auto_ms = at;
                state.last_hold = hold;
            }
            true
        }
        Err(err) => {
            let state = s.kernel.slots.get_mut(&STATE);
            push_line(state, format!("Could not start the worker: {err}"));
            false
        }
    }
}

/// After a successful rotation the old egress address is no longer rate-limited, so drop the
/// free-tier hold (memory and persisted state) before restarting the engine.
fn clear_free_limit(s: &mut App) {
    crate::free_limit::clear(s);
}

fn restart_engine(_s: &mut App) -> bool {
    crate::servers::sidecar::restart_service()
}

fn poll(s: &mut App, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if !s.kernel.slots.get(&STATE).loaded {
        let prefs = load_prefs();
        let now = now_ms(s);
        let state = s.kernel.slots.get_mut(&STATE);
        state.proxy_edit = TextEdit::new(prefs.proxy.as_str());
        state.tor_port_edit = TextEdit::new(&prefs.tor_port.to_string());
        state.wg_edit = TextEdit::new(prefs.wg_config.as_str());
        state.prefs = prefs;
        state.loaded = true;
        state.last_watch_ms = now - WATCH_MS;
        state.proxy_alive = None;
        state.cooldown = None;
        state.last_cooldown_check_ms = 0;
        changed = true;
    }
    loop {
        let step_result = {
            let state = s.kernel.slots.get(&STATE);
            match &state.phase {
                Phase::Idle => None,
                Phase::Busy { rx, .. } => Some(rx.try_recv()),
            }
        };
        let Some(result) = step_result else { break };
        match result {
            Ok(Msg::Step(line)) => {
                push_line(s.kernel.slots.get_mut(&STATE), line);
                changed = true;
            }
            Ok(Msg::Done(outcome)) => {
                let (was_rotate, auto_rotate, deactivate, save) = {
                    let state = s.kernel.slots.get_mut(&STATE);
                    let (was_rotate, auto_rotate, deactivate) = match state.phase {
                        Phase::Busy { clears_limit, auto_rotate, deactivate, .. } => (clears_limit, auto_rotate, deactivate),
                        Phase::Idle => (false, false, false),
                    };
                    state.phase = Phase::Idle;
                    state.watch_rx = None;
                    if outcome.ok && outcome.enable_routing {
                        state.prefs.enabled = true;
                    }
                    // WARP trusted-network toggles SKUYCODE switched off so WARP stays connected on
                    // this network: remember them so Routing off restores them later.
                    if outcome.trusted_changed != 0 {
                        state.prefs.trusted_restore |= outcome.trusted_changed;
                    }
                    if let Some((tunnel, started)) = &outcome.wireguard {
                        state.prefs.wg_tunnel = tunnel.clone();
                        state.prefs.wg_started = *started;
                    }
                    let save = (outcome.ok && outcome.enable_routing)
                        || outcome.trusted_changed != 0
                        || outcome.wireguard.is_some()
                        || (deactivate && outcome.ok);
                    // Refresh route health on every finished job; enabling routing already
                    // verified the route is live. WARP reports health from its tunnel check
                    // (proxy mode + connected + listening + real WARP trace), not from the
                    // service's Connected status alone; the other backends use `connected`.
                    state.proxy_alive = if !state.prefs.enabled {
                        None
                    } else if outcome.ok && outcome.enable_routing {
                        Some(true)
                    } else if let Some(report) = &outcome.report {
                        Some(if report.backend == "warp" {
                            report.tunnel_ok
                        } else {
                            report.connected
                        })
                    } else {
                        state.proxy_alive
                    };
                    state.last_watch_ms = *s.now_ms;
                    state.last_cooldown_check_ms = 0;
                    if let Some(report) = &outcome.report {
                        state.report = Some(report.clone());
                    }
                    if was_rotate {
                        state.last_auto_ms = *s.now_ms;
                        state.last_ok = outcome.ok;
                        if outcome.ok {
                            // The hold is cleared below; reset the relapse anchors so the next
                            // limit hit on the new address is counted even when the provider
                            // reports the same reset window.
                            state.last_hold = None;
                            state.counted_hold = None;
                        } else {
                            state.auto_failures = state.auto_failures.saturating_add(1);
                        }
                    }
                    push_line(state, outcome.summary.clone());
                    (was_rotate, auto_rotate, deactivate, save)
                };
                if save {
                    save_prefs(&s.kernel.slots.get(&STATE).prefs);
                }
                changed = true;
                let auto_continue = if outcome.ok && was_rotate && auto_rotate {
                    let hold = crate::free_limit::hold_reset(s).is_some();
                    let session = match &*s.route {
                        crate::Route::Session { id, .. } => Some(id.to_string()),
                        _ => None,
                    };
                    (hold, session)
                } else {
                    (false, None)
                };
                if outcome.ok {
                    crate::status_toast::succeed(s, "Egress router", &outcome.summary);
                    if was_rotate {
                        clear_free_limit(s);
                    }
                } else {
                    crate::status_toast::fail(s, "Egress router", &outcome.summary);
                }
                let routing_on = s.kernel.slots.get(&STATE).prefs.enabled;
                if outcome.restart_engine && (deactivate || routing_on) {
                    if restart_engine(s) {
                        crate::status_toast::say(
                            s,
                            "Egress router",
                            if deactivate {
                                "Routing off. Restarting the local engine to go direct."
                            } else {
                                "Restarting the local engine so new requests use the new route."
                            },
                        );
                    } else {
                        crate::status_toast::say(
                            s,
                            "Egress router",
                            "Restart SKUYCODE to apply the new route to the local engine.",
                        );
                    }
                }
                if let (true, Some(session)) = auto_continue {
                    // The hold was cleared in this window without a relaunch: say `continue`
                    // automatically once the restarted engine settles.
                    crate::usage::reset::arm_continue(s, &session, 5000);
                }
                break;
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                let state = s.kernel.slots.get_mut(&STATE);
                state.phase = Phase::Idle;
                state.watch_rx = None;
                push_line(state, "The egress worker stopped unexpectedly.".into());
                changed = true;
                break;
            }
        }
    }
    let wall = rotation_guard::now_ms();
    {
        let state = s.kernel.slots.get_mut(&STATE);
        if refresh_cooldown_state(state, wall, false) {
            changed = true;
        }
    }
    if let Some(until) = s.kernel.slots.get(&STATE).cooldown.as_ref().map(|cd| cd.until) {
        let wait = (until - wall).clamp(250, 30_000) as u64;
        tx.wake_after(Duration::from_millis(wait));
    }
    // Background route watchdog: every 8 s while routing is on, a worker thread checks that the
    // enabled route is still reachable. A dead route shows `Check` in the sidebar/titlebar and a
    // warning in the status text instead of a stale `On`.
    if let Some(alive) = {
        let state = s.kernel.slots.get(&STATE);
        state.watch_rx.as_ref().and_then(|rx| rx.try_recv().ok())
    } {
        let state = s.kernel.slots.get_mut(&STATE);
        state.watch_rx = None;
        if state.proxy_alive != Some(alive) {
            state.proxy_alive = Some(alive);
            changed = true;
        }
    }
    let watch_start = {
        let state = s.kernel.slots.get(&STATE);
        state.loaded
            && state.prefs.enabled
            && matches!(state.phase, Phase::Idle)
            && state.watch_rx.is_none()
            && now_ms(s).saturating_sub(state.last_watch_ms) >= WATCH_MS
    };
    if watch_start {
        let prefs = s.kernel.slots.get(&STATE).prefs.clone();
        let (watch_tx, watch_rx) = mpsc::channel::<bool>();
        let spawned = std::thread::Builder::new()
            .name("skuycode-egress-watch".into())
            .spawn(move || {
                let alive = super::worker::egress_alive(&prefs);
                let _ = watch_tx.send(alive);
            })
            .is_ok();
        let now = now_ms(s);
        let state = s.kernel.slots.get_mut(&STATE);
        state.last_watch_ms = now;
        if spawned {
            state.watch_rx = Some(watch_rx);
            tx.wake_after(Duration::from_millis(200));
        }
    } else if s.kernel.slots.get(&STATE).watch_rx.is_some() {
        tx.wake_after(Duration::from_millis(200));
    } else {
        let state = s.kernel.slots.get(&STATE);
        if state.loaded && state.prefs.enabled && matches!(state.phase, Phase::Idle) {
            let elapsed = now_ms(s).saturating_sub(state.last_watch_ms).max(0);
            let remaining = WATCH_MS.saturating_sub(elapsed).max(50);
            tx.wake_after(Duration::from_millis(remaining as u64));
        }
    }
    // Automatic rotation: unexpired free-tier hold, routing and auto-rotate on, WARP backend only
    // (only WARP has a free-tier limit tied to its rotating egress address).
    let hold = crate::free_limit::hold_reset(s);
    let now = now_ms(s);
    {
        let state = s.kernel.slots.get_mut(&STATE);
        // A successful rotation clears the hold. If a limit hit shows up again within the
        // stability window, the new route is limited too: count it as a misfire so repeated
        // relapses back off instead of rotating forever.
        if hold.is_some() && state.last_hold != hold && state.counted_hold != hold {
            state.counted_hold = hold;
            if state.last_ok && now.saturating_sub(state.last_auto_ms) < AUTO_STABLE_MS {
                state.auto_failures = state.auto_failures.saturating_add(1);
            }
        }
        // No hold for a full stability window: the route is healthy again, so clear the backoff.
        if hold.is_none()
            && state.auto_failures > 0
            && now.saturating_sub(state.last_auto_ms) >= AUTO_STABLE_MS
        {
            state.auto_failures = 0;
        }
    }
    let cooldown_active = s.kernel.slots.get(&STATE).cooldown.is_some();
    let due = {
        let state = s.kernel.slots.get(&STATE);
        let elapsed = now.saturating_sub(state.last_auto_ms);
        let gap = if state.last_hold != hold {
            // A limit hit we have not rotated for yet. The first re-roll after a rotation that
            // did not escape the limit is prompt; repeated relapses back off exponentially.
            if state.last_ok && state.auto_failures > 0 && state.counted_hold == hold {
                if state.auto_failures <= 1 {
                    AUTO_MIN_GAP_MS
                } else {
                    auto_retry_ms(state.auto_failures - 1)
                }
            } else {
                AUTO_MIN_GAP_MS
            }
        } else {
            auto_retry_ms(state.auto_failures)
        };
        state.loaded
            && state.prefs.enabled
            && state.prefs.backend == Backend::Warp
            && state.prefs.auto
            && matches!(state.phase, Phase::Idle)
            && hold.is_some()
            && !cooldown_active
            && elapsed >= gap
    };
    if due {
        spawn_job(s, Job::Rotate { auto: true });
        changed = true;
    }
    changed
}

mod ui;
use ui::card;
