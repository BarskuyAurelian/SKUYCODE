use super::*;
use std::path::Path;
#[cfg(windows)]
use std::io::{Read, Write};

pub(crate) fn job_status(prefs: Prefs, step: &dyn Fn(Msg)) -> Outcome {
    // Cloudflare WARP only; any saved Proxy backend is migrated to WARP by `load_prefs`.
    warp_status(&prefs, step)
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
        };
    }
    Outcome {
        ok: true,
        summary: "WARP status refreshed.".into(),
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
    }
}

pub(crate) fn job_rotate(prefs: Prefs, step: &dyn Fn(Msg)) -> Outcome {
    // Cloudflare WARP-only recovery: rotations request fresh WARP registrations whose real trace
    // and free-usage check pass before routing is enabled.
    recovery::job_rotate(&prefs, step)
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

struct RotateExit {
    ip: String,
    previous: String,
}

struct FreeExitError {
    failure: String,
    extra: String,
    attempted_registration: bool,
}

struct FreeExit {
    ip: String,
    rotated_from: Option<String>,
}

fn purge_free_identity_note(step: &dyn Fn(Msg)) {
    match purge_free_identity() {
        Ok(true) => step_text(step, "Saved free sign-in cleared (other providers kept)."),
        Ok(false) => {}
        Err(err) => step_text(step, format!("Note: could not clear the saved free sign-in ({err}).")),
    }
}

fn pause_rotation_after_failure(failure: &str) {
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
fn confirm_free_warp_exit(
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
    let before = match probe_route(route.clone(), Instant::now() + Duration::from_secs(8), Duration::from_secs(3)) {
        Ok(trace) if trace.is_warp() => trace.ip,
        _ => String::new(),
    };
    step_text(step, "Checking free usage on the current address…");
    let current_exit = if before.is_empty() {
        format!("warp:{port}")
    } else {
        before.clone()
    };
    if usage_probe::confirm_usage(&probe, route.clone(), &current_exit, &mut |line| step_text(step, line)) == Usage::Works {
        purge_free_identity_note(step);
        rotation_guard::clear();
        // Recovery returns a winning WARP exit with `enable_routing = true`, so keep the
        // trusted-network switches off and report them for persistence.
        return Outcome {
            ok: true,
            summary: format!(
                "Free usage already works on the current address{}. No rotation was needed.",
                if before.is_empty() { String::new() } else { format!(" ({before})") }
            ),
            report: Some(collect_report(Some(&cli), port)),
            restart_engine: false,
            enable_routing: false,
            trusted_changed: trusted,
        };
    }
    match rotate_warp_exit(&cli, port, &probe, &before, step) {
        Ok(rotated) => {
            purge_free_identity_note(step);
            rotation_guard::clear();
            Outcome {
                ok: true,
                summary: format!(
                    "New WARP address {} (was {}); free usage works on this address.",
                    rotated.ip, rotated.previous
                ),
                report: Some(collect_report(Some(&cli), port)),
                restart_engine: true,
                enable_routing: false,
                trusted_changed: trusted,
            }
        }
        Err(err) => {
            // A failed rotation may have left WARP disconnected or without a healthy tunnel. Restore
            // a working proxy so routing keeps going; the next automatic attempt can rotate again.
            step_text(step, "Rotation failed — restoring the WARP proxy…");
            let _ = restore_warp_route(&cli, port);
            let trusted_changed = keep_or_restore_trusted(&cli, trusted, prefs.enabled);
            let report = collect_report(Some(&cli), port);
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
                    if let Some(was) = &free.rotated_from {
                        let report = collect_report(Some(&cli), port);
                        return Outcome {
                            ok: true,
                            summary: format!(
                                "Routing on. Cloudflare WARP rotated to {} (was {was}); free usage works on this address.",
                                free.ip
                            ),
                            report: Some(report),
                            restart_engine: true,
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
                        restart_engine: true,
                        enable_routing: true,
                        trusted_changed: trusted,
                    };
                }
                Err(err) => {
                    if err.attempted_registration {
                        pause_rotation_after_failure(&err.failure);
                    }
                    let _ = restore_warp_route(&cli, port);
                    let report = collect_report(Some(&cli), port);
                    restore_trusted_warp(&cli, trusted);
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

pub(crate) fn job_deactivate(prefs: &Prefs, step: &dyn Fn(Msg), restore_trusted: u8) -> Outcome {
    let mut notes: Vec<String> = Vec::new();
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
    super::stop_bridges();
    let report = light_report(prefs);
    let mut summary = "Routing off.".to_owned();
    for note in &notes {
        summary.push(' ');
        summary.push_str(note);
    }
    Outcome {
        ok: true,
        summary,
        report: Some(report),
        restart_engine: true,
        enable_routing: false,
        trusted_changed: 0,
    }
}

/// Live check used by the UI's background watchdog: is the enabled Cloudflare WARP route still
/// reachable?
pub(crate) fn router_alive(prefs: &Prefs) -> bool {
    if !prefs.enabled || prefs.backend != Backend::Warp {
        return false;
    }
    let Some(cli) = resolve_cli() else { return false };
    match warp_mode(&cli) {
        Some(WarpMode::Proxy(port))
            if port == prefs.port && warp_connected(&cli) && super::proxy_listening(port) =>
        {
            match probe_route(
                Route::Proxy(port),
                Instant::now() + WARP_VERIFY_BUDGET,
                WARP_VERIFY_EACH,
            ) {
                Ok(trace) => trace.is_warp(),
                Err(_) => false,
            }
        }
        _ => false,
    }
}

#[cfg(windows)]
fn warp_agent() -> ureq::Agent {
    let config = net_trust::with_external_buffers(net_trust::agent_config())
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_recv_body(Some(Duration::from_secs(900)))
        .build();
    net_trust::build_agent(config)
}

#[cfg(windows)]
fn msi_in_dir(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !name.ends_with(".msi") || !(name.contains("warp") || name.contains("cloudflare")) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        if best.as_ref().is_none_or(|(at, _)| modified > *at) {
            best = Some((modified, path));
        }
    }
    best.map(|(_, path)| path)
}

/// Looks for an installer the user already downloaded: `SKUYCODE_WARP_MSI` /
/// `SKUYCODE_WARP_INSTALLER` (a `.msi` file or a folder containing one), then the
/// `warp-installer` folder under SKUYCODE's app-data directories.
#[cfg(windows)]
fn local_warp_msi() -> Option<PathBuf> {
    let from_path = |raw: &Path| -> Option<PathBuf> {
        if raw.is_file() {
            let is_msi = raw
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("msi"));
            return is_msi.then(|| raw.to_path_buf());
        }
        if raw.is_dir() {
            return msi_in_dir(raw);
        }
        None
    };
    for key in ["SKUYCODE_WARP_MSI", "SKUYCODE_WARP_INSTALLER"] {
        if let Some(value) = std::env::var_os(key)
            && let Some(found) = from_path(Path::new(&value))
        {
            return Some(found);
        }
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("skuycode").join("warp-installer"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("skuycode").join("warp-installer"));
    }
    dirs.into_iter().find_map(|dir| msi_in_dir(&dir))
}

#[cfg(windows)]
fn download_warp_ureq(msi: &Path, step: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut response = warp_agent()
        .get(GA_URL)
        .header("User-Agent", "SKUYCODE")
        .call()
        .map_err(|err| format!("GET {GA_URL}: {err}"))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("GET {GA_URL}: HTTP {status}"));
    }
    let total = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());
    let mut file =
        std::fs::File::create(msi).map_err(|err| format!("could not create {}: {err}", msi.display()))?;
    let mut reader = response.body_mut().as_reader();
    let mut buffer = [0u8; 64 * 1024];
    let mut received: u64 = 0;
    let mut next_report: u64 = 0;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|err| format!("download interrupted: {err}"))?;
        if read == 0 {
            break;
        }
        received += read as u64;
        file.write_all(&buffer[..read])
            .map_err(|err| format!("could not write installer: {err}"))?;
        if received >= next_report {
            let mb = received as f64 / (1024.0 * 1024.0);
            let message = match total {
                Some(total) if total > 0 => format!(
                    "Downloading Cloudflare WARP… {:.0}% ({mb:.1} / {:.1} MB)",
                    (received as f64 / total as f64 * 100.0).min(100.0),
                    total as f64 / (1024.0 * 1024.0),
                ),
                _ => format!("Downloading Cloudflare WARP… {mb:.1} MB"),
            };
            step(&message);
            next_report = received + 4 * 1024 * 1024;
        }
    }
    file.flush().map_err(|err| format!("could not write installer: {err}"))?;
    drop(file);
    if received < 1_000_000 {
        return Err(format!("only {received} bytes were received"));
    }
    Ok(())
}

