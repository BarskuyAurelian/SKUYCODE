use super::*;

pub(crate) struct RotateExit {
    pub(crate) ip: String,
    pub(crate) previous: String,
}

pub(crate) struct FreeExitError {
    pub(crate) failure: String,
    pub(crate) extra: String,
    pub(crate) attempted_registration: bool,
}

pub(crate) struct FreeExit {
    pub(crate) ip: String,
    pub(crate) rotated_from: Option<String>,
}

fn purge_free_identity_note(step: &dyn Fn(Msg)) {
    match purge_free_identity() {
        Ok(true) => step_text(step, "Saved free sign-in cleared (other providers kept)."),
        Ok(false) => {}
        Err(err) => step_text(step, format!("Note: could not clear the saved free sign-in ({err}).")),
    }
}

pub(crate) fn pause_rotation_after_failure(failure: &str) {
    let reason = if failure.contains("still rate-limited") {
        "fresh Cloudflare WARP registrations were still rate-limited for free usage"
    } else if failure.contains("could not be verified") {
        "free usage could not be verified after rotating Cloudflare WARP"
    } else if failure.contains("did not produce a new address") || failure.contains("new address could not be confirmed") {
        "Cloudflare WARP rotation did not confirm a usable new address"
    } else {
        "Cloudflare WARP rotation did not produce a verified free-usage exit"
    };
    rotation_guard::pause(reason, rotation_guard::now_ms());
}

/// Requests fresh Cloudflare WARP registrations (up to three) until one connects with a new
/// address that verifies free usage. Shared by manual Rotate IP, automatic recovery and enabling
/// routing when the current WARP exit is rate-limited.
fn rotate_warp_exit(
    cli: &Path,
    port: u16,
    probe: &Path,
    before: &str,
    step: &dyn Fn(Msg),
) -> Result<RotateExit, FreeExitError> {
    let route = Route::Proxy(port);
    let mut before = before.to_owned();
    let mut failure = "Rotation did not produce a new address.".to_owned();
    let mut extra = String::new();
    let mut attempted_registration = false;
    for attempt in 1..=3u32 {
        if attempt > 1 {
            let backoff = (4u64 << (attempt - 2)) + u64::from((attempt * 7) % 3);
            step_text(step, format!("Attempt {attempt} of 3 — waiting {backoff}s…"));
            sleep_ms(backoff * 1000);
        }
        step_text(step, format!("Attempt {attempt} of 3 — requesting a fresh registration…"));
        attempted_registration = true;
        if let Err(err) = fresh_registration(cli) {
            failure = err;
            extra.clear();
            step_text(step, "Cloudflare refused a new registration; rotation is paused.");
            break;
        }
        if let Err(err) = configure_proxy_retry(cli, port) {
            failure = format!("The new WARP registration was created, but proxy settings could not be applied: {err}");
            step_text(step, "Cloudflare WARP proxy settings could not be applied.");
            continue;
        }
        if let Err(err) = connect_warp(cli) {
            failure = format!("The new WARP registration was created, but WARP could not connect: {err}");
            step_text(step, "Cloudflare WARP could not connect with the new registration.");
            continue;
        }
        step_text(step, "Waiting for the new address…");
        let new_ip = match wait_new_address(route.clone(), &before, Duration::from_secs(30)) {
            Ok(trace) => trace.ip,
            Err(last_route) => {
                failure = format!("WARP connected, but a new address could not be confirmed: {last_route}");
                extra = WARP_TUNNEL_GUIDANCE.to_owned();
                step_text(step, "The address did not change.");
                continue;
            }
        };
        let was = if before.is_empty() { "unknown".to_owned() } else { before.clone() };
        step_text(step, format!("New address {new_ip} — checking free usage…"));
        match usage_probe::confirm_usage(probe, route.clone(), &new_ip, &mut |line| step_text(step, line)) {
            Usage::Works => return Ok(RotateExit { ip: new_ip, previous: was }),
            Usage::Limited => {
                before = new_ip;
                failure = "Every new address was still rate-limited for free usage.".to_owned();
                extra = usage_probe::QUOTA_GUIDANCE.to_owned();
                step_text(step, "Free usage is still limited on this address.");
            }
            Usage::Unverified => {
                before = new_ip;
                failure = "Free usage could not be verified on the new address with the bundled CLI.".to_owned();
                extra = WARP_TUNNEL_GUIDANCE.to_owned();
                step_text(step, "Free usage could not be verified on this address.");
            }
        }
    }
    Err(FreeExitError { failure, extra, attempted_registration })
}

