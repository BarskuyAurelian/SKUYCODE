use super::*;

pub(crate) fn proxy_enable(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    let spec = match ProxySpec::parse(&prefs.proxy) {
        Ok(spec) => spec,
        Err(err) => {
            return fail_outcome(
                format!("Routing was not turned on. {}", sentence(&err)),
                Some(proxy_report(prefs)),
            );
        }
    };
    let route = if spec.is_socks() {
        step_text(step, format!("Starting the local bridge to {}…", spec.redacted()));
        match super::ensure_socks_proxy_bridge(&spec) {
            Ok(port) => Route::Proxy(port),
            Err(err) => {
                return fail_outcome(
                    format!("Routing was not turned on. {}", sentence(&err)),
                    Some(proxy_report(prefs)),
                );
            }
        }
    } else {
        Route::Url(spec.url())
    };
    step_text(step, format!("Checking the route through {}…", spec.redacted()));
    let verdict = verify_route_any(route, Duration::from_secs(22), PROBE_TIMEOUT);
    let mut report = Report {
        backend: "proxy".into(),
        mode: format!("Proxy · {}", spec.redacted()),
        ..Report::default()
    };
    report.ip = verdict.trace.ip.clone();
    report.warp = verdict.trace.warp.clone();
    if verdict.complete_ok() {
        report.connected = true;
        return Outcome {
            ok: true,
            summary: format!("Routing on. Traffic is going through {} ({}).", spec.redacted(), verdict.trace.ip),
            report: Some(report),
            restart_engine: true,
            enable_routing: true,
            trusted_changed: 0,
            wireguard: None,
        };
    }
    report.detail = if verdict.detail.is_empty() {
        "The proxy did not return a complete Cloudflare trace.".into()
    } else {
        verdict.detail.clone()
    };
    fail_outcome(
        format!("Routing was not turned on. Traffic did not pass through the proxy. {}", sentence(&report.detail)),
        Some(report),
    )
}

pub(crate) fn tor_enable(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    let port = prefs.tor_port;
    if !super::address_listening("127.0.0.1", port) {
        return fail_outcome(
            format!(
                "Routing was not turned on. Tor is not listening on 127.0.0.1:{port}. Start Tor (or Tor Browser) and make sure its SOCKS port is {port}."
            ),
            Some(tor_report_light(prefs)),
        );
    }
    step_text(step, format!("Starting the local bridge to Tor on 127.0.0.1:{port}…"));
    let bridge_port = match super::ensure_tor_bridge(port) {
        Ok(port) => port,
        Err(err) => {
            return fail_outcome(
                format!("Routing was not turned on. {}", sentence(&err)),
                Some(tor_report_light(prefs)),
            );
        }
    };
    step_text(step, "Checking the route through Tor…");
    let verdict = verify_route_any(Route::Proxy(bridge_port), Duration::from_secs(24), PROBE_TIMEOUT);
    let mut report = tor_report_light(prefs);
    report.ip = verdict.trace.ip.clone();
    report.warp = verdict.trace.warp.clone();
    if verdict.complete_ok() {
        report.connected = true;
        return Outcome {
            ok: true,
            summary: format!("Routing on. Traffic is going through Tor ({}).", verdict.trace.ip),
            report: Some(report),
            restart_engine: true,
            enable_routing: true,
            trusted_changed: 0,
            wireguard: None,
        };
    }
    report.detail = if verdict.detail.is_empty() {
        "Tor did not return a complete Cloudflare trace.".into()
    } else {
        verdict.detail.clone()
    };
    fail_outcome(
        format!("Routing was not turned on. Traffic did not pass through Tor. {}", sentence(&report.detail)),
        Some(report),
    )
}

pub(crate) fn tor_control_port(socks_port: u16) -> u16 {
    match socks_port {
        9050 => 9051,
        9150 => 9151,
        other => other.saturating_add(1),
    }
}

