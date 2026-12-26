use super::*;

pub(crate) fn warp(cli: &Path, args: &[&str]) -> (bool, String) {
    let mut full: Vec<&str> = vec!["--accept-tos", "--no-ansi"];
    full.extend_from_slice(args);
    run(&cli.to_string_lossy(), &full)
}

pub(crate) fn warp_json(cli: &Path, args: &[&str]) -> Option<Value> {
    let mut full: Vec<&str> = vec!["--accept-tos", "--no-ansi", "-j"];
    full.extend_from_slice(args);
    let (code, stdout, _) = run_full(&cli.to_string_lossy(), &full);
    if code != Some(0) {
        return None;
    }
    let start = stdout.find('{')?;
    serde_json::from_str(&stdout[start..]).ok()
}

pub(crate) fn warp_connected(cli: &Path) -> bool {
    if let Some(status) = warp_json(cli, &["status"]) {
        return status["status"].as_str() == Some("Connected");
    }
    let (_, out) = warp(cli, &["status"]);
    out.contains("Connected") && !out.contains("Disconnected")
}

pub(crate) fn warp_managed(cli: &Path) -> Option<bool> {
    warp_json(cli, &["registration", "show"]).and_then(|v| v["managed"].as_bool())
}

pub(crate) fn warp_registered(cli: &Path) -> bool {
    if let Some(reg) = warp_json(cli, &["registration", "show"]) {
        return reg.get("id").and_then(Value::as_str).is_some_and(|v| !v.is_empty())
            || reg.get("device_id").and_then(Value::as_str).is_some_and(|v| !v.is_empty());
    }
    warp(cli, &["registration", "show"]).0
}

/// How Cloudflare WARP is currently configured to carry traffic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WarpMode {
    /// Local proxy mode, listening on the given loopback port while connected.
    Proxy(u16),
    /// System-wide or DNS-only mode name reported by `warp-cli settings`.
    Other(String),
}

pub(crate) fn warp_mode(cli: &Path) -> Option<WarpMode> {
    let settings = warp_json(cli, &["settings"])?;
    let s = &settings["settings"];
    let mode = s["operation_mode"].as_str().unwrap_or("");
    if mode == "proxy" {
        let port = s["proxy_port"]
            .as_u64()
            .filter(|port| (1..=65535).contains(port))
            .unwrap_or(40000) as u16;
        Some(WarpMode::Proxy(port))
    } else {
        Some(WarpMode::Other(mode.to_owned()))
    }
}

/// WARP "Trusted Networks" switches that auto-disconnect WARP on wired/wireless networks
/// (`warp-cli trusted ethernet|wifi`), read from the settings JSON.
pub(crate) fn trusted_blocked_flags(cli: &Path) -> u8 {
    let Some(settings) = warp_json(cli, &["settings"]) else { return 0 };
    let s = &settings["settings"];
    let mut flags = 0;
    if s["disable_for_ethernet"].as_bool() == Some(true) {
        flags |= super::TRUSTED_ETHERNET;
    }
    if s["disable_for_wifi"].as_bool() == Some(true) {
        flags |= super::TRUSTED_WIFI;
    }
    flags
}

/// Lets WARP stay connected on networks marked as trusted (where WARP would otherwise turn itself
/// off, which breaks wired Ethernet/household routers). Only settings currently blocking are
/// changed; returns a bitmask of what was switched off so it can be restored later.
pub(crate) fn unblock_trusted_warp(cli: &Path) -> u8 {
    let mut changed = 0;
    for (kind, flag) in [("ethernet", super::TRUSTED_ETHERNET), ("wifi", super::TRUSTED_WIFI)] {
        if trusted_blocked_flags(cli) & flag == 0 {
            continue;
        }
        let (ok, _) = warp(cli, &["trusted", kind, "disable"]);
        if ok {
            changed |= flag;
        }
    }
    changed
}

/// Restores WARP trusted-network toggles previously switched off by [`unblock_trusted_warp`].
pub(crate) fn restore_trusted_warp(cli: &Path, mask: u8) {
    for (kind, flag) in [("ethernet", super::TRUSTED_ETHERNET), ("wifi", super::TRUSTED_WIFI)] {
        if mask & flag != 0 {
            let _ = warp(cli, &["trusted", kind, "enable"]);
        }
    }
}

pub(crate) fn configure_proxy(cli: &Path, port: u16) -> Result<(), String> {
    let (mut mode_ok, _) = warp(cli, &["mode", "proxy"]);
    if !mode_ok {
        mode_ok = warp(cli, &["set-mode", "proxy"]).0;
    }
    let port_s = port.to_string();
    let (mut port_ok, _) = warp(cli, &["proxy", "port", &port_s]);
    if !port_ok {
        port_ok = warp(cli, &["set-proxy-port", &port_s]).0;
    }
    let settings = warp_json(cli, &["settings"])
        .ok_or_else(|| "Could not read Cloudflare WARP settings.".to_owned())?;
    let settings = &settings["settings"];
    let mode = settings["operation_mode"].as_str().unwrap_or("");
    let actual_port = settings["proxy_port"].as_u64().unwrap_or(0);
    if mode != "proxy" {
        return Err(if mode_ok {
            format!(
                "Cloudflare WARP is in '{}' mode instead of Proxy mode (it may be locked by your organization).",
                if mode.is_empty() { "unknown" } else { mode }
            )
        } else {
            "Cloudflare WARP could not be switched to Proxy mode (it may be locked by your organization).".into()
        });
    }
    if actual_port != u64::from(port) {
        return Err(if port_ok {
            format!("Cloudflare WARP is listening on port {actual_port}, not {port}.")
        } else {
            format!("Cloudflare WARP did not accept local proxy port {port}.")
        });
    }
    Ok(())
}

