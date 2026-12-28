use super::*;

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


mod install;
mod rotate;

pub(crate) use install::*;
pub(crate) use rotate::*;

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