/// Confirms the WARP exit can use free usage before routing is turned on. A rate-limited exit is
/// rotated to fresh WARP registrations until one verifies free usage; an unverified or exhausted
/// exit is returned as an error so routing stays off and the direct connection keeps working.
pub(crate) fn confirm_free_warp_exit(
    cli: &Path,
    port: u16,
    report: &Report,
    step: &dyn Fn(Msg),
) -> Result<FreeExit, FreeExitError> {
    let Some(probe) = usage_probe::probe_binary() else {
        return Err(FreeExitError {
            failure: "The bundled OpenCode CLI was not found, so free usage could not be verified on the Cloudflare WARP exit.".into(),
            extra: String::new(),
            attempted_registration: false,
        });
    };
    let route = Route::Proxy(port);
    let current = report.ip.trim().to_owned();
    let exit_id = if current.is_empty() { format!("warp:{port}") } else { current.clone() };
    step_text(step, "Checking free usage on the current WARP address…");
    match usage_probe::confirm_usage(&probe, route, &exit_id, &mut |line| step_text(step, line)) {
        Usage::Works => {
            purge_free_identity_note(step);
            rotation_guard::clear();
            Ok(FreeExit { ip: exit_id, rotated_from: None })
        }
        Usage::Limited => {
            step_text(step, "Free usage is limited on this WARP address — rotating to a fresh Cloudflare WARP registration…");
            let rotated = rotate_warp_exit(cli, port, &probe, &current, step)?;
            purge_free_identity_note(step);
            rotation_guard::clear();
            Ok(FreeExit { ip: rotated.ip, rotated_from: Some(rotated.previous) })
        }
        Usage::Unverified => Err(FreeExitError {
            failure: "Free usage could not be verified on this WARP exit with the bundled CLI; routing was not turned on.".into(),
            extra: WARP_TUNNEL_GUIDANCE.into(),
            attempted_registration: false,
        }),
    }
}

pub(crate) fn warp_rotate(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    let port = prefs.port;
    let Some(cli) = resolve_cli() else {
        return fail_outcome(
            "Cloudflare WARP is not installed. Use Install Cloudflare WARP first.",
            Some(collect_report(None, port)),
        );
    };
    if warp_managed(&cli) == Some(true) {
        return fail_outcome(
            "This WARP registration is managed by an organization, so SKUYCODE will not rotate it.",
            Some(collect_report(Some(&cli), port)),
        );
    }
    let now = rotation_guard::now_ms();
    if let Some(cd) = rotation_guard::active(now) {
        return fail_outcome(
            rotation_guard::wait_message(&cd, now),
            Some(collect_report(Some(&cli), port)),
        );
    }
    let Some(probe) = usage_probe::probe_binary() else {
        return fail_outcome(
            "The bundled OpenCode CLI was not found, so free usage could not be verified. Rotation was not attempted.",
            Some(collect_report(Some(&cli), port)),
        );
    };
    // WARP's trusted-network switches turn it off on Ethernet/Wi-Fi. Switch them off for the
    // rotation; while routing stays on SKUYCODE keeps them off and restores them when Routing is off.
    let trusted = unblock_trusted_warp(&cli);
    step_text(step, "Checking the current address…");
    if let Err(err) = ensure_proxy(&cli, port) {
        let trusted_changed = keep_or_restore_trusted(&cli, trusted, prefs.enabled);
        return Outcome {
            ok: false,
            summary: with_guidance(&err, WARP_TUNNEL_GUIDANCE),
            report: Some(collect_report(Some(&cli), port)),
            restart_engine: false,
            enable_routing: false,
            trusted_changed,
        };
    }
    let route = Route::Proxy(port);
    let current = probe_route(route.clone(), Instant::now() + WARP_VERIFY_BUDGET, WARP_VERIFY_EACH).ok();
    let before = match &current {
        Some(trace) if trace.is_warp() => trace.ip.clone(),
        _ => String::new(),
    };
    let current_exit = if before.is_empty() {
        format!("warp:{port}")
    } else {
        before.clone()
    };
    // Only run the expensive CLI usage matrix on a WARP exit that already passed the trace
    // health/latency check; a dead or slow exit goes straight to a fresh registration.
    let current_fast = current.as_ref().is_some_and(Trace::is_fast_warp);
    if current_fast {
        step_text(step, "Checking free usage on the current address…");
        if usage_probe::confirm_usage(&probe, route.clone(), &current_exit, &mut |line| step_text(step, line)) == Usage::Works {
            purge_free_identity_note(step);
            rotation_guard::clear();
            route_proxy_set_warp(port);
            // Recovery returns a winning WARP exit with `enable_routing = true`, so keep the
            // trusted-network switches off and report them for persistence.
            return Outcome {
                ok: true,
                summary: format!(
                    "Free usage already works on the current address{}. No rotation was needed.",
                    if before.is_empty() { String::new() } else { format!(" ({before})") }
                ),
                report: Some(collect_report_verdict(
                    Some(&cli),
                    port,
                    &Verdict { trace: current.clone().unwrap_or_default(), detail: String::new() },
                )),
                restart_engine: false,
                enable_routing: false,
                trusted_changed: trusted,
            };
        }
    } else {
        step_text(step, "The current WARP exit did not answer correctly and quickly; rotating to a fresh registration…");
    }
    // Fail closed at the fixed local proxy while WARP disconnects for the fresh registration.
    route_proxy_clear();
    match rotate_warp_exit(&cli, port, &probe, &before, step) {
        Ok(rotated) => {
            purge_free_identity_note(step);
            rotation_guard::clear();
            route_proxy_set_warp(port);
            Outcome {
                ok: true,
                summary: format!(
                    "New WARP address {} (was {}); free usage works on this address.",
                    rotated.ip, rotated.previous
                ),
                report: Some(collect_report(Some(&cli), port)),
                restart_engine: false,
                enable_routing: false,
                trusted_changed: trusted,
            }
        }
        Err(err) => {
            // A failed rotation may have left WARP disconnected or without a healthy tunnel. Restore
            // a working proxy so routing keeps going; the next automatic attempt can rotate again.
            step_text(step, "Rotation failed — restoring the WARP proxy…");
            let report = match restore_warp_route_checked(&cli, port) {
                Ok((restored, verdict)) => {
                    route_proxy_set_warp(restored);
                    collect_report_verdict(Some(&cli), restored, &verdict)
                }
                Err(restore_err) => {
                    route_proxy_clear();
                    collect_report_error(Some(&cli), port, &restore_err)
                }
            };
            let trusted_changed = keep_or_restore_trusted(&cli, trusted, prefs.enabled);
            let extra = if err.extra.is_empty() && !report.tunnel_ok {
                WARP_TUNNEL_GUIDANCE.to_owned()
            } else {
                err.extra
            };
            if err.attempted_registration {
                pause_rotation_after_failure(&err.failure);
            }
            Outcome {
                ok: false,
                summary: with_guidance(&err.failure, &extra),
                report: Some(report),
                restart_engine: false,
                enable_routing: false,
                trusted_changed,
            }
        }
    }
}

