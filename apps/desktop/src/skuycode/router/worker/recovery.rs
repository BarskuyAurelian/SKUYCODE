//! Combined WARP + Proxy free-usage recovery.
//!
//! A rate-limited route moves through one unified exit pool: fresh Cloudflare WARP
//! registrations (when WARP is installed, not organization-managed, and not in registration
//! cooldown) and verified Proxy Pool exits (Manual list or Auto public lists). Each candidate
//! must pass a real Cloudflare trace and the shared free-usage probe before it wins. The winning
//! backend is returned with `enable_routing = true`, so SkuyRouter persists the switch and
//! restarts the engine without restarting the app.
//!
//! Cooldown rules: the Cloudflare registration cooldown skips only the WARP branch — verified
//! Proxy exits are still tried. Either branch's verified success clears the cooldown. A failed
//! combined recovery that actually asked Cloudflare for a new registration pauses WARP
//! registration so automatic UI retries do not hammer Cloudflare; a Proxy-only failure never
//! pauses the Cloudflare guard.

use super::*;

const PROXY_TRIES: usize = 3;

fn proxy_route_for(bare: &str) -> Result<(Route, ProxySpec), String> {
    let raw = pool::active_proxy_url(bare);
    let spec = ProxySpec::parse(&raw)?;
    if spec.is_socks() {
        let port = super::ensure_socks_proxy_bridge(&spec)?;
        Ok((Route::Proxy(port), spec))
    } else {
        Ok((Route::Url(spec.url()), spec))
    }
}

fn attempt_proxy(
    probe: &Path,
    bare: &str,
    meta: &pool::PoolReport,
    step: &dyn Fn(Msg),
) -> Result<(Outcome, pool::PoolReport), String> {
    let (route, spec) = proxy_route_for(bare)?;
    step_text(step, format!("Checking the real trace through {}…", spec.redacted()));
    let verdict = verify_route_any(route.clone(), Duration::from_secs(14), PROBE_TIMEOUT);
    if !verdict.complete_ok() {
        let detail = if verdict.detail.is_empty() {
            "the proxy did not return a complete Cloudflare trace".to_owned()
        } else {
            verdict.detail.clone()
        };
        return Err(format!("{}: {detail}", spec.redacted()));
    }
    step_text(
        step,
        format!(
            "Proxy trace OK ({}); checking free usage on every default free model…",
            verdict.trace.ip
        ),
    );
    let exit_id = if verdict.trace.ip.trim().is_empty() {
        spec.bare_url()
    } else {
        verdict.trace.ip.trim().to_owned()
    };
    match usage_probe::confirm_usage(probe, route, &exit_id, &mut |line| step_text(step, line)) {
        Usage::Works => {
            let purge_note = match purge_free_identity() {
                Ok(true) => " Saved free sign-in cleared (other providers kept).",
                Ok(false) => "",
                Err(_) => "",
            };
            let latency = meta
                .working
                .iter()
                .find(|w| w.bare == bare)
                .map(|w| w.latency_ms)
                .unwrap_or(0);
            let mut pooled = meta.clone();
            pooled.kind = pool::PoolKind::Rotate;
            pooled.selected = Some(bare.to_owned());
            pooled.detail = format!(
                "Verified exit {} · {latency} ms · trace {} (warp={}).",
                spec.redacted(),
                verdict.trace.ip,
                if verdict.trace.warp.is_empty() { "missing" } else { &verdict.trace.warp }
            );
            let report = Report {
                backend: "proxy".into(),
                mode: format!("Proxy · {}", spec.redacted()),
                connected: true,
                ip: verdict.trace.ip.clone(),
                warp: verdict.trace.warp,
                ..Report::default()
            };
            rotation_guard::clear();
            let outcome = Outcome {
                ok: true,
                summary: format!(
                    "Routing on. Free usage works through verified proxy exit {} ({}).{purge_note}",
                    spec.redacted(),
                    verdict.trace.ip
                ),
                report: Some(report),
                restart_engine: true,
                enable_routing: true,
                trusted_changed: 0,
            };
            Ok((outcome, pooled))
        }
        Usage::Limited => Err(format!(
            "{}: free usage is still limited on this exit",
            spec.redacted()
        )),
        Usage::Unverified => Err(format!(
            "{}: free usage could not be verified with the bundled CLI",
            spec.redacted()
        )),
    }
}

