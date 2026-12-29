//! Reset usage: an explicit user action that closes SKUYCODE, opens a small console supervisor
//! that runs this executable's `--usage-reset-worker` mode (which runs SkuyRouter's Cloudflare
//! WARP-only recovery, verifies with the bundled CLI that free usage works again, clears only
//! the saved free-tier sign-in after verified success, and relaunches SKUYCODE), then sends
//! `continue` in the session that was open.
//!
//! Reset usage never runs automatically: closing the app would drop open turns and remote
//! sessions, so the button always opens a confirmation dialog that warns about that disconnect
//! before the supervisor starts.
//!
//! Markers live next to the app database (`crate::dirs::data()`):
//! - `usage-reset-pending.json`: `{ "startedAt": ms, "session": id | null }` written on press.
//! - `usage-reset-result.json`: `{ "ok": bool, "message": text, "finishedAt": ms }` from the worker.
//! - `usage-reset-continue.json`: `{ "session": id, "startedAt": ms }` armed by a successful result.

use std::path::Path;
use std::time::Duration;

use opencode_kernel::{Feature, KernelBuilder, Slot};
use opencode_ui::dialog::TITLE;
use opencode_ui::focus::FocusExt as _;
use opencode_ui::palette::Pal;
use opencode_ui::style::UI_MED;
use opencode_ui::widgets::{
    BODY, DialogKind, DialogSize, Fit, button as widget_button, danger_surface, dialog_card, dialog_window, sized_modal,
};
use rune::{Cx, Easing, El, Shadow, ShadowBeat, ShadowSequence, Tx, col, row, spacer, text};
use rune_kit::ButtonVariant;
use serde_json::{Value, json};

use crate::palette::kit;
use crate::pickers::PickerHost as _;
use crate::{App, Route, Source};

mod launch;
use launch::spawn;

const PENDING_FILE: &str = "usage-reset-pending.json";
const RESULT_FILE: &str = "usage-reset-result.json";
const CONTINUE_FILE: &str = "usage-reset-continue.json";
/// Overlay stack identifier for the Reset usage confirmation dialog.
pub const OVERLAY_ID: &str = "dialog.usage_reset_confirm";

/// A pending marker older than this without a result came from an interrupted reset.
const PENDING_STALE_MS: i64 = 45 * 60_000;
/// How long a restored app waits for the reset session to hydrate before giving up.
const CONTINUE_TIMEOUT_MS: i64 = 180_000;
/// How many times a withheld auto-continue submit is retried before stopping.
const CONTINUE_ATTEMPTS: u32 = 12;

pub(crate) static USAGE_RESET: Slot<UsageReset> = Slot::new();

#[derive(Clone, Debug)]
struct Continue {
    session: String,
    started_at: i64,
    /// Do not submit before this time (lets an in-app engine restart settle first).
    ready_at: i64,
    attempts: u32,
}

/// Explicit Reset usage confirmation dialog state: `Closed` or asking the user to confirm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Confirm {
    #[default]
    Closed,
    Asking,
}

pub enum ConfirmEvent {
    Asked,
    Cancelled,
    Confirmed,
}

enum ConfirmEffect {
    Opened,
    Closed,
    StartReset,
}

fn step_confirm(state: &mut Confirm, event: ConfirmEvent) -> Vec<ConfirmEffect> {
    match (*state, event) {
        (Confirm::Closed, ConfirmEvent::Asked) => {
            *state = Confirm::Asking;
            vec![ConfirmEffect::Opened]
        }
        (Confirm::Asking, ConfirmEvent::Asked) => vec![],
        (Confirm::Asking, ConfirmEvent::Cancelled) => {
            *state = Confirm::Closed;
            vec![ConfirmEffect::Closed]
        }
        (Confirm::Asking, ConfirmEvent::Confirmed) => {
            *state = Confirm::Closed;
            vec![ConfirmEffect::Closed, ConfirmEffect::StartReset]
        }
        (Confirm::Closed, ConfirmEvent::Cancelled | ConfirmEvent::Confirmed) => vec![],
    }
}

#[derive(Default)]
pub struct UsageReset {
    continue_session: Option<Continue>,
    loaded: bool,
    /// Explicit confirmation dialog before closing the app for a manual Reset usage.
    confirm: Confirm,
    /// End of the shared Cloudflare WARP registration cooldown (epoch ms), or 0 when rotation is
    /// allowed.
    cooldown_until: i64,
    cooldown_checked_at: i64,
}

