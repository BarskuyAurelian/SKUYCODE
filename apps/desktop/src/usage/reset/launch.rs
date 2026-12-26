use super::*;

pub(super) fn spawn(s: &App) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        spawn_windows(s)
    }
    #[cfg(target_os = "linux")]
    {
        spawn_linux(s)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = s;
        Err("Reset usage is available on Windows and Linux only.".to_owned())
    }
}

#[cfg(target_os = "windows")]
fn spawn_windows(s: &App) -> Result<(), String> {
    use std::process::{Command, Stdio};

    let data = crate::dirs::data().ok_or_else(|| "The SKUYCODE data folder is not available.".to_owned())?;
    std::fs::create_dir_all(&data).map_err(|e| format!("Could not prepare the reset markers: {e}"))?;
    let pending_path = data.join(PENDING_FILE);
    let result_path = data.join(RESULT_FILE);
    let continue_path = data.join(CONTINUE_FILE);

    let session = match &*s.route {
        Route::Session { id, .. } => Some(id.clone()),
        _ => None,
    };
    let pending = json!({ "startedAt": *s.now_ms, "session": session });
    std::fs::write(&pending_path, pending.to_string()).map_err(|e| format!("Could not write the reset marker: {e}"))?;
    let _ = std::fs::remove_file(&result_path);
    let _ = std::fs::remove_file(&continue_path);

    let exe = std::env::current_exe().map_err(|e| format!("Could not locate SKUYCODE: {e}"))?;
    let cwd = std::env::current_dir().map_err(|e| format!("Could not locate the working directory: {e}"))?;
    let restart_args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let probe = crate::servers::sidecar::probe_binary();
    let warp_cli = std::env::var("WARP_CLI").unwrap_or_default();
    let config = json!({
        "appPid": std::process::id(),
        "probeCli": probe.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        "restartExe": exe.to_string_lossy().into_owned(),
        "restartArgs": restart_args,
        "restartCwd": cwd.to_string_lossy().into_owned(),
        "resultPath": result_path.to_string_lossy().into_owned(),
        "warpCli": warp_cli,
    });
    let config_path = std::env::temp_dir().join(format!("skuycode-usage-reset-{}.json", std::process::id()));
    let script_path = std::env::temp_dir().join(format!("skuycode-usage-reset-{}.ps1", std::process::id()));
    if let Err(e) = std::fs::write(&config_path, config.to_string()) {
        let _ = std::fs::remove_file(&pending_path);
        return Err(format!("Could not write the reset configuration: {e}"));
    }

    let restart_line = restart_args
        .iter()
        .map(|arg| windows_argument(arg))
        .collect::<Vec<_>>()
        .join(" ");
    let script = supervisor_script(&exe, &config_path, &result_path, &cwd, &restart_line);
    let mut bytes = Vec::with_capacity(script.len() + 3);
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes.extend_from_slice(script.as_bytes());
    if let Err(e) = std::fs::write(&script_path, bytes) {
        let _ = std::fs::remove_file(&pending_path);
        let _ = std::fs::remove_file(&config_path);
        return Err(format!("Could not write the reset supervisor: {e}"));
    }

    let mut cmd = Command::new("cmd.exe");
    cmd.arg("/c")
        .arg("start")
        .arg("")
        .arg("powershell.exe")
        .arg("-NoLogo")
        .arg("-NoProfile")
        .arg("-ExecutionPolicy")
        .arg("Bypass")
        .arg("-File")
        .arg(&script_path);
    if let Ok(cwd) = std::env::current_dir() {
        cmd.current_dir(cwd);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    match cmd.spawn() {
        Ok(_) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&pending_path);
            let _ = std::fs::remove_file(&config_path);
            let _ = std::fs::remove_file(&script_path);
            Err(format!("Could not open the reset console: {e}"))
        }
    }
}

/// Linux Reset usage launch: writes the same markers and worker config as Windows, then starts
/// the POSIX-shell supervisor in its own session so it survives this app quitting.
#[cfg(target_os = "linux")]
fn spawn_linux(s: &App) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let data = crate::dirs::data().ok_or_else(|| "The SKUYCODE data folder is not available.".to_owned())?;
    std::fs::create_dir_all(&data).map_err(|e| format!("Could not prepare the reset markers: {e}"))?;
    let pending_path = data.join(PENDING_FILE);
    let result_path = data.join(RESULT_FILE);
    let continue_path = data.join(CONTINUE_FILE);

    let session = match &*s.route {
        Route::Session { id, .. } => Some(id.clone()),
        _ => None,
    };
    let pending = json!({ "startedAt": *s.now_ms, "session": session });
    std::fs::write(&pending_path, pending.to_string()).map_err(|e| format!("Could not write the reset marker: {e}"))?;
    let _ = std::fs::remove_file(&result_path);
    let _ = std::fs::remove_file(&continue_path);

    let exe = std::env::current_exe().map_err(|e| format!("Could not locate SKUYCODE: {e}"))?;
    let cwd = std::env::current_dir().map_err(|e| format!("Could not locate the working directory: {e}"))?;
    let restart_args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let probe = crate::servers::sidecar::probe_binary();
    let warp_cli = std::env::var("WARP_CLI").unwrap_or_default();
    let config = json!({
        "appPid": std::process::id(),
        "probeCli": probe.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        "restartExe": exe.to_string_lossy().into_owned(),
        "restartArgs": restart_args,
        "restartCwd": cwd.to_string_lossy().into_owned(),
        "resultPath": result_path.to_string_lossy().into_owned(),
        "warpCli": warp_cli,
    });
    let config_path = std::env::temp_dir().join(format!("skuycode-usage-reset-{}.json", std::process::id()));
    let script_path = std::env::temp_dir().join(format!("skuycode-usage-reset-{}.sh", std::process::id()));
    if let Err(e) = std::fs::write(&config_path, config.to_string()) {
        let _ = std::fs::remove_file(&pending_path);
        return Err(format!("Could not write the reset configuration: {e}"));
    }

    let script = supervisor_script_linux(&exe, &config_path, &result_path, &cwd, &restart_args);
    if let Err(e) = std::fs::write(&script_path, script) {
        let _ = std::fs::remove_file(&pending_path);
        let _ = std::fs::remove_file(&config_path);
        return Err(format!("Could not write the reset supervisor: {e}"));
    }

    let mut cmd = Command::new("sh");
    cmd.arg(&script_path).current_dir(&cwd);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Own process group so the supervisor and the worker survive this app exiting.
    cmd.process_group(0);
    match cmd.spawn() {
        Ok(_) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&pending_path);
            let _ = std::fs::remove_file(&config_path);
            let _ = std::fs::remove_file(&script_path);
            Err(format!("Could not open the reset console: {e}"))
        }
    }
}

