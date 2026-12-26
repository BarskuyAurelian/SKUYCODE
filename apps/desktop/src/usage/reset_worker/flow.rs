use super::*;

pub(super) fn reset(con: &mut Console, cfg: &Config, probe: &Path) -> ResetOutcome {
    let prefs = skuycode_router::load_prefs();
    match prefs.backend {
        skuycode_router::Backend::Warp => reset_warp(con, cfg, probe),
        skuycode_router::Backend::Tor => reset_tor(con, probe, &prefs),
        skuycode_router::Backend::Proxy | skuycode_router::Backend::WireGuard => {
            reset_verify_only(con, probe, &prefs)
        }
    }
}

fn reset_warp(con: &mut Console, cfg: &Config, probe: &Path) -> ResetOutcome {
    con.step("looking for the Cloudflare WARP client...");
    let mut cli = cfg.warp_cli.clone().filter(|path| path.is_file());
    if cli.is_none() {
        cli = skuycode_router::resolve_cli();
    }

    let current_route = skuycode_router::current_route(cli.as_deref());
    if let Route::Proxy(port) = &current_route {
        con.step(format!("WARP is in local proxy mode; using 127.0.0.1:{port} for network checks."));
    }
    let last_known_ip = match skuycode_router::probe_route(
        current_route.clone(),
        Instant::now() + Duration::from_secs(8),
        Duration::from_secs(3),
    ) {
        Ok(trace) if !trace.ip.is_empty() => {
            let warp = if trace.warp.is_empty() { "missing" } else { trace.warp.as_str() };
            con.step(format!("current address: {} (warp={warp}).", trace.ip));
            trace.ip
        }
        Ok(_) => {
            con.step("could not read the current address.");
            String::new()
        }
        Err(err) => {
            con.step(format!("could not read the current address: {err}"));
            String::new()
        }
    };

    con.step("checking whether free usage still works on the current address...");
    let current_usage = confirm_usage(con, probe, current_route.clone());
    if current_usage == Usage::Works {
        con.ok("free usage works here, so the address stays.");
        purge_identity(con);
        return ResetOutcome {
            result: Ok(()),
            proxy_port: active_proxy_port(cli.as_deref()),
            trusted_changed: 0,
        };
    }
    if current_usage == Usage::Limited {
        con.step("this address is rate-limited; looking for a fresh one...");
    } else {
        con.step("free usage could not be verified on this address (the route or the bundled CLI did not answer clearly).");
    }

    let now = rotation_guard::now_ms();
    if let Some(cd) = rotation_guard::active(now) {
        let message = rotation_guard::wait_message(&cd, now);
        con.bad(&message);
        return ResetOutcome {
            result: Err(message),
            proxy_port: active_proxy_port(cli.as_deref()),
            trusted_changed: 0,
        };
    }

    let cli = match cli {
        Some(cli) => cli,
        None => {
            con.step("Cloudflare WARP is not installed; downloading and installing it...");
            let installed = skuycode_router::install_warp(&mut |line| con.step(line));
            match installed {
                Ok(found) => {
                    con.ok(format!("WARP installed at {}", found.display()));
                    found
                }
                Err(err) => {
                    return ResetOutcome {
                        result: Err(format!(
                            "Cloudflare WARP is not available, so the address cannot be rotated. {err}"
                        )),
                        proxy_port: None,
                        trusted_changed: 0,
                    };
                }
            }
        }
    };

    if skuycode_router::warp_managed(&cli) == Some(true) {
        return ResetOutcome {
            result: Err("This Cloudflare WARP registration is managed by an organization, so SKUYCODE will not rotate it.".into()),
            proxy_port: active_proxy_port(Some(&cli)),
            trusted_changed: 0,
        };
    }

    // WARP's trusted-network switches turn it off on Ethernet/Wi-Fi home networks. Switch them
    // off for the reset and put them back if the reset fails.
    let trusted = skuycode_router::unblock_trusted_warp(&cli);
    if trusted != 0 {
        con.step("Cloudflare WARP was set to turn off on this network (Trusted Networks); switched that off for the reset.");
    }

    let egress_port = skuycode_router::egress_port();

    // Preflight: a WARP "Connected" status can hide a dead local proxy (HTTP 502) or a missing
    // listener. Before asking Cloudflare for a new registration, make sure the tunnel itself is
    // healthy; repair it once if not, and never touch the registration while it stays broken.
    let needs_preflight = current_usage == Usage::Unverified || !matches!(current_route, Route::Proxy(_));
    let mut route = current_route.clone();
    let mut check_after_route = true;
    if needs_preflight {
        con.step("checking that the Cloudflare WARP tunnel is healthy before rotating...");
        let repaired = skuycode_router::restore_warp_route(&cli, egress_port).or_else(|first| {
            con.step(format!("the WARP proxy did not answer ({first}); restarting the CloudflareWARP service..."));
            skuycode_router::repair_warp_route(&cli, egress_port)
        });
        match repaired {
            Ok(port) => {
                con.ok(format!("Cloudflare WARP tunnel is healthy on 127.0.0.1:{port}."));
                route = Route::Proxy(port);
                check_after_route = false;
                con.step("checking free usage on the WARP address...");
                if confirm_usage(con, probe, route.clone()) == Usage::Works {
                    con.ok("free usage works on this address.");
                    purge_identity(con);
                    return ResetOutcome {
                        result: Ok(()),
                        proxy_port: active_proxy_port(Some(&cli)),
                        trusted_changed: trusted,
                    };
                }
                con.step("this WARP address is used up too; looking for a fresh one...");
            }
            Err(err) => {
                skuycode_router::restore_trusted_warp(&cli, trusted);
                return ResetOutcome {
                    result: Err(format!(
                        "Cloudflare WARP's tunnel is not healthy, so no new registration was requested: {err} {}",
                        skuycode_router::WARP_TUNNEL_GUIDANCE
                    )),
                    proxy_port: None,
                    trusted_changed: 0,
                };
            }
        }
    } else {
        con.step("preparing Cloudflare WARP for a fresh registration...");
        match establish_rotation_route(con, &cli, egress_port) {
            Ok(found) => route = found,
            Err(err) => {
                let proxy_port = restore_warp(con, Some(&cli), egress_port);
                skuycode_router::restore_trusted_warp(&cli, trusted);
                return ResetOutcome {
                    result: Err(format!("{err} {}", skuycode_router::WARP_TUNNEL_GUIDANCE)),
                    proxy_port,
                    trusted_changed: 0,
                };
            }
        }
    }
    if let Route::Proxy(port) = &route {
        con.step(format!("checking the current address through 127.0.0.1:{port}..."));
    }

    let before_ip = match skuycode_router::probe_route(route.clone(), Instant::now() + Duration::from_secs(8), Duration::from_secs(3)) {
        Ok(trace) if !trace.ip.is_empty() => trace.ip,
        _ => last_known_ip.clone(),
    };

    // Connecting an existing registration in proxy mode can land on a different WARP address
    // than the one just checked directly. Give that address one check before rotating it away.
    if check_after_route && !before_ip.is_empty() && before_ip != last_known_ip {
        con.step("checking free usage on the connected WARP address...");
        if confirm_usage(con, probe, route.clone()) == Usage::Works {
            con.ok("free usage works on this address.");
            purge_identity(con);
            return ResetOutcome {
                result: Ok(()),
                proxy_port: active_proxy_port(Some(&cli)),
                trusted_changed: trusted,
            };
        }
        con.step("this WARP address is used up too; looking for a fresh one...");
    }
    let mut before = before_ip;

    let mut failure = "every new address was still rate-limited for free usage.".to_owned();
    let mut extra = String::new();
    for attempt in 1..=3u32 {
        if attempt > 1 {
            let backoff = (4u64 << (attempt - 2)) + u64::from((attempt * 7) % 3);
            con.step(format!("attempt {attempt} of 3: waiting {backoff} seconds before asking Cloudflare again..."));
            sleep_ms(backoff * 1000);
        }
        con.step(format!("attempt {attempt} of 3: asking Cloudflare for a fresh registration..."));
        if let Err(err) = skuycode_router::fresh_registration(&cli) {
            failure = err;
            extra = String::new();
            con.step("Cloudflare refused a new registration; rotation is paused.");
            break;
        }
        let prepared = match &route {
            Route::Proxy(port) => skuycode_router::configure_proxy_retry(&cli, *port)
                .and_then(|()| skuycode_router::connect_warp(&cli)),
            Route::Direct => skuycode_router::connect_warp(&cli),
            Route::Url(_) => Ok(()),
        };
        if let Err(err) = prepared {
            failure = format!("Cloudflare WARP connected registration could not be brought up: {err}");
            con.step(format!("the new registration could not be connected: {err}"));
            continue;
        }
        con.step("waiting for the new address...");
        let trace = match skuycode_router::wait_new_address(route.clone(), &before, Duration::from_secs(30)) {
            Ok(trace) => trace,
            Err(reason) => {
                failure = format!("Cloudflare WARP connected, but the new address could not be confirmed: {reason}");
                extra = skuycode_router::WARP_TUNNEL_GUIDANCE.to_owned();
                con.step("the address did not change.");
                continue;
            }
        };
        con.blank();
        if before.is_empty() {
            con.ok(format!("new address: {}", trace.ip));
        } else {
            con.ok(format!("new address: {} (was {})", trace.ip, before));
        }
        before = trace.ip.clone();

        con.step("checking free usage on the new address...");
        match confirm_usage(con, probe, route.clone()) {
            Usage::Works => {
                con.ok("free usage works on this address.");
                purge_identity(con);
                return ResetOutcome {
                    result: Ok(()),
                    proxy_port: active_proxy_port(Some(&cli)),
                    trusted_changed: trusted,
                };
            }
            Usage::Limited => {
                failure = "every new address was still rate-limited for free usage.".to_owned();
                extra = usage_probe::QUOTA_GUIDANCE.to_owned();
                con.step("still rate-limited; rotating again...");
            }
            Usage::Unverified => {
                failure = "could not verify free usage on the new address with the bundled CLI.".to_owned();
                extra = skuycode_router::WARP_TUNNEL_GUIDANCE.to_owned();
                con.step("the usage check did not return a clear answer; rotating again...");
            }
        }
    }

    con.step("reconnecting Cloudflare WARP so the machine keeps its connection...");
    let proxy_port = restore_warp(con, Some(&cli), egress_port);
    skuycode_router::restore_trusted_warp(&cli, trusted);
    let summary = if extra.is_empty() {
        failure
    } else {
        format!("{failure} {extra}")
    };
    ResetOutcome {
        result: Err(summary),
        proxy_port,
        trusted_changed: 0,
    }
}

