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
    } else if report.backend == "proxy" && !report.detail.trim().is_empty() {
        return format!(
            "The Proxy route is not ready: {}. Press Rotate exit or Reconnect to try again.",
            report.detail.trim().trim_end_matches('.')
        );
    }
    outcome.summary.clone()
}

pub(super) fn poll(s: &mut App, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if !s.kernel.slots.get(&STATE).loaded {
        let prefs = load_prefs();
        let now = now_ms(s);
        let state = s.kernel.slots.get_mut(&STATE);
        state.manual_edit = init_manual_edit(&prefs);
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
        state.last_pool_refresh_ms = now - AUTO_POOL_REFRESH_GAP_MS;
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
            Ok(Msg::Pool(report)) => {
                let state = s.kernel.slots.get_mut(&STATE);
                let report = *report;
                state.pool = Some(report.clone());
                state.fresh_pool = Some(report);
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
                let auto_rotate = matches!(job, Job::Rotate { auto: true });
                let deactivate = is_deactivate(&job);
                let auto_hold = crate::free_limit::hold_reset(s).is_some();
                let held_session = crate::free_limit::hold_session(s);
                let mut save = false;
                let (auto_continue, restart) = {
                    let state = s.kernel.slots.get_mut(&STATE);
                    state.phase = Phase::Idle;
                    state.watch_rx = None;
                    let backend_report = outcome.report.as_ref().map(|r| r.backend.clone());
                    if outcome.ok && outcome.enable_routing {
                        state.prefs.enabled = true;
                        if backend_report.as_deref() == Some("proxy") {
                            state.prefs.backend = Backend::Proxy;
                            state.tab = Some(Backend::Proxy);
                        } else if backend_report.as_deref() == Some("warp") {
                            state.prefs.backend = Backend::Warp;
                            state.tab = Some(Backend::Warp);
                        }
                        state.prefs.needs_attention = None;
                    }
                    if outcome.trusted_changed != 0 {
                        state.prefs.trusted_restore |= outcome.trusted_changed;
                    }
                    // Apply Proxy Pool results only when this job published a fresh report. A
                    // WARP-only recovery keeps displaying the previous pool without re-applying it.
                    if let Some(pool) = state.fresh_pool.take() {
                        if let Some(manual) = &pool.manual {
                            state.prefs.pool_manual = manual.clone();
                            state.manual_edit = TextEdit::new(manual.join("\n").as_str());
                            save = true;
                        }
                        if pool.auto_mode && !pool.working.is_empty() {
                            state.prefs.pool_cache = pool.working.iter().take(15).map(|w| w.bare.clone()).collect();
                            save = true;
                        }
                        if outcome.ok && outcome.enable_routing {
                            if let Some(selected) = &pool.selected {
                                state.prefs.proxy = selected.clone();
                                state.prefs.backend = Backend::Proxy;
                                state.prefs.enabled = true;
                                state.prefs.needs_attention = None;
                                state.tab = Some(Backend::Proxy);
                            }
                        }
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
                        Job::Enable | Job::PoolVerify { .. } | Job::PoolFetch | Job::Install | Job::Repair => {
                            if outcome.ok && enabled_now {
                                save |= set_attention(state, None);
                                step_mode(state, ModeEvent::Verified { backend: verified_backend, at: now });
                            } else if outcome.ok {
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
                            } else if enabled_now && alive_now {
                                save |= set_attention(state, None);
                                step_mode(state, ModeEvent::Verified { backend: verified_backend, at: now });
                            } else if !outcome.ok {
                                if enabled_now {
                                    save |= set_attention(state, Some(outcome.summary.clone()));
                                }
                                step_mode(state, ModeEvent::Failed { reason: outcome.summary.clone() });
                            } else {
                                step_mode(state, ModeEvent::Off);
                            }
                        }
                    }
                    let auto_continue = if outcome.ok && was_rotate && auto_rotate {
                        (auto_hold, held_session)
                    } else {
                        (false, None)
                    };
                    let restart = outcome.restart_engine && (deactivate || state.prefs.enabled);
                    (auto_continue, restart)
                };
                if save {
                    save_prefs(&s.kernel.slots.get(&STATE).prefs);
                }
                changed = true;
                if outcome.ok {
                    crate::status_toast::succeed(s, "SkuyRouter", &outcome.summary);
                    if was_rotate {
                        clear_free_limit(s);
                    }
                } else {
                    if was_rotate {
                        crate::free_limit::recovery_failed(s, &outcome.summary);
                    }
                    crate::status_toast::fail(s, "SkuyRouter", &outcome.summary);
                }
                if restart {
                    if restart_engine(s) {
                        crate::status_toast::say(
                            s,
                            "SkuyRouter",
                            if deactivate {
                                "Routing off. Restarting the local engine to go direct."
                            } else {
                                "Restarting the local engine so new requests use the new route."
                            },
                        );
                    } else {
                        crate::status_toast::say(
                            s,
                            "SkuyRouter",
                            "Restart SKUYCODE to apply the new route to the local engine.",
                        );
                    }
                }
                if let (true, Some(session)) = auto_continue {
                    crate::usage::reset::arm_continue(s, &session, 5000);
                }
                break;
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                let state = s.kernel.slots.get_mut(&STATE);
                state.phase = Phase::Idle;
                state.watch_rx = None;
                state.fresh_pool = None;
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
    // enabled route still passes a real trace. A dead route moves SkuyRouter to Needs attention
    // (the engine env fails closed through the dead loopback sentinel) and Auto Proxy Pool
    // refreshes itself when applicable.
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
                if !state.mode.is_on() {
                    step_mode(state, ModeEvent::Verified { backend, at: now });
                    changed = true;
                }
                if state.prefs.needs_attention.take().is_some() {
                    save_prefs(&state.prefs);
                }
            } else {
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
    // Auto Proxy Pool refresh when an enabled Auto-pool Proxy route is dead or the verified pool
    // dropped below the minimum; Manual mode is never overwritten by public lists.
    let pool_refresh_due = {
        let state = s.kernel.slots.get(&STATE);
        let working = state.pool.as_ref().map(|p| p.working.len());
        let low = working.is_some_and(|n| n < crate::skuycode::router::worker::POOL_MIN);
        state.loaded
            && state.prefs.enabled
            && state.prefs.backend == Backend::Proxy
            && state.prefs.pool_auto
            && matches!(state.phase, Phase::Idle)
            && (state.proxy_alive == Some(false) || low)
            && now_ms(s).saturating_sub(state.last_pool_refresh_ms) >= AUTO_POOL_REFRESH_GAP_MS
    };
    if pool_refresh_due {
        let refreshed_at = now_ms(s);
        s.kernel.slots.get_mut(&STATE).last_pool_refresh_ms = refreshed_at;
        if spawn_job(s, Job::PoolFetch) {
            changed = true;
        }
    }
    // Automatic free-usage recovery: unexpired hold, routing and auto-recovery on (WARP or
    // Proxy through the combined exit pool).
    let hold = crate::free_limit::hold_reset(s);
    let wants_recovery = crate::free_limit::wants_recovery(s);
    let now = now_ms(s);
    {
        let state = s.kernel.slots.get_mut(&STATE);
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
    }
    let cooldown_active = s.kernel.slots.get(&STATE).cooldown.is_some();
    let proxy_configured = {
        let state = s.kernel.slots.get(&STATE);
        proxy_pool_configured(&state.prefs)
    };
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
        state.loaded
            && state.prefs.enabled
            && state.prefs.auto
            && matches!(state.phase, Phase::Idle)
            && wants_recovery
            && (!cooldown_active || proxy_configured)
            && elapsed >= gap
    };
    if due && spawn_job(s, Job::Rotate { auto: true }) {
        changed = true;
    }
    changed
}

