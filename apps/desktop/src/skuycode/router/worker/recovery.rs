//! Cloudflare WARP free-usage recovery.
//!
//! A rate-limited route rotates through fresh Cloudflare WARP registrations when WARP is
//! installed, not organization-managed, and not in registration cooldown. Each candidate must
//! pass a real Cloudflare trace and the shared free-usage probe before it wins. The winning WARP
//! exit is returned with `enable_routing = true`, so SkuyRouter persists the route and restarts
//! the engine without restarting the app.
//!
//! Manual Rotate IP, automatic recovery and Reset usage all share this WARP-only path. A failed
//! recovery that actually asked Cloudflare for a new registration pauses WARP registration so
//! automatic retries do not hammer Cloudflare.

use super::*;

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
        // The fixed local proxy swaps its upstream generation in place, so an already running
        // routed engine needs no restart. Only turning routing on for a direct engine needs one.
        outcome.restart_engine = !prefs.enabled;
        Ok(outcome)
    } else {
        Err(outcome.summary)
    }
}

pub(crate) fn job_rotate(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    let now = rotation_guard::now_ms();
    if let Some(cd) = rotation_guard::active(now) {
        return fail_outcome(
            rotation_guard::wait_message(&cd, now),
            Some(light_report(prefs)),
        );
    }
    if let Err(err) = warp_rotation_ready() {
        let summary = format!(
            "Free-usage recovery could not rotate Cloudflare WARP: {err}. Install or register a personal Cloudflare WARP client and try again. {}",
            usage_probe::QUOTA_GUIDANCE
        );
        return fail_outcome(summary, Some(light_report(prefs)));
    }
    step_text(step, "Trying a fresh Cloudflare WARP exit…");
    match try_warp_recovery(prefs, step) {
        Ok(outcome) => {
            rotation_guard::clear();
            outcome
        }
        Err(err) => {
            step_text(step, format!("Cloudflare WARP recovery: {}", sentence(&err)));
            let summary = format!(
                "Free-usage recovery could not find a working Cloudflare WARP exit. {} {}",
                sentence(&err),
                usage_probe::QUOTA_GUIDANCE
            );
            fail_outcome(summary, Some(light_report(prefs)))
        }
    }
}