/// Resets usage when routing through Tor: if the current exit works, just clears the saved
/// free sign-in; otherwise requests new Tor circuits via the control port until free usage
/// works on a fresh exit. Never touches Cloudflare WARP.
fn reset_tor(con: &mut Console, probe: &Path, prefs: &skuycode_router::Prefs) -> ResetOutcome {
    let tor_port = prefs.tor_port;
    if !skuycode_router::address_listening("127.0.0.1", tor_port) {
        return ResetOutcome {
            result: Err(format!(
                "Tor is not listening on 127.0.0.1:{tor_port}. Start Tor (or Tor Browser) and try again."
            )),
            proxy_port: None,
            trusted_changed: 0,
        };
    }
    let bridge_port = match skuycode_router::ensure_tor_bridge(tor_port) {
        Ok(port) => port,
        Err(err) => {
            return ResetOutcome {
                result: Err(err),
                proxy_port: None,
                trusted_changed: 0,
            };
        }
    };
    let route = Route::Proxy(bridge_port);
    let mut before = match skuycode_router::probe_route(
        route.clone(),
        Instant::now() + Duration::from_secs(10),
        Duration::from_secs(4),
    ) {
        Ok(trace) if !trace.ip.is_empty() => {
            con.step(format!("current Tor exit address: {}.", trace.ip));
            trace.ip
        }
        Ok(_) => {
            con.step("could not read the current Tor exit address.");
            String::new()
        }
        Err(err) => {
            con.step(format!("could not read the current Tor exit address: {err}"));
            String::new()
        }
    };

    con.step("checking whether free usage works on the current Tor exit...");
    if confirm_usage(con, probe, route.clone()) == Usage::Works {
        con.ok("free usage works on this Tor exit, so it stays.");
        purge_identity(con);
        return ResetOutcome {
            result: Ok(()),
            proxy_port: None,
            trusted_changed: 0,
        };
    }

    let now = rotation_guard::now_ms();
    if let Some(cd) = rotation_guard::active(now) {
        let message = rotation_guard::wait_message(&cd, now);
        con.bad(&message);
        return ResetOutcome {
            result: Err(message),
            proxy_port: None,
            trusted_changed: 0,
        };
    }

    let control_port = match tor_port {
        9050 => 9051,
        9150 => 9151,
        other => other.saturating_add(1),
    };
    if !skuycode_router::address_listening("127.0.0.1", control_port) {
        return ResetOutcome {
            result: Err(format!(
                "This Tor exit is rate-limited, but Tor's control port 127.0.0.1:{control_port} is not open, so a new circuit cannot be requested. Enable ControlPort {control_port} in torrc (with cookie authentication or a control password in egress.json) and try again."
            )),
            proxy_port: None,
            trusted_changed: 0,
        };
    }
    let mut failure = "every new Tor exit was still rate-limited for free usage.".to_owned();
    let mut extra = String::new();
    for attempt in 1..=3u32 {
        if attempt > 1 {
            sleep_ms(2_000);
        }
        con.step(format!("attempt {attempt} of 3: requesting a new Tor circuit..."));
        if let Err(err) = skuycode_egress::tor::newnym(control_port, &prefs.tor_password) {
            con.step(format!("Tor's control port did not accept the circuit reset: {err}"));
            failure = format!("Tor did not accept the circuit reset: {err}");
            break;
        }
        sleep_ms(1_500);
        con.step("waiting for a new Tor exit address...");
        match skuycode_router::wait_new_address_any(route.clone(), &before, Duration::from_secs(24)) {
            Ok(trace) => {
                if before.is_empty() {
                    con.ok(format!("new Tor exit address: {}", trace.ip));
                } else {
                    con.ok(format!("new Tor exit address: {} (was {})", trace.ip, before));
                }
                before = trace.ip.clone();
                con.step("checking free usage on the new Tor exit...");
                match confirm_usage(con, probe, route.clone()) {
                    Usage::Works => {
                        con.ok("free usage works on this Tor exit.");
                        purge_identity(con);
                        return ResetOutcome {
                            result: Ok(()),
                            proxy_port: None,
                            trusted_changed: 0,
                        };
                    }
                    Usage::Limited => {
                        failure = "every new Tor exit was still rate-limited for free usage.".to_owned();
                        extra = usage_probe::QUOTA_GUIDANCE.to_owned();
                        con.step("still rate-limited; rotating again...");
                    }
                    Usage::Unverified => {
                        failure = "could not verify free usage on the new Tor exit with the bundled CLI.".to_owned();
                        extra = "Check that Tor can reach the internet and that the bundled CLI works, then try again.".to_owned();
                        con.step("the usage check did not return a clear answer; rotating again...");
                    }
                }
            }
            Err(reason) => {
                failure = format!("Tor rotated, but a new exit address could not be confirmed: {reason}");
                con.step("the exit address did not change.");
            }
        }
    }
    let summary = if extra.is_empty() {
        failure
    } else {
        format!("{failure} {extra}")
    };
    ResetOutcome {
        result: Err(summary),
        proxy_port: None,
        trusted_changed: 0,
    }
}

