use super::*;

pub(crate) fn proxy_enable(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    let raw = pool::active_proxy_url(&prefs.proxy);
    let spec = match ProxySpec::parse(&raw) {
        Ok(spec) => spec,
        Err(err) => {
            return fail_outcome(
                format!("Routing was not turned on. {}", sentence(&err)),
                Some(proxy_report(prefs)),
            );
        }
    };
    let route = if spec.is_socks() {
        step_text(step, format!("Starting the local bridge to {}…", spec.redacted()));
        match super::ensure_socks_proxy_bridge(&spec) {
            Ok(port) => Route::Proxy(port),
            Err(err) => {
                return fail_outcome(
                    format!("Routing was not turned on. {}", sentence(&err)),
                    Some(proxy_report(prefs)),
                );
            }
        }
    } else {
        Route::Url(spec.url())
    };
    step_text(step, format!("Checking the route through {}…", spec.redacted()));
    let verdict = verify_route_any(route, Duration::from_secs(22), PROBE_TIMEOUT);
    let mut report = Report {
        backend: "proxy".into(),
        mode: format!("Proxy · {}", spec.redacted()),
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
    fail_outcome(
        format!("Routing was not turned on. Traffic did not pass through the proxy. {}", sentence(&report.detail)),
        Some(report),
    )
}

pub(crate) fn light_report(prefs: &Prefs) -> Report {
    match prefs.backend {
        Backend::Warp => {
            let cli = resolve_cli();
            base_report(cli.as_deref(), prefs.port)
        }
        Backend::Proxy => Report {
            backend: "proxy".into(),
            mode: match ProxySpec::parse(&pool::active_proxy_url(&prefs.proxy)) {
                Ok(spec) => format!("Proxy · {}", spec.redacted()),
                Err(_) => "Proxy".into(),
            },
            ..Report::default()
        },
    }
}
