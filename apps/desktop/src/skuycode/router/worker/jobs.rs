use super::*;

pub(crate) fn job_status(prefs: Prefs, step: &dyn Fn(Msg)) -> Outcome {
    match prefs.backend {
        Backend::Warp => warp_status(&prefs, step),
        Backend::Proxy => proxy_status(&prefs, step),
        Backend::Tor => tor_status(&prefs, step),
        Backend::WireGuard => wireguard_status(&prefs, step),
    }
}

pub(crate) fn warp_status(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    step_text(step, "Checking WARP status…");
    let cli = resolve_cli();
    let report = collect_report(cli.as_deref(), prefs.port);
    if report.cli.is_none() {
        return Outcome {
            ok: false,
            summary: "Cloudflare WARP is not installed on this machine yet.".into(),
            report: Some(report),
            restart_engine: false,
            enable_routing: false,
            trusted_changed: 0,
            wireguard: None,
        };
    }
    Outcome {
        ok: true,
        summary: "WARP status refreshed.".into(),
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
        wireguard: None,
    }
}

pub(crate) fn job_rotate(prefs: Prefs, step: &dyn Fn(Msg)) -> Outcome {
    match prefs.backend {
        Backend::Warp => warp_rotate(&prefs, step),
        Backend::Tor => tor_rotate(&prefs, step),
        Backend::Proxy => fail_outcome(
            "Rotation is only available for Cloudflare WARP and Tor. Change the Proxy exit, or rotate on your provider's side.",
            Some(proxy_report(&prefs)),
        ),
        Backend::WireGuard => fail_outcome(
            "Rotation is only available for Cloudflare WARP and Tor. Reconnect your WireGuard tunnel to change its endpoint.",
            Some(wireguard_report(&prefs)),
        ),
    }
}

pub(crate) fn keep_or_restore_trusted(cli: &Path, trusted: u8, enabled: bool) -> u8 {
    if enabled {
        trusted
    } else {
        restore_trusted_warp(cli, trusted);
        0
    }
}