/// Resets usage when routing through a user proxy or WireGuard tunnel: checks free usage over
/// the configured route, and if it works clears the saved free sign-in. SKUYCODE does not rotate
/// those routes (nor touch WARP); when limited it asks the user to change the exit.
fn reset_verify_only(con: &mut Console, probe: &Path, prefs: &skuycode_router::Prefs) -> ResetOutcome {
    let (route, label, hint) = match prefs.backend {
        skuycode_router::Backend::Proxy => {
            let spec = match skuycode_router::ProxySpec::parse(&prefs.proxy) {
                Ok(spec) => spec,
                Err(err) => {
                    return ResetOutcome {
                        result: Err(format!("The configured proxy is not valid: {err}")),
                        proxy_port: None,
                        trusted_changed: 0,
                    };
                }
            };
            if spec.is_socks() {
                match skuycode_router::ensure_socks_proxy_bridge(&spec) {
                    Ok(port) => (
                        Route::Proxy(port),
                        format!("proxy {}", spec.redacted()),
                        "Change the proxy exit (in the Egress router dialog) and try Reset usage again.",
                    ),
                    Err(err) => {
                        return ResetOutcome {
                            result: Err(err),
                            proxy_port: None,
                            trusted_changed: 0,
                        };
                    }
                }
            } else {
                (
                    Route::Url(spec.url()),
                    format!("proxy {}", spec.redacted()),
                    "Change the proxy exit (in the Egress router dialog) and try Reset usage again.",
                )
            }
        }
        _ => {
            if let Err(err) = skuycode_router::wireguard_ready(prefs) {
                return ResetOutcome {
                    result: Err(format!("WireGuard is not ready: {err}")),
                    proxy_port: None,
                    trusted_changed: 0,
                };
            }
            (
                Route::Direct,
                "the WireGuard tunnel".to_owned(),
                "Reconnect the WireGuard tunnel (or pick another endpoint) and try Reset usage again.",
            )
        }
    };
    con.step(format!("checking free usage through {label}..."));
    match confirm_usage(con, probe, route) {
        Usage::Works => {
            con.ok(format!("free usage works through {label}."));
            purge_identity(con);
            ResetOutcome {
                result: Ok(()),
                proxy_port: None,
                trusted_changed: 0,
            }
        }
        Usage::Limited => ResetOutcome {
            result: Err(format!(
                "Free usage is rate-limited through {label}. SKUYCODE does not rotate this backend automatically. {hint} {}",
                usage_probe::QUOTA_GUIDANCE
            )),
            proxy_port: None,
            trusted_changed: 0,
        },
        Usage::Unverified => ResetOutcome {
            result: Err(format!(
                "Could not verify free usage through {label} with the bundled CLI. Check the route in the Egress router dialog and try again."
            )),
            proxy_port: None,
            trusted_changed: 0,
        },
    }
}

