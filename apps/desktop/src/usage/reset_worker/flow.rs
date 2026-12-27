use super::*;

pub(super) fn reset(con: &mut Console, _cfg: &Config, probe: &Path) -> ResetOutcome {
    let prefs = skuycode_router::load_prefs();
    if prefs.backend == skuycode_router::Backend::Proxy {
        if let Some((route, label)) = current_proxy_route(con, &prefs) {
            con.step(format!("checking free usage through {label}..."));
            if confirm_usage(con, probe, route, &prefs.proxy) == Usage::Works {
                con.ok(format!("free usage works through {label}."));
                purge_identity(con);
                return ResetOutcome {
                    result: Ok(()),
                    winner: Some(ResetWinner::Proxy {
                        selected: None,
                        pool_cache: Vec::new(),
                    }),
                };
            }
            con.step("free usage is not available on the current exit; trying Cloudflare WARP and the Proxy Pool...");
        }
    }
    let recovered = {
        let cell = std::cell::RefCell::new(&mut *con);
        skuycode_router::recover_free_usage(&prefs, &|line| {
            if let Ok(mut con) = cell.try_borrow_mut() {
                con.step(line);
            }
        })
    };
    if recovered.ok {
        con.ok(&recovered.summary);
        let winner = match recovered.backend {
            Some(skuycode_router::Backend::Proxy) => ResetWinner::Proxy {
                selected: recovered.proxy_selected,
                pool_cache: recovered.proxy_cache,
            },
            _ => ResetWinner::Warp {
                port: prefs.port,
                trusted_changed: recovered.trusted_changed,
            },
        };
        ResetOutcome {
            result: Ok(()),
            winner: Some(winner),
        }
    } else {
        ResetOutcome {
            result: Err(recovered.summary),
            winner: None,
        }
    }
}

fn current_proxy_route(con: &mut Console, prefs: &skuycode_router::Prefs) -> Option<(Route, String)> {
    let raw = skuycode_router::active_proxy_url(&prefs.proxy);
    if raw.trim().is_empty() {
        con.step("no active Proxy exit is saved; trying Cloudflare WARP and the Proxy Pool...");
        return None;
    }
    let spec = match skuycode_router::ProxySpec::parse(&raw) {
        Ok(spec) => spec,
        Err(err) => {
            con.step(format!(
                "the saved proxy is not valid ({err}); trying Cloudflare WARP and the Proxy Pool..."
            ));
            return None;
        }
    };
    let label = format!("proxy {}", spec.redacted());
    let route = if spec.is_socks() {
        match skuycode_router::ensure_socks_proxy_bridge(&spec) {
            Ok(port) => Route::Proxy(port),
            Err(err) => {
                con.step(format!(
                    "the local bridge to {label} could not start ({err}); trying Cloudflare WARP and the Proxy Pool..."
                ));
                return None;
            }
        }
    } else {
        Route::Url(spec.url())
    };
    Some((route, label))
}

fn purge_identity(con: &mut Console) {
    match skuycode_router::purge_free_identity() {
        Ok(true) => con.ok("saved free sign-in cleared (other providers kept; backup saved)."),
        Ok(false) => con.step("no saved free sign-in found to clear."),
        Err(err) => con.step(format!("note: could not clear the saved free sign-in ({err}).")),
    }
}

/// Runs the shared strict probe (two clean `WC_OK` replies out of three tries, every default free
/// model verified) and reports progress to the console. The saved proxy URL (credential-free)
/// identifies the current exit for the per-day limited cache.
fn confirm_usage(con: &mut Console, probe: &Path, route: Route, exit_id: &str) -> Usage {
    usage_probe::confirm_usage(probe, route, exit_id, &mut |line| con.step(line))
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
/// only keys inherited from an outer SKUYCODE launch (`SKUYCODE_ROUTER_PROXY` / legacy marker)
/// when routing direct or through a Proxy exit (the app computes that env itself from prefs).
fn apply_relaunch_proxy_env(cmd: &mut Command, proxy_port: Option<u16>) {
    const PROXY_KEYS: [&str; 4] = ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"];
    match proxy_port {
        Some(port) => {
            let proxy = format!("http://127.0.0.1:{port}");
            for key in PROXY_KEYS {
                cmd.env(key, &proxy);
            }
            cmd.env("SKUYCODE_ROUTER_PROXY", &proxy);
            cmd.env_remove("SKUYCODE_PROXY");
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
            let markers = [
                std::env::var("SKUYCODE_ROUTER_PROXY").ok(),
                std::env::var("SKUYCODE_PROXY").ok(),
            ];
            cmd.env_remove("SKUYCODE_ROUTER_PROXY");
            cmd.env_remove("SKUYCODE_PROXY");
            for marker in markers.into_iter().flatten() {
                for key in PROXY_KEYS {
                    if std::env::var(key).ok().is_some_and(|value| value.eq_ignore_ascii_case(&marker)) {
                        cmd.env_remove(key);
                    }
                }
            }
        }
    }
}