pub(crate) fn with_guidance(failure: &str, guidance: &str) -> String {
    let head = sentence(failure);
    if guidance.is_empty() {
        head
    } else {
        format!("{head} {guidance}")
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
            wireguard: None,
        };
    }
    let route = Route::Proxy(port);
    let mut before = match probe_route(route.clone(), Instant::now() + Duration::from_secs(8), Duration::from_secs(3)) {
        Ok(trace) if trace.is_warp() => trace.ip,
        _ => String::new(),
    };
    step_text(step, "Checking free usage on the current address…");
    if usage_probe::confirm_usage(&probe, route.clone(), &mut |line| step_text(step, line)) == Usage::Works {
        match purge_free_identity() {
            Ok(true) => step_text(step, "Saved free sign-in cleared (other providers kept)."),
            Ok(false) => {}
            Err(err) => step_text(step, format!("Note: could not clear the saved free sign-in ({err}).")),
        }
        let trusted_changed = keep_or_restore_trusted(&cli, trusted, prefs.enabled);
        return Outcome {
            ok: true,
            summary: format!(
                "Free usage already works on the current address{}. No rotation was needed.",
                if before.is_empty() { String::new() } else { format!(" ({before})") }
            ),
            report: Some(collect_report(Some(&cli), port)),
            restart_engine: false,
            enable_routing: false,
            trusted_changed,
            wireguard: None,
        };
    }
    let mut failure = "Rotation did not produce a new address.".to_owned();
    let mut extra = String::new();
    for attempt in 1..=3u32 {
        if attempt > 1 {
            let backoff = (4u64 << (attempt - 2)) + u64::from((attempt * 7) % 3);
            step_text(step, format!("Attempt {attempt} of 3 — waiting {backoff}s…"));
            sleep_ms(backoff * 1000);
        }
        step_text(step, format!("Attempt {attempt} of 3 — requesting a fresh registration…"));
        if let Err(err) = fresh_registration(&cli) {
            failure = err;
            extra = String::new();
            step_text(step, "Cloudflare refused a new registration; rotation is paused.");
            break;
        }
        if let Err(err) = configure_proxy_retry(&cli, port) {
            failure = format!("The new WARP registration was created, but proxy settings could not be applied: {err}");
            step_text(step, "Cloudflare WARP proxy settings could not be applied.");
            continue;
        }
        if let Err(err) = connect_warp(&cli) {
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
        match usage_probe::confirm_usage(&probe, route.clone(), &mut |line| step_text(step, line)) {
            Usage::Works => {
                match purge_free_identity() {
                    Ok(true) => step_text(step, "Saved free sign-in cleared (other providers kept)."),
                    Ok(false) => step_text(step, "No saved free sign-in found to clear."),
                    Err(err) => step_text(step, format!("Note: could not clear the saved free sign-in ({err}). Rotation still applied.")),
                }
                return Outcome {
                    ok: true,
                    summary: format!("New egress address {new_ip} (was {was}); free usage works on this address."),
                    report: Some(collect_report(Some(&cli), port)),
                    restart_engine: true,
                    enable_routing: false,
                    trusted_changed: trusted,
                    wireguard: None,
                };
            }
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
    // A failed rotation may have left WARP disconnected or without a healthy tunnel. Restore a
    // working proxy so routing keeps going; the next automatic attempt can rotate again.
    step_text(step, "Rotation failed — restoring the WARP proxy…");
    let _ = restore_warp_route(&cli, port);
    let trusted_changed = keep_or_restore_trusted(&cli, trusted, prefs.enabled);
    let report = collect_report(Some(&cli), port);
    if extra.is_empty() && !report.tunnel_ok {
        extra = WARP_TUNNEL_GUIDANCE.to_owned();
    }
    Outcome {
        ok: false,
        summary: with_guidance(&failure, &extra),
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed,
        wireguard: None,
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
        wireguard: None,
    }
}

pub(crate) fn job_repair(prefs: Prefs, step: &dyn Fn(Msg)) -> Outcome {
    if prefs.backend != Backend::Warp {
        return fail_outcome(
            "Repair WARP is only for the Cloudflare WARP backend.",
            Some(match prefs.backend {
                Backend::Proxy => proxy_report(&prefs),
                Backend::Tor => tor_report(&prefs),
                Backend::WireGuard => wireguard_report(&prefs),
                Backend::Warp => Report::default(),
            }),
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
        Ok(repaired_port) => {
            let report = collect_report(Some(&cli), repaired_port);
            if report.tunnel_ok {
                let trusted_changed = keep_or_restore_trusted(&cli, trusted, prefs.enabled);
                return Outcome {
                    ok: true,
                    summary: format!(
                        "Cloudflare WARP repaired. The tunnel is healthy on 127.0.0.1:{repaired_port} ({}).",
                        report.ip
                    ),
                    report: Some(report),
                    restart_engine: prefs.enabled,
                    enable_routing: false,
                    trusted_changed,
                    wireguard: None,
                };
            }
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
                wireguard: None,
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
                wireguard: None,
            }
        }
    }
}

pub(crate) fn job_enable(prefs: Prefs, step: &dyn Fn(Msg)) -> Outcome {
    match prefs.backend {
        Backend::Warp => warp_enable(&prefs, step),
        Backend::Proxy => proxy_enable(&prefs, step),
        Backend::Tor => tor_enable(&prefs, step),
        Backend::WireGuard => wireguard_enable(&prefs, step),
    }
}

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
            wireguard: None,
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
    let route = Route::Proxy(port);
    let mut verdict = verify_route(route.clone(), Duration::from_secs(22), PROBE_TIMEOUT);
    if !verdict.route_ok() && warp_connected(&cli) {
        // WARP says connected but nothing answers through its local proxy. A fresh WARP session
        // usually brings the tunnel back, so reconnect once before giving up.
        step_text(step, "WARP is connected, but the route did not answer yet. Reconnecting WARP once…");
        let _ = warp(&cli, &["disconnect"]);
        sleep_ms(1_200);
        match ensure_proxy(&cli, port) {
            Ok(()) => {
                step_text(step, "Checking the route again after reconnecting…");
                verdict = verify_route(route.clone(), Duration::from_secs(30), PROBE_TIMEOUT);
            }
            Err(err) => return enable_failed(&cli, port, &err, trusted),
        }
    }
    if verdict.route_ok() {
        let report = collect_report(Some(&cli), port);
        if report.tunnel_ok {
            return Outcome {
                ok: true,
                summary: format!(
                    "Routing on. Cloudflare WARP proxy is connected on 127.0.0.1:{} ({}).",
                    report.port, report.ip
                ),
                report: Some(report),
                restart_engine: true,
                enable_routing: true,
                trusted_changed: trusted,
                wireguard: None,
            };
        }
    }
    restore_trusted_warp(&cli, trusted);
    // Leave WARP in as healthy a state as possible for the next attempt.
    let _ = restore_warp_route(&cli, port);
    let report = collect_report(Some(&cli), port);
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
        wireguard: None,
    }
}