/// POSIX-shell supervisor around the Rust worker: if the worker dies before writing a result,
/// record a failure and reopen SKUYCODE so the app is never left closed.
#[cfg(target_os = "linux")]
fn supervisor_script_linux(
    exe: &Path,
    config: &Path,
    result: &Path,
    cwd: &Path,
    restart_args: &[String],
) -> String {
    let exe = sh_quote(&exe.to_string_lossy());
    let config = sh_quote(&config.to_string_lossy());
    let result = sh_quote(&result.to_string_lossy());
    let cwd = sh_quote(&cwd.to_string_lossy());
    let args: String = restart_args.iter().map(|arg| format!(" {}", sh_quote(arg))).collect();
    format!(
        r#"#!/bin/sh
EXE={exe}
CFG={config}
RESULT={result}
CWD={cwd}
"$EXE" --usage-reset-worker "$CFG"
if [ ! -f "$RESULT" ]; then
  printf '{{"ok":false,"message":"The reset worker stopped before reporting a result.","finishedAt":%s000}}' "$(date +%s)" > "$RESULT"
  (cd "$CWD" && nohup "$EXE"{args} >/dev/null 2>&1 &)
  printf '\n  x The reset worker stopped unexpectedly. SKUYCODE was reopened.\n'
  sleep 15
fi
rm -f "$0"
"#
    )
}

#[cfg(target_os = "linux")]
fn sh_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// The tiny console supervisor around the Rust worker. If the worker ever dies before writing a
/// result (crash or killed process), this still records a failure and reopens SKUYCODE so the
/// app is never left closed.
#[cfg(target_os = "windows")]
fn supervisor_script(exe: &Path, config: &Path, result: &Path, cwd: &Path, restart_args: &str) -> String {
    let exe = ps_quote(&exe.to_string_lossy());
    let config = ps_quote(&config.to_string_lossy());
    let result = ps_quote(&result.to_string_lossy());
    let cwd = ps_quote(&cwd.to_string_lossy());
    let restart_args = ps_quote(restart_args);
    format!(
        r#"$ErrorActionPreference = 'SilentlyContinue'
try {{ $Host.UI.RawUI.WindowTitle = 'SKUYCODE - Reset usage' }} catch {{}}
$exe = {exe}
$cfg = {config}
$result = {result}
$restartArgs = {restart_args}
$workerArgs = '--usage-reset-worker "' + $cfg + '"'
Start-Process -FilePath $exe -ArgumentList $workerArgs -NoNewWindow -Wait
if (-not (Test-Path -LiteralPath $result)) {{
  $message = 'The reset worker stopped before reporting a result.'
  $payload = '{{"ok":false,"message":"' + $message + '","finishedAt":' + [int64]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) + '}}'
  [System.IO.File]::WriteAllText($result, $payload, (New-Object System.Text.UTF8Encoding($false)))
  try {{
    if ($restartArgs) {{
      Start-Process -FilePath $exe -ArgumentList $restartArgs -WorkingDirectory {cwd} | Out-Null
    }} else {{
      Start-Process -FilePath $exe -WorkingDirectory {cwd} | Out-Null
    }}
  }} catch {{}}
  Write-Host ''
  Write-Host '  x The reset worker stopped unexpectedly. SKUYCODE was reopened.' -ForegroundColor Red
  Start-Sleep -Seconds 15
}}
Remove-Item -LiteralPath $MyInvocation.MyCommand.Path -Force
"#
    )
}

#[cfg(target_os = "windows")]
fn ps_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(target_os = "windows")]
fn windows_argument(value: &str) -> String {
    if !value.chars().any(|c| c.is_whitespace() || c == '"') {
        return value.to_owned();
    }
    let mut result = String::from("\"");
    let mut backslashes = 0usize;
    for ch in value.chars() {
        if ch == '\\' {
            backslashes += 1;
            continue;
        }
        if ch == '"' {
            result.push_str(&"\\".repeat(backslashes * 2 + 1));
            result.push('"');
            backslashes = 0;
            continue;
        }
        result.push_str(&"\\".repeat(backslashes));
        result.push(ch);
        backslashes = 0;
    }
    result.push_str(&"\\".repeat(backslashes * 2));
    result.push('"');
    result
}
