use super::*;
use rune::col;

mod detail;
use detail::*;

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

fn warp_panel(mut body: El, p: &Pal, k: &rune_kit::Kit, state: &RouterState, working: bool) -> El {
    let prefs = &state.prefs;
    let report = state.report.as_ref().filter(|r| r.backend == "warp");
    let installed = warp_installed(state);
    let managed = prefs.backend == Backend::Warp && report.is_some_and(|r| r.managed);
    let mine = !prefs.enabled || prefs.backend == Backend::Warp;
    let waiting = working || (!installed && prefs.backend == Backend::Warp);
    body = body.child(
        text(warp_detail(state))
            .font(widgets::BODY)
            .color(p.muted)
            .wrap(),
    );
    if !installed {
        let note = if prefs.auto {
            "Auto-recover is on. Install Cloudflare WARP to use its exits; until then automatic recovery has no exit to try and routing stays off. The official installer needs one Windows administrator prompt (UAC); after a successful install, free usage is checked first and routing turns on automatically only when a working WARP exit is confirmed."
        } else {
            "Install Cloudflare WARP to use its exits. The official installer needs one Windows administrator prompt (UAC). After it finishes, press Turn routing on — or switch Auto-recover on first to turn routing on automatically after a successful install."
        };
        body = body.child(text(note).font(widgets::BODY).color(p.muted).wrap());
    }
    if let Some(note) = mode_note(state, Backend::Warp) {
        body = body.child(text(note).font(widgets::BODY).color(p.warning).wrap());
    }
    if installed && report.is_none() {
        body = body.child(text("Press Refresh to check Cloudflare WARP on this PC.").font(widgets::BODY).color(p.muted).wrap());
    }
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
                    spawn_job(s, Job::Rotate { auto: false, manual: false });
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
    body.child(actions)
}

pub(super) fn card(s: &App, p: &Pal) -> El {
    let k = &kit(p);
    let state = s.kernel.slots.get(&STATE);
    let working = matches!(state.phase, Phase::Busy { .. });
    let active = active_backend(state);
    let mut card = widgets::dialog_card(p, DialogKind::Form)
        .key("skuycode-router")
        .label_static("SkuyRouter")
        .px(22.0)
        .pt(22.0)
        .pb(18.0)
        .gap(8.0)
        .child(text("SkuyRouter").font(TITLE).color(p.text))
        .child(
            text("Route this app's AI traffic through Cloudflare WARP. SkuyRouter verifies the route with a real trace and checks that free usage works before turning routing on, rotating to a fresh WARP registration when the current exit is rate-limited. Proxy support is disabled. Nothing else on this PC changes.")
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
    // Header/status stays fixed; only the last step line is shown when idle so old lines do not
    // pile up under the status. While working, the newest progress line stays in view here.
    if working {
        let line = state
            .lines
            .last()
            .map(|line| clean_text(line, 240))
            .unwrap_or_else(|| "Working…".into());
        card = card.child(text(format!("Working: {line}")).font(widgets::BODY).color(p.muted).wrap());
    } else if let Some(line) = state.lines.last() {
        card = card.child(text(clean_text(line, 240)).font(widgets::BODY).color(p.muted).wrap());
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
    let body = col().w_full().gap(8.0).child(tabs);
    let body = warp_panel(body, p, k, state, working);
    // Only the tabbed body scrolls; status above and primary actions below stay fixed.
    let scroll = opencode_ui::scroller::scroller("skuycode-router-body")
        .build::<App>(p, col().w_full().max_h(330.0), body);
    card = card.child(scroll);
    let mut actions = row().mt(8.0).w_full().center_y().gap(6.0).child(
        widgets::button(
            if state.prefs.enabled { "Routing · On" } else { "Turn routing on" },
            if state.prefs.enabled { ButtonVariant::Ghost } else { ButtonVariant::Contrast },
        )
        .disabled(working || (!state.prefs.enabled && !warp_installed(state)))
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
                    toast_say(s, "SkuyRouter", "Routing off. Stopping the route and restarting the local engine.");
                }
            } else {
                let backend = {
                    let state = s.kernel.slots.get_mut(&STATE);
                    if state.prefs.backend != Backend::Warp || state.tab != Some(Backend::Warp) {
                        state.prefs.backend = Backend::Warp;
                        state.tab = Some(Backend::Warp);
                        save_prefs(&state.prefs);
                    }
                    Backend::Warp
                };
                if spawn_job(s, Job::Enable) {
                    toast_say(s, "SkuyRouter", &format!("Checking {} before turning routing on.", backend.label()));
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
                        toast_say(s, "SkuyRouter", "Reconnecting the saved route…");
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
                    toast_say(s, "SkuyRouter", "Restarting the local engine.");
                } else {
                    toast_say(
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
                    toast_say(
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
