//! Read-only status, detail and diagnostics text shown by the SkuyRouter dialog.
//!
//! Failure text and toasts are cleaned through `clean_text` so CLI noise cannot leak control
//! characters into the UI.

use super::super::*;

pub(super) fn status_color(state: &RouterState, p: &Pal) -> rune::Color {
    match &state.mode {
        RouterMode::On { .. } if state.proxy_alive != Some(false) => p.success,
        RouterMode::On { .. } | RouterMode::NeedsAttention { .. } => p.warning,
        _ => p.text,
    }
}

pub(super) fn mode_status(s: &App, state: &RouterState) -> String {
    let prefs = &state.prefs;
    let mut out = format!(
        "Status: {} - routing {}.",
        mode_label(&state.mode),
        if prefs.enabled {
            format!("on via {}", prefs.backend.label())
        } else {
            "off".into()
        }
    );
    if let Some(reason) = state.mode.attention_reason() {
        out.push_str(&format!("\nNeeds attention: {}", clean_text(reason, 280)));
    } else if prefs.enabled && state.proxy_alive == Some(false) {
        out.push_str(&format!(
            "\nNeeds attention: the {} route is not reachable (it did not pass a real trace). SkuyRouter is failing closed so the engine does not go direct. Check the route or press Reconnect.",
            prefs.backend.label()
        ));
    }
    if prefs.trusted_restore != 0 {
        let kinds = super::super::super::trusted_mask_label(prefs.trusted_restore);
        if prefs.enabled {
            out.push_str(&format!(
                "\nWARP trusted-network auto-off ({kinds}) is off while routing is on; it is restored when routing is turned off."
            ));
        } else {
            out.push_str(&format!("\nWARP trusted-network auto-off ({kinds}) is being restored."));
        }
    }
    if let Some(cd) = &state.cooldown {
        out.push_str(&format!("\n{}", rotation_guard::wait_message(cd, rotation_guard::now_ms())));
    }
    if let Some(line) = crate::free_limit::status_line(s) {
        out.push_str(&format!("\n{line}"));
    }
    out
}

pub(super) fn warp_installed(state: &RouterState) -> bool {
    !state.report.as_ref().filter(|r| r.backend == "warp").is_some_and(|r| r.cli.is_none())
}

pub(super) fn warp_detail(state: &RouterState) -> String {
    let prefs = &state.prefs;
    let Some(report) = state.report.as_ref().filter(|r| r.backend == "warp") else {
        return format!(
            "No WARP check yet. The local proxy port is 127.0.0.1:{}. Press Refresh to check installation, service and tunnel health.",
            prefs.port
        );
    };
    if report.cli.is_none() {
        return "Cloudflare WARP is not installed yet. Use Install Cloudflare WARP to install it (one Windows administrator prompt); until then routing stays off and automatic recovery has no exit to try.".into();
    }
    let service = if report.connected { "Connected" } else { "Disconnected" };
    let managed = if report.managed { " (organization managed · rotation disabled)" } else { "" };
    let tunnel = if !report.tunnel.is_empty() {
        report.tunnel.clone()
    } else if report.tunnel_ok {
        "OK".into()
    } else {
        "DOWN - not checked yet".into()
    };
    let owner = if report.port_owner.is_empty() {
        String::new()
    } else {
        format!(" · port owner: {}", report.port_owner)
    };
    let ip = if report.ip.is_empty() { "-" } else { &report.ip };
    let warp = if report.warp.is_empty() { "-" } else { &report.warp };
    let mut out = format!(
        "Cloudflare WARP {} · {} · 127.0.0.1:{}\nService: {service}{managed}\nTunnel: {tunnel}{owner}\nAddress: {ip} · warp={warp}",
        report.version, report.mode, report.port
    );
    if !report.detail.is_empty() {
        out.push_str(&format!("\n{}", clean_text(&report.detail, 420)));
    }
    out
}

