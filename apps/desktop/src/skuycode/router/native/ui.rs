use super::super::worker::{POOL_MIN, PoolKind};
use super::*;
use rune_kit::TextArea;

fn status_color(state: &RouterState, p: &Pal) -> rune::Color {
    match &state.mode {
        RouterMode::On { .. } if state.proxy_alive != Some(false) => p.success,
        RouterMode::On { .. } | RouterMode::NeedsAttention { .. } => p.warning,
        _ => p.text,
    }
}

fn mode_status(s: &App, state: &RouterState) -> String {
    let prefs = &state.prefs;
    let mut out = format!(
        "Status: {} — routing {}.",
        mode_label(&state.mode),
        if prefs.enabled { format!("on via {}", prefs.backend.label()) } else { "off".into() }
    );
    if let Some(reason) = state.mode.attention_reason() {
        out.push_str(&format!("\n{reason}"));
    }
    let watch = if prefs.enabled && state.proxy_alive == Some(false) {
        format!(
            "\nThe {} route is not reachable (it did not pass a real trace). SkuyRouter is failing closed so the engine does not go direct. Check the route or press Reconnect.",
            prefs.backend.label()
        )
    } else {
        String::new()
    };
    out.push_str(&watch);
    if prefs.trusted_restore != 0 {
        let kinds = super::super::trusted_mask_label(prefs.trusted_restore);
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

fn warp_installed(state: &RouterState) -> bool {
    !state.report.as_ref().filter(|r| r.backend == "warp").is_some_and(|r| r.cli.is_none())
}

fn warp_detail(state: &RouterState) -> String {
    let prefs = &state.prefs;
    let Some(report) = state.report.as_ref().filter(|r| r.backend == "warp") else {
        return format!(
            "No WARP check yet. The local proxy port is 127.0.0.1:{}. Press Refresh to check installation, service and tunnel health.",
            prefs.port
        );
    };
    if report.cli.is_none() {
        return "Cloudflare WARP is not installed yet. Use Install Cloudflare WARP to install it.".into();
    }
    let service = if report.connected { "Connected" } else { "Disconnected" };
    let managed = if report.managed { " (organization managed · rotation disabled)" } else { "" };
    let tunnel = if !report.tunnel.is_empty() {
        report.tunnel.clone()
    } else if report.tunnel_ok {
        "OK".into()
    } else {
        "DOWN — not checked yet".into()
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
        out.push_str(&format!("\n{}", report.detail));
    }
    out
}

fn proxy_detail(state: &RouterState) -> String {
    let prefs = &state.prefs;
    let mut out = String::new();
    if prefs.proxy.trim().is_empty() {
        out.push_str("No working proxy exit selected yet.\n");
    } else {
        let shown = match super::super::ProxySpec::parse(&super::super::active_proxy_url(&prefs.proxy)) {
            Ok(spec) => spec.redacted(),
            Err(_) => "(invalid proxy URL)".into(),
        };
        out.push_str(&format!("Active exit: {shown} (credentials hidden)\n"));
    }
    if let Some(report) = state.report.as_ref().filter(|r| r.backend == "proxy") {
        out.push_str(&format!(
            "Route: {} · {}\n",
            report.mode,
            if report.connected { "ready" } else { "not ready" }
        ));
        if !report.detail.is_empty() {
            out.push_str(&format!("{}\n", report.detail));
        }
    }
    out
}

fn pool_detail(state: &RouterState) -> String {
    let kind = match state.prefs.pool_auto {
        true => "Auto pool",
        false => "Manual pool",
    };
    let Some(pool) = &state.pool else {
        return format!("{kind}: not checked since the last change. Verify or fetch to see real results.");
    };
    let label = match pool.kind {
        PoolKind::Manual => "Manual verification",
        PoolKind::Auto => "Auto fetch",
        PoolKind::Rotate => "Rotate test",
    };
    let mut out = format!(
        "{label}: tested {} · working {} · failed {}.\n",
        pool.tested,
        pool.working.len(),
        pool.failed
    );
    if !pool.detail.is_empty() {
        out.push_str(&format!("{}\n", pool.detail));
    }
    if pool.working.len() < POOL_MIN {
        out.push_str(&format!(
            "Only {} working exit{} verified — at least {POOL_MIN} are recommended (Auto needs {POOL_MIN}).\n",
            pool.working.len(),
            if pool.working.len() == 1 { "" } else { "s" }
        ));
    }
    for (idx, item) in pool.working.iter().take(8).enumerate() {
        let selected = pool.selected.as_deref() == Some(item.bare.as_str());
        out.push_str(&format!(
            "{}. {} · {} ms{}\n",
            idx + 1,
            item.bare,
            item.latency_ms,
            if selected { " · selected" } else { "" }
        ));
    }
    if pool.working.len() > 8 {
        out.push_str(&format!("... and {} more working exits.\n", pool.working.len() - 8));
    }
    out
}

fn mode_note(state: &RouterState, tab: Backend) -> Option<String> {
    if state.prefs.enabled && state.prefs.backend != tab {
        Some(format!(
            "Routing is currently on via {}. Turn routing off to switch to {}.",
            state.prefs.backend.label(),
            tab.label()
        ))
    } else {
        None
    }
}

fn select_tab(s: &mut App, backend: Backend) {
    if busy(s) {
        return;
    }
    let mut spawn_status = false;
    {
        let state = s.kernel.slots.get_mut(&STATE);
        if state.tab == Some(backend) {
            return;
        }
        state.tab = Some(backend);
        if !state.prefs.enabled && state.prefs.backend != backend {
            state.prefs.backend = backend;
            state.report = None;
            state.proxy_alive = None;
            save_prefs(&state.prefs);
            spawn_status = backend == Backend::Warp;
        }
    }
    if spawn_status {
        spawn_job(s, Job::Status);
    }
}

fn warp_panel(mut card: El, p: &Pal, k: &rune_kit::Kit, state: &RouterState, working: bool) -> El {
    let prefs = &state.prefs;
    let report = state.report.as_ref().filter(|r| r.backend == "warp");
    let installed = warp_installed(state);
    let managed = prefs.backend == Backend::Warp && report.is_some_and(|r| r.managed);
    let mine = !prefs.enabled || prefs.backend == Backend::Warp;
    let waiting = working || (!installed && prefs.backend == Backend::Warp);
    card = card.child(
        text(warp_detail(state))
            .font(widgets::BODY)
            .color(p.muted)
            .wrap(),
    );
    if let Some(note) = mode_note(state, Backend::Warp) {
        card = card.child(text(note).font(widgets::BODY).color(p.warning).wrap());
    }
    if installed && report.is_none() {
        card = card.child(text("Press Refresh to check Cloudflare WARP on this PC.").font(widgets::BODY).color(p.muted).wrap());
    }
    let proxy_configured = proxy_pool_configured(prefs);
    let cooldown_until = state
        .cooldown
        .as_ref()
        .map(|cd| cd.until)
        .filter(|until| *until > rotation_guard::now_ms());
    let repair_allowed = prefs.backend == Backend::Warp
        && installed
        && (state.proxy_alive == Some(false)
            || ((prefs.enabled || report.is_some_and(|r| r.connected))
                && report.is_some_and(|r| !r.tunnel_ok)));
    let mut actions = row().mt(6.0).w_full().center_y().gap(6.0).child(
        widgets::button("Refresh", ButtonVariant::Ghost)
            .disabled(waiting || !mine)
            .on_press(|s: &mut App, _tx: &mut Tx| {
                spawn_job(s, Job::Status);
            })
            .build(k)
            .key("skuycode-router-warp-refresh"),
    );
    if installed && !managed {
        let (label, cooling) = match cooldown_until {
            Some(until) if proxy_configured => (
                format!("Rotate IP · WARP paused until {}", rotation_guard::time_label(until)),
                false,
            ),
            Some(until) => (
                format!("Rotate IP · paused until {}", rotation_guard::time_label(until)),
                true,
            ),
            None => ("Rotate IP".to_owned(), false),
        };
        actions = actions.child(
            widgets::button(label, ButtonVariant::Contrast)
                .disabled(working || cooling || prefs.backend != Backend::Warp)
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    spawn_job(s, Job::Rotate { auto: false });
                })
                .build(k)
                .key("skuycode-router-warp-rotate"),
        );
    }
    if repair_allowed {
        actions = actions.child(
            widgets::button("Repair WARP", ButtonVariant::Contrast)
                .disabled(working)
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    spawn_job(s, Job::Repair);
                })
                .build(k)
                .key("skuycode-router-warp-repair"),
        );
    }
    if !installed {
        actions = actions.child(
            widgets::button("Install Cloudflare WARP", ButtonVariant::Contrast)
                .disabled(working || !mine)
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    spawn_job(s, Job::Install);
                })
                .build(k)
                .key("skuycode-router-warp-install"),
        );
    }
    card.child(actions)
}

