use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::{
    Backend, Job, Msg, Outcome, Prefs, ProxySpec, Report, TRUSTED_ETHERNET, TRUSTED_WIFI,
    ensure_socks_proxy_bridge, prefs_path, proxy_listening, route_proxy_clear,
    route_proxy_set_warp, stop_bridges, trusted_mask_label,
};
use crate::rotation_guard;
use crate::usage::probe::{self as usage_probe, Usage};

#[cfg(windows)]
const GA_URL: &str = "https://downloads.cloudflareclient.com/v1/download/windows/ga";
#[cfg(windows)]
const MSI_NAME: &str = "skuycode-cloudflare-warp.msi";
const TRACE_URL: &str = "https://www.cloudflare.com/cdn-cgi/trace";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Shown when WARP is connected at the service level but its tunnel is not carrying traffic.
pub(crate) const WARP_TUNNEL_GUIDANCE: &str = "WARP can report Connected while its tunnel is stuck (HTTP 502) or its local proxy port is taken by another program. Repair WARP restarts the Cloudflare WARP service, reapplies Proxy mode, reconnects and verifies a real WARP trace. If it still fails, toggle WARP off and on, check your firewall or VPN, or switch networks (for example a phone hotspot).";

pub(super) fn run_job(job: Job, prefs: Prefs, step: &dyn Fn(Msg)) -> Outcome {
    let outcome = match &job {
        Job::Status => job_status(prefs.clone(), step),
        Job::Rotate { .. } => job_rotate(prefs.clone(), step),
        Job::Install => job_install(prefs.clone(), step),
        Job::Repair => job_repair(prefs.clone(), step),
        Job::Enable => job_enable(prefs.clone(), step),
        Job::Deactivate { restore_trusted } => job_deactivate(&prefs, step, *restore_trusted),
    };
    // Keep the cached "WARP installed and not managed" answer fresh after any job that may have
    // installed, registered or repaired Cloudflare WARP (never on the UI thread).
    let touches_warp = match &job {
        Job::Install | Job::Rotate { .. } | Job::Status => true,
        Job::Enable | Job::Repair => prefs.backend == Backend::Warp,
        _ => false,
    };
    if touches_warp {
        refresh_warp_auto();
    }
    outcome
}

fn fail_outcome(summary: impl Into<String>, report: Option<Report>) -> Outcome {
    Outcome {
        ok: false,
        summary: summary.into(),
        report,
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
    }
}

fn step_text(step: &dyn Fn(Msg), line: impl Into<String>) {
    step(Msg::Step(line.into()));
}

fn hidden_command(program: &str) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

fn run_full(program: &str, args: &[&str]) -> (Option<i32>, String, String) {
    match hidden_command(program).args(args).output() {
        Ok(out) => (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ),
        Err(err) => (None, String::new(), err.to_string()),
    }
}

fn run(program: &str, args: &[&str]) -> (bool, String) {
    let (code, stdout, stderr) = run_full(program, args);
    (code == Some(0), format!("{stdout}{stderr}"))
}

fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

pub(crate) fn resolve_cli() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            candidates.push(PathBuf::from(pf).join("Cloudflare").join("Cloudflare WARP").join("warp-cli.exe"));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles(x86)") {
            candidates.push(PathBuf::from(pf).join("Cloudflare").join("Cloudflare WARP").join("warp-cli.exe"));
        }
        if let Some(la) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(la).join("Cloudflare").join("Cloudflare WARP").join("warp-cli.exe"));
        }
    }
    #[cfg(not(windows))]
    candidates.extend([
        PathBuf::from("/Applications/Cloudflare WARP.app/Contents/Resources/warp-cli"),
        PathBuf::from("/usr/local/bin/warp-cli"),
        PathBuf::from("/opt/homebrew/bin/warp-cli"),
        PathBuf::from("/usr/bin/warp-cli"),
    ]);
    for path in &candidates {
        if path.is_file() {
            return Some(path.clone());
        }
    }
    let finder = if cfg!(windows) { "where" } else { "which" };
    let (ok, out) = run(finder, &["warp-cli"]);
    if ok {
        if let Some(line) = out.lines().map(str::trim).find(|l| !l.is_empty()) {
            let path = PathBuf::from(line);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

mod backends;
mod jobs;
pub(crate) mod pool;
mod probe;
mod recovery;
mod route;
mod tunnels;
mod warp;

pub(crate) use backends::*;
pub(crate) use jobs::*;
pub(crate) use probe::*;
pub(crate) use route::*;
pub(crate) use tunnels::*;
pub(crate) use warp::*;
