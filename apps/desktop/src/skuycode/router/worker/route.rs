use super::*;

/// How long a WARP connect command may take to report Connected before giving up.
const WARP_CONNECT_WAIT: Duration = Duration::from_secs(12);
const WARP_CONNECT_POLL_MS: u64 = 400;
/// How long to wait for WARP's local proxy port to start listening after connecting.
const WARP_LISTEN_WAIT: Duration = Duration::from_secs(8);
const WARP_LISTEN_POLL_MS: u64 = 250;
/// Short trace budget for one WARP route verification round (kept to 3-5 seconds so a dead
/// tunnel reports back quickly).
pub(crate) const WARP_VERIFY_BUDGET: Duration = Duration::from_secs(5);
pub(crate) const WARP_VERIFY_EACH: Duration = Duration::from_millis(2_500);
/// Pause before the single allowed WARP reconnect when a connected tunnel does not pass traffic.
const WARP_RECONNECT_PAUSE_MS: u64 = 800;

/// Waits until WARP reports Connected, polling the uncached status so the wait ends as soon as
/// the daemon is up. Retries the connect command once after a short pause because the daemon can
/// briefly refuse it; an already connected client returns immediately.
pub(crate) fn connect_warp(cli: &Path) -> Result<(), String> {
    if warp_connected_uncached(cli) {
        return Ok(());
    }
    let (ok, first_out) = warp(cli, &["connect"]);
    if !ok {
        sleep_ms(WARP_CONNECT_POLL_MS * 2);
        let (retry_ok, retry_out) = warp(cli, &["connect"]);
        if !retry_ok {
            let out = if retry_out.trim().is_empty() { first_out } else { retry_out };
            return Err(format!("WARP refused to connect: {}", out.trim()));
        }
    }
    let deadline = Instant::now() + WARP_CONNECT_WAIT;
    loop {
        if warp_connected_uncached(cli) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            break;
        }
        sleep_ms(WARP_CONNECT_POLL_MS);
    }
    Err("WARP did not reach the connected state.".into())
}

/// Makes sure WARP is registered, in local proxy mode on `port`, connected, and listening.
/// Short-circuits as soon as the listener answers so a healthy tunnel costs no waiting.
pub(crate) fn ensure_proxy(cli: &Path, port: u16) -> Result<(), String> {
    if !warp_registered(cli) {
        let now = rotation_guard::now_ms();
        if let Some(cd) = rotation_guard::active(now) {
            return Err(format!("WARP is not registered. {}", rotation_guard::wait_message(&cd, now)));
        }
        let (ok, _) = warp(cli, &["registration", "new"]);
        if !ok {
            let now = rotation_guard::now_ms();
            let cd = rotation_guard::pause(rotation_guard::REGISTRATION_REFUSED, now);
            return Err(rotation_guard::wait_message(&cd, now));
        }
        rotation_guard::clear();
    }
    configure_proxy(cli, port)?;
    if !warp_connected(cli) {
        connect_warp(cli)?;
    }
    if super::proxy_listening(port) {
        return Ok(());
    }
    let deadline = Instant::now() + WARP_LISTEN_WAIT;
    loop {
        if super::proxy_listening(port) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            break;
        }
        sleep_ms(WARP_LISTEN_POLL_MS);
    }
    Err(format!("WARP connected, but its local proxy is not listening on 127.0.0.1:{port}."))
}

/// One bounded WARP trace check through the local proxy, with at most one clean reconnect when
/// WARP claims to be connected but traffic does not pass. Returns the port and final verdict.
pub(crate) fn verify_warp_route(cli: &Path, port: u16) -> (Verdict, bool) {
    let route = Route::Proxy(port);
    let mut verdict = verify_route(route.clone(), WARP_VERIFY_BUDGET, WARP_VERIFY_EACH);
    let mut reconnected = false;
    // A slow-but-working WARP tunnel is already confirmed reachable; reconnecting it only
    // drops live connections and wastes another full probe round, so leave it as a failure.
    let slow_warp = verdict.trace.is_warp() && verdict.trace.too_slow();
    if !verdict.route_ok() && !slow_warp && warp_connected_uncached(cli) {
        reconnected = true;
        let _ = warp(cli, &["disconnect"]);
        sleep_ms(WARP_RECONNECT_PAUSE_MS);
        match ensure_proxy(cli, port) {
            Ok(()) => {
                verdict = verify_route(route, WARP_VERIFY_BUDGET, WARP_VERIFY_EACH);
            }
            Err(err) => {
                verdict = Verdict {
                    detail: err,
                    ..verdict
                };
            }
        }
    }
    (verdict, reconnected)
}

