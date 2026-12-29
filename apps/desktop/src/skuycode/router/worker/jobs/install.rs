use super::*;

#[cfg(windows)]
use std::io::{Read, Write};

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
    routing_on: bool,
) -> Outcome {
    step_text(step, "Checking the tunnel through Cloudflare WARP…");
    let (verdict, reconnected) = verify_warp_route(cli, port);
    if reconnected {
        step_text(step, "The tunnel did not answer; WARP was reconnected once and checked again.");
    }
    let report = collect_report_verdict(Some(cli), port, &verdict);
    if report.tunnel_ok {
        route_proxy_set_warp(port);
        if !auto_on {
            let summary = format!(
                "Cloudflare WARP {verb} and its tunnel is healthy on 127.0.0.1:{} ({}).",
                report.port, report.ip
            );
            return Outcome {
                ok: true,
                summary,
                report: Some(report),
                restart_engine: false,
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
                route_proxy_set_warp(report.port);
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
                    restart_engine: !routing_on,
                    enable_routing: true,
                    trusted_changed: trusted,
                }
            }
            Err(err) => {
                if err.attempted_registration {
                    pause_rotation_after_failure(&err.failure);
                }
                restore_trusted_warp(cli, trusted);
                let report = match restore_warp_route_checked(cli, port) {
                    Ok((restored, verdict)) => {
                        route_proxy_set_warp(restored);
                        collect_report_verdict(Some(cli), restored, &verdict)
                    }
                    Err(restore_err) => {
                        route_proxy_clear();
                        collect_report_error(Some(cli), port, &restore_err)
                    }
                };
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
    route_proxy_clear();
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
    let routing_on = prefs.enabled;
    if let Some(cli) = resolve_cli() {
        // Already present: just configure it.
        step_text(step, "WARP is already installed — configuring proxy mode…");
        let trusted = unblock_trusted_warp(&cli);
        return match ensure_proxy(&cli, port) {
            Ok(()) => finish_install(&cli, port, trusted, "is connected", step, auto_on, routing_on),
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
        Ok(()) => finish_install(&cli, port, trusted, "is installed", step, auto_on, routing_on),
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