/// Makes sure WARP can carry traffic for rotation: prefers WARP's local proxy mode (so route
/// checks and the isolated CLI probe use the same path), and falls back to WARP's current
/// system-wide mode only when traffic is confirmed to pass through WARP directly.
fn establish_rotation_route(con: &mut Console, cli: &Path, egress_port: u16) -> Result<Route, String> {
    let mode = skuycode_router::warp_mode(cli);
    let preferred = match &mode {
        Some(WarpMode::Proxy(port)) => *port,
        _ => egress_port,
    };
    match skuycode_router::ensure_proxy(cli, preferred) {
        Ok(()) => Ok(Route::Proxy(preferred)),
        Err(proxy_err) => {
            if matches!(mode, Some(WarpMode::Proxy(_))) {
                return Err(proxy_err);
            }
            con.step(format!("WARP local proxy mode is not available ({proxy_err}); trying its current mode..."));
            if !skuycode_router::warp_connected(cli) {
                skuycode_router::connect_warp(cli)?;
            }
            let verdict = skuycode_router::verify_route(Route::Direct, Duration::from_secs(12), Duration::from_secs(4));
            if verdict.route_ok() {
                con.step("WARP is carrying traffic in its current system mode.");
                Ok(Route::Direct)
            } else {
                let detail = if verdict.detail.is_empty() {
                    "no Cloudflare trace reply arrived".to_owned()
                } else {
                    verdict.detail
                };
                Err(format!(
                    "WARP could not be switched to local proxy mode ({proxy_err}) and its current mode is not carrying traffic ({detail})."
                ))
            }
        }
    }
}