fn proxy_panel(mut card: El, p: &Pal, k: &rune_kit::Kit, state: &RouterState, working: bool) -> El {
    let prefs = &state.prefs;
    let mine = !prefs.enabled || prefs.backend == Backend::Proxy;
    card = card.child(text(proxy_detail(state)).font(widgets::BODY).color(p.muted).wrap());
    card = card.child(text(pool_detail(state)).font(widgets::BODY).color(p.text).wrap());
    if let Some(note) = mode_note(state, Backend::Proxy) {
        card = card.child(text(note).font(widgets::BODY).color(p.warning).wrap());
    }
    let mut modes = row().mt(4.0).w_full().center_y().gap(6.0);
    for (auto, label, key) in [
        (false, "Manual list", "skuycode-router-proxy-mode-manual"),
        (true, "Auto pool", "skuycode-router-proxy-mode-auto"),
    ] {
        let selected = prefs.pool_auto == auto;
        modes = modes.child(
            widgets::button(label, if selected { ButtonVariant::Contrast } else { ButtonVariant::Ghost })
                .disabled(working || !mine)
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    if busy(s) {
                        return;
                    }
                    let state = s.kernel.slots.get_mut(&STATE);
                    if state.prefs.pool_auto != auto {
                        state.prefs.pool_auto = auto;
                        state.pool = None;
                        save_prefs(&state.prefs);
                    }
                })
                .build(k)
                .key(key),
        );
    }
    card = card.child(modes);
    if prefs.pool_auto {
        card = card.child(
            text("Fetches free public HTTP/SOCKS5 proxy lists (no API key), rejects private or reserved targets, and keeps up to 15 exits verified within 120 ms (preferring under 100 ms). Auto mode needs at least 3 working exits and refreshes/replaces dead exits without touching Manual lists.")
                .font(widgets::BODY)
                .color(p.muted)
                .wrap(),
        );
    } else {
        card = card.child(
            text("Paste one proxy per line (HTTP, HTTPS or SOCKS5; missing port defaults to 80 for HTTP or 1080 for SOCKS5). Up to 15 unique entries are normalized and verified; credentials move to the OS keyring and are never written to skuyrouter.json or diagnostics. Manual mode is never overwritten by public lists.")
                .font(widgets::BODY)
                .color(p.muted)
                .wrap(),
        );
        card = card.child(
            TextArea::new(&state.manual_edit)
                .auto_grow(3, 8)
                .wrap_anywhere()
                .return_inserts_newline(true)
                .width(None)
                .label("Manual proxies")
                .placeholder("http://host:port\nsocks5://user:pass@host:port")
                .on_edit_opt(|s: &mut App| Some(&mut s.kernel.slots.get_mut(&STATE).manual_edit))
                .build(k)
                .key("skuycode-router-proxy-manual"),
        );
    }
    let mut actions = row().mt(6.0).w_full().center_y().gap(6.0);
    if prefs.pool_auto {
        actions = actions.child(
            widgets::button("Fetch & connect Auto pool", ButtonVariant::Contrast)
                .disabled(working || !mine)
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    if busy(s) {
                        return;
                    }
                    let state = s.kernel.slots.get_mut(&STATE);
                    state.prefs.backend = Backend::Proxy;
                    save_prefs(&state.prefs);
                    spawn_job(s, Job::PoolFetch);
                })
                .build(k)
                .key("skuycode-router-proxy-fetch"),
        );
    } else {
        actions = actions.child(
            widgets::button("Verify & connect manual proxies", ButtonVariant::Contrast)
                .disabled(working || !mine)
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    if busy(s) {
                        return;
                    }
                    let text = {
                        let state = s.kernel.slots.get_mut(&STATE);
                        state.prefs.backend = Backend::Proxy;
                        save_prefs(&state.prefs);
                        state.manual_edit.text.clone()
                    };
                    spawn_job(s, Job::PoolVerify { text });
                })
                .build(k)
                .key("skuycode-router-proxy-verify"),
        );
    }
    actions = actions.child(
        widgets::button("Refresh", ButtonVariant::Ghost)
            .disabled(working || !mine || prefs.backend != Backend::Proxy)
            .on_press(|s: &mut App, _tx: &mut Tx| {
                spawn_job(s, Job::Status);
            })
            .build(k)
            .key("skuycode-router-proxy-refresh"),
    );
    let proxy_configured = proxy_pool_configured(prefs);
    let rotate_blocked = !proxy_configured || prefs.backend != Backend::Proxy;
    actions = actions.child(
        widgets::button("Rotate exit", ButtonVariant::Ghost)
            .disabled(working || rotate_blocked || !mine)
            .on_press(|s: &mut App, _tx: &mut Tx| {
                spawn_job(s, Job::Rotate { auto: false });
            })
            .build(k)
            .key("skuycode-router-proxy-rotate"),
    );
    card.child(actions)
}