pub(crate) fn enable_failed(cli: &Path, port: u16, reason: &str, trusted: u8) -> Outcome {
    restore_trusted_warp(cli, trusted);
    let report = collect_report(Some(cli), port);
    Outcome {
        ok: false,
        summary: format!("Routing was not turned on. {}", with_guidance(reason, WARP_TUNNEL_GUIDANCE)),
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
    }
}

pub(crate) fn job_repair(prefs: Prefs, step: &dyn Fn(Msg)) -> Outcome {
    if prefs.backend != Backend::Warp {
        return fail_outcome(
            "Repair WARP is only for Cloudflare WARP. Proxy support is disabled; SkuyRouter uses Cloudflare WARP only.",
            Some(light_report(&prefs)),
        );
    }
    let port = prefs.port;
    let Some(cli) = resolve_cli() else {
        return fail_outcome(
            "Cloudflare WARP is not installed. Use Install Cloudflare WARP first.",
            Some(collect_report(None, port)),
        );
    };
    let trusted = unblock_trusted_warp(&cli);
    step_text(step, "Restarting the Cloudflare WARP service…");
    match repair_warp_route(&cli, port) {
        Ok((repaired_port, verdict)) => {
            let report = collect_report_verdict(Some(&cli), repaired_port, &verdict);
            if report.tunnel_ok {
                route_proxy_set_warp(repaired_port);
                let trusted_changed = keep_or_restore_trusted(&cli, trusted, prefs.enabled);
                return Outcome {
                    ok: true,
                    summary: format!(
                        "Cloudflare WARP repaired. The tunnel is healthy on 127.0.0.1:{repaired_port} ({}).",
                        report.ip
                    ),
                    report: Some(report),
                    restart_engine: false,
                    enable_routing: false,
                    trusted_changed,
                };
            }
            route_proxy_clear();
            restore_trusted_warp(&cli, trusted);
            let why = if report.detail.is_empty() {
                format!("the tunnel on 127.0.0.1:{repaired_port} is still not healthy")
            } else {
                sentence(&report.detail)
            };
            Outcome {
                ok: false,
                summary: format!(
                    "The Cloudflare WARP service restarted, but {why} {WARP_TUNNEL_GUIDANCE}"
                ),
                report: Some(report),
                restart_engine: false,
                enable_routing: false,
                trusted_changed: 0,
            }
        }
        Err(err) => {
            restore_trusted_warp(&cli, trusted);
            Outcome {
                ok: false,
                summary: with_guidance(&err, WARP_TUNNEL_GUIDANCE),
                report: Some(collect_report(Some(&cli), port)),
                restart_engine: false,
                enable_routing: false,
                trusted_changed: 0,
            }
        }
    }
}

