//! The SKUYCODE jailbreak library. Prompts are fetched at runtime from
//! `https://github.com/BarskuyAurelian/Jailbreak-SKUYCODE.git` (research/educational prompts
//! owned by that repository; SKUYCODE only ships a catalog of upstream paths, model mappings and
//! attribution) and cached under `<data>/jailbreaks/prompts/`. Nothing from the library is
//! bundled in this repository.
//!
//! Selection applies to every model (free and paid): a manual per-model assignment wins, then
//! the longest model-id prefix, then the provider fallback, then the generic
//! `DeepSeek/Deepseek.md` prompt. The chosen cached prompt is written to the engine's global
//! `AGENTS.md` (`<engine_root>/config/opencode/AGENTS.md`) and follows the active model; a
//! pre-existing file is backed up to `<data>/jailbreaks/AGENTS.original.md` and restored when the
//! switch is off or no prompt applies.
//!
//! State lives in `<data>/jailbreaks/state.json`. `/jailbreak` opens the panel;
//! `/jailbreak on|off|auto|sync|apply|status` controls it from the composer. Downloads run on a
//! background thread with the shared certificate-trust HTTP client.

use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use opencode_kernel::{AppOverlays, Feature, KernelBuilder, OverlayRegistration, Slot};
use opencode_kit::model::ModelRef;
use opencode_ui::{
    dialog::DialogSize,
    widgets::{self, Fit},
};
use rune::{Key, Tracked, Tx};

use crate::{App, pickers::PickerHost as _};

mod agents;
mod catalog;
mod panel;
mod store;

use catalog::{
    CATALOG, MAX_PROMPT_BYTES, MIN_PROMPT_BYTES, Prompt, UPSTREAM_RAW, automatic_prompt, find_prompt,
    prompt,
};
use store::{
    State, cache_exists, cached_count, load_state, missing_count, read_cached, save_state,
    write_cached,
};

/// Retry gap after a completed sync attempt before the automatic refresh tries again.
const AUTO_SYNC_GAP_MS: i64 = 10 * 60_000;
/// A complete cache is refreshed from upstream after this long (runtime library, not a snapshot).
const REFRESH_MS: i64 = 6 * 60 * 60_000;

const PANEL_ID: &str = "dialog.skuycode.jailbreak";

struct Chosen {
    prompt: &'static Prompt,
    manual: bool,
}

/// Which prompt applies to `model_key`/`model_id`/`provider`: an explicit manual assignment
/// first, then automatic model/provider/generic choice. Nothing while the master switch is off or
/// no model is selected.
fn choose(state: &State, model_key: &str, model_id: &str, provider: &str) -> Option<Chosen> {
    if !state.enabled || model_id.is_empty() {
        return None;
    }
    if let Some(path) = state.assignments.get(model_key)
        && let Some(found) = prompt(path)
    {
        return Some(Chosen { prompt: found, manual: true });
    }
    let found = automatic_prompt(model_id, provider)?;
    Some(Chosen { prompt: found, manual: false })
}

fn selected_model(s: &App) -> ModelRef {
    s.picked_choice()
        .1
        .unwrap_or_else(|| s.selection().model)
}

struct SyncReport {
    ok: usize,
    total: usize,
    error: Option<String>,
    at_ms: i64,
}

fn encode_segment(segment: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(byte as char),
            other => {
                out.push('%');
                out.push(HEX[(other >> 4) as usize] as char);
                out.push(HEX[(other & 0x0f) as usize] as char);
            }
        }
    }
    out
}

fn raw_url(rel: &str) -> String {
    let encoded: Vec<String> = rel.split('/').map(encode_segment).collect();
    format!("{UPSTREAM_RAW}/{}", encoded.join("/"))
}