#[cfg(windows)]
fn download_warp_curl(msi: &Path) -> Result<(), String> {
    let msi_s = msi.to_string_lossy().into_owned();
    let (code, _, stderr) = run_full(
        "curl.exe",
        &[
            "-L",
            "--fail",
            "--retry",
            "2",
            "--connect-timeout",
            "30",
            "--max-time",
            "900",
            "-o",
            &msi_s,
            GA_URL,
        ],
    );
    let size = std::fs::metadata(msi).map(|meta| meta.len()).unwrap_or(0);
    if code == Some(0) && size >= 1_000_000 {
        Ok(())
    } else if stderr.trim().is_empty() {
        Err(format!("curl received {size} bytes"))
    } else {
        Err(format!("{size} bytes received: {}", stderr.trim()))
    }
}

#[cfg(windows)]
fn download_warp_msi(msi: &Path, step: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut failures: Vec<String> = Vec::new();
    for attempt in 1..=3u32 {
        if attempt > 1 {
            let wait = 2u64 * u64::from(attempt - 1);
            step(&format!("Download attempt {attempt} of 3 after a short wait…"));
            sleep_ms(wait * 1000);
        }
        let _ = std::fs::remove_file(msi);
        match download_warp_ureq(msi, step) {
            Ok(()) => return Ok(()),
            Err(err) => failures.push(format!("attempt {attempt}: {err}")),
        }
        let _ = std::fs::remove_file(msi);
        match download_warp_curl(msi) {
            Ok(()) => return Ok(()),
            Err(err) => failures.push(format!("curl: {err}")),
        }
    }
    let _ = std::fs::remove_file(msi);
    Err(failures
        .last()
        .cloned()
        .unwrap_or_else(|| "the WARP download failed".into()))
}

