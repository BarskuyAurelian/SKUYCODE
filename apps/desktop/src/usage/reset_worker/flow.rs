use super::*;

pub(super) fn reset(con: &mut Console, _cfg: &Config, probe: &Path) -> ResetOutcome {
    crate::usage::probe::set_probe_binary(probe.to_path_buf());
    let prefs = skuycode_router::load_prefs();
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
        ResetOutcome {
            result: Ok(()),
            winner: Some(ResetWinner::Warp {
                port: prefs.port,
                trusted_changed: recovered.trusted_changed,
            }),
        }
    } else {
        ResetOutcome {
            result: Err(recovered.summary),
            winner: None,
        }
    }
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
/// when routing direct (the app computes that env itself from prefs).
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