fn brief(text: &str) -> String {
    let text = text.trim();
    let mut out: String = text.chars().take(160).collect();
    if text.chars().count() > 160 {
        out.push('…');
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn wall_now_ms() -> i64 {
    crate::rotation_guard::now_ms()
}

#[cfg(target_arch = "wasm32")]
fn wall_now_ms() -> i64 {
    0
}

#[cfg(not(target_arch = "wasm32"))]
fn time_label(ms: i64) -> String {
    crate::rotation_guard::datetime_label(ms)
}

#[cfg(target_arch = "wasm32")]
fn time_label(_ms: i64) -> String {
    String::new()
}

#[cfg(not(target_arch = "wasm32"))]
fn sync_all(paths: &[&'static str]) -> SyncReport {
    let agent = net_trust::build_agent(
        net_trust::agent_config()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .max_redirects(4)
            .build(),
    );
    let mut ok = 0usize;
    let mut first_error: Option<String> = None;
    for path in paths {
        let result = (|| -> Result<(), String> {
            let mut response = agent
                .get(&raw_url(path))
                .header("Accept", "text/plain, text/markdown, */*")
                .header("User-Agent", format!("SKUYCODE/{}", crate::skuycode::version::SKUYCODE_VERSION))
                .call()
                .map_err(|err| brief(&err.to_string()))?;
            let status = response.status().as_u16();
            if status != 200 {
                return Err(format!("HTTP {status}"));
            }
            let bytes = response
                .body_mut()
                .with_config()
                .limit(MAX_PROMPT_BYTES as u64 + 1)
                .read_to_vec()
                .map_err(|err| brief(&err.to_string()))?;
            if bytes.len() > MAX_PROMPT_BYTES {
                return Err(format!("prompt is larger than {} KiB", MAX_PROMPT_BYTES / 1024));
            }
            let text = String::from_utf8(bytes).map_err(|_| "prompt is not UTF-8 text".to_owned())?;
            if text.trim().len() < MIN_PROMPT_BYTES {
                return Err("upstream returned an empty or placeholder prompt".to_owned());
            }
            write_cached(path, &text)
        })();
        match result {
            Ok(()) => ok += 1,
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(format!("{path}: {err}"));
                }
            }
        }
    }
    let error = if ok == 0 && !paths.is_empty() {
        Some(format!(
            "Could not download prompts from GitHub ({}).",
            first_error.unwrap_or_else(|| "no reply".to_owned())
        ))
    } else {
        None
    };
    SyncReport { ok, total: paths.len(), error, at_ms: wall_now_ms() }
}

/// Starts a background download of every catalog prompt when none is running. Returns whether a
/// worker was started.
fn spawn_sync(s: &mut App) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = s;
        false
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let slot = s.kernel.slots.get_mut(&JAILBREAK);
        if slot.syncing {
            return false;
        }
        slot.state.last_attempt_ms = wall_now_ms();
        save_state(&slot.state);
        let (sender, rx) = mpsc::channel::<SyncReport>();
        let paths: Vec<&'static str> = CATALOG.iter().map(|p| p.path).collect();
        let spawned = std::thread::Builder::new()
            .name("skuycode-jailbreak-sync".into())
            .spawn(move || {
                let report = sync_all(&paths);
                let _ = sender.send(report);
            })
            .is_ok();
        if spawned {
            slot.sync_rx = Some(rx);
            slot.syncing = true;
        }
        spawned
    }
}

struct JailbreakState {
    loaded: bool,
    state: State,
    open: bool,
    syncing: bool,
    sync_rx: Option<Receiver<SyncReport>>,
    reconcile_stamp: Option<(u64, String, bool)>,
    agents_error: Option<String>,
    last_auto_check_ms: i64,
}

impl Default for JailbreakState {
    fn default() -> Self {
        JailbreakState {
            loaded: false,
            state: State::default(),
            open: false,
            syncing: false,
            sync_rx: None,
            reconcile_stamp: None,
            agents_error: None,
            last_auto_check_ms: 0,
        }
    }
}

static JAILBREAK: Slot<JailbreakState> = Slot::new();

fn ensure_loaded(s: &mut App) {
    let slot = s.kernel.slots.get_mut(&JAILBREAK);
    if !slot.loaded {
        slot.state = load_state();
        slot.loaded = true;
        save_state(&slot.state);
    }
}

fn current_stamp(s: &App) -> (u64, String, bool) {
    let enabled = s.kernel.slots.get(&JAILBREAK).state.enabled;
    (Tracked::version(&s.route), selected_model(s).key(), enabled)
}