/// Requests a fresh registration, which Cloudflare WARP replaces in place with a single
/// `registration new` call (the previous registration stays if Cloudflare refuses). No request is
/// made while the shared cooldown is active, and a refusal pauses every rotation path so
/// Cloudflare's registration limit is never hammered.
pub(crate) fn fresh_registration(cli: &Path) -> Result<(), String> {
    let now = rotation_guard::now_ms();
    if let Some(cd) = rotation_guard::active(now) {
        return Err(rotation_guard::wait_message(&cd, now));
    }
    let _ = warp(cli, &["disconnect"]);
    let (ok, _) = warp(cli, &["registration", "new"]);
    if ok {
        rotation_guard::clear();
        Ok(())
    } else {
        let now = rotation_guard::now_ms();
        let cd = rotation_guard::pause(rotation_guard::REGISTRATION_REFUSED, now);
        Err(rotation_guard::wait_message(&cd, now))
    }
}

/// Re-establishes WARP's local proxy and verifies a real WARP trace through it. `fallback_port`
/// is used when WARP is not already configured for proxy mode. Returns the verified port and
/// verdict so callers can build a report without probing the route a second time.
pub(crate) fn restore_warp_route_checked(
    cli: &Path,
    fallback_port: u16,
) -> Result<(u16, Verdict), String> {
    let port = match warp_mode(cli) {
        Some(WarpMode::Proxy(port)) => port,
        _ => fallback_port,
    };
    ensure_proxy(cli, port)?;
    let (verdict, _reconnected) = verify_warp_route(cli, port);
    if verdict.route_ok() {
        return Ok((port, verdict));
    }
    let detail = if verdict.detail.is_empty() {
        "no WARP trace arrived through the local proxy".to_owned()
    } else {
        verdict.detail.clone()
    };
    Err(format!(
        "Cloudflare WARP's proxy is listening on 127.0.0.1:{port}, but traffic did not pass through WARP ({detail})."
    ))
}

/// Restarts the Cloudflare WARP service (elevated where needed), waits for the daemon and then
/// restores and verifies the local proxy route.
pub(crate) fn repair_warp_route(cli: &Path, fallback_port: u16) -> Result<(u16, Verdict), String> {
    restart_warp_service()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if warp_json(cli, &["settings"]).is_some() {
            break;
        }
        if Instant::now() >= deadline {
            return Err(
                "The Cloudflare WARP service did not respond within 30 seconds after the restart.".into(),
            );
        }
        sleep_ms(800);
    }
    sleep_ms(1_500);
    restore_warp_route_checked(cli, fallback_port)
        .map_err(|err| format!("The Cloudflare WARP service restarted, but the tunnel still is not healthy: {err}"))
}

#[cfg(target_os = "linux")]
pub(crate) fn restart_warp_service() -> Result<(), String> {
    let (code, out, err) = run_elevated_output("systemctl", &["restart", "warp-svc"])?;
    if code == Some(0) {
        return Ok(());
    }
    // Only fall back to `service` when systemd is missing or does not know the unit.
    let text = format!("{out}{err}").to_ascii_lowercase();
    if code == Some(127)
        || text.contains("not found")
        || text.contains("not-found")
        || text.contains("no such file")
        || text.contains("does not exist")
    {
        let (code, out, err) = run_elevated_output("service", &["warp-svc", "restart"])?;
        if code == Some(0) {
            return Ok(());
        }
        return Err(format!("restarting warp-svc failed ({})", command_failure(&out, &err)));
    }
    Err(format!("restarting warp-svc failed ({})", command_failure(&out, &err)))
}

#[cfg(not(windows))]
pub(crate) fn command_failure(out: &str, err: &str) -> String {
    let detail = format!("{}{}", out.trim(), err.trim());
    if detail.is_empty() {
        "the command was cancelled or failed".to_owned()
    } else {
        brief(&detail)
    }
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub(crate) fn restart_warp_service() -> Result<(), String> {
    Err("Automatic WARP service restart is available on Linux and Windows only. Restart Cloudflare WARP manually and try again.".into())
}

#[cfg(windows)]
pub(crate) fn restart_warp_service() -> Result<(), String> {
    let script_path = std::env::temp_dir().join(format!("skuycode-warp-repair-{}.ps1", std::process::id()));
    let script = "$ErrorActionPreference='Stop'\r\ntry { Restart-Service -Name 'CloudflareWARP' -Force -ErrorAction Stop } catch { Write-Output $_.Exception.Message; exit 1 }\r\nStart-Sleep -Seconds 2\r\nexit 0\r\n";
    std::fs::write(&script_path, script).map_err(|e| format!("could not write the repair script: {e}"))?;
    let powershell = std::env::var_os("SystemRoot")
        .map(|root| {
            PathBuf::from(root)
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe")
        })
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("powershell.exe"));
    let arg_line = format!(
        "-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{}\"",
        script_path.display()
    );
    let result = run_elevated(&powershell, &arg_line);
    let _ = std::fs::remove_file(&script_path);
    result.map_err(|err| format!("restarting the CloudflareWARP service failed ({err})"))
}

