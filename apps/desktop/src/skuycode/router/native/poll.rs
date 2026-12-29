use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use rune::Tx;

use super::*;
use crate::{App, rotation_guard};

fn status_failure_reason(outcome: &Outcome) -> String {
    let Some(report) = &outcome.report else { return outcome.summary.clone() };
    if report.backend == "warp" && report.cli.is_some() {
        let detail = if !report.detail.trim().is_empty() {
            report.detail.trim()
        } else {
            report.tunnel.trim()
        };
        if !detail.is_empty() {
            return format!(
                "The Cloudflare WARP route is not ready: {detail} Press Repair WARP or Reconnect to try again."
            );
        }
    }
    outcome.summary.clone()
}

pub(super) fn poll(s: &mut App, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if !s.kernel.slots.get(&STATE).loaded {
        let prefs = load_prefs();
        let now = now_ms(s);
        let state = s.kernel.slots.get_mut(&STATE);
        state.tab = Some(prefs.backend);
        state.mode = if let Some(reason) = prefs.needs_attention.clone() {
            RouterMode::NeedsAttention { reason }
        } else if prefs.enabled {
            RouterMode::Checking
        } else {
            RouterMode::Off
        };
        let enabled = prefs.enabled;
        state.prefs = prefs;
        state.loaded = true;
        state.last_watch_ms = now - WATCH_MS;
        state.proxy_alive = None;
        state.cooldown = None;
        state.last_cooldown_check_ms = 0;
        changed = true;
        if enabled {
            spawn_job(s, Job::Status);
        }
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
                let job = {
                    let state = s.kernel.slots.get(&STATE);
                    match &state.phase {
                        Phase::Busy { job, .. } => job.clone(),
                        Phase::Idle => Job::Status,
                    }
                };
                let was_rotate = matches!(job, Job::Rotate { .. });
                let auto_rotate = matches!(job, Job::Rotate { auto: true, .. });
                let manual_rotate = matches!(job, Job::Rotate { manual: true, .. });
                let deactivate = is_deactivate(&job);
                let hold_before = crate::free_limit::hold_reset(s);
                let auto_hold = hold_before.is_some();
                let held_session = crate::free_limit::hold_session(s);
                let mut save = false;
                let mut deactivate_restore: Option<u8> = None;
                let (auto_continue, restart, fail_mark) = {
                    let state = s.kernel.slots.get_mut(&STATE);
                    state.phase = Phase::Idle;
                    state.watch_rx = None;
                    if outcome.ok && outcome.enable_routing {
                        state.prefs.enabled = true;
                        state.prefs.backend = Backend::Warp;
                        state.tab = Some(Backend::Warp);
                        state.prefs.needs_attention = None;
                    }
                    if outcome.trusted_changed != 0 {
                        state.prefs.trusted_restore |= outcome.trusted_changed;
                    }
                    save = save
                        || (outcome.ok && outcome.enable_routing)
                        || outcome.trusted_changed != 0
                        || (deactivate && outcome.ok);
                    let alive = report_alive(outcome.ok, outcome.enable_routing, outcome.report.as_ref());
                    state.proxy_alive = if !state.prefs.enabled {
                        None
                    } else {
                        alive.or(if deactivate { None } else { state.proxy_alive })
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
                            state.last_hold = None;
                            state.counted_hold = None;
                        } else {
                            state.auto_failures = state.auto_failures.saturating_add(1);
                        }
                    }
                    // Persistent per-hold budget: automatic attempts stay Recovering (with
                    // backoff) until the budget is spent; only then, or when Auto-recover is off,
                    // does the first pass mark the panel Exhausted. A manual Retry reports its
                    // failure immediately.
                    let fail_mark = if was_rotate {
                        let now = *s.now_ms;
                        if outcome.ok {
                            state.auto_budget = auto_budget::complete_ok(now);
                            None
                        } else if manual_rotate {
                            Some(outcome.summary.clone())
                        } else if auto_rotate {
                            let budget = auto_budget::complete_fail(hold_before, now, &outcome.summary);
                            let exhausted = budget.failures >= auto_budget::AUTO_MAX_FAILURES
                                || !state.prefs.auto;
                            let detail = if budget.last_error.is_empty() {
                                outcome.summary.clone()
                            } else {
                                budget.last_error.clone()
                            };
                            state.auto_budget = budget;
                            exhausted.then_some(detail)
                        } else {
                            Some(outcome.summary.clone())
                        }
                    } else {
                        None
                    };
                    push_line(state, outcome.summary.clone());
                    let now = *s.now_ms;
                    let verified_backend = state.prefs.backend;
                    let enabled_now = state.prefs.enabled;
                    let alive_now = state.proxy_alive == Some(true);
                    match &job {
                        Job::Deactivate { .. } => {
                            if outcome.ok {
                                state.prefs.needs_attention = None;
                                state.prefs.enabled = false;
                                step_mode(state, ModeEvent::Off);
                            }
                        }
                        Job::Status => {
                            if enabled_now {
                                if alive_now {
                                    save |= set_attention(state, None);
                                    step_mode(state, ModeEvent::Verified { backend: verified_backend, at: now });
                                } else {
                                    let reason = status_failure_reason(&outcome);
                                    save |= set_attention(state, Some(reason.clone()));
                                    step_mode(state, ModeEvent::Failed { reason });
                                }
                            } else if let Some(reason) = state.prefs.needs_attention.clone() {
                                step_mode(state, ModeEvent::Failed { reason });
                            } else {
                                step_mode(state, ModeEvent::Off);
                            }
                        }
                        Job::Enable | Job::Install | Job::Repair => {
                            if outcome.ok && enabled_now {
                                save |= set_attention(state, None);
                                step_mode(state, ModeEvent::Verified { backend: verified_backend, at: now });
                            } else if outcome.ok {
                                step_mode(state, ModeEvent::Off);
                            } else if matches!(&job, Job::Enable | Job::Install) && enabled_now {
                                // The route could not be verified for free usage: turn routing off
                                // so the engine goes direct instead of staying on a limited or
                                // shared exit. Deactivate also restores WARP trusted-network toggles.
                                save = true;
                                state.prefs.enabled = false;
                                state.prefs.needs_attention = None;
                                state.proxy_alive = None;
                                deactivate_restore = Some(state.prefs.trusted_restore);
                                state.prefs.trusted_restore = 0;
                                step_mode(state, ModeEvent::Off);
                            } else if enabled_now && alive_now {
                                // A failed pool refresh/verify leaves the already verified active
                                // route alone when the report confirms it still passes a trace.
                                save |= set_attention(state, None);
                                step_mode(state, ModeEvent::Verified { backend: verified_backend, at: now });
                            } else {
                                if enabled_now {
                                    save |= set_attention(state, Some(outcome.summary.clone()));
                                }
                                step_mode(state, ModeEvent::Failed { reason: outcome.summary.clone() });
                            }
                        }
                        Job::Rotate { .. } => {
                            if outcome.ok && enabled_now {
                                save |= set_attention(state, None);
                                step_mode(state, ModeEvent::Verified { backend: verified_backend, at: now });
                            } else if !outcome.ok && enabled_now {
                                // The current exit was rate-limited or unverified and no fresh WARP
                                // exit won: turn routing off so the engine goes direct instead of
                                // staying on a limited/shared exit. Automatic recovery retries from
                                // routing off and turns it on again only after a verified exit.
                                save = true;
                                state.prefs.enabled = false;
                                state.prefs.needs_attention = None;
                                state.proxy_alive = None;
                                deactivate_restore = Some(state.prefs.trusted_restore);
                                state.prefs.trusted_restore = 0;
                                step_mode(state, ModeEvent::Off);
                            } else {
                                step_mode(state, ModeEvent::Off);
                            }
                        }
                    }
                    // Keep the stable local proxy's upstream generation in sync with the verified
                    // route. An enabled but unverified route fails closed inside the proxy.
                    if !state.prefs.enabled {
                        route_proxy_clear();
                    } else if state.proxy_alive == Some(true) {
                        route_proxy_set_warp(state.prefs.port);
                    } else if state.proxy_alive == Some(false) {
                        route_proxy_clear();
                    }
                    let auto_continue = if outcome.ok && was_rotate && auto_rotate {
                        (auto_hold, held_session)
                    } else {
                        (false, None)
                    };
                    let restart = outcome.restart_engine && (deactivate || state.prefs.enabled);
                    (auto_continue, restart, fail_mark)
                };
                if save {
                    save_prefs(&s.kernel.slots.get(&STATE).prefs);
                }
                changed = true;
                if outcome.ok {
                    toast_ok(s, "SkuyRouter", &outcome.summary);
                    if was_rotate {
                        clear_free_limit(s);
                    }
                } else {
                    if let Some(detail) = &fail_mark {
                        crate::free_limit::recovery_failed(s, detail);
                    }
                    if manual_rotate || !was_rotate || fail_mark.is_some() {
                        toast_fail(s, "SkuyRouter", &outcome.summary);
                    }
                }
                if restart {
                    let message = if deactivate {
                        "Routing off. Restarting the local engine to go direct."
                    } else {
                        "Restarting the local engine so new requests use the new route."
                    };
                    if crate::keep_awake::has_active_work(s) {
                        let state = s.kernel.slots.get_mut(&STATE);
                        state.pending_restart = PendingRestart::Deferred { message: message.to_owned() };
                        push_line(
                            state,
                            "Engine restart deferred while sessions or streams are active.".into(),
                        );
                        changed = true;
                    } else if restart_engine_now() {
                        toast_say(s, "SkuyRouter", message);
                    } else {
                        toast_say(s, "SkuyRouter", "Restart SKUYCODE to apply the new route to the local engine.");
                    }
                }
                if let (true, Some(session)) = auto_continue {
                    crate::usage::reset::arm_continue(s, &session, 5000);
                }
                if let Some(restore) = deactivate_restore {
                    spawn_job(s, Job::Deactivate { restore_trusted: restore });
                }
                break;
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                let state = s.kernel.slots.get_mut(&STATE);
                state.phase = Phase::Idle;
                state.watch_rx = None;
                push_line(state, "The SkuyRouter worker stopped unexpectedly.".into());
                step_mode(state, ModeEvent::Failed {
                    reason: "The SkuyRouter worker stopped unexpectedly. Press Reconnect to try again.".into(),
                });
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
    // Background route watchdog: every 8 s while routing is on, a worker thread verifies the
    // enabled Cloudflare WARP route still passes a real trace. A dead route moves SkuyRouter to
    // Needs attention (the engine env fails closed through the dead loopback sentinel).
    if let Some(alive) = {
        let state = s.kernel.slots.get(&STATE);
        state.watch_rx.as_ref().and_then(|rx| rx.try_recv().ok())
    } {
        let now = now_ms(s);
        let state = s.kernel.slots.get_mut(&STATE);
        state.watch_rx = None;
        if state.proxy_alive != Some(alive) {
            state.proxy_alive = Some(alive);
            changed = true;
        }
        if state.prefs.enabled {
            let backend = state.prefs.backend;
            if alive {
                route_proxy_set_warp(state.prefs.port);
                if !state.mode.is_on() {
                    step_mode(state, ModeEvent::Verified { backend, at: now });
                    changed = true;
                }
                if state.prefs.needs_attention.take().is_some() {
                    save_prefs(&state.prefs);
                }
            } else {
                route_proxy_clear();
                let reason = format!(
                    "The {} route is not reachable (it did not pass a real trace). SkuyRouter is failing closed so the engine does not go direct. Check the route or press Reconnect.",
                    backend.label()
                );
                if set_attention(state, Some(reason.clone())) {
                    save_prefs(&state.prefs);
                }
                if step_mode(state, ModeEvent::Failed { reason }) {
                    changed = true;
                }
            }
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
            .name("skuycode-router-watch".into())
            .spawn(move || {
                let alive = crate::skuycode::router::worker::router_alive(&prefs);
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
    // Single automatic free-usage recovery orchestrator: unexpired hold + Auto-recover on
    // (routing may be Off; a verified winner turns routing on automatically). Attempts are
    // budgeted per hold in `router-auto.json`; while budget and backoff remain the guard stays
    // Recovering, and only an exhausted budget stops the panel in Exhausted.
    let hold = crate::free_limit::hold_reset(s);
    let wants_recovery = crate::free_limit::wants_recovery(s);
    let now = now_ms(s);
    let mut exhausted_detail: Option<String> = None;
    {
        let state = s.kernel.slots.get_mut(&STATE);
        let key = auto_budget::hold_key(hold);
        if state.auto_budget.hold != key {
            state.auto_budget = if hold.is_some() {
                auto_budget::for_hold(hold)
            } else {
                auto_budget::AutoBudget::default()
            };
            changed = true;
        }
        if hold.is_some() && state.last_hold != hold && state.counted_hold != hold {
            state.counted_hold = hold;
            if state.last_ok && now.saturating_sub(state.last_auto_ms) < AUTO_STABLE_MS {
                state.auto_failures = state.auto_failures.saturating_add(1);
            }
        }
        if hold.is_none()
            && state.auto_failures > 0
            && now.saturating_sub(state.last_auto_ms) >= AUTO_STABLE_MS
        {
            state.auto_failures = 0;
        }
        if hold.is_some()
            && wants_recovery
            && state.prefs.auto
            && state.auto_budget.failures >= auto_budget::AUTO_MAX_FAILURES
            && matches!(state.phase, Phase::Idle)
        {
            exhausted_detail = Some(if state.auto_budget.last_error.is_empty() {
                "Automatic recovery used its attempt budget for this free-usage hold.".to_owned()
            } else {
                state.auto_budget.last_error.clone()
            });
        }
    }
    if let Some(detail) = exhausted_detail
        && crate::free_limit::recovery_failed(s, &detail)
    {
        changed = true;
    }
    let cooldown_active = s.kernel.slots.get(&STATE).cooldown.is_some();
    // Automatic recovery rotates the route and may restart the engine to inject routing into a
    // direct engine. Never do that while a live session, stream, or browser RPC is running:
    // defer until the work settles instead of disconnecting it.
    let active_work = crate::keep_awake::has_active_work(s);
    let due = {
        let state = s.kernel.slots.get(&STATE);
        let elapsed = now.saturating_sub(state.last_auto_ms);
        let gap = if state.last_hold != hold {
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
        let budget = &state.auto_budget;
        let budget_ok = budget.failures < auto_budget::AUTO_MAX_FAILURES
            && (budget.failures == 0
                || now.saturating_sub(budget.last_attempt_at) >= auto_retry_ms(budget.failures));
        state.loaded
            && state.prefs.auto
            && matches!(state.phase, Phase::Idle)
            && wants_recovery
            && !cooldown_active
            && !active_work
            && elapsed >= gap
            && budget_ok
    };
    if due && spawn_job(s, Job::Rotate { auto: true, manual: false }) {
        let budget = auto_budget::begin_attempt(hold, now);
        s.kernel.slots.get_mut(&STATE).auto_budget = budget;
        changed = true;
    }
    // Keep polling while automatic recovery waits out its backoff so the retry is not left
    // waiting for unrelated input.
    let wake_ms = {
        let state = s.kernel.slots.get(&STATE);
        if state.loaded && state.prefs.auto && wants_recovery && matches!(state.phase, Phase::Idle) {
            let budget = &state.auto_budget;
            let until_budget = if budget.failures > 0 {
                budget
                    .last_attempt_at
                    .saturating_add(auto_retry_ms(budget.failures))
                    .saturating_sub(now)
            } else {
                0
            };
            Some(if until_budget > 0 {
                until_budget.clamp(250, 30_000)
            } else {
                1_000
            })
        } else {
            None
        }
    };
    if let Some(wait) = wake_ms {
        tx.wake_after(Duration::from_millis(wait as u64));
    }
    let pending_restart = {
        let state = s.kernel.slots.get(&STATE);
        match &state.pending_restart {
            PendingRestart::None => None,
            PendingRestart::Deferred { message } => {
                Some((message.clone(), matches!(state.phase, Phase::Idle)))
            }
        }
    };
    if let Some((message, idle)) = pending_restart {
        if idle && !crate::keep_awake::has_active_work(s) {
            s.kernel.slots.get_mut(&STATE).pending_restart = PendingRestart::None;
            if restart_engine_now() {
                toast_say(s, "SkuyRouter", &message);
            } else {
                toast_say(s, "SkuyRouter", "Restart SKUYCODE to apply the new route to the local engine.");
            }
            changed = true;
        } else {
            tx.wake_after(Duration::from_millis(500));
        }
    }
    changed
}