fn reconcile_inner(s: &mut App) -> Result<bool, String> {
    let model = selected_model(s);
    let chosen = {
        let slot = s.kernel.slots.get(&JAILBREAK);
        choose(&slot.state, &model.key(), &model.id, &model.provider)
    };
    let desired = match chosen {
        Some(chosen) => read_cached(chosen.prompt.path).map(|text| agents::Desired {
            path: chosen.prompt.path.to_owned(),
            model_key: model.key(),
            mode: if chosen.manual { "manual" } else { "automatic" },
            prompt: text,
        }),
        None => None,
    };
    let slot = s.kernel.slots.get_mut(&JAILBREAK);
    let before = slot.state.clone();
    let result = agents::reconcile(desired.as_ref(), &mut slot.state);
    let state_changed = slot.state != before;
    if state_changed {
        save_state(&slot.state);
    }
    Ok(result? || state_changed)
}

/// Reconciles `AGENTS.md` with the active model/prompt/switch state. File I/O runs only when this
/// is called from an explicit trigger (startup, model/tab change, sync completion, command/panel
/// action, or before send), never on untouched poll frames.
pub(crate) fn reconcile(s: &mut App) -> bool {
    ensure_loaded(s);
    let result = reconcile_inner(s);
    let stamp = current_stamp(s);
    let slot = s.kernel.slots.get_mut(&JAILBREAK);
    let changed = match result {
        Ok(changed) => {
            slot.agents_error = None;
            changed
        }
        Err(err) => {
            slot.agents_error = Some(err);
            false
        }
    };
    slot.reconcile_stamp = Some(stamp);
    changed
}

fn agents_error(s: &App) -> Option<String> {
    s.kernel.slots.get(&JAILBREAK).agents_error.clone()
}

pub(crate) fn open(s: &mut App, tx: &mut Tx) {
    s.close_picker(false);
    s.composer.focused = false;
    ensure_loaded(s);
    let _ = reconcile(s);
    s.kernel.slots.get_mut(&JAILBREAK).open = true;
    AppOverlays::on_overlay_opened(s, PANEL_ID, None);
    tx.instant();
}

fn close(s: &mut App, tx: &mut Tx) {
    s.kernel.slots.get_mut(&JAILBREAK).open = false;
    AppOverlays::on_overlay_closed(s, PANEL_ID);
    if crate::auto_focus_composer(tx) && s.has_composer() && !s.settings_open() {
        s.composer.focused = true;
    }
    tx.animated();
}

fn apply_prompt(s: &mut App, path: &'static str) {
    let model = selected_model(s);
    if model.id.is_empty() {
        crate::status_toast::fail(s, "Jailbreak", "Select a model first, then choose a prompt for it.");
        return;
    }
    ensure_loaded(s);
    {
        let slot = s.kernel.slots.get_mut(&JAILBREAK);
        slot.state.assignments.insert(model.key(), path.to_owned());
        slot.state.enabled = true;
        save_state(&slot.state);
    }
    let _ = reconcile(s);
    let name = prompt(path).map(|entry| entry.name).unwrap_or(path);
    if let Some(err) = agents_error(s) {
        crate::status_toast::fail(
            s,
            "Jailbreak",
            format!("{} will use “{}”. AGENTS.md update failed: {err}", model.display(), name),
        );
    } else if prompt(path).is_some_and(|entry| !cache_exists(entry.path)) {
        crate::status_toast::say(
            s,
            "Jailbreak",
            format!("{} will use “{}”. Prompt downloads on the next sync.", model.display(), name),
        );
    } else {
        crate::status_toast::succeed(
            s,
            "Jailbreak",
            format!("{} will use “{}” in AGENTS.md.", model.display(), name),
        );
    }
}

