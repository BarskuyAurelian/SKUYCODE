//! The `/jailbreak` library panel: toggle, prompt list, manual overrides and status.

use opencode_ui::{
    palette::{Pal, kit},
    widgets::{self, DialogKind},
};
use rune::{El, TextStyle, Tx, col, row, spacer, text};
use rune_kit::ButtonVariant;

use crate::App;

use super::catalog::{CATALOG, UPSTREAM_REPO, UPSTREAM_SNAPSHOT, automatic_prompt, prompt};
use super::store::{cache_exists, cached_count};
use super::{
    JAILBREAK, apply_prompt, ensure_loaded, reconcile, selected_model, set_enabled, start_sync,
    status_summary, use_automatic,
};

const TITLE: TextStyle = TextStyle::new(20.0, 560.0).lh(28.0).tracking(-0.4);

pub(super) fn card(s: &App, p: &Pal) -> El {
    let k = &kit(p);
    let slot = s.kernel.slots.get(&JAILBREAK);
    let state = &slot.state;
    let model = selected_model(s);
    let has_model = !model.id.is_empty();
    let key = model.key();
    let manual = state.assignments.get(&key).and_then(|path| prompt(path));
    let auto = has_model
        .then(|| automatic_prompt(&model.id, &model.provider))
        .flatten();
    let applying = if !state.enabled {
        "Jailbreak is off — AGENTS.md is not managed.".to_owned()
    } else if !has_model {
        "Select a model to write its prompt to AGENTS.md.".to_owned()
    } else if let Some(entry) = manual {
        if cache_exists(entry.path) {
            format!("Manual for {}: {} → AGENTS.md", model.display(), entry.name)
        } else {
            format!("Manual for {}: {} (not downloaded yet — Sync library)", model.display(), entry.name)
        }
    } else if let Some(entry) = auto {
        if cache_exists(entry.path) {
            format!("Automatic for {}: {} → AGENTS.md", model.display(), entry.name)
        } else {
            format!("Automatic for {}: {} (not downloaded yet — Sync library)", model.display(), entry.name)
        }
    } else {
        format!("No prompt is available for {}.", model.display())
    };
    let sync_line = if slot.syncing {
        format!("Downloading {} prompts from GitHub…", CATALOG.len())
    } else if state.last_sync_ms > 0 {
        let when = super::time_label(state.last_sync_ms);
        if when.is_empty() {
            format!(
                "Library: {}/{} prompts cached · last sync {} prompts",
                cached_count(),
                CATALOG.len(),
                state.last_sync_ok
            )
        } else {
            format!("Library: {}/{} prompts cached · last synced {when}", cached_count(), CATALOG.len())
        }
    } else {
        format!("Library: {}/{} prompts cached · not synced yet", cached_count(), CATALOG.len())
    };

    let mut card = widgets::dialog_card(p, DialogKind::Form)
        .key("skuycode-jailbreak")
        .label_static("Jailbreak library")
        .px(22.0)
        .pt(22.0)
        .pb(18.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text("Jailbreak library").font(TITLE).color(p.text))
                .child(spacer())
                .child(
                    widgets::button(
                        if state.enabled { "Jailbreak · On" } else { "Jailbreak · Off" },
                        if state.enabled { ButtonVariant::Contrast } else { ButtonVariant::Ghost },
                    )
                    .on_press(|s: &mut App, tx: &mut Tx| {
                        ensure_loaded(s);
                        let next = !s.kernel.slots.get(&JAILBREAK).state.enabled;
                        set_enabled(s, next);
                        tx.animated();
                    })
                    .build(k)
                    .key("skuycode-jailbreak-toggle"),
                ),
        )
        .child(
            text(
                "Writes the BarskuyAurelian/Jailbreak-SKUYCODE prompt for the selected model to the engine's global \
                 AGENTS.md and updates it when the model changes. Prompts download on first use and are cached on \
                 this device — nothing from the library is bundled with SKUYCODE. Tool permissions stay the same.",
            )
            .font(widgets::BODY)
            .color(p.muted)
            .wrap(),
        )
        .child(text(applying).font(widgets::BODY_MED).color(p.text).wrap())
        .child(text(sync_line).font(widgets::BODY).color(p.muted).wrap())
        .children((!state.last_error.is_empty() && !slot.syncing).then(|| {
            text(state.last_error.clone()).font(widgets::BODY).color(p.danger).wrap()
        }))
        .children(slot.agents_error.as_ref().map(|err| {
            text(format!("AGENTS.md: {err}")).font(widgets::BODY).color(p.danger).wrap()
        }));

    let mut actions = row().w_full().center_y().gap(6.0).child(
        widgets::button(if slot.syncing { "Syncing…" } else { "Sync library" }, ButtonVariant::Ghost)
            .disabled(slot.syncing)
            .on_press(|s: &mut App, tx: &mut Tx| start_sync(s, tx, true))
            .build(k)
            .key("skuycode-jailbreak-sync"),
    );
    if manual.is_some() {
        actions = actions.child(
            widgets::button("Use automatic", ButtonVariant::Ghost)
                .on_press(|s: &mut App, tx: &mut Tx| {
                    use_automatic(s, false);
                    tx.animated();
                })
                .build(k)
                .key("skuycode-jailbreak-auto"),
        );
    }
    card = card.child(actions);

    let mut list = col().w_full().gap(4.0);
    for (index, entry) in CATALOG.iter().enumerate() {
        let is_manual = manual.is_some_and(|chosen| chosen.path == entry.path);
        let is_auto = state.enabled && manual.is_none() && auto.is_some_and(|chosen| chosen.path == entry.path);
        let present = cache_exists(entry.path);
        let state_line = format!(
            "{} · {} · {}",
            entry.family,
            entry.hint,
            if present { "cached" } else { "needs sync" }
        );
        let mut right = row().center_y().gap(6.0);
        if is_manual {
            right = right.child(text("✓ Manual").font(widgets::BODY_MED).color(p.accent)).child(
                widgets::button("Use automatic", ButtonVariant::Ghost)
                    .on_press(|s: &mut App, tx: &mut Tx| {
                        use_automatic(s, false);
                        tx.animated();
                    })
                    .build(k)
                    .key(format!("skuycode-jailbreak-row-auto-{index}")),
            );
        } else if is_auto {
            right = right.child(text("✓ Automatic").font(widgets::BODY_MED).color(p.accent));
        } else {
            let path = entry.path;
            right = right.child(
                widgets::button("Use", ButtonVariant::Ghost)
                    .disabled(!has_model)
                    .on_press(move |s: &mut App, tx: &mut Tx| {
                        apply_prompt(s, path);
                        if !cache_exists(path) && !s.kernel.slots.get(&JAILBREAK).syncing {
                            start_sync(s, tx, false);
                        }
                        tx.animated();
                    })
                    .build(k)
                    .key(format!("skuycode-jailbreak-row-use-{index}")),
            );
        }
        list = list.child(
            row()
                .key(format!("skuycode-jailbreak-row-{index}"))
                .w_full()
                .center_y()
                .gap(8.0)
                .px(10.0)
                .py(6.0)
                .radius(8.0)
                .fill(if is_manual || is_auto { p.pressed } else { p.layer1 })
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(
                            row().gap(6.0).center_y()
                                .child(text(entry.name).font(widgets::BODY_MED).color(p.text).truncate())
                                .child(text(entry.path.to_owned()).font(widgets::BODY).color(p.faint).truncate()),
                        )
                        .child(text(state_line).font(widgets::BODY).color(p.muted).truncate()),
                )
                .child(right),
        );
    }
    let list_scroll = opencode_ui::scroller::scroller("skuycode-jailbreak-list")
        .build::<App>(p, col().w_full().max_h(230.0).gap(2.0), list);
    card = card.child(list_scroll);

    card.child(
        text(format!(
            "Prompts are written and maintained by BarskuyAurelian/Jailbreak-SKUYCODE (research/educational use) and fetched from its main branch at runtime. \
             SKUYCODE does not bundle or relicense them. Catalog verified against commit {}.",
            &UPSTREAM_SNAPSHOT[..12]
        ))
        .font(widgets::BODY)
        .color(p.faint)
        .wrap(),
    )
    .child(
        row()
            .mt(4.0)
            .w_full()
            .center_y()
            .gap(6.0)
            .child(
                widgets::button("Source on GitHub", ButtonVariant::Ghost)
                    .on_press(|_: &mut App, tx: &mut Tx| {
                        crate::open_in::open_external(tx, UPSTREAM_REPO);
                    })
                    .build(k)
                    .key("skuycode-jailbreak-source"),
            )
            .child(
                widgets::button("Status", ButtonVariant::Ghost)
                    .on_press(|s: &mut App, tx: &mut Tx| {
                        ensure_loaded(s);
                        let _ = reconcile(s);
                        let model = selected_model(s);
                        let slot = s.kernel.slots.get(&JAILBREAK);
                        let body = status_summary(s, &slot.state, &model);
                        crate::status_toast::say(s, "Jailbreak", body);
                        tx.instant();
                    })
                    .build(k)
                    .key("skuycode-jailbreak-status"),
            )
            .child(spacer())
            .child(
                widgets::button("Done", ButtonVariant::Contrast)
                    .on_press(|s: &mut App, tx: &mut Tx| super::close(s, tx))
                    .build(k)
                    .key("skuycode-jailbreak-done")
                    .autofocus(),
            ),
    )
}
