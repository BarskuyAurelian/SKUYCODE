//! Free-usage guard (`packages/app/src/session/composer/free-limit-panel.tsx`,
//! `anomalyco/opencode#63531`, SkuyRouter combined recovery).
//!
//! Free usage on OpenCode Zen is counted per network address (IP) per UTC day, not per session,
//! so one `provider.free-limit` refusal holds across sessions and restarts until its reset
//! timestamp. Instead of blocking the composer immediately, the guard enters `Recovering` and lets
//! SkuyRouter try the combined Cloudflare WARP + Proxy Pool exits. While `Recovering` (a recovery
//! exit remains) the composer and its draft stay mounted. Only after every tried exit fails does
//! the guard stop in `Exhausted`, where this panel replaces the composer with the honest status,
//! the next reset time, and Retry recovery / Reset usage / Connect actions. Connecting a paid
//! provider or passing the reset timestamp brings the composer back on its own.

use std::time::Duration;

use opencode_i18n::t;
use opencode_kernel::{Feature, KernelBuilder, Slot};
use opencode_ui::focus::FocusExt as _;
use opencode_ui::palette::{Elevate as _, Pal};
use opencode_ui::style::{UI, UI_MED, dock_w};
use rune::machine::Effects;
use rune::{El, LocalTime, Tx, col, row, text};
use serde_json::{Value, json};
use session_view::composer::{RADIUS, composer_fill, submit_surface};
use session_view::turn_errors::{date_time, short_time};

use crate::{App, Route};

const STORAGE_NS: &str = "opencode.global.dat";
const STORAGE_KEY: &str = "free-limit";
/// Plain-language note on how OpenCode Zen counts free usage (kept literal so every locale shows it).
pub(crate) const QUOTA_NOTE: &str = "OpenCode Zen counts free usage per network address (IP) per UTC day, shared across its free models. It is refused before inference and resets at 00:00 UTC. Shared Cloudflare WARP addresses are often already used up.";
/// Honest status shown after every configured WARP/Proxy Pool exit failed the strict probe.
pub(crate) const DETAIL_ALL_EXHAUSTED: &str =
    "Every tried Cloudflare WARP and Proxy Pool exit is still rate-limited for free usage.";
/// Honest status when automatic recovery is not configured (routing off or Auto-recover off).
pub(crate) const DETAIL_AUTO_OFF: &str =
    "Automatic recovery is off (SkuyRouter routing or Auto-recover is off), so no recovery exit was tried. Use Retry recovery to try Cloudflare WARP and the Proxy Pool, or Reset usage.";
/// `MAX_RETRY_AFTER_MS` (`usage-exceeded-dialogs.tsx:21`): 45 days.
const MAX_RETRY_AFTER_MS: i64 = 45 * 86_400_000;

/// Next 00:00 UTC after `now_ms`: OpenCode Zen's per-network daily free usage resets then.
fn next_utc_midnight_ms(now_ms: i64) -> i64 {
    const DAY_MS: i64 = 86_400_000;
    (now_ms.div_euclid(DAY_MS) + 1).saturating_mul(DAY_MS)
}

pub(crate) static FREE_LIMIT: Slot<FreeLimit> = Slot::new();

/// Explicit free-limit guard lifecycle:
/// - `Unloaded`: storage has not hydrated yet.
/// - `Clear`: no hold; or the hold/reset timestamp passed.
/// - `Recovering`: a free-limit refusal was seen; SkuyRouter is trying the combined WARP + Proxy
///   Pool exits. The composer and draft stay mounted (never blocked/replaced).
/// - `Exhausted`: every tried exit is still limited; the panel replaces the composer with the
///   honest reason, reset time and Retry/Reset actions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Unloaded,
    Clear,
    Recovering { reset_at: Option<i64>, since_ms: i64, session: Option<String> },
    Exhausted { reset_at: Option<i64>, detail: String, session: Option<String> },
}

/// Explicit timer-arming state for the free-limit expiry wake so each deadline is armed once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ExpiryWake {
    #[default]
    Idle,
    Armed(i64),
}

#[derive(Debug, Default)]
pub struct FreeLimit {
    pub state: State,
    wake: std::cell::Cell<ExpiryWake>,
}