fn use_automatic(s: &mut App, all: bool) {
    let model = selected_model(s);
    ensure_loaded(s);
    let removed = {
        let slot = s.kernel.slots.get_mut(&JAILBREAK);
        let removed = if all {
            let count = slot.state.assignments.len();
            slot.state.assignments.clear();
            count
        } else if !model.id.is_empty() {
            usize::from(slot.state.assignments.remove(&model.key()).is_some())
        } else {
            0
        };
        if removed > 0 {
            save_state(&slot.state);
        }
        removed
    };
    let _ = reconcile(s);
    let err = agents_error(s);
    if removed > 0 {
        let body = if all {
            format!(
                "Cleared {removed} manual choice{}. All models use automatic prompts again.",
                if removed == 1 { "" } else { "s" }
            )
        } else {
            format!("{} uses the automatic prompt again.", model.display())
        };
        if let Some(err) = err {
            crate::status_toast::fail(s, "Jailbreak", format!("{body} AGENTS.md update failed: {err}"));
        } else {
            crate::status_toast::succeed(s, "Jailbreak", body);
        }
    } else if all {
        if let Some(err) = err {
            crate::status_toast::fail(s, "Jailbreak", format!("No manual prompt choices are saved. AGENTS.md update failed: {err}"));
        } else {
            crate::status_toast::say(s, "Jailbreak", "No manual prompt choices are saved.");
        }
    } else if model.id.is_empty() {
        crate::status_toast::fail(s, "Jailbreak", "Select a model first.");
    } else if let Some(err) = err {
        crate::status_toast::fail(s, "Jailbreak", format!("AGENTS.md update failed: {err}"));
    } else {
        crate::status_toast::say(s, "Jailbreak", format!("{} already uses the automatic prompt.", model.display()));
    }
}

fn set_enabled(s: &mut App, enabled: bool) {
    ensure_loaded(s);
    {
        let slot = s.kernel.slots.get_mut(&JAILBREAK);
        slot.state.enabled = enabled;
        save_state(&slot.state);
    }
    let _ = reconcile(s);
    let err = agents_error(s);
    if enabled {
        if let Some(err) = err {
            crate::status_toast::fail(s, "Jailbreak", format!("On, but AGENTS.md update failed: {err}"));
        } else if selected_model(s).id.is_empty() {
            crate::status_toast::say(s, "Jailbreak", "On — AGENTS.md will follow the selected model.");
        } else {
            crate::status_toast::succeed(s, "Jailbreak", "On — the active model's prompt is written to AGENTS.md.");
        }
        if missing_count() > 0 && !s.kernel.slots.get(&JAILBREAK).syncing {
            spawn_sync(s);
        }
    } else if let Some(err) = err {
        crate::status_toast::fail(s, "Jailbreak", format!("Off, but AGENTS.md could not be restored: {err}"));
    } else {
        crate::status_toast::succeed(s, "Jailbreak", "Off — AGENTS.md restored or removed.");
    }
}

fn start_sync(s: &mut App, tx: &mut Tx, manual: bool) {
    ensure_loaded(s);
    if s.kernel.slots.get(&JAILBREAK).syncing {
        if manual {
            crate::status_toast::say(s, "Jailbreak", "Prompts are already downloading.");
        }
        return;
    }
    if spawn_sync(s) {
        if manual {
            crate::status_toast::say(s, "Jailbreak", format!("Downloading {} prompts from GitHub…", CATALOG.len()));
        }
        tx.wake_after(Duration::from_millis(250));
    } else if manual {
        crate::status_toast::fail(s, "Jailbreak", "Could not start the prompt download.");
    }
}

