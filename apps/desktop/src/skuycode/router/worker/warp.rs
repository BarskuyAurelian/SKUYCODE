use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};

/// Cached WARP availability for automatic recovery: 0 unknown, 1 installed and not managed,
/// 2 unavailable (not installed or managed by an organization). Kept out of the UI thread's
/// per-frame path because resolving `warp-cli` and reading its registration spawns processes.
static WARP_AUTO: AtomicU8 = AtomicU8::new(0);

/// Whether Cloudflare WARP is installed and not organization-managed, so the automatic recovery
/// orchestrator can use the WARP branch. WARP not installed skips the branch immediately.
pub(crate) fn warp_auto_allowed() -> bool {
    match WARP_AUTO.load(Ordering::Relaxed) {
        1 => true,
        2 => false,
        _ => {
            let allowed = resolve_cli().is_some_and(|cli| warp_managed(&cli) != Some(true));
            WARP_AUTO.store(if allowed { 1 } else { 2 }, Ordering::Relaxed);
            allowed
        }
    }
}

/// Re-evaluates the cached WARP availability; call from worker threads after WARP-related jobs
/// (install, status, repair) so a new install or a changed registration is picked up.
pub(crate) fn refresh_warp_auto() {
    WARP_AUTO.store(0, Ordering::Relaxed);
    invalidate_snapshot_only();
    let _ = warp_auto_allowed();
}

/// Short-lived single snapshot of the `warp-cli` queries a status/report cycle needs. Every job
/// used to spawn `warp-cli` again for version, settings, status, registration and trusted flags;
/// one snapshot (still invalidated by any mutating command) keeps a cycle to a single pass.
const SNAPSHOT_TTL_MS: i64 = 1_800;
const PORT_OWNER_TTL_MS: i64 = 2_000;

#[derive(Clone)]
struct WarpSnapshot {
    cli: PathBuf,
    at: i64,
    version: String,
    settings: Option<Value>,
    status: Option<Value>,
    status_text: String,
    registration: Option<Value>,
    registration_ok: bool,
}

static SNAPSHOT: Mutex<Option<WarpSnapshot>> = Mutex::new(None);
static PORT_OWNER: Mutex<Option<(u16, i64, String)>> = Mutex::new(None);

fn invalidate_snapshot_only() {
    if let Ok(mut guard) = SNAPSHOT.lock() {
        *guard = None;
    }
}

/// Drops the cached snapshot and port-owner lookup after any mutating `warp-cli` call or external
/// state change.
pub(crate) fn invalidate_warp_caches() {
    invalidate_snapshot_only();
    if let Ok(mut guard) = PORT_OWNER.lock() {
        *guard = None;
    }
}

fn warp_raw(cli: &Path, args: &[&str]) -> (bool, String) {
    let mut full: Vec<&str> = vec!["--accept-tos", "--no-ansi"];
    full.extend_from_slice(args);
    run(&cli.to_string_lossy(), &full)
}

fn warp_json_raw(cli: &Path, args: &[&str]) -> Option<Value> {
    let mut full: Vec<&str> = vec!["--accept-tos", "--no-ansi", "-j"];
    full.extend_from_slice(args);
    let (code, stdout, _) = run_full(&cli.to_string_lossy(), &full);
    if code != Some(0) {
        return None;
    }
    let start = stdout.find('{')?;
    serde_json::from_str(&stdout[start..]).ok()
}

pub(crate) fn warp(cli: &Path, args: &[&str]) -> (bool, String) {
    let out = warp_raw(cli, args);
    // Any command routed through here may change WARP state (connect, registration, settings),
    // so the next status read must be fresh.
    invalidate_warp_caches();
    out
}

pub(crate) fn warp_json(cli: &Path, args: &[&str]) -> Option<Value> {
    let out = warp_json_raw(cli, args);
    invalidate_warp_caches();
    out
}