pub enum Event {
    Hydrated { reset_at: Option<i64>, detail: Option<String>, can_recover: bool, now_ms: i64 },
    LimitHit { created_ms: i64, retry_after_ms: Option<i64>, session: Option<String>, can_recover: bool },
    /// The combined WARP + Proxy recovery worker could not find a verified free-usage exit.
    RecoveryFailed { detail: String },
    /// User pressed Retry recovery on the exhausted panel.
    Retry { now_ms: i64 },
    Tick { now_ms: i64 },
    /// Clears the hold after a recovery or reset confirmed free usage is available again.
    Clear,
    /// Used by scenes/stories to force a specific panel state without persisting.
    #[cfg(not(target_arch = "wasm32"))]
    Seed(State),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Persisted {
    Clear,
    Hold { reset_at: Option<i64>, detail: Option<String> },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Persist(Persisted),
}

/// When a usage limit resets (`usage-exceeded-dialogs.tsx:26-41`), or `None` when `retry_after_ms`
/// is missing or out of `[0, 45 days]`.
pub fn limit_reset_at(created_ms: i64, retry_after_ms: Option<i64>) -> Option<i64> {
    let delay = retry_after_ms?;
    if created_ms <= 0 || !(0..=MAX_RETRY_AFTER_MS).contains(&delay) {
        return None;
    }
    created_ms.checked_add(delay)
}

fn persisted_for(state: &State) -> Persisted {
    match state {
        State::Recovering { reset_at, .. } => Persisted::Hold { reset_at: *reset_at, detail: None },
        State::Exhausted { reset_at, detail, .. } => {
            Persisted::Hold { reset_at: *reset_at, detail: Some(detail.clone()) }
        }
        State::Unloaded | State::Clear => Persisted::Clear,
    }
}

pub fn step(state: &mut State, event: Event) -> Effects<Effect> {
    match (&*state, event) {
        (
            State::Unloaded,
            Event::Hydrated { reset_at, detail, can_recover, now_ms },
        ) => {
            *state = match reset_at {
                Some(at) if at > now_ms => match detail {
                    Some(detail) => State::Exhausted {
                        reset_at: Some(at),
                        detail,
                        session: None,
                    },
                    None if can_recover => State::Recovering {
                        reset_at: Some(at),
                        since_ms: now_ms,
                        session: None,
                    },
                    None => State::Exhausted {
                        reset_at: Some(at),
                        detail: DETAIL_AUTO_OFF.to_owned(),
                        session: None,
                    },
                },
                _ => State::Clear,
            };
            Effects::none()
        }
        (_, Event::Hydrated { .. }) => Effects::none(),
        (
            _,
            Event::LimitHit { created_ms, retry_after_ms, session, can_recover },
        ) => {
            let at = limit_reset_at(created_ms, retry_after_ms)
                .unwrap_or_else(|| next_utc_midnight_ms(created_ms));
            *state = if can_recover {
                State::Recovering {
                    reset_at: Some(at),
                    since_ms: created_ms,
                    session,
                }
            } else {
                State::Exhausted {
                    reset_at: Some(at),
                    detail: DETAIL_AUTO_OFF.to_owned(),
                    session,
                }
            };
            Effects::one(Effect::Persist(persisted_for(state)))
        }
        (current, Event::RecoveryFailed { detail }) => match current {
            State::Recovering { reset_at, session, .. }
            | State::Exhausted { reset_at, session, .. } => {
                let next = State::Exhausted {
                    reset_at: *reset_at,
                    detail,
                    session: session.clone(),
                };
                let changed = *state != next;
                *state = next;
                if changed {
                    Effects::one(Effect::Persist(persisted_for(state)))
                } else {
                    Effects::none()
                }
            }
            State::Unloaded | State::Clear => Effects::none(),
        },
        (State::Exhausted { reset_at, session, .. }, Event::Retry { now_ms }) => {
            *state = State::Recovering {
                reset_at: *reset_at,
                since_ms: now_ms,
                session: session.clone(),
            };
            Effects::one(Effect::Persist(persisted_for(state)))
        }
        (_, Event::Retry { .. }) => Effects::none(),
        (
            State::Recovering { reset_at: Some(at), .. }
            | State::Exhausted { reset_at: Some(at), .. },
            Event::Tick { now_ms },
        ) if now_ms >= *at => {
            *state = State::Clear;
            Effects::one(Effect::Persist(Persisted::Clear))
        }
        (_, Event::Tick { .. }) => Effects::none(),
        (State::Clear, Event::Clear) => Effects::none(),
        (_, Event::Clear) => {
            *state = State::Clear;
            Effects::one(Effect::Persist(Persisted::Clear))
        }
        #[cfg(not(target_arch = "wasm32"))]
        (_, Event::Seed(next)) => {
            *state = next;
            Effects::none()
        }
    }
}

fn dispatch(s: &mut App, event: Event) -> bool {
    let before = s.kernel.slots.get(&FREE_LIMIT).state.clone();
    let effects = step(&mut s.kernel.slots.get_mut(&FREE_LIMIT).state, event);
    let changed = s.kernel.slots.get(&FREE_LIMIT).state != before;
    for effect in effects {
        match effect {
            Effect::Persist(Persisted::Clear) if s.persists() => {
                crate::storage::set_json(
                    STORAGE_NS,
                    STORAGE_KEY,
                    &json!({ "resetAt": Value::Null }),
                );
            }
            Effect::Persist(Persisted::Hold { reset_at, detail }) if s.persists() => {
                crate::storage::set_json(
                    STORAGE_NS,
                    STORAGE_KEY,
                    &json!({ "resetAt": reset_at, "detail": detail }),
                );
            }
            Effect::Persist(_) => {}
        }
    }
    changed
}

#[cfg(not(target_arch = "wasm32"))]
fn can_auto_recover(s: &App) -> bool {
    crate::skuycode::router::auto_recover_enabled(s)
}

#[cfg(target_arch = "wasm32")]
fn can_auto_recover(_s: &App) -> bool {
    false
}

/// Records a `provider.free-limit` step failure from any session (`free-limit-panel.tsx:28-34`).
/// With automatic recovery available the guard enters non-blocking `Recovering` and lets
/// SkuyRouter rotate through WARP + Proxy Pool; otherwise it stops in `Exhausted` with actions.
pub(crate) fn on_step_failed(s: &mut App, data: &Value) -> bool {
    if data["error"]["type"].as_str() != Some("provider.free-limit") {
        return false;
    }
    let created_ms = data["eventCreated"].as_i64().unwrap_or(*s.now_ms);
    let retry_after_ms = data["error"]["retryAfterMs"]
        .as_i64()
        .or_else(|| data["error"]["retryAfterMs"].as_f64().filter(|x| x.is_finite() && *x >= 0.0).map(|x| x as i64));
    let session = data["sessionID"]
        .as_str()
        .or_else(|| data["session"].as_str())
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let can_recover = can_auto_recover(s);
    let changed = dispatch(
        s,
        Event::LimitHit {
            created_ms,
            retry_after_ms,
            session,
            can_recover,
        },
    );
    if replaces_composer(s) {
        s.composer.focused = false;
    }
    changed
}

/// Marks the active recovery as exhausted with an honest reason (from the recovery worker or
/// when automatic recovery is unavailable/blocked). Keeps persistence so a restart still shows
/// the honest panel instead of silently retrying.
pub(crate) fn recovery_failed(s: &mut App, detail: &str) -> bool {
    let detail = detail.trim();
    let detail = if detail.is_empty() { DETAIL_ALL_EXHAUSTED } else { detail };
    dispatch(s, Event::RecoveryFailed { detail: detail.to_owned() })
}

/// Clears an active free-tier hold (for example after a verified recovery or reset confirmed
/// fresh free usage) and persists the reset so it stays cleared across restarts.
pub(crate) fn clear(s: &mut App) -> bool {
    dispatch(s, Event::Clear)
}

fn unexpired(state: &State, now_ms: i64) -> bool {
    match state {
        State::Recovering { reset_at, .. } | State::Exhausted { reset_at, .. } => {
            reset_at.is_none_or(|at| at > now_ms)
        }
        State::Unloaded | State::Clear => false,
    }
}

/// Reset timestamp of the unexpired free-tier hold, independent of the provider catalog.
/// `Some(None)` means a hold without a known reset time.
pub(crate) fn hold_reset(s: &App) -> Option<Option<i64>> {
    let state = &s.kernel.slots.get(&FREE_LIMIT).state;
    if !unexpired(state, *s.now_ms) {
        return None;
    }
    match state {
        State::Recovering { reset_at, .. } | State::Exhausted { reset_at, .. } => Some(*reset_at),
        State::Unloaded | State::Clear => None,
    }
}

/// Whether a `provider.free-limit` hold currently holds (recovering or exhausted), unexpired and
/// without a connected paid provider.
pub(crate) fn active(s: &App) -> bool {
    let state = &s.kernel.slots.get(&FREE_LIMIT).state;
    if !unexpired(state, *s.now_ms) {
        return false;
    }
    if s.composer_ext.pickers.has_paid_provider() {
        return false;
    }
    true
}

/// Whether the guard is actively recovering through SkuyRouter exits (composer stays mounted).
pub(crate) fn recovering(s: &App) -> bool {
    matches!(s.kernel.slots.get(&FREE_LIMIT).state, State::Recovering { .. }) && active(s)
}

/// Whether the guard exhausted every tried exit and the panel replaces the composer.
pub(crate) fn exhausted(s: &App) -> bool {
    matches!(s.kernel.slots.get(&FREE_LIMIT).state, State::Exhausted { .. }) && active(s)
}

/// Whether SkuyRouter's automatic combined recovery should run now for this hold.
pub(crate) fn wants_recovery(s: &App) -> bool {
    recovering(s)
}

/// The session whose step hit the free limit, for continuing it once recovery succeeds.
pub(crate) fn hold_session(s: &App) -> Option<String> {
    match &s.kernel.slots.get(&FREE_LIMIT).state {
        State::Recovering { session, .. } | State::Exhausted { session, .. } => session.clone(),
        State::Unloaded | State::Clear => None,
    }
}

/// Whether the exhausted free-limit panel stands in place of the session composer
/// (`region.tsx:613-620`). While `Recovering`, the composer is never blocked or replaced.
pub(crate) fn replaces_composer(s: &App) -> bool {
    matches!(*s.route, Route::Session { .. }) && !s.dock_shown() && exhausted(s)
}

/// One-line status for SkuyRouter's dialog/diagnostics so the guard's state is visible there too.
pub(crate) fn status_line(s: &App) -> Option<String> {
    if s.composer_ext.pickers.has_paid_provider() {
        return None;
    }
    let reset_text = |reset_at: &Option<i64>| match formatted_reset(*reset_at, *s.now_ms) {
        Some(time) => format!("Free usage resets at {time}."),
        None => "Free usage resets at 00:00 UTC; connect a paid provider to continue now.".to_owned(),
    };
    match &s.kernel.slots.get(&FREE_LIMIT).state {
        State::Recovering { reset_at, .. } if unexpired(&s.kernel.slots.get(&FREE_LIMIT).state, *s.now_ms) => {
            Some(format!(
                "Free-usage guard: recovering through Cloudflare WARP / Proxy Pool; the composer and draft stay available. {}",
                reset_text(reset_at)
            ))
        }
        State::Exhausted { reset_at, detail, .. } if unexpired(&s.kernel.slots.get(&FREE_LIMIT).state, *s.now_ms) => {
            Some(format!(
                "Free-usage guard: exhausted — {detail} {} Use Retry recovery or Reset usage in the composer panel.",
                reset_text(reset_at)
            ))
        }
        _ => None,
    }
}

/// Retry recovery from the exhausted panel: moves back to `Recovering`, persists the hold, and
/// asks SkuyRouter to try the combined WARP + Proxy Pool exits now (even if Auto-recover is off).
pub(crate) fn retry(s: &mut App, tx: &mut Tx) {
    if dispatch(s, Event::Retry { now_ms: *s.now_ms }) {
        tx.animated();
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Err(err) = crate::skuycode::router::try_recovery(s) {
        if recovering(s) {
            recovery_failed(s, &err);
        }
        crate::status_toast::fail(s, "Free usage", err);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = tx;
}

/// Hydrates persisted free-limit state once storage is ready and wakes once when an active hold
/// expires (zero idle wakes when inactive or when a paid provider is connected).
fn poll(s: &mut App, _now: f64, tx: &mut Tx) -> bool {
    let state = s.kernel.slots.get(&FREE_LIMIT).state.clone();
    match state {
        State::Unloaded => {
            if s.persists() && !crate::storage::is_ready() {
                return false;
            }
            #[cfg(not(target_arch = "wasm32"))]
            if !crate::skuycode::router::state_loaded(s) {
                return false;
            }
            let stored = s
                .persists()
                .then(|| crate::storage::json(STORAGE_NS, STORAGE_KEY))
                .flatten();
            let reset_at = stored.as_ref().and_then(|v| v["resetAt"].as_i64());
            let detail = stored
                .as_ref()
                .and_then(|v| v["detail"].as_str())
                .filter(|d| !d.is_empty())
                .map(str::to_owned);
            let now_ms = *s.now_ms;
            let changed = dispatch(
                s,
                Event::Hydrated {
                    reset_at,
                    detail,
                    can_recover: can_auto_recover(s),
                    now_ms,
                },
            );
            arm_expiry(s, tx);
            changed
        }
        State::Recovering { reset_at, .. } => {
            let now_ms = *s.now_ms;
            if reset_at.is_some_and(|at| now_ms >= at) {
                return dispatch(s, Event::Tick { now_ms });
            }
            // If the user turned routing or Auto-recover off mid-recovery while no recovery
            // worker is running (for example after a cooldown pause), stop hiding the actions
            // behind `Recovering` and show the honest exhausted panel instead. A running worker
            // (including an on-demand Retry) reports its own success or failure.
            let mut stopped = !can_auto_recover(s);
            #[cfg(not(target_arch = "wasm32"))]
            {
                stopped = stopped && !crate::skuycode::router::recovery_running(s);
            }
            if stopped {
                let changed = recovery_failed(s, DETAIL_AUTO_OFF);
                arm_expiry(s, tx);
                return changed;
            }
            arm_expiry(s, tx);
            false
        }
        State::Exhausted { reset_at, .. } => {
            let now_ms = *s.now_ms;
            if reset_at.is_some_and(|at| now_ms >= at) {
                return dispatch(s, Event::Tick { now_ms });
            }
            arm_expiry(s, tx);
            false
        }
        State::Clear => false,
    }
}

fn arm_expiry(s: &App, tx: &mut Tx) {
    let slot = s.kernel.slots.untracked(&FREE_LIMIT);
    let reset_at = match slot.state {
        State::Recovering { reset_at: Some(at), .. }
        | State::Exhausted { reset_at: Some(at), .. } => at,
        _ => {
            slot.wake.set(ExpiryWake::Idle);
            return;
        }
    };
    if s.composer_ext.pickers.has_paid_provider() {
        slot.wake.set(ExpiryWake::Idle);
        return;
    }
    let now_ms = *s.now_ms;
    let remaining_ms = (reset_at - now_ms).clamp(50, 3_600_000);
    let due_ms = now_ms.saturating_add(remaining_ms);
    if matches!(slot.wake.get(), ExpiryWake::Armed(prev) if prev > now_ms && prev <= due_ms) {
        return;
    }
    slot.wake.set(ExpiryWake::Armed(due_ms));
    // Wake once when the limit expires (capped at 1 h so wall-clock jumps still settle cleanly).
    tx.wake_after(Duration::from_millis(remaining_ms as u64));
}

fn duration_label(ms: i64) -> String {
    let mins = ((ms.max(0) + 59_999) / 60_000).max(1);
    if mins >= 60 {
        let hours = mins / 60;
        let rest = mins % 60;
        if rest == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {rest}m")
        }
    } else {
        format!("{mins}m")
    }
}

fn formatted_reset(reset_at: Option<i64>, now_ms: i64) -> Option<String> {
    let at = reset_at?;
    let (t, today) = (LocalTime::at(at), LocalTime::at(now_ms));
    let same_day = (t.year, t.month, t.day) == (today.year, today.month, today.day);
    let time = if same_day { short_time(t) } else { date_time(t) };
    if at > now_ms {
        Some(format!("{time} (in {})", duration_label(at - now_ms)))
    } else {
        Some(time)
    }
}

/// Retry recovery action on the exhausted panel: asks SkuyRouter to try the combined
/// Cloudflare WARP + Proxy Pool exits again right now.
fn retry_button(p: &Pal) -> El {
    let label = "Retry recovery";
    row()
        .key("session-free-limit-retry")
        .role("button")
        .label_static(label)
        .h(24.0)
        .px(6.0)
        .center()
        .radius(4.0)
        .hover(p.hover)
        .press(p.pressed)
        .focus_inset(p)
        .on_press(|s: &mut App, tx: &mut Tx| retry(s, tx))
        .child(text(label).font(UI_MED).color(p.warning))
}

/// `SessionFreeLimitPanel` (`free-limit-panel.tsx:93-132`): stands in for the composer only when
/// every tried exit is exhausted and no paid provider is connected.
pub(crate) fn panel(s: &App, p: &Pal) -> El {
    let (reset_at, detail) = match &s.kernel.slots.get(&FREE_LIMIT).state {
        State::Exhausted { reset_at, detail, .. } => (*reset_at, detail.clone()),
        State::Recovering { reset_at, .. } => {
            (*reset_at, "Recovery is still running through Cloudflare WARP and the Proxy Pool.".to_owned())
        }
        _ => (None, DETAIL_ALL_EXHAUSTED.to_owned()),
    };
    let description = match formatted_reset(reset_at, s.now_minute_ms()) {
        Some(time) => t!("session.freeLimit.reset", time = time),
        None => t!("session.freeLimit.noReset").to_owned(),
    };
    let connect_label = t!("session.freeLimit.connect");
    let connect = submit_surface(
        row()
            .key("session-free-limit-connect")
            .role("button")
            .label_static(connect_label)
            .h(28.0)
            .px(11.0)
            .center()
            .radius(6.0),
        p,
        true,
    )
    .on_press(|s: &mut App, tx: &mut Tx| s.open_connect(None, false, tx))
    .child(text(connect_label).font(UI_MED.features("\"tnum\"")).color(p.q.submit_text));

    col()
        .key("session-free-limit")
        .role("status")
        .w_full()
        .max_w(dock_w())
        .corners([RADIUS; 4])
        .box_shadow(Pal::ring_out(p.bg_base))
        .fill(composer_fill(p))
        .elevate(p.raised)
        .padding(8.0)
        .gap(16.0)
        .child(
            col()
                .w_full()
                .gap(2.0)
                .pl(6.0)
                .pr(4.0)
                .pt(4.0)
                .child(text(t!("session.freeLimit.title")).font(UI_MED).color(p.text))
                .child(text(description).font(UI.features("\"tnum\"")).color(p.muted).wrap())
                .child(text(detail).font(UI_MED).color(p.warning).wrap().pt(4.0))
                .child(
                    text(QUOTA_NOTE)
                        .font(UI)
                        .color(p.faint)
                        .wrap()
                        .pt(4.0),
                )
                .child(row().w_full().pt(6.0).child(retry_button(p))),
        )
        .child(
            row()
                .w_full()
                .justify_end()
                .center_y()
                .gap(6.0)
                .child(crate::usage::reset::button(s, p))
                .child(connect),
        )
}

/// Kernel feature registration for the Free Usage Guard panel.
pub struct FreeLimitFeature;

impl Feature<App> for FreeLimitFeature {
    fn id(&self) -> &'static str {
        "feature.free_limit"
    }

    fn register(&self, builder: &mut KernelBuilder<App>) {
        builder.register_slot(&FREE_LIMIT);
        builder.schedule(crate::tick::stage::INGEST_HYDRATE, "free_limit.poll", poll);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn scene(s: &mut App, reset_at: Option<i64>) {
    crate::scenes::open_scene(s);
    // Keep only a free OpenCode model so `has_paid_provider()` stays false in the scene.
    s.composer_ext.pickers.catalog.set_provider_order(vec!["opencode".into()]);
    s.composer_ext.pickers.catalog.set_models(vec![
        crate::pickers::Model::new("opencode", "big-pickle", "OpenCode", "Big Pickle")
            .with_free(true)
            .with_tools(true),
    ]);
    dispatch(
        s,
        Event::Seed(State::Exhausted {
            reset_at,
            detail: DETAIL_ALL_EXHAUSTED.to_owned(),
            session: None,
        }),
    );
}

#[cfg(not(target_arch = "wasm32"))]
rune_register::register!(crate::scenes::SCENE_LIST: crate::scenes::Scene = [
    ("free-limit", |s| {
        let at = *s.now_ms + 3 * 3_600_000;
        scene(s, Some(at));
    }),
    ("free-limit-tomorrow", |s| {
        let at = *s.now_ms + 28 * 3_600_000;
        scene(s, Some(at));
    }),
    ("free-limit-no-reset", |s| scene(s, None)),
]);