#[cfg(not(target_arch = "wasm32"))]
fn wall_now_ms() -> i64 {
    crate::rotation_guard::now_ms()
}

#[cfg(target_arch = "wasm32")]
fn wall_now_ms() -> i64 {
    0
}

#[cfg(not(target_arch = "wasm32"))]
fn cooldown_time_label(ms: i64) -> String {
    crate::rotation_guard::time_label(ms)
}

#[cfg(target_arch = "wasm32")]
fn cooldown_time_label(_ms: i64) -> String {
    String::new()
}

/// Refreshes the shared cooldown at most once a second; returns whether the state changed.
#[cfg(not(target_arch = "wasm32"))]
fn refresh_cooldown(slot: &mut UsageReset) -> bool {
    let now_ms = crate::rotation_guard::now_ms();
    let before_until = slot.cooldown_until;
    let expired = slot.cooldown_until > 0 && now_ms >= slot.cooldown_until;
    if !expired
        && slot.cooldown_checked_at > 0
        && now_ms.abs_diff(slot.cooldown_checked_at) < 1_000
    {
        return false;
    }
    slot.cooldown_checked_at = now_ms;
    slot.cooldown_until = crate::rotation_guard::active(now_ms).map_or(0, |cd| cd.until);
    slot.cooldown_until != before_until
}

#[cfg(target_arch = "wasm32")]
fn refresh_cooldown(_slot: &mut UsageReset) -> bool {
    false
}

/// A calm pulse for the Reset usage button's accent glow: the first pose is the resting pose
/// held under Reduce Motion.
static RESET_GLOW: &[ShadowBeat] = &[
    ShadowBeat::new(0.0).blur(10.0).spread(0.0).alpha(0.45),
    ShadowBeat::new(0.9).blur(21.0).spread(2.0).alpha(1.0).easing(Easing::EASE_IN_OUT),
    ShadowBeat::new(1.8).blur(10.0).spread(0.0).alpha(0.45).easing(Easing::EASE_IN_OUT),
];

/// The glowing Reset usage control shown beside Connect while the free-limit panel replaces
/// the composer. With Reduce Motion the accent glow stays still.
pub(crate) fn button(s: &App, p: &Pal) -> El {
    let slot = s.kernel.slots.get(&USAGE_RESET);
    let until = slot.cooldown_until;
    if until > 0 {
        let label = format!("Reset usage · wait until {}", cooldown_time_label(until));
        return row()
            .key("session-free-limit-reset")
            .role("button")
            .label(label.clone())
            .h(28.0)
            .px(11.0)
            .center()
            .radius(6.0)
            .fill(p.layer1)
            .disabled(true)
            .child(text(label).font(UI_MED).color(p.faint));
    }
    let mut el = row()
        .key("session-free-limit-reset")
        .role("button")
        .label_static("Reset usage")
        .h(28.0)
        .px(11.0)
        .center()
        .radius(6.0)
        .fill(p.bg_accent)
        .hover(p.on_fill.alpha(0.16))
        .press(p.on_fill.alpha(0.26))
        .focus_inset(p)
        .box_shadow(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 14.0,
            spread: 1.0,
            color: p.accent.alpha(0.55),
            inset: false,
        });
    if !s.effective_reduced_motion_now() {
        el = el.shadow_sequence(ShadowSequence::new(RESET_GLOW).repeating().fps(30.0));
    }
    el.on_press(|s: &mut App, tx: &mut Tx| ask(s, tx))
        .child(text("Reset usage").font(UI_MED).color(p.on_fill))
}

/// Reset usage press: opens the confirmation dialog first. Reset usage closes SKUYCODE, which
/// disconnects open turns and remote sessions, so it only runs after an explicit confirm.
pub(crate) fn ask(s: &mut App, tx: &mut Tx) {
    dispatch_confirm(s, ConfirmEvent::Asked, tx);
    tx.animated();
}

pub(crate) fn cancel(s: &mut App, tx: &mut Tx) {
    dispatch_confirm(s, ConfirmEvent::Cancelled, tx);
    tx.animated();
}