/// Puts WARP back into a verified, connected state and returns the local proxy port only when a
/// real WARP trace succeeds through it.
fn restore_warp(con: &mut Console, cli: Option<&Path>, fallback_port: u16) -> Option<u16> {
    let cli = cli?;
    match skuycode_router::restore_warp_route(cli, fallback_port) {
        Ok(port) => {
            if skuycode_router::current_route(Some(cli)) == Route::Proxy(port) {
                con.step(format!("Cloudflare WARP's local proxy is verified again on 127.0.0.1:{port}."));
                Some(port)
            } else {
                con.step("note: Cloudflare WARP's local proxy could not be verified after restoring it.");
                None
            }
        }
        Err(err) => {
            con.step(format!("note: Cloudflare WARP's tunnel could not be restored ({err})."));
            None
        }
    }
}

fn active_proxy_port(cli: Option<&Path>) -> Option<u16> {
    match skuycode_router::current_route(cli) {
        Route::Proxy(port) => Some(port),
        Route::Direct | Route::Url(_) => None,
    }
}

fn purge_identity(con: &mut Console) {
    match skuycode_router::purge_free_identity() {
        Ok(true) => con.ok("saved free sign-in cleared (other providers kept; backup saved)."),
        Ok(false) => con.step("no saved free sign-in found to clear."),
        Err(err) => con.step(format!("note: could not clear the saved free sign-in ({err}).")),
    }
}