fn load_snapshot(cli: &Path, previous_version: Option<String>) -> WarpSnapshot {
    let at = rotation_guard::now_ms();
    let version = match previous_version.filter(|version| !version.is_empty()) {
        Some(version) => version,
        None => {
            let (_, stdout, _) = run_full(&cli.to_string_lossy(), &["--version"]);
            stdout
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .trim_start_matches("warp-cli")
                .trim()
                .to_owned()
        }
    };
    let settings = warp_json_raw(cli, &["settings"]);
    let status = warp_json_raw(cli, &["status"]);
    let status_text = if status.is_some() {
        String::new()
    } else {
        warp_raw(cli, &["status"]).1
    };
    let registration = warp_json_raw(cli, &["registration", "show"]);
    let registration_ok = if registration.is_some() {
        true
    } else {
        warp_raw(cli, &["registration", "show"]).0
    };
    WarpSnapshot {
        cli: cli.to_path_buf(),
        at,
        version,
        settings,
        status,
        status_text,
        registration,
        registration_ok,
    }
}

fn snapshot_for(cli: &Path, force: bool) -> WarpSnapshot {
    let now = rotation_guard::now_ms();
    let previous_version = {
        let guard = SNAPSHOT.lock().unwrap_or_else(|poison| poison.into_inner());
        match guard.as_ref() {
            Some(snapshot) if snapshot.cli == cli => {
                if !force && now.saturating_sub(snapshot.at) < SNAPSHOT_TTL_MS {
                    return snapshot.clone();
                }
                Some(snapshot.version.clone())
            }
            _ => None,
        }
    };
    let loaded = load_snapshot(cli, previous_version);
    let mut guard = SNAPSHOT.lock().unwrap_or_else(|poison| poison.into_inner());
    *guard = Some(loaded.clone());
    loaded
}

fn refresh_snapshot(cli: &Path) -> WarpSnapshot {
    snapshot_for(cli, true)
}

impl WarpSnapshot {
    fn connected(&self) -> bool {
        if let Some(status) = &self.status {
            return status["status"].as_str() == Some("Connected");
        }
        self.status_text.contains("Connected") && !self.status_text.contains("Disconnected")
    }

    fn managed(&self) -> Option<bool> {
        self.registration
            .as_ref()
            .and_then(|value| value["managed"].as_bool())
    }

    fn registered(&self) -> bool {
        if let Some(reg) = &self.registration {
            return reg.get("id").and_then(Value::as_str).is_some_and(|value| !value.is_empty())
                || reg.get("device_id").and_then(Value::as_str).is_some_and(|value| !value.is_empty());
        }
        self.registration_ok
    }