fn try_proxy_recovery(prefs: &Prefs, step: &dyn Fn(Msg)) -> Result<Outcome, String> {
    if !prefs.pool_auto && prefs.pool_manual.is_empty() {
        return Err("No Manual Proxy Pool entries are saved".into());
    }
    let Some(probe) = usage_probe::probe_binary() else {
        return Err("The bundled OpenCode CLI was not found, so free usage could not be verified".into());
    };
    let (cached, mut report) = pool::rotate_candidates(prefs, step);
    let mut batch = cached;
    let mut tried: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let mut fresh_done = false;
    loop {
        let mut tried_this_round = 0usize;
        let round: Vec<PoolWorking> = batch
            .iter()
            .filter(|w| !tried.iter().any(|t| t == &w.bare))
            .take(PROXY_TRIES)
            .cloned()
            .collect();
        for item in round {
            tried_this_round += 1;
            tried.push(item.bare.clone());
            let shown = ProxySpec::parse(&pool::active_proxy_url(&item.bare))
                .map(|spec| spec.redacted())
                .unwrap_or_else(|_| "proxy".into());
            step_text(step, format!("Testing proxy exit {shown} ({} ms)…", item.latency_ms));
            match attempt_proxy(&probe, &item.bare, &report, step) {
                Ok((outcome, pooled)) => {
                    step(Msg::Pool(Box::new(pooled)));
                    return Ok(outcome);
                }
                Err(err) => {
                    step_text(step, format!("Exit {shown} did not work: {}", sentence(&err)));
                    failures.push(err);
                }
            }
        }
        if prefs.pool_auto && !fresh_done && (tried_this_round > 0 || batch.is_empty()) {
            fresh_done = true;
            step_text(step, "Refreshing the Auto Proxy Pool for fresh exits…");
            let fresh = pool::fresh_auto_candidates(step);
            if fresh.is_empty() {
                break;
            }
            report.tested = report.tested.saturating_add(fresh.len());
            report.working = fresh.clone();
            batch = fresh;
            continue;
        }
        break;
    }
    report.detail = if failures.is_empty() {
        "No working proxy exit was available in the Proxy Pool.".to_owned()
    } else {
        format!(
            "Proxy Pool recovery failed: {}",
            failures.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
        )
    };
    step(Msg::Pool(Box::new(report)));
    if failures.is_empty() {
        Err("No working proxy exit was available in the Proxy Pool".into())
    } else {
        Err(failures.into_iter().next().unwrap_or_else(|| "no working proxy exit".into()))
    }
}

fn warp_rotation_ready() -> Result<(), String> {
    let Some(cli) = resolve_cli() else {
        return Err("Cloudflare WARP is not installed".into());
    };
    if warp_managed(&cli) == Some(true) {
        return Err("This Cloudflare WARP registration is managed by an organization".into());
    }
    Ok(())
}

fn try_warp_recovery(prefs: &Prefs, step: &dyn Fn(Msg)) -> Result<Outcome, String> {
    warp_rotation_ready()?;
    let mut outcome = warp_rotate(prefs, step);
    if outcome.ok {
        outcome.enable_routing = true;
        outcome.restart_engine = true;
        Ok(outcome)
    } else {
        Err(outcome.summary)
    }
}

pub(crate) fn job_rotate(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    let now = rotation_guard::now_ms();
    let cooldown = rotation_guard::active(now);
    let proxy_configured = proxy_pool_configured(prefs);
    if let Some(cd) = &cooldown
        && !proxy_configured
    {
        return fail_outcome(
            rotation_guard::wait_message(cd, now),
            Some(light_report(prefs)),
        );
    }
    if let Some(cd) = &cooldown {
        step_text(
            step,
            format!(
                "{} Trying verified Proxy Pool exits instead.",
                rotation_guard::wait_message(cd, now)
            ),
        );
    }
    let order = if prefs.backend == Backend::Warp {
        [Backend::Warp, Backend::Proxy]
    } else {
        [Backend::Proxy, Backend::Warp]
    };
    let mut failures: Vec<String> = Vec::new();
    for backend in order {
        let result = match backend {
            Backend::Warp => {
                if let Some(cd) = &cooldown {
                    failures.push(format!(
                        "Cloudflare WARP: skipped while registration is paused until {}",
                        rotation_guard::time_label(cd.until)
                    ));
                    continue;
                }
                step_text(step, "Trying a fresh Cloudflare WARP exit…");
                try_warp_recovery(prefs, step)
            }
            Backend::Proxy => {
                if !proxy_configured {
                    Err("No Proxy Pool exits are configured".into())
                } else {
                    step_text(step, "Trying the combined Proxy Pool exits…");
                    try_proxy_recovery(prefs, step)
                }
            }
        };
        match result {
            Ok(outcome) => {
                rotation_guard::clear();
                return outcome;
            }
            Err(err) => {
                step_text(step, format!("{} recovery: {}", backend.label(), sentence(&err)));
                failures.push(format!("{}: {}", backend.label(), sentence(&err)));
            }
        }
    }
    let detail = if failures.is_empty() {
        "No recovery route was available.".to_owned()
    } else {
        failures.join(" ")
    };
    let summary = format!(
        "Free-usage recovery could not find a working exit across Cloudflare WARP and the Proxy Pool. {detail} {}",
        usage_probe::QUOTA_GUIDANCE
    );
    fail_outcome(summary, Some(light_report(prefs)))
}