/// Redacted, copy-pasteable diagnostics for support: version, install location check, backend
/// settings (proxy credentials hidden), WARP service vs tunnel health, pool results, cooldown
/// and recent steps.
fn diagnostics_text(s: &App) -> String {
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
        out.push_str(&format!("Needs attention: {reason}\n"));
    }
    if let Some(line) = crate::free_limit::status_line(s) {
        out.push_str(&format!("{line}\n"));
    }
    match prefs.backend {
        Backend::Warp => out.push_str(&format!("WARP proxy port: 127.0.0.1:{}\n", prefs.port)),
        Backend::Proxy => {
            let proxy = if prefs.proxy.trim().is_empty() {
                "not set".to_owned()
            } else {
                match super::super::ProxySpec::parse(&super::super::active_proxy_url(&prefs.proxy)) {
                    Ok(spec) => format!("{} (credentials hidden if set)", spec.redacted()),
                    Err(_) => "(invalid proxy URL)".to_owned(),
                }
            };
            out.push_str(&format!(
                "Proxy: {proxy}\nPool mode: {} · manual saved: {} · auto cache: {}\n",
                if prefs.pool_auto { "Auto" } else { "Manual" },
                prefs.pool_manual.len(),
                prefs.pool_cache.len()
            ));
        }
    }
    if prefs.trusted_restore != 0 {
        out.push_str(&format!(
            "WARP trusted-network toggles switched off: {}\n",
            super::super::trusted_mask_label(prefs.trusted_restore)
        ));
    }
    if let Some(pool) = &state.pool {
        out.push_str(&format!(
            "Pool report: kind={:?} · auto={} · tested={} · working={} · failed={}\n",
            pool.kind,
            pool.auto_mode,
            pool.tested,
            pool.working.len(),
            pool.failed
        ));
        if !pool.detail.is_empty() {
            out.push_str(&format!("Pool detail: {}\n", pool.detail));
        }
        for item in pool.working.iter().take(15) {
            out.push_str(&format!("  - {} · {} ms\n", item.bare, item.latency_ms));
        }
    } else {
        out.push_str("Pool report: none\n");
    }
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
                out.push_str(&format!("Detail: {}\n", report.detail));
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
                out.push_str(&format!("Detail: {}\n", report.detail));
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
            out.push_str(&format!("  - {line}\n"));
        }
    }
    out
}