    fn mode(&self) -> Option<WarpMode> {
        let settings = self.settings.as_ref()?;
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

    fn trusted_flags(&self) -> u8 {
        let Some(settings) = self.settings.as_ref() else { return 0 };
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
}

/// Fresh status check used while waiting for a connect/disconnect command to take effect; it
/// bypasses the snapshot cache so a quick poll never reads a stale state.
pub(crate) fn warp_connected_uncached(cli: &Path) -> bool {
    if let Some(status) = warp_json_raw(cli, &["status"]) {
        return status["status"].as_str() == Some("Connected");
    }
    let (_, out) = warp_raw(cli, &["status"]);
    out.contains("Connected") && !out.contains("Disconnected")
}

pub(crate) fn warp_connected(cli: &Path) -> bool {
    snapshot_for(cli, false).connected()
}

pub(crate) fn warp_managed(cli: &Path) -> Option<bool> {
    snapshot_for(cli, false).managed()
}

pub(crate) fn warp_registered(cli: &Path) -> bool {
    snapshot_for(cli, false).registered()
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
    snapshot_for(cli, false).mode()
}

/// WARP "Trusted Networks" switches that auto-disconnect WARP on wired/wireless networks
/// (`warp-cli trusted ethernet|wifi`), read from the cached settings snapshot.
pub(crate) fn trusted_blocked_flags(cli: &Path) -> u8 {
    snapshot_for(cli, false).trusted_flags()
}

/// Lets WARP stay connected on networks marked as trusted (where WARP would otherwise turn itself
/// off, which breaks wired Ethernet/household routers). Only settings currently blocking are
/// changed; returns a bitmask of what was switched off so it can be restored later.
pub(crate) fn unblock_trusted_warp(cli: &Path) -> u8 {
    let mut changed = 0;
    let mut blocked = trusted_blocked_flags(cli);
    for (kind, flag) in [("ethernet", super::TRUSTED_ETHERNET), ("wifi", super::TRUSTED_WIFI)] {
        if blocked & flag == 0 {
            continue;
        }
        let (ok, _) = warp(cli, &["trusted", kind, "disable"]);
        if ok {
            changed |= flag;
            blocked &= !flag;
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
    let current = warp_mode(cli);
    if current == Some(WarpMode::Proxy(port)) {
        return Ok(());
    }
    let need_mode = !matches!(current, Some(WarpMode::Proxy(_)));
    let mut mode_ok = true;
    if need_mode {
        mode_ok = warp(cli, &["mode", "proxy"]).0;
        if !mode_ok {
            mode_ok = warp(cli, &["set-mode", "proxy"]).0;
        }
    }
    let port_s = port.to_string();
    let mut port_ok = warp(cli, &["proxy", "port", &port_s]).0;
    if !port_ok {
        port_ok = warp(cli, &["set-proxy-port", &port_s]).0;
    }
    let snapshot = refresh_snapshot(cli);
    let Some(settings) = snapshot.settings.as_ref() else {
        return Err("Could not read Cloudflare WARP settings.".to_owned());
    };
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
        sleep_ms(500);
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

/// Uncache port-owner lookup (spawns `netstat`/`tasklist` or `ss`/`ps` on demand).
fn detect_port_owner(port: u16) -> String {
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

/// Identifies the process listening on loopback TCP `port`, cached for a short window so one
/// UI/report cycle never runs `netstat` and `tasklist` repeatedly.
pub(crate) fn port_owner(port: u16) -> String {
    let now = rotation_guard::now_ms();
    {
        let guard = PORT_OWNER.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some((cached_port, at, name)) = guard.as_ref()
            && *cached_port == port
            && now.saturating_sub(*at) < PORT_OWNER_TTL_MS
        {
            return name.clone();
        }
    }
    let name = detect_port_owner(port);
    let mut guard = PORT_OWNER.lock().unwrap_or_else(|poison| poison.into_inner());
    *guard = Some((port, now, name.clone()));
    name
}

pub(crate) fn base_report(cli: Option<&Path>, fallback_port: u16) -> Report {
    let mut report = Report { backend: "warp".into(), port: fallback_port, ..Report::default() };
    let Some(cli) = cli else { return report };
    report.cli = Some(cli.to_string_lossy().into_owned());
    let snapshot = snapshot_for(cli, false);
    report.version = snapshot.version.clone();
    match snapshot.mode() {
        Some(WarpMode::Proxy(port)) => {
            report.port = port;
            report.mode = format!("Proxy · 127.0.0.1:{port}");
        }
        Some(WarpMode::Other(mode)) => {
            report.mode = if mode.is_empty() { "Unknown".to_owned() } else { mode };
        }
        None => {}
    }
    report.connected = snapshot.connected();
    report.managed = snapshot.managed() == Some(true);
    report.listening = super::proxy_listening(report.port);
    if report.listening {
        report.port_owner = port_owner(report.port);
    }
    if !report.connected {
        let blocked = snapshot.trusted_flags();
        if blocked != 0 {
            report.detail = format!(
                "Cloudflare WARP is set to turn off on {} networks (Trusted Networks). Turn Routing on and SKUYCODE switches that off while routing is in use.",
                super::trusted_mask_label(blocked)
            );
        }
    }
    report
}

fn precheck_tunnel(report: &mut Report) -> bool {
    if !report.mode.starts_with("Proxy") {
        report.tunnel = "DOWN · WARP is not in local proxy mode".into();
        if report.connected {
            report.detail =
                "WARP is connected but not in local proxy mode, so there is no local proxy to route through."
                    .into();
        }
        return false;
    }
    if !report.listening {
        report.tunnel = format!("DOWN · nothing is listening on 127.0.0.1:{}", report.port);
        if !report.connected {
            report.detail = format!(
                "WARP is not connected, so 127.0.0.1:{} is not carrying traffic.",
                report.port
            );
            return false;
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
        return false;
    }
    if !report.port_owner.is_empty() && !is_warp_owner(&report.port_owner) {
        report.tunnel = format!("DOWN · port {} is owned by {}", report.port, report.port_owner);
        report.detail = format!(
            "Port {} is taken by {} instead of Cloudflare WARP. Close that program or change the WARP proxy port, then reconnect.",
            report.port, report.port_owner
        );
        return false;
    }
    if !report.connected {
        report.tunnel = format!("DOWN · WARP is not connected (something is listening on {})", report.port);
        report.detail = format!(
            "WARP is not connected, so 127.0.0.1:{} is not carrying traffic.",
            report.port
        );
        return false;
    }
    true
}

fn apply_trace(report: &mut Report, trace: &Trace) {
    report.ip = trace.ip.clone();
    report.warp = trace.warp.clone();
    if !trace_ok(&report.ip, &report.warp) {
        report.tunnel_ok = false;
        report.tunnel = format!(
            "DOWN · proxy answers but traffic is not going through WARP (warp={})",
            if report.warp.is_empty() { "missing" } else { &report.warp }
        );
        report.detail = format!(
            "Traffic passed through 127.0.0.1:{} but not through Cloudflare WARP (warp={}).",
            report.port,
            if report.warp.is_empty() { "missing" } else { &report.warp }
        );
    } else if trace.too_slow() {
        report.tunnel_ok = false;
        report.tunnel = format!("DOWN · WARP trace too slow ({} ms)", trace.latency_ms);
        report.detail = format!(
            "Cloudflare WARP answered too slowly ({} ms > {} ms).",
            trace.latency_ms, WARP_CANDIDATE_MAX_MS
        );
    } else {
        report.tunnel_ok = true;
        report.tunnel = "OK".into();
    }
}

fn apply_probe_error(report: &mut Report, err: &str) {
    report.tunnel_ok = false;
    report.tunnel = "DOWN · proxy answers but the WARP trace fails".into();
    report.detail = sentence(err);
}

pub(crate) fn probe_report(report: &mut Report) {
    if !precheck_tunnel(report) {
        return;
    }
    match probe_route(
        Route::Proxy(report.port),
        Instant::now() + Duration::from_secs(5),
        Duration::from_millis(2_500),
    ) {
        Ok(trace) => apply_trace(report, &trace),
        Err(err) => apply_probe_error(report, &err),
    }
}

pub(crate) fn collect_report(cli: Option<&Path>, fallback_port: u16) -> Report {
    let mut report = base_report(cli, fallback_port);
    if report.cli.is_some() {
        probe_report(&mut report);
    }
    report
}

/// Builds a failed report from a probe/verification error without running another probe round.
pub(crate) fn collect_report_error(cli: Option<&Path>, fallback_port: u16, err: &str) -> Report {
    let mut report = base_report(cli, fallback_port);
    if report.cli.is_some() {
        apply_probe_error(&mut report, err);
    }
    report
}

/// Builds a report from an existing verification verdict without probing again.
pub(crate) fn collect_report_verdict(
    cli: Option<&Path>,
    fallback_port: u16,
    verdict: &Verdict,
) -> Report {
    let mut report = base_report(cli, fallback_port);
    if report.cli.is_some() && precheck_tunnel(&mut report) {
        if verdict.trace.is_complete() {
            apply_trace(&mut report, &verdict.trace);
        } else {
            let err = if verdict.detail.is_empty() {
                "the route probe failed"
            } else {
                verdict.detail.as_str()
            };
            apply_probe_error(&mut report, err);
        }
    }
    report
}
