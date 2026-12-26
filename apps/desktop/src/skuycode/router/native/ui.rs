use super::*;

fn status_text(state: &RouterState) -> String {
    let prefs = &state.prefs;
    let routing = if prefs.enabled { "On" } else { "Off" };
    let auto = if prefs.auto { "On" } else { "Off" };
    let watch = if prefs.enabled && state.proxy_alive == Some(false) {
        if prefs.backend == Backend::Warp {
            "\nThe Cloudflare WARP route is not reachable: the tunnel itself (not only the WARP service status) must pass a real WARP trace. Use Repair WARP, then turn Routing off and on again.".to_owned()
        } else {
            format!(
                "\nThe {} route is not reachable. Check it and turn Routing off and on again.",
                prefs.backend.label()
            )
        }
    } else {
        String::new()
    };
    let trusted = if prefs.trusted_restore != 0 {
        let kinds = super::super::trusted_mask_label(prefs.trusted_restore);
        if prefs.enabled {
            format!(
                "\nWARP trusted-network auto-off ({kinds}) is off while routing is on; it is restored when Routing is turned off."
            )
        } else {
            format!("\nRestoring WARP trusted-network auto-off ({kinds}).")
        }
    } else {
        String::new()
    };
    let cooldown = match &state.cooldown {
        Some(cd) => format!("\n{}", rotation_guard::wait_message(cd, rotation_guard::now_ms())),
        None => String::new(),
    };
    let Some(report) = &state.report else {
        return format!(
            "Backend {} · Routing {routing}\nOpen Refresh to check the route.{watch}{trusted}{cooldown}",
            prefs.backend.label()
        );
    };
    let detail = if report.detail.is_empty() {
        String::new()
    } else {
        format!("\n{}", report.detail)
    };
    if report.backend == "warp" {
        let auto_line = format!("Routing {routing} · Auto-rotate {auto}");
        if report.cli.is_none() {
            return format!(
                "Cloudflare WARP is not installed yet.\n{auto_line} · 127.0.0.1:{}{watch}{trusted}{cooldown}",
                prefs.port
            );
        }
        let service = if report.connected { "Connected" } else { "Disconnected" };
        let managed = if report.managed {
            " (organization managed · rotation disabled)"
        } else {
            ""
        };
        let tunnel = if !report.tunnel.is_empty() {
            report.tunnel.clone()
        } else if report.tunnel_ok {
            "OK".to_owned()
        } else {
            "DOWN · not checked yet".to_owned()
        };
        let owner = if report.port_owner.is_empty() {
            String::new()
        } else {
            format!(" · port owner: {}", report.port_owner)
        };
        let ip = if report.ip.is_empty() { "—".to_owned() } else { report.ip.clone() };
        let warp = if report.warp.is_empty() { "—".to_owned() } else { report.warp.clone() };
        return format!(
            "WARP {} · {} · 127.0.0.1:{}\nService: {service}{managed} · Tunnel: {tunnel}{owner}\n{ip} · warp={warp}\n{auto_line}{detail}{watch}{trusted}{cooldown}",
            report.version, report.mode, report.port
        );
    }
    let conn = if report.connected { "Ready" } else { "Not ready" };
    let ip = if report.ip.is_empty() { "—".to_owned() } else { report.ip.clone() };
    let warp = if report.warp.is_empty() { "—".to_owned() } else { report.warp.clone() };
    format!(
        "{} · {} · {conn}\n{ip} · warp={warp}\nRouting {routing}{detail}{watch}{trusted}{cooldown}",
        prefs.backend.label(),
        report.mode
    )
}

fn backend_hint(backend: Backend) -> &'static str {
    match backend {
        Backend::Warp => "Routes the engine through Cloudflare WARP's local proxy. WARP's service status is checked separately from tunnel health: a real WARP trace must pass through 127.0.0.1. Auto-rotate gets a fresh address when free usage is limited; every new address is verified before SKUYCODE switches to it. If WARP is stuck, use Repair WARP.",
        Backend::Proxy => "Send the engine through your own HTTP(S) or SOCKS5 proxy. SOCKS5 runs through a local loopback bridge. Credentials stay on this PC and are never shown in diagnostics.",
        Backend::Tor => "Use your system Tor's SOCKS port (default 9050) through a local bridge. Rotation needs Tor's ControlPort (9051) with cookie or password auth; each new exit is verified for free usage before it is kept.",
        Backend::WireGuard => "Activate a full-tunnel WireGuard .conf with the system WireGuard tools (the WireGuard app on Windows, wg-quick on Linux); the engine then goes direct through that system tunnel. This backend is not rotated automatically.",
    }
}