pub(crate) fn tor_rotate(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    let now = rotation_guard::now_ms();
    if let Some(cd) = rotation_guard::active(now) {
        return fail_outcome(rotation_guard::wait_message(&cd, now), Some(tor_report_light(prefs)));
    }
    if !super::address_listening("127.0.0.1", prefs.tor_port) {
        return fail_outcome(
            format!("Tor is not listening on 127.0.0.1:{}. Start Tor first.", prefs.tor_port),
            Some(tor_report_light(prefs)),
        );
    }
    let bridge_port = match super::ensure_tor_bridge(prefs.tor_port) {
        Ok(port) => port,
        Err(err) => return fail_outcome(err, Some(tor_report_light(prefs))),
    };
    let control_port = tor_control_port(prefs.tor_port);
    if !super::address_listening("127.0.0.1", control_port) {
        return fail_outcome(
            format!(
                "Tor's control port 127.0.0.1:{control_port} is not open, so the exit address cannot be rotated. Enable ControlPort {control_port} in torrc (with cookie authentication or a control password in egress.json) and try again."
            ),
            Some(tor_report_light(prefs)),
        );
    }
    let Some(probe) = usage_probe::probe_binary() else {
        return fail_outcome(
            "The bundled OpenCode CLI was not found, so free usage could not be verified. Rotation was not attempted.",
            Some(tor_report_light(prefs)),
        );
    };
    let route = Route::Proxy(bridge_port);
    step_text(step, "Checking the current Tor exit address and free usage…");
    let mut before = match probe_route(route.clone(), Instant::now() + Duration::from_secs(10), Duration::from_secs(4)) {
        Ok(trace) if trace.is_complete() => trace.ip,
        _ => String::new(),
    };
    if usage_probe::confirm_usage(&probe, route.clone(), &mut |line| step_text(step, line)) == Usage::Works {
        let _ = purge_free_identity();
        let mut report = tor_report_light(prefs);
        report.connected = true;
        report.ip = before.clone();
        return Outcome {
            ok: true,
            summary: format!(
                "Free usage already works on the current Tor exit address{}. No rotation was needed.",
                if before.is_empty() { String::new() } else { format!(" ({before})") }
            ),
            report: Some(report),
            restart_engine: false,
            enable_routing: false,
            trusted_changed: 0,
            wireguard: None,
        };
    }
    let mut failure = "Tor did not switch to a new exit address.".to_owned();
    let mut extra = String::new();
    for attempt in 1..=3u32 {
        if attempt > 1 {
            sleep_ms(2_000);
        }
        step_text(step, format!("Requesting a new Tor circuit (attempt {attempt} of 3)…"));
        if let Err(err) = skuycode_egress::tor::newnym(control_port, &prefs.tor_password) {
            failure = format!("Tor did not accept the circuit reset: {err}");
            step_text(step, "Tor's control port did not accept the circuit reset.");
            break;
        }
        sleep_ms(1_500);
        step_text(step, "Waiting for a new exit address…");
        let trace = match wait_new_address_any(route.clone(), &before, Duration::from_secs(24)) {
            Ok(trace) => trace,
            Err(reason) => {
                failure = format!("Tor rotated, but a new address could not be confirmed: {reason}");
                step_text(step, "The exit address did not change.");
                continue;
            }
        };
        let new_ip = trace.ip.clone();
        let was = if before.is_empty() { "unknown".to_owned() } else { before.clone() };
        step_text(step, format!("New Tor exit address {new_ip} — checking free usage…"));
        match usage_probe::confirm_usage(&probe, route.clone(), &mut |line| step_text(step, line)) {
            Usage::Works => {
                match purge_free_identity() {
                    Ok(true) => step_text(step, "Saved free sign-in cleared (other providers kept)."),
                    Ok(false) => step_text(step, "No saved free sign-in found to clear."),
                    Err(err) => step_text(
                        step,
                        format!("Note: could not clear the saved free sign-in ({err}). Rotation still applied."),
                    ),
                }
                let mut report = tor_report_light(prefs);
                report.connected = true;
                report.ip = trace.ip.clone();
                report.warp = trace.warp.clone();
                return Outcome {
                    ok: true,
                    summary: format!("New Tor exit address {new_ip} (was {was}); free usage works on this address."),
                    report: Some(report),
                    restart_engine: true,
                    enable_routing: false,
                    trusted_changed: 0,
                    wireguard: None,
                };
            }
            Usage::Limited => {
                before = new_ip;
                failure = "Every new Tor exit address was still rate-limited for free usage.".to_owned();
                extra = usage_probe::QUOTA_GUIDANCE.to_owned();
                step_text(step, "Free usage is still limited on this exit address.");
            }
            Usage::Unverified => {
                before = new_ip;
                failure = "Free usage could not be verified on the new Tor exit address with the bundled CLI.".to_owned();
                extra = "Check that Tor can reach the internet and that the bundled CLI works, then try again.".to_owned();
                step_text(step, "Free usage could not be verified on this exit address.");
            }
        }
    }
    let mut report = tor_report_light(prefs);
    report.ip = before;
    report.detail = failure.clone();
    Outcome {
        ok: false,
        summary: with_guidance(&failure, &extra),
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
        wireguard: None,
    }
}