/// Uses a local WARP installer when one is supplied, otherwise downloads Cloudflare's official
/// WARP installer with progress and retries. Either way it verifies Cloudflare's Authenticode
/// signature, installs it after the Windows elevation prompt and resolves `warp-cli.exe`. Error
/// text is written to be shown directly to the user.
#[cfg(windows)]
pub(crate) fn install_warp(step: &mut dyn FnMut(&str)) -> Result<PathBuf, String> {
    let local = local_warp_msi();
    let msi = match &local {
        Some(path) => {
            step("Using the local Cloudflare WARP installer…");
            path.clone()
        }
        None => {
            let msi = std::env::temp_dir().join(MSI_NAME);
            step("Downloading Cloudflare WARP (about 69 MB)…");
            download_warp_msi(&msi, step).map_err(|err| {
                format!(
                    "The Cloudflare WARP download failed: {err}. You can download Cloudflare WARP manually, place the .msi in %APPDATA%\\skuycode\\warp-installer (or set SKUYCODE_WARP_MSI to its path), and press Install Cloudflare WARP again."
                )
            })?;
            msi
        }
    };
    let msi_s = msi.to_string_lossy().into_owned();
    let size = std::fs::metadata(&msi).map(|meta| meta.len()).unwrap_or(0);
    if size < 1_000_000 {
        if local.is_none() {
            let _ = std::fs::remove_file(&msi);
        }
        return Err(format!(
            "The WARP installer at {} is too small or incomplete ({size} bytes).",
            msi.display()
        ));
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
        if local.is_none() {
            let _ = std::fs::remove_file(&msi);
        }
        return Err("The WARP installer did not pass Cloudflare signature verification. Download the official installer from Cloudflare and try again.".into());
    }
    step("Installing — approve the Windows prompt…");
    let install_script = format!(
        "$ErrorActionPreference='Stop'; $p=Start-Process msiexec -Verb RunAs -Wait -PassThru -ArgumentList '/i','\"{quoted}\"','/qn','/norestart'; exit $p.ExitCode"
    );
    let (code, _, _) = run_full(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", &install_script],
    );
    if local.is_none() {
        let _ = std::fs::remove_file(&msi);
    }
    if !matches!(code, Some(0) | Some(3010)) {
        let detail = code.map(|code| format!(" (msiexec exit code {code})")).unwrap_or_default();
        return Err(format!(
            "Installation was cancelled or declined{detail}. Nothing was changed; WARP stays optional."
        ));
    }
    step("Waiting for warp-cli.exe to become available…");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(cli) = resolve_cli() {
            return Ok(cli);
        }
        if Instant::now() >= deadline {
            break;
        }
        sleep_ms(500);
    }
    Err("Install finished, but warp-cli.exe was not found yet. Restart SKUYCODE and try again.".into())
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