fn dispatch_confirm(s: &mut App, event: ConfirmEvent, tx: &mut Tx) {
    let effects = {
        let slot = s.kernel.slots.get_mut(&USAGE_RESET);
        step_confirm(&mut slot.confirm, event)
    };
    for effect in effects {
        tx.instant();
        match effect {
            ConfirmEffect::Opened => {
                let return_focus = tx.focused().map(str::to_owned);
                opencode_kernel::AppOverlays::on_overlay_opened(s, OVERLAY_ID, return_focus);
            }
            ConfirmEffect::Closed => {
                opencode_kernel::AppOverlays::on_overlay_closed(s, OVERLAY_ID);
            }
            ConfirmEffect::StartReset => start(s, tx),
        }
    }
}

/// Reset usage confirm: write the pending marker, open the reset console, then quit so the
/// worker can stop the engine, recover a working Cloudflare WARP exit, verify free usage and
/// relaunch.
pub(crate) fn start(s: &mut App, tx: &mut Tx) {
    if let Err(message) = start_inner(s, tx) {
        crate::status_toast::fail(s, "Reset usage", message);
    }
}

fn start_inner(s: &mut App, tx: &mut Tx) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let now = crate::rotation_guard::now_ms();
        if let Some(cd) = crate::rotation_guard::active(now) {
            return Err(crate::rotation_guard::wait_message(&cd, now));
        }
    }
    match spawn(s) {
        Ok(()) => {
            let slot = s.kernel.slots.get_mut(&USAGE_RESET);
            slot.continue_session = None;
            slot.loaded = true;
            tx.quit();
            Ok(())
        }
        Err(message) => Err(message),
    }
}

/// Arms the automatic `continue` prompt for `session` after an in-app rotation cleared the
/// free-tier hold (the window was not relaunched). The same readiness gates as a restored window
/// apply; `delay_ms` lets an engine restart finish first.
pub(crate) fn arm_continue(s: &mut App, session: &str, delay_ms: i64) {
    if session.is_empty() || !s.persists() {
        return;
    }
    let Some(data) = crate::dirs::data() else { return };
    let now = *s.now_ms;
    let armed = Continue {
        session: session.to_owned(),
        started_at: now,
        ready_at: now.saturating_add(delay_ms.max(0)),
        attempts: 0,
    };
    write_marker(
        &data.join(CONTINUE_FILE),
        &json!({ "session": armed.session, "startedAt": armed.started_at }),
    );
    let slot = s.kernel.slots.get_mut(&USAGE_RESET);
    slot.continue_session = Some(armed);
    slot.loaded = true;
}