pub(super) fn card(s: &App, p: &Pal) -> El {
    let k = &kit(p);
    let state = s.kernel.slots.get(&STATE);
    let working = matches!(state.phase, Phase::Busy { .. });
    let active = active_backend(state);
    let tail: Vec<String> = state.lines.iter().rev().take(3).cloned().collect();
    let mut card = widgets::dialog_card(p, DialogKind::Form)
        .key("skuycode-router")
        .label_static("SkuyRouter")
        .px(22.0)
        .pt(22.0)
        .pb(18.0)
        .gap(8.0)
        .child(text("SkuyRouter").font(TITLE).color(p.text))
        .child(
            text("Route this app's AI traffic through Cloudflare WARP or your own Proxy (single URL or verified Proxy Pool). SkuyRouter verifies the route with a real trace before turning it on. Nothing else on this PC changes.")
                .font(widgets::BODY)
                .color(p.muted)
                .wrap()
                .mb(4.0),
        )
        .child(
            text(mode_status(s, state))
                .font(widgets::BODY_MED)
                .color(status_color(state, p))
                .wrap(),
        );
    if working && !state.lines.is_empty() {
        card = card.child(
            text(format!("Working: {}", state.lines.last().cloned().unwrap_or_default()))
                .font(widgets::BODY)
                .color(p.muted)
                .wrap(),
        );
    } else {
        for line in tail.iter().rev() {
            card = card.child(text(line.clone()).font(widgets::BODY).color(p.muted).wrap());
        }
    }
    let mut tabs = row().mt(6.0).w_full().center_y().gap(6.0);
    for backend in Backend::ALL {
        let selected = active == backend;
        let key = format!("skuycode-router-tab-{}", backend.key());
        tabs = tabs.child(
            widgets::button(backend.label(), if selected { ButtonVariant::Contrast } else { ButtonVariant::Ghost })
                .disabled(working)
                .on_press(move |s: &mut App, _tx: &mut Tx| select_tab(s, backend))
                .build(k)
                .key(key),
        );
    }
    card = card.child(tabs);
    card = match active {
        Backend::Warp => warp_panel(card, p, k, state, working),
        Backend::Proxy => proxy_panel(card, p, k, state, working),
    };
    let mut actions = row().mt(8.0).w_full().center_y().gap(6.0).child(
        widgets::button(
            if state.prefs.enabled { "Routing · On" } else { "Turn routing on" },
            if state.prefs.enabled { ButtonVariant::Ghost } else { ButtonVariant::Contrast },
        )
        .disabled(working || (!state.prefs.enabled && active == Backend::Warp && !warp_installed(state)))
        .on_press(move |s: &mut App, _tx: &mut Tx| {
            if busy(s) {
                return;
            }
            let enabled = s.kernel.slots.get(&STATE).prefs.enabled;
            if enabled {
                let restore = {
                    let state = s.kernel.slots.get_mut(&STATE);
                    let restore = state.prefs.trusted_restore;
                    state.prefs.enabled = false;
                    state.prefs.trusted_restore = 0;
                    state.proxy_alive = None;
                    state.watch_rx = None;
                    save_prefs(&state.prefs);
                    restore
                };
                if spawn_job(s, Job::Deactivate { restore_trusted: restore }) {
                    crate::status_toast::say(
                        s,
                        "SkuyRouter",
                        "Routing off. Stopping the route and restarting the local engine.",
                    );
                }
            } else {
                let backend = {
                    let state = s.kernel.slots.get_mut(&STATE);
                    let backend = active_backend(state);
                    if state.prefs.backend != backend {
                        state.prefs.backend = backend;
                        save_prefs(&state.prefs);
                    }
                    backend
                };
                if spawn_job(s, Job::Enable) {
                    crate::status_toast::say(
                        s,
                        "SkuyRouter",
                        format!("Checking {} before turning routing on.", backend.label()),
                    );
                }
            }
        })
        .build(k)
        .key("skuycode-router-routing"),
    );
    if state.prefs.enabled {
        actions = actions.child(
            widgets::button("Reconnect", ButtonVariant::Ghost)
                .disabled(working)
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    if spawn_job(s, Job::Enable) {
                        crate::status_toast::say(s, "SkuyRouter", "Reconnecting the saved route…");
                    }
                })
                .build(k)
                .key("skuycode-router-reconnect"),
        );
    }
    actions = actions.child(spacer()).child(
        widgets::button(
            if state.prefs.auto { "Auto-recover · On" } else { "Auto-recover · Off" },
            ButtonVariant::Ghost,
        )
        .disabled(working)
        .on_press(|s: &mut App, _tx: &mut Tx| {
            if busy(s) {
                return;
            }
            let state = s.kernel.slots.get_mut(&STATE);
            state.prefs.auto = !state.prefs.auto;
            save_prefs(&state.prefs);
        })
        .build(k)
        .key("skuycode-router-auto"),
    );
    card = card.child(actions);
    let mut tools = row().w_full().center_y().gap(6.0).child(
        widgets::button("Restart engine", ButtonVariant::Ghost)
            .disabled(working)
            .on_press(|s: &mut App, _tx: &mut Tx| {
                if busy(s) {
                    return;
                }
                if restart_engine(s) {
                    crate::status_toast::say(s, "SkuyRouter", "Restarting the local engine.");
                } else {
                    crate::status_toast::say(
                        s,
                        "SkuyRouter",
                        "No bundled engine to restart. Restart SKUYCODE to apply routing.",
                    );
                }
            })
            .build(k)
            .key("skuycode-router-restart"),
    );
    let running = crate::skuycode::version::running_version();
    tools = tools
        .child(text(format!("SKUYCODE {running}")).font(widgets::BODY).color(p.faint))
        .child(spacer())
        .child(
            widgets::button("Copy diagnostics", ButtonVariant::Ghost)
                .on_press(|s: &mut App, tx: &mut Tx| {
                    let text = diagnostics_text(s);
                    tx.copy_rich(rune::ClipboardContent::new(text));
                    crate::status_toast::say(
                        s,
                        "Diagnostics",
                        "Copied to the clipboard (no passwords or proxy credentials included).",
                    );
                })
                .build(k)
                .key("skuycode-router-copy-diagnostics"),
        )
        .child(
            widgets::button("Check updates", ButtonVariant::Ghost)
                .on_press(|s: &mut App, tx: &mut Tx| {
                    crate::skuycode::updater::check_now(s, tx);
                })
                .build(k)
                .key("skuycode-router-check-updates"),
        )
        .child(
            widgets::button("Done", ButtonVariant::Contrast)
                .on_press(|s: &mut App, tx: &mut Tx| close(s, tx))
                .build(k)
                .key("skuycode-router-done")
                .autofocus(),
        );
    card = card.child(tools);
    if let Some(note) = crate::skuycode::version::install_mismatch() {
        card = card.child(
            text(format!("Version warning: {note}"))
                .font(widgets::BODY)
                .color(p.warning)
                .wrap(),
        );
    }
    card
}