/// Runs the shared strict probe (two clean `WC_OK` replies out of three tries) and reports
/// progress to the console.
fn confirm_usage(con: &mut Console, probe: &Path, route: Route) -> Usage {
    usage_probe::confirm_usage(probe, route, &mut |line| con.step(line))
}

pub(super) fn relaunch(cfg: &Config, proxy_port: Option<u16>) -> Result<(), String> {
    match relaunch_direct(cfg, proxy_port) {
        Ok(()) => Ok(()),
        Err(first) => {
            #[cfg(windows)]
            {
                relaunch_cmd(cfg, proxy_port).map_err(|second| format!("{first}; {second}"))
            }
            #[cfg(not(windows))]
            {
                Err(first)
            }
        }
    }
}

fn relaunch_direct(cfg: &Config, proxy_port: Option<u16>) -> Result<(), String> {
    let mut cmd = Command::new(&cfg.restart_exe);
    cmd.args(&cfg.restart_args)
        .current_dir(&cfg.restart_cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    apply_relaunch_proxy_env(&mut cmd, proxy_port);
    #[cfg(windows)]
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Own process group so the relaunched app outlives this worker and its supervisor.
        cmd.process_group(0);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("could not start SKUYCODE: {e}"))
}

#[cfg(windows)]
fn relaunch_cmd(cfg: &Config, proxy_port: Option<u16>) -> Result<(), String> {
    let mut cmd = Command::new("cmd.exe");
    cmd.arg("/c")
        .arg("start")
        .arg("")
        .arg(&cfg.restart_exe)
        .args(&cfg.restart_args)
        .current_dir(&cfg.restart_cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    apply_relaunch_proxy_env(&mut cmd, proxy_port);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("fallback launcher failed: {e}"))
}

/// Gives the relaunched app the local WARP proxy env when WARP is left in proxy mode, and drops
/// only keys inherited from an outer SKUYCODE launch (`SKUYCODE_PROXY`) when routing direct.
fn apply_relaunch_proxy_env(cmd: &mut Command, proxy_port: Option<u16>) {
    const PROXY_KEYS: [&str; 4] = ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"];
    match proxy_port {
        Some(port) => {
            let proxy = format!("http://127.0.0.1:{port}");
            for key in PROXY_KEYS {
                cmd.env(key, &proxy);
            }
            cmd.env("SKUYCODE_PROXY", &proxy);
            cmd.env_remove("ALL_PROXY").env_remove("all_proxy");
            let mut parts: Vec<String> = Vec::new();
            for key in ["NO_PROXY", "no_proxy"] {
                if let Ok(value) = std::env::var(key) {
                    for piece in value.split(',') {
                        let piece = piece.trim();
                        if !piece.is_empty()
                            && piece != "*"
                            && !parts.iter().any(|part| part.eq_ignore_ascii_case(piece))
                        {
                            parts.push(piece.to_owned());
                        }
                    }
                }
            }
            for loopback in ["127.0.0.1", "localhost", "::1"] {
                if !parts.iter().any(|part| part.eq_ignore_ascii_case(loopback)) {
                    parts.push(loopback.to_owned());
                }
            }
            let joined = parts.join(",");
            cmd.env("NO_PROXY", &joined).env("no_proxy", &joined);
        }
        None => {
            let marker = std::env::var("SKUYCODE_PROXY").ok();
            cmd.env_remove("SKUYCODE_PROXY");
            if let Some(marker) = marker {
                for key in PROXY_KEYS {
                    if std::env::var(key).ok().is_some_and(|value| value.eq_ignore_ascii_case(&marker)) {
                        cmd.env_remove(key);
                    }
                }
            }
        }
    }
}