/// Applies local proxy mode and port, retrying once after a short pause because the WARP
/// daemon can briefly reject settings right after a fresh registration.
pub(crate) fn configure_proxy_retry(cli: &Path, port: u16) -> Result<(), String> {
    if configure_proxy(cli, port).is_err() {
        sleep_ms(1_200);
        configure_proxy(cli, port)?;
    }
    Ok(())
}

pub(crate) fn curl_program() -> &'static str {
    if cfg!(windows) { "curl.exe" } else { "curl" }
}

/// Whether a process name belongs to Cloudflare WARP's local proxy daemon.
pub(crate) fn is_warp_owner(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.contains("warp")
}

/// Parses `netstat -ano` output and returns the PID of the process listening on TCP `port`.
#[cfg(windows)]
pub(crate) fn listening_pid(netstat: &str, port: u16) -> Option<u32> {
    let suffix = format!(":{port}");
    for line in netstat.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 || !cols[0].eq_ignore_ascii_case("TCP") {
            continue;
        }
        let local = cols[1];
        let foreign = cols[2];
        if !foreign.ends_with(":0") || !local.ends_with(&suffix) {
            continue;
        }
        if let Ok(pid) = cols[cols.len() - 1].parse::<u32>() {
            return Some(pid);
        }
    }
    None
}

#[cfg(windows)]
pub(crate) fn process_name(pid: u32) -> String {
    let filter = format!("PID eq {pid}");
    let (_, out, _) = run_full("tasklist", &["/FI", &filter, "/FO", "CSV", "/NH"]);
    for line in out.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix('"')
            && let Some(end) = rest.find('"')
        {
            return rest[..end].to_owned();
        }
    }
    String::new()
}

#[cfg(target_os = "linux")]
pub(crate) fn process_name(pid: u32) -> String {
    if let Ok(name) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
        let name = name.trim();
        if !name.is_empty() {
            return name.to_owned();
        }
    }
    let (_, out, _) = run_full("ps", &["-o", "comm=", "-p", &pid.to_string()]);
    out.lines().next().unwrap_or("").trim().to_owned()
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub(crate) fn process_name(pid: u32) -> String {
    let (_, out, _) = run_full("ps", &["-o", "comm=", "-p", &pid.to_string()]);
    out.lines().next().unwrap_or("").trim().to_owned()
}