/// Redacted, copy-pasteable diagnostics for support: version, install location check, backend
/// settings (proxy credentials hidden), WARP service vs tunnel health, cooldown and recent steps.
fn diagnostics_text(state: &RouterState) -> String {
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
        "Backend: {}\nRouting: {} · Auto-rotate: {}\nRoute health: {}\n",
        prefs.backend.label(),
        if prefs.enabled { "On" } else { "Off" },
        if prefs.auto { "On" } else { "Off" },
        match state.proxy_alive {
            Some(true) => "reachable",
            Some(false) => "not reachable",
            None => "not checked",
        }
    ));
    match prefs.backend {
        Backend::Warp => out.push_str(&format!("WARP proxy port: 127.0.0.1:{}\n", prefs.port)),
        Backend::Proxy => {
            let proxy = if prefs.proxy.trim().is_empty() {
                "not set".to_owned()
            } else {
                match super::super::ProxySpec::parse(&prefs.proxy) {
                    Ok(spec) => spec.redacted(),
                    Err(_) => "(invalid proxy URL)".to_owned(),
                }
            };
            out.push_str(&format!("Proxy (redacted): {proxy}\n"));
        }
        Backend::Tor => out.push_str(&format!(
            "Tor SOCKS: 127.0.0.1:{} · control password: {}\n",
            prefs.tor_port,
            if prefs.tor_password.is_empty() { "not set" } else { "set (hidden)" }
        )),
        Backend::WireGuard => out.push_str(&format!(
            "WireGuard config: {} · tunnel: {}\n",
            if prefs.wg_config.trim().is_empty() { "not set" } else { "set" },
            if prefs.wg_tunnel.trim().is_empty() { "not running" } else { &prefs.wg_tunnel }
        )),
    }
    if prefs.trusted_restore != 0 {
        out.push_str(&format!(
            "WARP trusted-network toggles switched off: {}\n",
            super::super::trusted_mask_label(prefs.trusted_restore)
        ));
    }
    if let Some(report) = &state.report {
        if report.backend == "warp" {
            out.push_str(&format!(
                "WARP CLI: {}\nWARP version: {}\nWARP mode: {}\n",
                report.cli.as_deref().unwrap_or("not installed"),
                if report.version.is_empty() { "—" } else { &report.version },
                if report.mode.is_empty() { "—" } else { &report.mode }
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
                if report.ip.is_empty() { "—" } else { &report.ip },
                if report.warp.is_empty() { "—" } else { &report.warp }
            ));
            if !report.detail.is_empty() {
                out.push_str(&format!("Detail: {}\n", report.detail));
            }
        } else {
            out.push_str(&format!(
                "Route: {} · ready={}\nAddress: {} · warp={}\n",
                report.mode,
                report.connected,
                if report.ip.is_empty() { "—" } else { &report.ip },
                if report.warp.is_empty() { "—" } else { &report.warp }
            ));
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
    let locked = working || state.prefs.enabled;
    let installed = match state.prefs.backend {
        Backend::Warp => state.report.as_ref().is_some_and(|r| r.cli.is_some()),
        _ => true,
    };
    let warp_report = state.report.as_ref().filter(|r| r.backend == "warp");
    let warp_managed = state.prefs.backend == Backend::Warp && warp_report.is_some_and(|r| r.managed);
    let rotate_allowed = matches!(state.prefs.backend, Backend::Warp | Backend::Tor) && installed && !warp_managed;
    let cooldown_until = state
        .cooldown
        .as_ref()
        .map(|cd| cd.until)
        .filter(|until| *until > rotation_guard::now_ms());
    let repair_allowed = state.prefs.backend == Backend::Warp
        && installed
        && (state.proxy_alive == Some(false)
            || ((state.prefs.enabled || warp_report.is_some_and(|r| r.connected))
                && warp_report.is_some_and(|r| !r.tunnel_ok)));
    let status = status_text(state);
    let tail: Vec<String> = state.lines.iter().rev().take(3).cloned().collect();
    let mut card = widgets::dialog_card(p, DialogKind::Form)
        .key("skuycode-egress")
        .label_static("Egress router")
        .px(22.0)
        .pt(22.0)
        .pb(18.0)
        .gap(8.0)
        .child(text("Egress router").font(TITLE).color(p.text))
        .child(
            text("Route this app's AI traffic through Cloudflare WARP, a proxy, Tor, or a WireGuard tunnel. \
                  Pick a working backend; SKUYCODE verifies the route before turning it on. Nothing else on this PC changes.")
                .font(widgets::BODY)
                .color(p.muted)
                .wrap()
                .mb(4.0),
        )
        .child(text(status).font(widgets::BODY_MED).color(p.text).wrap().mb(4.0));
    for line in tail.iter().rev() {
        card = card.child(text(line.clone()).font(widgets::BODY).color(p.muted).wrap());
    }
    // Backend selector.
    let mut backend_row = row().mt(6.0).w_full().center_y().gap(6.0);
    for backend in Backend::ALL {
        let selected = state.prefs.backend == backend;
        backend_row = backend_row.child(
            widgets::button(backend.label(), if selected { ButtonVariant::Contrast } else { ButtonVariant::Ghost })
                .disabled(locked)
                .on_press(move |s: &mut App, _tx: &mut Tx| {
                    if busy(s) {
                        return;
                    }
                    let state = s.kernel.slots.get_mut(&STATE);
                    if state.prefs.enabled || state.prefs.backend == backend {
                        return;
                    }
                    state.prefs.backend = backend;
                    state.report = None;
                    state.lines.clear();
                    state.proxy_alive = None;
                    save_prefs(&state.prefs);
                    spawn_job(s, Job::Status);
                })
                .build(k)
                .key(format!("skuycode-egress-backend-{}", backend.key())),
        );
    }
    card = card
        .child(backend_row)
        .child(text(backend_hint(state.prefs.backend)).font(widgets::BODY).color(p.muted).wrap());
    // Backend configuration fields.
    match state.prefs.backend {
        Backend::Proxy => {
            card = card.child(
                TextInput::new(&state.proxy_edit)
                    .width(None)
                    .placeholder("http://host:port or socks5://user:pass@host:port")
                    .label("Proxy URL")
                    .disabled(locked)
                    .on_edit_opt(|s: &mut App| Some(&mut s.kernel.slots.get_mut(&STATE).proxy_edit))
                    .on_change(|s: &mut App, _tx: &mut Tx| {
                        let state = s.kernel.slots.get_mut(&STATE);
                        state.prefs.proxy = state.proxy_edit.text.trim().to_owned();
                        save_prefs(&state.prefs);
                    })
                    .build(k)
                    .key("skuycode-egress-proxy"),
            );
        }
        Backend::Tor => {
            card = card.child(
                TextInput::new(&state.tor_port_edit)
                    .width(None)
                    .placeholder("9050")
                    .label("Tor SOCKS port")
                    .disabled(locked)
                    .on_edit_opt(|s: &mut App| Some(&mut s.kernel.slots.get_mut(&STATE).tor_port_edit))
                    .on_change(|s: &mut App, _tx: &mut Tx| {
                        let state = s.kernel.slots.get_mut(&STATE);
                        if let Ok(port) = state.tor_port_edit.text.trim().parse::<u16>()
                            && port != 0
                        {
                            state.prefs.tor_port = port;
                            save_prefs(&state.prefs);
                        }
                    })
                    .build(k)
                    .key("skuycode-egress-tor-port"),
            );
        }
        Backend::WireGuard => {
            card = card.child(
                TextInput::new(&state.wg_edit)
                    .width(None)
                    .placeholder(r"C:\Users\you\wg-full-tunnel.conf")
                    .label("WireGuard config path")
                    .disabled(locked)
                    .on_edit_opt(|s: &mut App| Some(&mut s.kernel.slots.get_mut(&STATE).wg_edit))
                    .on_change(|s: &mut App, _tx: &mut Tx| {
                        let state = s.kernel.slots.get_mut(&STATE);
                        let next = state.wg_edit.text.trim().to_owned();
                        if state.prefs.wg_config != next {
                            state.prefs.wg_config = next;
                            if !state.prefs.enabled {
                                state.prefs.wg_tunnel.clear();
                                state.prefs.wg_started = false;
                            }
                            save_prefs(&state.prefs);
                        }
                    })
                    .build(k)
                    .key("skuycode-egress-wg-config"),
            );
        }
        Backend::Warp => {}
    }
    // Action row.
    let mut actions = row()
        .mt(8.0)
        .w_full()
        .center_y()
        .gap(6.0)
        .child(
            widgets::button("Refresh", ButtonVariant::Ghost)
                .disabled(working)
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    spawn_job(s, Job::Status);
                })
                .build(k)
                .key("skuycode-egress-refresh"),
        );
    if rotate_allowed {
        let (rotate_label, cooling) = match cooldown_until {
            Some(until) => (format!("Rotate IP · paused until {}", rotation_guard::time_label(until)), true),
            None => ("Rotate IP".to_owned(), false),
        };
        actions = actions.child(
            widgets::button(rotate_label, ButtonVariant::Contrast)
                .disabled(working || cooling)
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    spawn_job(s, Job::Rotate { auto: false });
                })
                .build(k)
                .key("skuycode-egress-rotate"),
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
                .key("skuycode-egress-repair"),
        );
    }
    if state.prefs.backend == Backend::Warp && !installed {
        actions = actions.child(
            widgets::button("Install Cloudflare WARP", ButtonVariant::Contrast)
                .disabled(working)
                .on_press(|s: &mut App, _tx: &mut Tx| {
                    spawn_job(s, Job::Install);
                })
                .build(k)
                .key("skuycode-egress-install"),
        );
    }
    card = card.child(
        actions
            .child(spacer())
            .child(
                widgets::button("Restart engine", ButtonVariant::Ghost)
                    .disabled(working)
                    .on_press(|s: &mut App, _tx: &mut Tx| {
                        if busy(s) {
                            return;
                        }
                        if restart_engine(s) {
                            crate::status_toast::say(s, "Egress router", "Restarting the local engine.");
                        } else {
                            crate::status_toast::say(
                                s,
                                "Egress router",
                                "No bundled engine to restart. Restart SKUYCODE to apply routing.",
                            );
                        }
                    })
                    .build(k)
                    .key("skuycode-egress-restart"),
            ),
    );
    // Bottom row: routing toggle, auto-rotate (WARP only), Done.
    let mut bottom = row().mt(2.0).w_full().center_y().gap(6.0).child(
        widgets::button(
            if state.prefs.enabled { "Routing · On" } else { "Routing · Off" },
            ButtonVariant::Ghost,
        )
        .disabled(working)
        .on_press(|s: &mut App, _tx: &mut Tx| {
            if busy(s) {
                return;
            }
            let enabled = s.kernel.slots.get(&STATE).prefs.enabled;
            if enabled {
                let (restore, wireguard) = {
                    let state = s.kernel.slots.get_mut(&STATE);
                    let restore = state.prefs.trusted_restore;
                    let wireguard = if state.prefs.wg_started && !state.prefs.wg_tunnel.is_empty() {
                        Some(state.prefs.wg_tunnel.clone())
                    } else {
                        None
                    };
                    state.prefs.enabled = false;
                    state.prefs.trusted_restore = 0;
                    state.prefs.wg_started = false;
                    state.prefs.wg_tunnel.clear();
                    state.proxy_alive = None;
                    state.watch_rx = None;
                    save_prefs(&state.prefs);
                    (restore, wireguard)
                };
                if spawn_job(s, Job::Deactivate { restore_trusted: restore, wireguard }) {
                    crate::status_toast::say(
                        s,
                        "Egress router",
                        "Routing off. Stopping the route and restarting the local engine…",
                    );
                }
            } else if spawn_job(s, Job::Enable) {
                let label = s.kernel.slots.get(&STATE).prefs.backend.label();
                crate::status_toast::say(
                    s,
                    "Egress router",
                    format!("Checking {label} before turning routing on."),
                );
            }
        })
        .build(k)
        .key("skuycode-egress-routing"),
    );
    if state.prefs.backend == Backend::Warp {
        bottom = bottom.child(
            widgets::button(
                if state.prefs.auto { "Auto-rotate · On" } else { "Auto-rotate · Off" },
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
            .key("skuycode-egress-auto"),
        );
    }
    let running = crate::skuycode::version::running_version();
    let mismatch = crate::skuycode::version::install_mismatch();
    let footer = row()
        .mt(4.0)
        .w_full()
        .center_y()
        .gap(6.0)
        .child(text(format!("SKUYCODE {running}")).font(widgets::BODY).color(p.faint))
        .child(spacer())
        .child(
            widgets::button("Copy diagnostics", ButtonVariant::Ghost)
                .on_press(|s: &mut App, tx: &mut Tx| {
                    let text = diagnostics_text(s.kernel.slots.get(&STATE));
                    tx.copy_rich(rune::ClipboardContent::new(text));
                    crate::status_toast::say(
                        s,
                        "Diagnostics",
                        "Copied to the clipboard (no passwords or proxy credentials included).",
                    );
                })
                .build(k)
                .key("skuycode-egress-copy-diagnostics"),
        )
        .child(
            widgets::button("Check updates", ButtonVariant::Ghost)
                .on_press(|s: &mut App, tx: &mut Tx| {
                    crate::skuycode::updater::check_now(s, tx);
                })
                .build(k)
                .key("skuycode-egress-check-updates"),
        );
    let mut card = card.child(
        bottom.child(spacer()).child(
            widgets::button("Done", ButtonVariant::Contrast)
                .on_press(|s: &mut App, tx: &mut Tx| close(s, tx))
                .build(k)
                .key("skuycode-egress-done")
                .autofocus(),
        ),
    );
    card = card.child(footer);
    if let Some(note) = &mismatch {
        card = card.child(
            text(format!("Version warning: {note}"))
                .font(widgets::BODY)
                .color(p.warning)
                .wrap(),
        );
    }
    card
}