fn read_marker(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn remove_marker(path: &Path) {
    let _ = std::fs::remove_file(path);
}

fn write_marker(path: &Path, value: &Value) {
    let _ = std::fs::write(path, value.to_string());
}

fn disarm(s: &mut App, continue_path: &Path, failure: Option<(&str, &str)>) {
    remove_marker(continue_path);
    {
        let slot = s.kernel.slots.get_mut(&USAGE_RESET);
        slot.continue_session = None;
        slot.loaded = true;
    }
    if let Some((title, body)) = failure {
        crate::status_toast::fail(s, title, body);
    }
}

/// Every gate the normal send path applies before a plain prompt leaves the composer, plus the
/// hydration and model-picker readiness the restored window needs before `continue` can go out.
fn continue_ready(s: &App, session: &str) -> bool {
    let Source::Live { allow_send: true, writes: Some(_), .. } = &*s.source else { return false };
    let Route::Session { id, .. } = &*s.route else { return false };
    if id.as_str() != session {
        return false;
    }
    if s.opening.is_some() {
        return false;
    }
    if s.launch.cold_transcripts.contains_key(session) {
        return false;
    }
    if !rune::Tracked::untracked(&s.pages).sync.live(session) {
        return false;
    }
    if s.busy(session) {
        return false;
    }
    if crate::free_limit::active(s) {
        return false;
    }
    if !s.composer.text.trim().is_empty() {
        return false;
    }
    if s.composer_ext.attach.any()
        || !s.composer_ext.attach.uploads.is_empty()
        || !s.composer_ext.attach.context.is_empty()
    {
        return false;
    }
    if s.kernel.slots.get(&crate::quote::QUOTE).any() {
        return false;
    }
    if s.has_pending_draft_blobs() {
        return false;
    }
    if s.kernel.slots.get(&crate::add_menu::ADD_MENU).shell() {
        return false;
    }
    if crate::dictation::is_active(s) {
        return false;
    }
    if let Some(q) = crate::queue::QueueHost::queue_ops(s).get(session)
        && (q.undoing() || q.editing().is_some())
    {
        return false;
    }
    let resolved = s.picked_choice().1.unwrap_or_else(|| s.selection().model);
    if resolved.id.is_empty()
        || !s.composer_ext.pickers.models_loaded()
        || !s.composer_ext.pickers.is_model_available(&resolved)
    {
        return false;
    }
    true
}

fn poll(s: &mut App, _now: f64, tx: &mut Tx) -> bool {
    if !s.persists() {
        return false;
    }
    let Some(data) = crate::dirs::data() else { return false };
    let (cooldown_until, cooldown_changed) = {
        let slot = s.kernel.slots.get_mut(&USAGE_RESET);
        let changed = refresh_cooldown(slot);
        (slot.cooldown_until, changed)
    };
    if cooldown_until > wall_now_ms() {
        let wait = (cooldown_until - wall_now_ms()).clamp(250, 30_000) as u64;
        tx.wake_after(Duration::from_millis(wait));
    }
    if cooldown_changed {
        tx.wake_after(Duration::from_millis(200));
    }
    let result_changed = poll_markers(s, tx, &data);
    result_changed || cooldown_changed
}

fn poll_markers(s: &mut App, tx: &mut Tx, data: &Path) -> bool {
    let pending_path = data.join(PENDING_FILE);
    let result_path = data.join(RESULT_FILE);
    let continue_path = data.join(CONTINUE_FILE);

    if result_path.is_file() {
        if !crate::storage::is_ready() {
            tx.wake_after(Duration::from_millis(250));
            return false;
        }
        let result = read_marker(&result_path);
        let pending = read_marker(&pending_path);
        remove_marker(&result_path);
        remove_marker(&pending_path);
        let ok = result.as_ref().and_then(|v| v["ok"].as_bool()).unwrap_or(false);
        let message = result
            .as_ref()
            .and_then(|v| v["message"].as_str())
            .unwrap_or("")
            .trim()
            .to_owned();
        if ok {
            crate::free_limit::clear(s);
            let session = pending
                .as_ref()
                .and_then(|v| v["session"].as_str())
                .filter(|id| !id.is_empty())
                .map(str::to_owned);
            if let Some(session) = session {
                let armed = Continue {
                    session,
                    started_at: *s.now_ms,
                    ready_at: *s.now_ms,
                    attempts: 0,
                };
                write_marker(&continue_path, &json!({ "session": armed.session, "startedAt": armed.started_at }));
                {
                    let slot = s.kernel.slots.get_mut(&USAGE_RESET);
                    slot.continue_session = Some(armed);
                    slot.loaded = true;
                }
                crate::status_toast::succeed(s, "Usage reset", "Free usage is ready. Continuing in this chat...");
            } else {
                crate::status_toast::succeed(s, "Usage reset", "Free usage is ready on the new connection.");
            }
        } else {
            let detail = if message.is_empty() {
                "Free usage could not be restored. Open SkuyRouter for details, or check the reset console window.".to_owned()
            } else {
                message
            };
            crate::status_toast::fail(s, "Usage reset", detail);
        }
        tx.wake_after(Duration::from_millis(200));
        return true;
    }

    if pending_path.is_file() {
        let pending = read_marker(&pending_path);
        let started = pending.as_ref().and_then(|v| v["startedAt"].as_i64());
        let recent = started.is_some_and(|at| s.now_ms.saturating_sub(at) <= PENDING_STALE_MS);
        if recent {
            tx.wake_after(Duration::from_millis(1000));
            return false;
        }
        remove_marker(&pending_path);
        crate::status_toast::fail(s, "Usage reset", "The reset did not finish. Try again from the free usage panel.");
        return true;
    }

    let armed = {
        let slot = s.kernel.slots.get_mut(&USAGE_RESET);
        if !slot.loaded {
            slot.loaded = true;
            if continue_path.is_file() {
                let value = read_marker(&continue_path);
                let session = value
                    .as_ref()
                    .and_then(|v| v["session"].as_str())
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned);
                let started_at = value.as_ref().and_then(|v| v["startedAt"].as_i64());
                if let (Some(session), Some(started_at)) = (session, started_at) {
                    slot.continue_session = Some(Continue {
                        session,
                        started_at,
                        ready_at: started_at,
                        attempts: 0,
                    });
                } else {
                    remove_marker(&continue_path);
                }
            }
        }
        slot.continue_session.clone()
    };
    let Some(mut armed) = armed else {
        return false;
    };

    if *s.now_ms < armed.ready_at {
        let wait = (armed.ready_at - *s.now_ms).clamp(1, 30_000) as u64;
        tx.wake_after(Duration::from_millis(wait));
        return false;
    }

    if s.now_ms.saturating_sub(armed.started_at) > CONTINUE_TIMEOUT_MS || crate::free_limit::active(s) {
        disarm(s, &continue_path, None);
        return true;
    }
    if !continue_ready(s, &armed.session) {
        tx.wake_after(Duration::from_millis(250));
        return false;
    }

    *s.composer = rune::TextEdit::new("continue");
    s.submit_mode(crate::send::SubmitMode::Default, tx);
    if s.composer.text.is_empty() {
        disarm(s, &continue_path, None);
        return true;
    }
    // The composer still holds the prompt, so the submit was withheld. Clear our draft and try
    // again a few times, then stop rather than leaving the draft behind.
    *s.composer = rune::TextEdit::new("");
    armed.attempts += 1;
    if armed.attempts >= CONTINUE_ATTEMPTS {
        disarm(s, &continue_path, Some(("Usage reset", "Free usage is ready, but the chat could not continue automatically.")));
        return true;
    }
    s.kernel.slots.get_mut(&USAGE_RESET).continue_session = Some(armed);
    tx.wake_after(Duration::from_millis(400));
    false
}