/// Extracts the first PID from an `ss -ltnp` process column such as
/// `users:(("warp-svc",pid=1234,fd=8))`.
#[cfg(target_os = "linux")]
pub(crate) fn pid_from_ss_users(users: &str) -> Option<u32> {
    let start = users.find("pid=")? + 4;
    let digits: String = users[start..].chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Parses `ss -ltnp` output and returns the PID of the process listening on TCP `port`.
#[cfg(target_os = "linux")]
pub(crate) fn listening_pid_ss(ss: &str, port: u16) -> Option<u32> {
    let suffix = format!(":{port}");
    for line in ss.lines() {
        let mut cols = line.split_whitespace();
        let Some(state) = cols.next() else { continue };
        // The header row has non-numeric queue columns; only listening sockets count.
        if !state.eq_ignore_ascii_case("LISTEN") {
            continue;
        }
        let Some(_recv) = cols.next() else { continue };
        let Some(_send) = cols.next() else { continue };
        let Some(local) = cols.next() else { continue };
        if !local.ends_with(&suffix) {
            continue;
        }
        if let Some(users) = cols.find(|col| col.starts_with("users:"))
            && let Some(pid) = pid_from_ss_users(users)
        {
            return Some(pid);
        }
    }
    None
}

/// Identifies the process listening on loopback TCP `port` (Windows `netstat -ano`, Linux
/// `ss -ltnp` with an `lsof` fallback).
pub(crate) fn port_owner(port: u16) -> String {
    #[cfg(windows)]
    {
        let (_, out, _) = run_full("netstat", &["-ano"]);
        if let Some(pid) = listening_pid(&out, port) {
            let name = process_name(pid);
            if name.is_empty() {
                return format!("PID {pid}");
            }
            return format!("{name} (PID {pid})");
        }
    }
    #[cfg(target_os = "linux")]
    {
        let (_, out, _) = run_full("ss", &["-ltnp"]);
        if let Some(pid) = listening_pid_ss(&out, port) {
            let name = process_name(pid);
            if name.is_empty() {
                return format!("PID {pid}");
            }
            return format!("{name} (PID {pid})");
        }
        let port_s = port.to_string();
        let (_, out, _) = run_full("lsof", &["-nP", &format!("-iTCP:{port_s}"), "-sTCP:LISTEN", "-t"]);
        if let Some(pid) = out.lines().find_map(|line| line.trim().parse::<u32>().ok()) {
            let name = process_name(pid);
            if name.is_empty() {
                return format!("PID {pid}");
            }
            return format!("{name} (PID {pid})");
        }
    }
    #[cfg(all(not(windows), not(target_os = "linux")))]
    let _ = port;
    String::new()
}

pub(crate) fn base_report(cli: Option<&Path>, fallback_port: u16) -> Report {
    let mut report = Report { backend: "warp".into(), port: fallback_port, ..Report::default() };
    let Some(cli) = cli else { return report };
    report.cli = Some(cli.to_string_lossy().into_owned());
    let (_, version_out) = run(&cli.to_string_lossy(), &["--version"]);
    report.version = version_out
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .trim_start_matches("warp-cli")
        .trim()
        .to_owned();
    if let Some(settings) = warp_json(cli, &["settings"]) {
        let s = &settings["settings"];
        let mode = s["operation_mode"].as_str().unwrap_or("").to_owned();
        if let Some(port) = s["proxy_port"].as_u64()
            && (1..=65535).contains(&port)
        {
            report.port = port as u16;
        }
        report.mode = if mode == "proxy" {
            format!("Proxy · 127.0.0.1:{}", report.port)
        } else if mode.is_empty() {
            "Unknown".to_owned()
        } else {
            mode
        };
    }
    report.connected = warp_connected(cli);
    report.managed = warp_managed(cli) == Some(true);
    report.listening = super::proxy_listening(report.port);
    report.port_owner = port_owner(report.port);
    if !report.connected {
        let blocked = trusted_blocked_flags(cli);
        if blocked != 0 {
            report.detail = format!(
                "Cloudflare WARP is set to turn off on {} networks (Trusted Networks). Turn Routing on and SKUYCODE switches that off while routing is in use.",
                super::trusted_mask_label(blocked)
            );
        }
    }
    report
}

pub(crate) fn probe_report(report: &mut Report) {
    if !report.mode.starts_with("Proxy") {
        report.tunnel = "DOWN · WARP is not in local proxy mode".into();
        if report.connected {
            report.detail =
                "WARP is connected but not in local proxy mode, so there is no local proxy to route through."
                    .into();
        }
        return;
    }
    if !report.listening {
        report.tunnel = format!("DOWN · nothing is listening on 127.0.0.1:{}", report.port);
        if !report.connected {
            report.detail = format!(
                "WARP is not connected, so 127.0.0.1:{} is not carrying traffic.",
                report.port
            );
            return;
        }
        if report.port_owner.is_empty() {
            report.detail = format!(
                "WARP reports Connected, but its local proxy is not listening on 127.0.0.1:{}. The tunnel is stuck; use Repair WARP.",
                report.port
            );
        } else {
            report.detail = format!(
                "WARP reports Connected, but 127.0.0.1:{} is not answering (port owner: {}). The tunnel is stuck; use Repair WARP.",
                report.port, report.port_owner
            );
        }
        return;
    }
    if !report.port_owner.is_empty() && !is_warp_owner(&report.port_owner) {
        report.tunnel = format!("DOWN · port {} is owned by {}", report.port, report.port_owner);
        report.detail = format!(
            "Port {} is taken by {} instead of Cloudflare WARP. Close that program or change the WARP proxy port, then reconnect.",
            report.port, report.port_owner
        );
        return;
    }
    if !report.connected {
        report.tunnel = format!("DOWN · WARP is not connected (something is listening on {})", report.port);
        report.detail = format!(
            "WARP is not connected, so 127.0.0.1:{} is not carrying traffic.",
            report.port
        );
        return;
    }
    match probe_route(
        Route::Proxy(report.port),
        Instant::now() + Duration::from_secs(6),
        Duration::from_secs(3),
    ) {
        Ok(trace) => {
            report.ip = trace.ip;
            report.warp = trace.warp;
            if trace_ok(&report.ip, &report.warp) {
                report.tunnel_ok = true;
                report.tunnel = "OK".into();
            } else {
                report.tunnel = format!(
                    "DOWN · proxy answers but traffic is not going through WARP (warp={})",
                    if report.warp.is_empty() { "missing" } else { &report.warp }
                );
                report.detail = format!(
                    "Traffic passed through 127.0.0.1:{} but not through Cloudflare WARP (warp={}).",
                    report.port,
                    if report.warp.is_empty() { "missing" } else { &report.warp }
                );
            }
        }
        Err(err) => {
            report.tunnel = "DOWN · proxy answers but the WARP trace fails".into();
            report.detail = sentence(&err);
        }
    }
}

pub(crate) fn collect_report(cli: Option<&Path>, fallback_port: u16) -> Report {
    let mut report = base_report(cli, fallback_port);
    if report.cli.is_some() {
        probe_report(&mut report);
    }
    report
}