pub(crate) fn wireguard_enable(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    let mut report = Report { backend: "wireguard".into(), mode: "WireGuard".into(), ..Report::default() };
    let config = match wg_config_summary(prefs) {
        Ok(config) => config,
        Err(err) => {
            report.detail = sentence(&err);
            return fail_outcome(format!("Routing was not turned on. {}", sentence(&err)), Some(report));
        }
    };
    let tunnel = if prefs.wg_tunnel.trim().is_empty() {
        config.tunnel.clone()
    } else {
        prefs.wg_tunnel.trim().to_owned()
    };
    if let Err(err) = skuycode_egress::wireguard::validate_tunnel_name(&tunnel) {
        report.detail = sentence(&err);
        return fail_outcome(format!("Routing was not turned on. {}", sentence(&err)), Some(report));
    }
    report.mode = format!("WireGuard · {tunnel}");
    if wireguard_exe().is_none() || wg_exe().is_none() {
        report.detail = "WireGuard tools are not installed. Install WireGuard (wireguard-tools) first.".into();
        return fail_outcome(format!("Routing was not turned on. {}", report.detail), Some(report));
    }
    let preexisting = wg_tunnel_active(&tunnel);
    let baseline = if preexisting {
        String::new()
    } else {
        step_text(step, "Recording the current address before starting the tunnel…");
        match probe_route(Route::Direct, Instant::now() + Duration::from_secs(6), Duration::from_secs(3)) {
            Ok(trace) if trace.is_complete() => trace.ip,
            _ => String::new(),
        }
    };
    let mut started = preexisting;
    if !preexisting {
        step_text(step, format!("Starting WireGuard tunnel '{tunnel}' — approve the administrator prompt…"));
        let conf = PathBuf::from(prefs.wg_config.trim());
        if let Err(err) = wireguard_activate(&conf, &tunnel) {
            report.detail = sentence(&err);
            return Outcome {
                ok: false,
                summary: format!("Routing was not turned on. {}", sentence(&err)),
                report: Some(report),
                restart_engine: false,
                enable_routing: false,
                trusted_changed: 0,
                wireguard: Some((tunnel, false)),
            };
        }
        started = true;
        step_text(step, "Waiting for the WireGuard handshake…");
        if !wait_wg_ready(&tunnel, Duration::from_secs(15)) {
            step_text(step, "No handshake arrived — removing the tunnel again…");
            let _ = wireguard_deactivate(&tunnel);
            report.detail = "WireGuard was installed but did not complete a handshake within 15 seconds.".into();
            return Outcome {
                ok: false,
                summary: "Routing was not turned on. WireGuard did not complete a handshake within 15 seconds, so the tunnel was removed again.".into(),
                report: Some(report),
                restart_engine: false,
                enable_routing: false,
                trusted_changed: 0,
                wireguard: Some((tunnel, false)),
            };
        }
    } else {
        step_text(step, format!("WireGuard tunnel '{tunnel}' is already running — checking its handshake…"));
        if !wg_handshake_recent_elevated(&tunnel) {
            report.detail = format!("WireGuard tunnel '{tunnel}' has no recent handshake.");
            return Outcome {
                ok: false,
                summary: format!("Routing was not turned on. WireGuard tunnel '{tunnel}' is running but has no recent handshake."),
                report: Some(report),
                restart_engine: false,
                enable_routing: false,
                trusted_changed: 0,
                wireguard: Some((tunnel, false)),
            };
        }
    }
    step_text(step, "Checking traffic through the WireGuard tunnel…");
    let verdict = if preexisting {
        verify_route_any(Route::Direct, Duration::from_secs(18), PROBE_TIMEOUT)
    } else {
        verify_complete_changed(Route::Direct, &baseline, Duration::from_secs(18), PROBE_TIMEOUT)
    };
    if verdict.complete_ok() {
        report.connected = true;
        report.ip = verdict.trace.ip.clone();
        report.warp = verdict.trace.warp.clone();
        let summary = if preexisting {
            format!("Routing on. WireGuard tunnel '{tunnel}' was already running and is carrying traffic ({}).", verdict.trace.ip)
        } else {
            format!("Routing on. WireGuard tunnel '{tunnel}' started and is carrying traffic ({}).", verdict.trace.ip)
        };
        return Outcome {
            ok: true,
            summary,
            report: Some(report),
            restart_engine: true,
            enable_routing: true,
            trusted_changed: 0,
            wireguard: Some((tunnel, started)),
        };
    }
    report.ip = verdict.trace.ip.clone();
    report.warp = verdict.trace.warp.clone();
    report.detail = if verdict.detail.is_empty() {
        "Traffic did not pass through the WireGuard tunnel.".into()
    } else {
        verdict.detail.clone()
    };
    if started && !preexisting {
        step_text(step, "Removing the WireGuard tunnel because the route check failed…");
        let _ = wireguard_deactivate(&tunnel);
        started = false;
    }
    let summary = if preexisting {
        format!("Routing was not turned on. WireGuard tunnel '{tunnel}' is running but traffic did not pass through it. {}", sentence(&report.detail))
    } else {
        format!("Routing was not turned on. {}", sentence(&report.detail))
    };
    Outcome {
        ok: false,
        summary,
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
        wireguard: Some((tunnel, started)),
    }
}

