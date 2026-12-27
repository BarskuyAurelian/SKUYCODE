#![allow(dead_code)]

use super::*;

pub(crate) fn proxy_report(prefs: &Prefs) -> Report {
    let mut report = Report { backend: "proxy".into(), mode: "Proxy".into(), ..Report::default() };
    match ProxySpec::parse(&pool::active_proxy_url(&prefs.proxy)) {
        Err(err) => {
            report.detail = sentence(&err);
        }
        Ok(spec) => {
            report.mode = format!("Proxy · {}", spec.redacted());
            report.proxy_bare = spec.bare_url();
            let route = if spec.is_socks() {
                match super::ensure_socks_proxy_bridge(&spec) {
                    Ok(port) => Route::Proxy(port),
                    Err(err) => {
                        report.detail = sentence(&err);
                        return report;
                    }
                }
            } else {
                Route::Url(spec.url())
            };
            match probe_route(route, Instant::now() + Duration::from_secs(6), Duration::from_secs(3)) {
                Ok(trace) => {
                    report.connected = trace.is_complete();
                    report.ip = trace.ip;
                    report.warp = trace.warp;
                    if !report.connected {
                        report.detail = "The proxy replied without a complete Cloudflare trace.".into();
                    }
                }
                Err(err) => report.detail = sentence(&err),
            }
        }
    }
    report
}

pub(crate) fn proxy_status(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    step_text(step, "Checking the proxy status…");
    let report = proxy_report(prefs);
    let ok = report.detail.is_empty() || report.connected;
    Outcome {
        ok,
        summary: if ok { "Proxy status refreshed.".into() } else { format!("Proxy check: {}", report.detail) },
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
    }
}