/// Redacted, copy-pasteable diagnostics for support: version, install location check, backend
/// settings, WARP service vs tunnel health, cooldown, auto-recovery budget and recent steps.
pub(super) fn diagnostics_text(s: &App) -> String {
    let state = s.kernel.slots.get(&STATE);
    let prefs = &state.prefs;
    let mut out = String::new();
    out.push_str("SKUYCODE diagnostics\n");
    out.push_str(&format!(
        "SKUYCODE version: {} (running {})\n",
        crate::skuycode::version::SKUYCODE_VERSION,
        crate::skuycode::version::running_version()
    ));
    match crate::skuycode::version::install_mismatch() {
        Some(note) => out.push_str(&format!("Install warning: {note}\n")),
        None => out.push_str("Install: running copy is the default install, or no default install was found.\n"),
    }
    out.push_str(&format!(
        "SkuyRouter mode: {}\nBackend: {}\nRouting: {} · Auto-recover: {}\nRoute health: {}\n",
        mode_label(&state.mode),
        prefs.backend.label(),
        if prefs.enabled { "On" } else { "Off" },
        if prefs.auto { "On" } else { "Off" },
        match state.proxy_alive {
            Some(true) => "reachable",
            Some(false) => "not reachable",
            None => "not checked",
        }
    ));
    if let Some(reason) = state.mode.attention_reason() {
        out.push_str(&format!("Needs attention: {}\n", clean_text(reason, 280)));
    }
    if let Some(line) = crate::free_limit::status_line(s) {
        out.push_str(&format!("{line}\n"));
    }
    out.push_str(&format!("{}\n", super::super::diagnostics_budget_line(s)));
    match prefs.backend {
        Backend::Warp => out.push_str(&format!("WARP proxy port: 127.0.0.1:{}\n", prefs.port)),
        Backend::Proxy => out.push_str("Proxy support: disabled (SkuyRouter uses Cloudflare WARP only)\n"),
    }
    match crate::skuycode::router::route_proxy_state() {
        Some((port, generation, has_upstream)) => out.push_str(&format!(
            "Fixed local proxy: 127.0.0.1:{port} (generation {generation}, upstream {}, {})\n",
            if has_upstream { "WARP" } else { "none" },
            if has_upstream { "forwarding" } else { "fail-closed HTTP 502" }
        )),
        None => out.push_str("Fixed local proxy: not started yet\n"),
    }
    if prefs.trusted_restore != 0 {
        out.push_str(&format!(
            "WARP trusted-network toggles switched off: {}\n",
            super::super::super::trusted_mask_label(prefs.trusted_restore)
        ));
    }
    out.push_str(&format!("{}\n", crate::usage::probe::diagnostics_line()));
    if let Some(report) = &state.report {
        if report.backend == "warp" {
            out.push_str(&format!(
                "WARP CLI: {}\nWARP version: {}\nWARP mode: {}\n",
                report.cli.as_deref().unwrap_or("not installed"),
                if report.version.is_empty() { "-" } else { &report.version },
                if report.mode.is_empty() { "-" } else { &report.mode }
            ));
            out.push_str(&format!(
                "WARP service: {}\nWARP tunnel: {} (ok={})\nWARP proxy listening: {} on 127.0.0.1:{}\n",
                if report.connected { "Connected" } else { "Disconnected" },
                if !report.tunnel.is_empty() {
                    report.tunnel.as_str()
                } else if report.tunnel_ok {
                    "OK"
                } else {
                    "unknown"
                },
                report.tunnel_ok,
                if report.listening { "yes" } else { "no" },
                report.port
            ));
            if !report.port_owner.is_empty() {
                out.push_str(&format!("WARP port owner: {}\n", report.port_owner));
            }
            out.push_str(&format!(
                "WARP managed: {}\nAddress: {} · warp={}\n",
                if report.managed { "yes" } else { "no" },
                if report.ip.is_empty() { "-" } else { &report.ip },
                if report.warp.is_empty() { "-" } else { &report.warp }
            ));
            if !report.detail.is_empty() {
                out.push_str(&format!("Detail: {}\n", clean_text(&report.detail, 420)));
            }
        } else {
            out.push_str(&format!(
                "Route: {} · ready={}\nAddress: {} · warp={}\n",
                report.mode,
                report.connected,
                if report.ip.is_empty() { "-" } else { &report.ip },
                if report.warp.is_empty() { "-" } else { &report.warp }
            ));
            if !report.detail.is_empty() {
                out.push_str(&format!("Detail: {}\n", clean_text(&report.detail, 420)));
            }
        }
    } else {
        out.push_str("Report: not checked yet\n");
    }
    if let Some(cd) = &state.cooldown {
        out.push_str(&format!(
            "IP rotation cooldown: active until {} ({})\n",
            rotation_guard::datetime_label(cd.until),
            cd.reason
        ));
    } else {
        out.push_str("IP rotation cooldown: none\n");
    }
    if state.lines.is_empty() {
        out.push_str("Recent steps: none\n");
    } else {
        out.push_str("Recent steps:\n");
        for line in &state.lines {
            out.push_str(&format!("  - {}\n", clean_text(line, 280)));
        }
    }
    out
}
