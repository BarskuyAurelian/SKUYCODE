#![allow(dead_code)]

use super::*;

/// Sequential proxy-enable attempts: the first candidates from the verified Pool are tried top
/// down until one passes a real trace, so a single flaky exit cannot sink the whole switch.
const ENABLE_TRIES: usize = 8;
const ENABLE_BUDGET: Duration = Duration::from_secs(4);
const ENABLE_EACH: Duration = Duration::from_millis(2_200);

pub(crate) fn proxy_enable(prefs: &Prefs, candidates: &[String], step: &dyn Fn(Msg)) -> Outcome {
    let mut list: Vec<String> = Vec::new();
    for bare in candidates.iter().map(|item| item.trim()).filter(|item| !item.is_empty()) {
        if !list.iter().any(|known| known == bare) {
            list.push(bare.to_owned());
        }
    }
    if list.is_empty() && !prefs.proxy.trim().is_empty() {
        list.push(prefs.proxy.trim().to_owned());
    }
    if list.is_empty() {
        return fail_outcome(
            "Proxy support is disabled. SkuyRouter now uses Cloudflare WARP only; use Cloudflare WARP instead.",
            Some(proxy_report(prefs)),
        );
    }
    let tries = list.len().min(ENABLE_TRIES);
    let mut last_error = String::new();
    let mut last_report: Option<Report> = None;
    for bare in list.iter().take(ENABLE_TRIES) {
        let raw = pool::active_proxy_url(bare);
        let spec = match ProxySpec::parse(&raw) {
            Ok(spec) => spec,
            Err(err) => {
                last_error = sentence(&err);
                continue;
            }
        };
        let route = if spec.is_socks() {
            step_text(step, format!("Starting the local bridge to {}…", spec.redacted()));
            match super::ensure_socks_proxy_bridge(&spec) {
                Ok(port) => Route::Proxy(port),
                Err(err) => {
                    last_error = sentence(&err);
                    continue;
                }
            }
        } else {
            Route::Url(spec.url())
        };
        step_text(step, format!("Checking the route through {}…", spec.redacted()));
        let verdict = verify_route_any(route, ENABLE_BUDGET, ENABLE_EACH);
        let mut report = Report {
            backend: "proxy".into(),
            mode: format!("Proxy · {}", spec.redacted()),
            proxy_bare: spec.bare_url(),
            ..Report::default()
        };
        report.ip = verdict.trace.ip.clone();
        report.warp = verdict.trace.warp.clone();
        if verdict.complete_ok() {
            report.connected = true;
            return Outcome {
                ok: true,
                summary: format!("Routing on. Traffic is going through {} ({}).", spec.redacted(), verdict.trace.ip),
                report: Some(report),
                restart_engine: true,
                enable_routing: true,
                trusted_changed: 0,
            };
        }
        report.detail = if verdict.detail.is_empty() {
            "The proxy did not return a complete Cloudflare trace.".into()
        } else {
            verdict.detail.clone()
        };
        last_error = sentence(&report.detail);
        last_report = Some(report);
    }
    if last_report.is_none() {
        return fail_outcome(
            format!("Routing was not turned on. {}", sentence(&last_error)),
            Some(proxy_report(prefs)),
        );
    }
    let summary = format!(
        "Routing was not turned on. Traffic did not pass through any of the {tries} verified proxy exit{} tried. {last_error}",
        if tries == 1 { "" } else { "s" }
    );
    fail_outcome(summary, last_report.or_else(|| Some(proxy_report(prefs))))
}

pub(crate) fn light_report(prefs: &Prefs) -> Report {
    match prefs.backend {
        Backend::Warp => {
            let cli = resolve_cli();
            base_report(cli.as_deref(), prefs.port)
        }
        Backend::Proxy => match ProxySpec::parse(&pool::active_proxy_url(&prefs.proxy)) {
            Ok(spec) => Report {
                backend: "proxy".into(),
                mode: format!("Proxy · {}", spec.redacted()),
                proxy_bare: spec.bare_url(),
                ..Report::default()
            },
            Err(_) => Report {
                backend: "proxy".into(),
                mode: "Proxy".into(),
                ..Report::default()
            },
        },
    }
}