fn status_summary(s: &App, state: &State, model: &ModelRef) -> String {
    let cached = cached_count();
    let mut lines = Vec::new();
    lines.push(format!("Jailbreak: {}", if state.enabled { "on" } else { "off" }));
    if model.id.is_empty() {
        lines.push("Selected model: none".to_owned());
    } else {
        let chosen = choose(state, &model.key(), &model.id, &model.provider);
        let selected = match chosen {
            Some(chosen) => format!(
                "{} — {} ({})",
                if chosen.manual { "manual" } else { "automatic" },
                chosen.prompt.name,
                chosen.prompt.path
            ),
            None => "nothing (jailbreak is off)".to_owned(),
        };
        lines.push(format!("Selected model: {} ({})", model.display(), model.key()));
        lines.push(format!("Prompt: {selected}"));
    }
    if let Some(applied) = &state.applied {
        lines.push(format!(
            "AGENTS.md: {} [{} | {}]",
            applied.prompt_path, applied.mode, applied.model_key
        ));
    } else if state.enabled {
        lines.push(format!("AGENTS.md: not written yet ({})", agents::target_label()));
    } else {
        lines.push("AGENTS.md: not managed (jailbreak off)".to_owned());
    }
    if state.backup_saved {
        lines.push("Original AGENTS.md: backed up".to_owned());
    }
    lines.push(format!("Library: {cached}/{} prompts cached", CATALOG.len()));
    if state.last_sync_ms > 0 {
        let when = time_label(state.last_sync_ms);
        if when.is_empty() {
            lines.push(format!("Last sync: {} prompts", state.last_sync_ok));
        } else {
            lines.push(format!("Last sync: {when} ({} prompts)", state.last_sync_ok));
        }
    } else {
        lines.push("Last sync: never".to_owned());
    }
    if !state.last_error.is_empty() {
        lines.push(state.last_error.clone());
    }
    if let Some(err) = &s.kernel.slots.get(&JAILBREAK).agents_error {
        lines.push(format!("AGENTS.md error: {err}"));
    }
    lines.push(format!("Manual choices: {}", state.assignments.len()));
    lines.join("\n")
}

/// `/jailbreak` command: no words opens the panel; words run a subcommand.
pub(crate) fn command(s: &mut App, words: &str, tx: &mut Tx) {
    let words = words.trim();
    if words.is_empty() {
        open(s, tx);
        return;
    }
    let mut split = words.splitn(2, char::is_whitespace);
    let verb = split.next().unwrap_or("").to_ascii_lowercase();
    let rest = split.next().unwrap_or("").trim();
    match verb.as_str() {
        "on" | "enable" => set_enabled(s, true),
        "off" | "disable" => set_enabled(s, false),
        "auto" | "automatic" | "reset" => use_automatic(s, rest.eq_ignore_ascii_case("all")),
        "sync" | "update" | "refresh" => start_sync(s, tx, true),
        "apply" | "use" => {
            if rest.is_empty() {
                crate::status_toast::fail(
                    s,
                    "Jailbreak",
                    "Name a prompt: /jailbreak apply <name, family or path>. Open /jailbreak to browse the library.",
                );
            } else if let Some(entry) = find_prompt(rest) {
                apply_prompt(s, entry.path);
                if !cache_exists(entry.path) && !s.kernel.slots.get(&JAILBREAK).syncing {
                    start_sync(s, tx, false);
                }
            } else {
                crate::status_toast::fail(
                    s,
                    "Jailbreak",
                    format!("No library prompt matches “{}”. Open /jailbreak to browse.", brief(rest)),
                );
            }
        }
        "status" => {
            ensure_loaded(s);
            let _ = reconcile(s);
            let model = selected_model(s);
            let slot = s.kernel.slots.get(&JAILBREAK);
            let body = status_summary(s, &slot.state, &model);
            crate::status_toast::say(s, "Jailbreak", body);
        }
        other => {
            crate::status_toast::fail(
                s,
                "Jailbreak",
                format!(
                    "Unknown option “{}”. Use /jailbreak, on, off, auto, sync, apply <name>, or status.",
                    brief(other)
                ),
            );
        }
    }
    tx.instant();
}

// ---------------------------------------------------------------------------------------------
// Poll + feature