pub(crate) fn job_enable(prefs: Prefs, step: &dyn Fn(Msg)) -> Outcome {
    if prefs.backend != Backend::Warp {
        return fail_outcome(
            "Proxy routing is disabled. SkuyRouter now uses Cloudflare WARP only; turn routing on to connect through WARP.",
            Some(light_report(&prefs)),
        );
    }
    warp_enable(&prefs, step)
}

/// Turns routing on through Cloudflare WARP only after confirming free usage works on the WARP
/// exit. A rate-limited exit is rotated to fresh WARP registrations; if no working exit is
/// verified, routing stays off so the engine keeps its working direct connection.
pub(crate) fn warp_enable(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    let port = prefs.port;
    let Some(cli) = resolve_cli() else {
        return Outcome {
            ok: false,
            summary: "Cloudflare WARP is not installed. Install Cloudflare WARP first; routing was not turned on.".into(),
            report: Some(collect_report(None, port)),
            restart_engine: false,
            enable_routing: false,
            trusted_changed: 0,
        };
    };
    // A home router on Ethernet is often a WARP "trusted network" where WARP switches itself off;
    // switch that off while routing is on so the connection attempt is not undone by WARP.
    let trusted = unblock_trusted_warp(&cli);
    step_text(step, "Preparing the Cloudflare WARP local proxy…");
    if let Err(err) = ensure_proxy(&cli, port) {
        return enable_failed(&cli, port, &err, trusted);
    }
    step_text(step, "Checking the route through Cloudflare WARP…");
    let (verdict, reconnected) = verify_warp_route(&cli, port);
    if reconnected {
        step_text(step, "The route did not answer yet; WARP was reconnected once and checked again.");
    }
    if verdict.route_ok() {
        let report = collect_report_verdict(Some(&cli), port, &verdict);
        if report.tunnel_ok {
            match confirm_free_warp_exit(&cli, port, &report, step) {
                Ok(free) => {
                    route_proxy_set_warp(port);
                    if let Some(was) = &free.rotated_from {
                        let report = collect_report(Some(&cli), port);
                        return Outcome {
                            ok: true,
                            summary: format!(
                                "Routing on. Cloudflare WARP rotated to {} (was {was}); free usage works on this address.",
                                free.ip
                            ),
                            report: Some(report),
                            restart_engine: !prefs.enabled,
                            enable_routing: true,
                            trusted_changed: trusted,
                        };
                    }
                    return Outcome {
                        ok: true,
                        summary: format!(
                            "Routing on. Cloudflare WARP proxy is connected on 127.0.0.1:{} ({}); free usage works on this address.",
                            report.port, free.ip
                        ),
                        report: Some(report),
                        restart_engine: !prefs.enabled,
                        enable_routing: true,
                        trusted_changed: trusted,
                    };
                }
                Err(err) => {
                    if err.attempted_registration {
                        pause_rotation_after_failure(&err.failure);
                    }
                    restore_trusted_warp(&cli, trusted);
                    let report = match restore_warp_route_checked(&cli, port) {
                        Ok((restored, verdict)) => {
                            route_proxy_set_warp(restored);
                            collect_report_verdict(Some(&cli), restored, &verdict)
                        }
                        Err(restore_err) => {
                            route_proxy_clear();
                            collect_report_error(Some(&cli), port, &restore_err)
                        }
                    };
                    let extra = if err.extra.is_empty() && !report.tunnel_ok {
                        WARP_TUNNEL_GUIDANCE.to_owned()
                    } else {
                        err.extra
                    };
                    return Outcome {
                        ok: false,
                        summary: format!(
                            "Routing was not turned on, so the engine keeps its direct connection. {}",
                            with_guidance(&err.failure, &extra)
                        ),
                        report: Some(report),
                        restart_engine: false,
                        enable_routing: false,
                        trusted_changed: 0,
                    };
                }
            }
        }
    }
    restore_trusted_warp(&cli, trusted);
    // verify_warp_route already checked the route (with one bounded reconnect when unhealthy);
    // reuse its verdict instead of probing the confirmed bad/slow route again.
    let report = collect_report_verdict(Some(&cli), port, &verdict);
    let head = if report.connected {
        format!(
            "Routing was not turned on. Cloudflare WARP connected, but traffic did not pass through 127.0.0.1:{port}."
        )
    } else {
        format!(
            "Routing was not turned on. Cloudflare WARP lost its connection before traffic passed through 127.0.0.1:{port}."
        )
    };
    let head = if verdict.detail.is_empty() {
        head
    } else {
        format!("{head} {}", sentence(&verdict.detail))
    };
    Outcome {
        ok: false,
        summary: format!("{head} {WARP_TUNNEL_GUIDANCE}"),
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
    }
}