/// Verifies the freshly connected WARP tunnel with the short budget (at most one reconnect).
/// When `auto_on` is set (Auto-recover is on) a healthy install verifies free usage on the WARP
/// exit (rotating on a rate-limited exit) and only then turns routing on.
pub(crate) fn finish_install(
    cli: &Path,
    port: u16,
    trusted: u8,
    verb: &str,
    step: &dyn Fn(Msg),
    auto_on: bool,
) -> Outcome {
    step_text(step, "Checking the tunnel through Cloudflare WARP…");
    let (verdict, reconnected) = verify_warp_route(cli, port);
    if reconnected {
        step_text(step, "The tunnel did not answer; WARP was reconnected once and checked again.");
    }
    let report = collect_report_verdict(Some(cli), port, &verdict);
    if report.tunnel_ok {
        if !auto_on {
            let summary = format!(
                "Cloudflare WARP {verb} and its tunnel is healthy on 127.0.0.1:{} ({}).",
                report.port, report.ip
            );
            return Outcome {
                ok: true,
                summary,
                report: Some(report),
                restart_engine: true,
                enable_routing: false,
                trusted_changed: trusted,
            };
        }
        return match confirm_free_warp_exit(cli, port, &report, step) {
            Ok(free) => {
                let report = if free.rotated_from.is_some() {
                    collect_report(Some(cli), port)
                } else {
                    report
                };
                let summary = match &free.rotated_from {
                    Some(was) => format!(
                        "Cloudflare WARP {verb}; rotated to a fresh address {} (was {was}) with free usage available. Routing is now on through Cloudflare WARP.",
                        free.ip
                    ),
                    None => format!(
                        "Cloudflare WARP {verb} and its tunnel is healthy on 127.0.0.1:{} ({}); free usage works on this address. Routing is now on through Cloudflare WARP.",
                        report.port, free.ip
                    ),
                };
                Outcome {
                    ok: true,
                    summary,
                    report: Some(report),
                    restart_engine: true,
                    enable_routing: true,
                    trusted_changed: trusted,
                }
            }
            Err(err) => {
                if err.attempted_registration {
                    pause_rotation_after_failure(&err.failure);
                }
                let _ = restore_warp_route(cli, port);
                let report = collect_report(Some(cli), port);
                restore_trusted_warp(cli, trusted);
                let extra = if err.extra.is_empty() && !report.tunnel_ok {
                    WARP_TUNNEL_GUIDANCE.to_owned()
                } else {
                    err.extra
                };
                Outcome {
                    ok: false,
                    summary: format!(
                        "Cloudflare WARP {verb}, but routing was not turned on, so the engine keeps its direct connection. {}",
                        with_guidance(&err.failure, &extra)
                    ),
                    report: Some(report),
                    restart_engine: false,
                    enable_routing: false,
                    trusted_changed: 0,
                }
            }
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
    }
}

fn install_failure(cli: Option<&Path>, port: u16, err: String, trusted: u8) -> Outcome {
    if let Some(cli) = cli {
        restore_trusted_warp(cli, trusted);
    }
    Outcome {
        ok: false,
        summary: with_guidance(&err, WARP_TUNNEL_GUIDANCE),
        report: Some(collect_report(cli, port)),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
    }
}

fn run_install(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    let port = prefs.port;
    let auto_on = prefs.auto;
    if let Some(cli) = resolve_cli() {
        // Already present: just configure it.
        step_text(step, "WARP is already installed — configuring proxy mode…");
        let trusted = unblock_trusted_warp(&cli);
        return match ensure_proxy(&cli, port) {
            Ok(()) => finish_install(&cli, port, trusted, "is connected", step, auto_on),
            Err(err) => install_failure(Some(&cli), port, err, trusted),
        };
    }
    let installed = install_warp(&mut |line: &str| step_text(step, line));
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
            };
        }
    };
    step_text(step, "Configuring local proxy mode…");
    let trusted = unblock_trusted_warp(&cli);
    match ensure_proxy(&cli, port) {
        Ok(()) => finish_install(&cli, port, trusted, "is installed", step, auto_on),
        Err(err) => install_failure(Some(&cli), port, err, trusted),
    }
}

pub(crate) fn job_install(prefs: Prefs, step: &dyn Fn(Msg)) -> Outcome {
    if prefs.backend != Backend::Warp {
        return fail_outcome(
            "Install is only for Cloudflare WARP. Proxy support is disabled; SkuyRouter uses Cloudflare WARP only.",
            Some(light_report(&prefs)),
        );
    }
    run_install(&prefs, step)
}