/// Verifies the active WireGuard tunnel is running with a recent handshake; returns its name.
pub(crate) fn wireguard_ready(prefs: &Prefs) -> Result<String, String> {
    let tunnel = if prefs.wg_tunnel.trim().is_empty() {
        wg_config_summary(prefs)?.tunnel
    } else {
        prefs.wg_tunnel.trim().to_owned()
    };
    if wireguard_exe().is_none() || wg_exe().is_none() {
        return Err("WireGuard tools are not installed (install wireguard-tools).".into());
    }
    if !wg_tunnel_active(&tunnel) {
        return Err(format!("WireGuard tunnel '{tunnel}' is not running."));
    }
    if !wg_handshake_recent_elevated(&tunnel) {
        return Err(format!("WireGuard tunnel '{tunnel}' has no recent handshake."));
    }
    Ok(tunnel)
}

pub(crate) fn light_report(prefs: &Prefs, tunnel_hint: Option<&str>) -> Report {
    match prefs.backend {
        Backend::Warp => {
            let cli = resolve_cli();
            base_report(cli.as_deref(), prefs.port)
        }
        Backend::Proxy => Report {
            backend: "proxy".into(),
            mode: match ProxySpec::parse(&prefs.proxy) {
                Ok(spec) => format!("Proxy · {}", spec.redacted()),
                Err(_) => "Proxy".into(),
            },
            ..Report::default()
        },
        Backend::Tor => tor_report_light(prefs),
        Backend::WireGuard => {
            let tunnel = tunnel_hint.unwrap_or_else(|| {
                if prefs.wg_tunnel.trim().is_empty() {
                    ""
                } else {
                    prefs.wg_tunnel.trim()
                }
            });
            Report {
                backend: "wireguard".into(),
                mode: if tunnel.is_empty() {
                    "WireGuard".into()
                } else {
                    format!("WireGuard · {tunnel}")
                },
                ..Report::default()
            }
        }
    }
}