#[cfg(windows)]
pub(crate) fn ps_quote_single(value: &str) -> String {
    value.replace('\'', "''")
}

/// Runs `exe` elevated with `arg_line` through PowerShell, returning its exit error text.
#[cfg(windows)]
pub(crate) fn run_elevated(exe: &Path, arg_line: &str) -> Result<(), String> {
    let script = format!(
        "$ErrorActionPreference='Stop'; try {{ $p=Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs -Wait -PassThru; exit $p.ExitCode }} catch {{ Write-Output $_.Exception.Message; exit 1 }}",
        ps_quote_single(&exe.to_string_lossy()),
        ps_quote_single(arg_line)
    );
    let (code, stdout, stderr) = run_full("powershell", &["-NoProfile", "-NonInteractive", "-Command", &script]);
    if code == Some(0) {
        return Ok(());
    }
    let detail = format!("{}{}", stdout.trim(), stderr.trim());
    if detail.is_empty() {
        Err("the elevation prompt was cancelled or the command failed".into())
    } else {
        Err(brief(&detail))
    }
}

/// Runs `program` as root on Unix: directly when already root, otherwise through polkit
/// (`pkexec`) or non-interactive `sudo -n`. Returns the exit code and captured output.
#[cfg(not(windows))]
pub(crate) fn run_elevated_output(program: &str, args: &[&str]) -> Result<(Option<i32>, String, String), String> {
    if is_root() {
        return Ok(run_full(program, args));
    }
    if let Some(pkexec) = unix_tool_path("pkexec") {
        let mut full = Vec::with_capacity(args.len() + 1);
        full.push(program);
        full.extend_from_slice(args);
        return Ok(run_full(&pkexec.to_string_lossy(), &full));
    }
    if let Some(sudo) = unix_tool_path("sudo") {
        let mut full = Vec::with_capacity(args.len() + 2);
        full.push("-n");
        full.push(program);
        full.extend_from_slice(args);
        return Ok(run_full(&sudo.to_string_lossy(), &full));
    }
    Err(format!(
        "administrator rights are needed to run `{program}`, but neither pkexec nor sudo was found"
    ))
}

/// Runs a command elevated on Unix, turning a failed or cancelled prompt into a readable error.
#[cfg(not(windows))]
pub(crate) fn run_elevated(program: &str, args: &[&str]) -> Result<(), String> {
    let (code, out, err) = run_elevated_output(program, args)?;
    if code == Some(0) {
        return Ok(());
    }
    Err(command_failure(&out, &err))
}

#[cfg(not(windows))]
pub(crate) fn is_root() -> bool {
    run_full("id", &["-u"]).1.trim() == "0"
}