/// Waits for a confirmed WARP trace whose address differs from `before`. Returns the last route
/// problem as the error text when the budget runs out, which makes failures specific.
pub(crate) fn wait_new_address(route: Route, before: &str, budget: Duration) -> Result<Trace, String> {
    let mut last_route;
    let deadline = Instant::now() + budget;
    loop {
        match probe_route(route.clone(), deadline, WARP_VERIFY_EACH) {
            Ok(trace) if trace.is_fast_warp() && trace.ip != before => return Ok(trace),
            Ok(trace) if trace.is_warp() && trace.too_slow() => {
                last_route = format!(
                    "the address {} answered too slowly ({} ms > {} ms)",
                    trace.ip, trace.latency_ms, WARP_CANDIDATE_MAX_MS
                );
            }
            Ok(trace) if trace.is_warp() => {
                last_route = format!("the address stayed {}", trace.ip);
            }
            Ok(trace) => {
                last_route = format!(
                    "traffic reached the internet without WARP (warp={})",
                    if trace.warp.is_empty() { "missing" } else { &trace.warp }
                );
            }
            Err(err) => last_route = err,
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let wait = (deadline - now).min(Duration::from_millis(800));
        sleep_ms(wait.as_millis() as u64);
    }
    Err(last_route)
}

pub(crate) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()).map(PathBuf::from))
}

/// Engine data directories to clear: the isolated engine data dir first, then the legacy
/// non-isolated OpenCode data locations used before engine isolation.
pub(crate) fn engine_data_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        if !path.as_os_str().is_empty() && !dirs.iter().any(|known| known == &path) {
            dirs.push(path);
        }
    };
    if let Some(root) = crate::dirs::engine_root() {
        push(root.join("data").join("opencode"));
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        push(PathBuf::from(xdg).join("opencode"));
    }
    if let Some(home) = home_dir() {
        push(home.join(".local").join("share").join("opencode"));
    }
    dirs
}

pub(crate) fn sqlite_value(value: rusqlite::types::Value) -> serde_json::Value {
    match value {
        rusqlite::types::Value::Null => serde_json::Value::Null,
        rusqlite::types::Value::Integer(i) => serde_json::json!(i),
        rusqlite::types::Value::Real(r) => serde_json::json!(r),
        rusqlite::types::Value::Text(s) => serde_json::json!(s),
        rusqlite::types::Value::Blob(b) => serde_json::json!(String::from_utf8_lossy(&b)),
    }
}

pub(crate) fn dump_rows(
    conn: &rusqlite::Connection,
    sql: &str,
    cols: &[&str],
) -> Result<Vec<serde_json::Value>, String> {
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let mut obj = serde_json::Map::new();
        for (i, col) in cols.iter().enumerate() {
            let v: rusqlite::types::Value = row.get(i).map_err(|e| e.to_string())?;
            obj.insert((*col).to_owned(), sqlite_value(v));
        }
        out.push(serde_json::Value::Object(obj));
    }
    Ok(out)
}