/// Confirmation dialog view shown above the free-limit panel. Closing or Escape cancels without
/// touching the running app or its sessions.
pub(crate) fn view(s: &App, p: &Pal, cx: &Cx<App>) -> Vec<El> {
    if s.kernel.slots.get(&USAGE_RESET).confirm != Confirm::Asking {
        return vec![];
    }
    let k = &kit(p);
    let title = "Reset usage?";
    let keep = widget_button("Cancel", ButtonVariant::Ghost)
        .on_press(|s: &mut App, tx: &mut Tx| cancel(s, tx))
        .build(k)
        .key("usage-reset-cancel")
        .autofocus();
    let reset = widget_button("Reset usage", ButtonVariant::Danger)
        .on_press(|s: &mut App, tx: &mut Tx| {
            dispatch_confirm(s, ConfirmEvent::Confirmed, tx);
            tx.animated();
        })
        .build(k)
        .key("usage-reset-confirm");
    let card = dialog_card(p, DialogKind::Form)
        .key("usage-reset-card")
        .role("alertdialog")
        .label(title)
        .clip_soft(0.0)
        .modal_tx(true, |s: &mut App, tx: &mut Tx| cancel(s, tx))
        .child(
            col()
                .key("usage-reset-header")
                .w_full()
                .padding(16.0)
                .gap(4.0)
                .child(text(title).font(TITLE).color(p.text).wrap().w_full())
                .child(
                    text("SKUYCODE closes, recovers a working Cloudflare WARP exit, verifies free usage, then reopens and continues this chat.")
                        .font(BODY)
                        .color(p.muted)
                        .wrap()
                        .w_full(),
                )
                .child(
                    text("Active sessions are interrupted: open turns, running tools, and remote or Android connections disconnect while SKUYCODE restarts.")
                        .font(BODY)
                        .color(p.warning)
                        .wrap()
                        .w_full(),
                ),
        )
        .child(
            row()
                .key("usage-reset-footer")
                .w_full()
                .padding(16.0)
                .gap(8.0)
                .child(spacer())
                .child(keep)
                .child(danger_surface(p, reset)),
        );
    sized_modal("usage-reset-dialog", p, DialogSize::Normal, Fit::Content, dialog_window(cx, s.effective_zoom()), card)
}

/// Kernel feature registration for Reset usage: its button state plus the marker poll that
/// clears the hold, reports failures and auto-continues the reset session.
pub struct UsageResetFeature;

impl Feature<App> for UsageResetFeature {
    fn id(&self) -> &'static str {
        "feature.usage_reset"
    }

    fn register(&self, builder: &mut KernelBuilder<App>) {
        builder.register_slot(&USAGE_RESET);
        builder.register_overlay(
            opencode_kernel::OverlayRegistration::<App>::new(OVERLAY_ID)
                .with_render(crate::overlays::layer::ELEVATED_DIALOG, |s, cx| {
                    let p = &crate::palette::pal(s.dark(cx));
                    view(s, p, cx)
                })
                .with_dismiss(cancel),
        );
        builder
            .schedule(crate::tick::stage::INGEST_HYDRATE, "usage_reset.poll", poll)
            .after("free_limit.poll");
    }
}