/// Resolves an executable on Unix through `PATH` and the usual system directories.
#[cfg(not(windows))]
pub(crate) fn unix_tool_path(name: &str) -> Option<PathBuf> {
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let path = dir.join(name);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    for dir in ["/usr/bin", "/usr/local/bin", "/usr/sbin", "/usr/local/sbin", "/bin", "/sbin"] {
        let path = PathBuf::from(dir).join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

pub(crate) fn job_deactivate(
    prefs: &Prefs,
    step: &dyn Fn(Msg),
    restore_trusted: u8,
    wireguard: Option<String>,
) -> Outcome {
    let mut notes: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    if restore_trusted != 0 {
        step_text(step, "Restoring Cloudflare WARP trusted-network settings…");
        match resolve_cli() {
            Some(cli) => {
                restore_trusted_warp(&cli, restore_trusted);
                notes.push("WARP trusted-network auto-off restored.".to_owned());
            }
            None => notes.push("WARP trusted-network settings could not be restored because warp-cli.exe was not found.".to_owned()),
        }
    }
    let removed_tunnel = wireguard.filter(|tunnel| !tunnel.trim().is_empty());
    if let Some(tunnel) = removed_tunnel.as_deref() {
        step_text(step, format!("Removing WireGuard tunnel '{tunnel}' — approve the administrator prompt…"));
        match wireguard_deactivate(tunnel) {
            Ok(()) => notes.push(format!("WireGuard tunnel '{tunnel}' removed.")),
            Err(err) => failures.push(err),
        }
    }
    super::stop_bridges();
    let report = light_report(prefs, removed_tunnel.as_deref());
    let mut summary = "Routing off.".to_owned();
    if failures.is_empty() {
        for note in &notes {
            summary.push(' ');
            summary.push_str(note);
        }
    } else {
        summary.push(' ');
        summary.push_str(&failures.join(" "));
    }
    Outcome {
        ok: failures.is_empty(),
        summary,
        report: Some(report),
        restart_engine: true,
        enable_routing: false,
        trusted_changed: 0,
        wireguard: None,
    }
}

/// Live check used by the UI's background watchdog: is the enabled backend still reachable?
pub(crate) fn egress_alive(prefs: &Prefs) -> bool {
    if !prefs.enabled {
        return false;
    }
    match prefs.backend {
        Backend::Warp => {
            let Some(cli) = resolve_cli() else { return false };
            match warp_mode(&cli) {
                Some(WarpMode::Proxy(port))
                    if port == prefs.port && warp_connected(&cli) && super::proxy_listening(port) =>
                {
                    match probe_route(
                        Route::Proxy(port),
                        Instant::now() + Duration::from_secs(8),
                        Duration::from_secs(4),
                    ) {
                        Ok(trace) => trace.is_warp(),
                        Err(_) => false,
                    }
                }
                _ => false,
            }
        }
        Backend::Proxy => match ProxySpec::parse(&prefs.proxy) {
            Ok(spec) if spec.is_http() => super::address_listening(&spec.host, spec.port),
            Ok(spec) if spec.is_socks() => super::ensure_socks_proxy_bridge(&spec)
                .map(|port| super::proxy_listening(port) && super::address_listening(&spec.host, spec.port))
                .unwrap_or(false),
            _ => false,
        },
        Backend::Tor => {
            super::address_listening("127.0.0.1", prefs.tor_port)
                && super::ensure_tor_bridge(prefs.tor_port)
                    .map(super::proxy_listening)
                    .unwrap_or(false)
        }
        Backend::WireGuard => {
            let tunnel = if prefs.wg_tunnel.trim().is_empty() {
                match wg_config_summary(prefs) {
                    Ok(summary) => summary.tunnel,
                    Err(_) => return false,
                }
            } else {
                prefs.wg_tunnel.trim().to_owned()
            };
            wg_tunnel_active(&tunnel) && wg_status_verified(&tunnel)
        }
    }
}

/// Downloads Cloudflare's official WARP installer, verifies Cloudflare's Authenticode signature,
/// installs it after the Windows elevation prompt and resolves `warp-cli.exe`. Error text is
/// written to be shown directly to the user.
#[cfg(windows)]
pub(crate) fn install_warp(step: &mut dyn FnMut(&str)) -> Result<PathBuf, String> {
    step("Downloading Cloudflare WARP (about 69 MB)…");
    let msi = std::env::temp_dir().join(MSI_NAME);
    let _ = std::fs::remove_file(&msi);
    let msi_s = msi.to_string_lossy().into_owned();
    let (code, _, stderr) = run_full(
        "curl.exe",
        &["-L", "--fail", "--max-time", "900", "-o", &msi_s, GA_URL],
    );
    let size = std::fs::metadata(&msi).map(|m| m.len()).unwrap_or(0);
    if code != Some(0) || size < 1_000_000 {
        let _ = std::fs::remove_file(&msi);
        return Err(format!("The WARP download failed ({size} bytes received). {}", stderr.trim()));
    }
    step("Verifying the Cloudflare signature…");
    let quoted = ps_quote_single(&msi_s);
    let sig_script = format!(
        "$ErrorActionPreference='Stop'; $s=Get-AuthenticodeSignature -LiteralPath '{quoted}'; $s.Status; $s.SignerCertificate.Subject"
    );
    let (_, sig_out) = run(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", &sig_script],
    );
    if !sig_out.contains("Valid") || !sig_out.contains("Cloudflare, Inc.") {
        let _ = std::fs::remove_file(&msi);
        return Err("The downloaded installer did not pass Cloudflare signature verification.".into());
    }
    step("Installing — approve the Windows prompt…");
    let install_script = format!(
        "$ErrorActionPreference='Stop'; $p=Start-Process msiexec -Verb RunAs -Wait -PassThru -ArgumentList '/i','\"{quoted}\"','/qn','/norestart'; exit $p.ExitCode"
    );
    let (code, _, _) = run_full(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", &install_script],
    );
    let _ = std::fs::remove_file(&msi);
    if !matches!(code, Some(0) | Some(3010)) {
        return Err("Installation was cancelled or declined. Nothing was changed; WARP stays optional.".into());
    }
    sleep_ms(3_000);
    resolve_cli().ok_or_else(|| {
        "Install finished, but warp-cli.exe was not found yet. Restart SKUYCODE and try again.".into()
    })
}

/// On Linux and macOS Cloudflare WARP is installed with the system package manager, so this
/// returns distro-specific guidance instead of downloading anything.
#[cfg(not(windows))]
pub(crate) fn install_warp(_step: &mut dyn FnMut(&str)) -> Result<PathBuf, String> {
    Err(
        "Install Cloudflare WARP with your system package manager, then press Refresh or Install again. \
         Arch Linux: install `cloudflare-warp-bin` from the AUR (for example `yay -S cloudflare-warp-bin`) or Cloudflare's `cloudflare-warp` package, then run `sudo systemctl enable --now warp-svc`. \
         Debian/Ubuntu: add Cloudflare's repository from https://pkg.cloudflare.com/ and install `cloudflare-warp`. \
         Fedora: install `cloudflare-warp` from Cloudflare's repository. \
         On a fresh install, register once with `warp-cli registration new`."
            .into(),
    )
}

pub(crate) fn finish_install(cli: &Path, port: u16, trusted: u8, verb: &str, step: &dyn Fn(Msg)) -> Outcome {
    step_text(step, "Checking the tunnel through Cloudflare WARP…");
    let verdict = verify_route(Route::Proxy(port), Duration::from_secs(16), PROBE_TIMEOUT);
    if !verdict.route_ok() {
        step_text(step, "The tunnel did not answer; reconnecting WARP once…");
        let _ = restore_warp_route(cli, port);
    }
    let report = collect_report(Some(cli), port);
    if report.tunnel_ok {
        return Outcome {
            ok: true,
            summary: format!(
                "Cloudflare WARP {verb} and its tunnel is healthy on 127.0.0.1:{} ({}).",
                report.port, report.ip
            ),
            report: Some(report),
            restart_engine: true,
            enable_routing: false,
            trusted_changed: trusted,
            wireguard: None,
        };
    }
    restore_trusted_warp(cli, trusted);
    let why = if report.detail.is_empty() {
        format!("the tunnel on 127.0.0.1:{} is not healthy", report.port)
    } else {
        sentence(&report.detail)
    };
    Outcome {
        ok: false,
        summary: format!("Cloudflare WARP {verb}, but {why} {WARP_TUNNEL_GUIDANCE}"),
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
        wireguard: None,
    }
}

pub(crate) fn job_install(prefs: Prefs, step: &dyn Fn(Msg)) -> Outcome {
    if prefs.backend != Backend::Warp {
        return fail_outcome(
            "Install is only for Cloudflare WARP. WireGuard, proxies and Tor are installed by their own apps.",
            Some(match prefs.backend {
                Backend::Proxy => proxy_report(&prefs),
                Backend::Tor => tor_report(&prefs),
                Backend::WireGuard => wireguard_report(&prefs),
                Backend::Warp => Report::default(),
            }),
        );
    }
    let port = prefs.port;
    if let Some(cli) = resolve_cli() {
        // Already present: just configure it.
        step_text(step, "WARP is already installed — configuring proxy mode…");
        let trusted = unblock_trusted_warp(&cli);
        return match ensure_proxy(&cli, port) {
            Ok(()) => finish_install(&cli, port, trusted, "is connected", step),
            Err(err) => {
                restore_trusted_warp(&cli, trusted);
                let report = collect_report(Some(&cli), port);
                Outcome {
                    ok: false,
                    summary: with_guidance(&err, WARP_TUNNEL_GUIDANCE),
                    report: Some(report),
                    restart_engine: false,
                    enable_routing: false,
                    trusted_changed: 0,
                    wireguard: None,
                }
            }
        };
    }
    let installed = install_warp(&mut |line| step_text(step, line));
    let cli = match installed {
        Ok(cli) => cli,
        Err(summary) => {
            return Outcome {
                ok: false,
                summary,
                report: Some(collect_report(None, port)),
                restart_engine: false,
                enable_routing: false,
                trusted_changed: 0,
                wireguard: None,
            };
        }
    };
    step_text(step, "Configuring local proxy mode…");
    let trusted = unblock_trusted_warp(&cli);
    match ensure_proxy(&cli, port) {
        Ok(()) => finish_install(&cli, port, trusted, "is installed", step),
        Err(err) => {
            restore_trusted_warp(&cli, trusted);
            let report = collect_report(Some(&cli), port);
            Outcome {
                ok: false,
                summary: with_guidance(&err, WARP_TUNNEL_GUIDANCE),
                report: Some(report),
                restart_engine: false,
                enable_routing: false,
                trusted_changed: 0,
                wireguard: None,
            }
        }
    }
}