pub(crate) fn dump_or_empty(
    conn: &rusqlite::Connection,
    sql: &str,
    cols: &[&str],
) -> Result<Vec<serde_json::Value>, String> {
    match dump_rows(conn, sql, cols) {
        Ok(rows) => Ok(rows),
        Err(err) if err.contains("no such table") => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

pub(crate) fn exec_or_zero(conn: &rusqlite::Connection, sql: &str) -> Result<usize, String> {
    match conn.execute(sql, []) {
        Ok(n) => Ok(n),
        Err(err) if err.to_string().contains("no such table") => Ok(0),
        Err(err) => Err(err.to_string()),
    }
}

/// Removes the `opencode` entry from one `auth.json`, keeping every other provider's entry and
/// writing a `.skuycode-backup` copy beside it first.
pub(crate) fn purge_auth_file(path: &Path) -> Result<bool, String> {
    if !path.is_file() {
        return Ok(false);
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("could not read the saved sign-in at {}: {e}", path.display()))?;
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Ok(false);
    };
    let Some(obj) = value.as_object_mut() else {
        return Ok(false);
    };
    if obj.remove("opencode").is_none() {
        return Ok(false);
    }
    let backup = path.with_extension("json.skuycode-backup");
    std::fs::write(&backup, &text)
        .map_err(|e| format!("could not back up the saved sign-in at {}: {e}", path.display()))?;
    std::fs::write(path, serde_json::to_string(&value).unwrap_or_default())
        .map_err(|e| format!("could not update the saved sign-in at {}: {e}", path.display()))?;
    Ok(true)
}

/// Clears the saved free-tier credential/account rows from one engine database, backing up the
/// affected rows under `%APPDATA%\skuycode\backups\` first. Other providers' rows are kept.
pub(crate) fn purge_identity_db(db_path: &Path, index: usize) -> Result<bool, String> {
    if !db_path.is_file() {
        return Ok(false);
    }
    let mut conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )
    .map_err(|e| format!("could not open the engine database at {}: {e}", db_path.display()))?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| format!("could not set the database timeout: {e}"))?;

    let credential = dump_or_empty(
        &conn,
        "SELECT id, integration_id, label, value, connector_id, method_id, active, time_created, time_updated \
         FROM credential WHERE integration_id = 'opencode'",
        &["id", "integration_id", "label", "value", "connector_id", "method_id", "active", "time_created", "time_updated"],
    )?;
    let account = dump_or_empty(
        &conn,
        "SELECT id, email, url, access_token, refresh_token, token_expiry, time_created, time_updated \
         FROM account WHERE url LIKE '%opencode.ai%'",
        &["id", "email", "url", "access_token", "refresh_token", "token_expiry", "time_created", "time_updated"],
    )?;
    let control_account = dump_or_empty(
        &conn,
        "SELECT email, url, access_token, refresh_token, token_expiry, active, time_created, time_updated \
         FROM control_account WHERE url LIKE '%opencode.ai%'",
        &["email", "url", "access_token", "refresh_token", "token_expiry", "active", "time_created", "time_updated"],
    )?;

    if credential.is_empty() && account.is_empty() && control_account.is_empty() {
        return Ok(false);
    }

    if let Some(prefs) = super::prefs_path()
        && let Some(dir) = prefs.parent()
    {
        let backups = dir.join("backups");
        std::fs::create_dir_all(&backups)
            .map_err(|e| format!("could not create the backup folder: {e}"))?;
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let backup = serde_json::json!({
            "credential": credential,
            "account": account,
            "control_account": control_account,
        });
        let name = if index == 0 {
            format!("free-identity-{secs}.json")
        } else {
            format!("free-identity-{secs}-{index}.json")
        };
        std::fs::write(
            backups.join(name),
            serde_json::to_string(&backup).unwrap_or_default(),
        )
        .map_err(|e| format!("could not back up the saved free sign-in: {e}"))?;
    }

    let tx = conn
        .transaction()
        .map_err(|e| format!("could not start clearing the saved free sign-in: {e}"))?;
    exec_or_zero(&tx, "DELETE FROM credential WHERE integration_id = 'opencode'")?;
    let accounts = exec_or_zero(&tx, "DELETE FROM account WHERE url LIKE '%opencode.ai%'")?;
    let controls = exec_or_zero(
        &tx,
        "DELETE FROM control_account WHERE url LIKE '%opencode.ai%'",
    )?;
    if accounts > 0 || controls > 0 {
        let _ = exec_or_zero(
            &tx,
            "UPDATE account_state SET active_account_id = NULL, active_org_id = NULL",
        );
    }
    tx.commit()
        .map_err(|e| format!("could not finish clearing the saved free sign-in: {e}"))?;
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    Ok(true)
}

/// Clears only the saved free-tier identity: the `opencode` entry in the engine's `auth.json`
/// (and the legacy non-isolated copy) and the matching credential/account rows in the engine
/// database. Other providers' credentials are kept. Affected rows are backed up first
/// under `%APPDATA%\skuycode\backups\`. Returns true when anything was removed.
pub(crate) fn purge_free_identity() -> Result<bool, String> {
    let mut removed = false;
    let mut failures: Vec<String> = Vec::new();
    for (index, dir) in engine_data_dirs().into_iter().enumerate() {
        match purge_auth_file(&dir.join("auth.json")) {
            Ok(true) => removed = true,
            Ok(false) => {}
            Err(err) => failures.push(err),
        }
        match purge_identity_db(&dir.join("opencode.db"), index) {
            Ok(true) => removed = true,
            Ok(false) => {}
            Err(err) => failures.push(err),
        }
    }
    if removed {
        Ok(true)
    } else if let Some(err) = failures.into_iter().next() {
        Err(err)
    } else {
        Ok(false)
    }
}