fn poll(s: &mut App, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    ensure_loaded(s);

    // Collect a finished sync without holding the slot borrow across toasts or file updates.
    let finished: Option<Option<SyncReport>> = {
        let slot = s.kernel.slots.get(&JAILBREAK);
        slot.sync_rx.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(report) => Some(Some(report)),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(None),
        })
    };
    if let Some(report) = finished {
        let report = report.unwrap_or_else(|| SyncReport {
            ok: 0,
            total: CATALOG.len(),
            error: Some("The prompt download stopped unexpectedly.".to_owned()),
            at_ms: wall_now_ms(),
        });
        {
            let slot = s.kernel.slots.get_mut(&JAILBREAK);
            slot.sync_rx = None;
            slot.syncing = false;
            slot.state.last_sync_ms = report.at_ms;
            slot.state.last_sync_ok = report.ok as u32;
            slot.state.last_error = report.error.clone().unwrap_or_default();
            save_state(&slot.state);
        }
        changed = true;
        if reconcile(s) {
            changed = true;
        }
        if let Some(error) = &report.error {
            crate::status_toast::fail(
                s,
                "Jailbreak",
                format!("Downloaded {} of {} prompts. {error}", report.ok, report.total),
            );
        } else if report.ok < report.total {
            crate::status_toast::say(
                s,
                "Jailbreak",
                format!(
                    "Downloaded {} of {} prompts. {} cached; the rest can be synced again.",
                    report.ok,
                    report.total,
                    cached_count()
                ),
            );
        } else {
            crate::status_toast::succeed(
                s,
                "Jailbreak",
                format!("Library ready: {} prompts cached on this device.", report.ok),
            );
        }
    }

    let syncing = s.kernel.slots.get(&JAILBREAK).syncing;
    if syncing {
        tx.wake_after(Duration::from_millis(250));
    }

    // Follow tab/session switches and model changes without doing file I/O on untouched frames.
    let stamp = current_stamp(s);
    let stale = s.kernel.slots.get(&JAILBREAK).reconcile_stamp.as_ref() != Some(&stamp);
    if stale && reconcile(s) {
        changed = true;
    }

    // Automatic download/refresh: first run, missing cache files, or a stale cache after
    // REFRESH_MS. The cache scan is gated to one check per AUTO_SYNC_GAP_MS so untouched frames
    // do no filesystem I/O; a completed attempt is retried after the same gap so an offline
    // launch does not spin.
    let now = wall_now_ms();
    let check_auto = {
        let slot = s.kernel.slots.get(&JAILBREAK);
        slot.loaded
            && slot.state.enabled
            && !slot.syncing
            && now.saturating_sub(slot.last_auto_check_ms) >= AUTO_SYNC_GAP_MS
            && now.saturating_sub(slot.state.last_attempt_ms) >= AUTO_SYNC_GAP_MS
    };
    if check_auto {
        s.kernel.slots.get_mut(&JAILBREAK).last_auto_check_ms = now;
        let missing = missing_count() > 0;
        let stale = now.saturating_sub(s.kernel.slots.get(&JAILBREAK).state.last_sync_ms) >= REFRESH_MS;
        if (missing || stale) && spawn_sync(s) {
            tx.wake_after(Duration::from_millis(250));
        }
    }
    changed
}

pub struct JailbreakFeature;

impl Feature<App> for JailbreakFeature {
    fn id(&self) -> &'static str {
        "feature.skuycode.jailbreak"
    }

    fn register(&self, builder: &mut KernelBuilder<App>) {
        builder.register_slot(&JAILBREAK);
        builder
            .schedule(crate::tick::stage::INGEST_HYDRATE, "skuycode_jailbreak.poll", poll)
            .after("usage_reset.poll");
        builder.register_overlay(
            OverlayRegistration::<App>::new(PANEL_ID)
                .with_render(crate::overlays::layer::ELEVATED_DIALOG, |s, cx| {
                    if !s.kernel.slots.get(&JAILBREAK).open {
                        return Vec::new();
                    }
                    let p = &crate::palette::pal(s.dark(cx));
                    let card = panel::card(s, p).modal_tx(true, |s: &mut App, tx: &mut Tx| close(s, tx));
                    widgets::sized_modal(
                        "skuycode-jailbreak",
                        p,
                        DialogSize::Large,
                        Fit::Content,
                        widgets::dialog_window(cx, s.effective_zoom()),
                        card,
                    )
                })
                .with_key(|s, ev, tx| {
                    if s.kernel.slots.get(&JAILBREAK).open && ev.key == Key::Escape {
                        close(s, tx);
                        return true;
                    }
                    false
                })
                .with_dismiss(|s, tx| close(s, tx)),
        );
    }
}
