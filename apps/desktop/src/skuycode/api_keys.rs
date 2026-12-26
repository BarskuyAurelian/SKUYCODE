//! SKUYCODE API Keys dialog for the bundled Exa and SerpApi MCP servers.
//!
//! Keys entered here are stored in the OS keyring through
//! `opencode_plugin_runtime::secrets` (and never in `opencode.json`, environment variables,
//! prompts, model context, logs or tool output). Fields are masked by default with an eye toggle.
//! The local `mcp_bridge` reads the saved key per request and adds the provider's auth header
//! only to the outbound MCP HTTPS call; when no key is saved it falls back to the optional
//! `EXA_API_KEY` / `SERPAPI_API_KEY` environment variable.

#![forbid(unsafe_code)]

use std::sync::mpsc::{self, Receiver, TryRecvError};

use opencode_kernel::{AppOverlays, CommandEntry, Feature, KernelBuilder, OverlayRegistration, Slot};
use opencode_plugin_runtime::secrets::{self, Credentials, SecretValue};
use opencode_ui::{
    dialog::DialogSize,
    focus::FocusExt,
    palette::{Pal, kit},
    widgets::{self, DialogKind, Fit},
};
use rune::{Color, El, Key, TextEdit, TextStyle, Tx, col, row, spacer, text};
use rune_kit::{ButtonVariant, TextInput};
use rune_theme_opencode::icons as ic;

use crate::{App, pickers::PickerHost as _};

const ID: &str = "dialog.skuycode.api-keys";
pub(crate) const PLUGIN_ID: &str = "skuycode";
const TITLE: TextStyle = TextStyle::new(20.0, 560.0).lh(28.0).tracking(-0.4);
const KEY_INPUT: TextStyle = TextStyle::new(12.0, 440.0).mono().lh(16.0);
const NOTE: TextStyle = TextStyle::new(11.0, 440.0).lh(15.0);
const MAX_KEY_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Provider {
    Exa,
    SerpApi,
}

impl Provider {
    pub(crate) const ALL: [Provider; 2] = [Provider::Exa, Provider::SerpApi];

    pub(crate) const fn index(self) -> usize {
        match self {
            Provider::Exa => 0,
            Provider::SerpApi => 1,
        }
    }

    pub(crate) const fn arg(self) -> &'static str {
        match self {
            Provider::Exa => "exa",
            Provider::SerpApi => "serpapi",
        }
    }

    pub(crate) const fn key_id(self) -> &'static str {
        match self {
            Provider::Exa => "exa_api_key",
            Provider::SerpApi => "serpapi_api_key",
        }
    }

    pub(crate) const fn env_key(self) -> &'static str {
        match self {
            Provider::Exa => "EXA_API_KEY",
            Provider::SerpApi => "SERPAPI_API_KEY",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Provider::Exa => "Exa",
            Provider::SerpApi => "SerpApi",
        }
    }

    pub(crate) const fn endpoint(self) -> &'static str {
        match self {
            Provider::Exa => "https://mcp.exa.ai/mcp",
            Provider::SerpApi => "https://mcp.serpapi.com/mcp",
        }
    }
}

/// Trims surrounding whitespace and rejects empty, oversized, or non-printable-ASCII keys.
/// Printable ASCII without spaces cannot break HTTP auth headers (no CR/LF or control bytes).
pub(crate) fn validate_key(raw: &str) -> Result<&str, &'static str> {
    let clean = raw.trim();
    if clean.is_empty() {
        return Err("Paste an API key first.");
    }
    if clean.len() > MAX_KEY_BYTES {
        return Err("This API key is too long.");
    }
    if !clean.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err("API keys can only contain printable ASCII characters with no spaces.");
    }
    Ok(clean)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum KeyState {
    #[default]
    Checking,
    Saved,
    FromEnv,
    Missing,
}

impl KeyState {
    fn summary(self, provider: Provider) -> String {
        match self {
            KeyState::Checking => "Checking…".to_owned(),
            KeyState::Saved => "Saved in system keyring".to_owned(),
            KeyState::FromEnv => format!("Using {} from environment", provider.env_key()),
            KeyState::Missing => "No key saved".to_owned(),
        }
    }

    fn color(self, p: &Pal) -> Color {
        match self {
            KeyState::Checking => p.muted,
            KeyState::Saved => p.success,
            KeyState::FromEnv => p.accent,
            KeyState::Missing => p.faint,
        }
    }
}

struct FormError {
    provider: Option<Provider>,
    message: String,
}

enum Msg {
    Loaded([KeyState; 2]),
    Saved { provider: Provider, ok: bool },
    Removed { provider: Provider, ok: bool, state: KeyState },
}

enum Phase {
    Idle,
    Loading {
        rx: Receiver<Msg>,
    },
    Saving {
        rx: Receiver<Msg>,
        provider: Provider,
    },
    Removing {
        rx: Receiver<Msg>,
        provider: Provider,
    },
}

impl Default for Phase {
    fn default() -> Self {
        Phase::Idle
    }
}

impl Phase {
    fn busy(&self) -> bool {
        !matches!(self, Phase::Idle)
    }

    fn rx(&self) -> Option<&Receiver<Msg>> {
        match self {
            Phase::Idle => None,
            Phase::Loading { rx } | Phase::Saving { rx, .. } | Phase::Removing { rx, .. } => Some(rx),
        }
    }
}

enum Taken {
    Idle,
    Empty,
    Gone,
    Message(Msg),
}

#[derive(Default)]
struct ApiKeysState {
    open: bool,
    exa_edit: TextEdit,
    serpapi_edit: TextEdit,
    visible: [bool; 2],
    status: [KeyState; 2],
    phase: Phase,
    error: Option<FormError>,
    notice: Option<String>,
}

impl ApiKeysState {
    fn edit(&self, provider: Provider) -> &TextEdit {
        match provider {
            Provider::Exa => &self.exa_edit,
            Provider::SerpApi => &self.serpapi_edit,
        }
    }

    fn edit_mut(&mut self, provider: Provider) -> &mut TextEdit {
        match provider {
            Provider::Exa => &mut self.exa_edit,
            Provider::SerpApi => &mut self.serpapi_edit,
        }
    }

    fn clear_edit(&mut self, provider: Provider) {
        self.visible[provider.index()] = false;
        let edit = self.edit_mut(provider);
        edit.replace_text("");
        edit.set_revealed(false);
    }

    fn set_revealed(&mut self, provider: Provider, visible: bool) {
        self.visible[provider.index()] = visible;
        self.edit_mut(provider).set_revealed(visible);
    }

    fn invalid_for(&self, provider: Provider) -> bool {
        self.error
            .as_ref()
            .is_some_and(|error| error.provider == Some(provider))
    }
}

static STATE: Slot<ApiKeysState> = Slot::new();

fn read_state(store: &Credentials, provider: Provider) -> KeyState {
    if secrets::get_in(store, PLUGIN_ID, provider.key_id()).is_some() {
        return KeyState::Saved;
    }
    match std::env::var(provider.env_key()) {
        Ok(raw) => {
            let raw = SecretValue::new(raw);
            let valid = validate_key(raw.as_str()).is_ok();
            drop(raw);
            if valid {
                KeyState::FromEnv
            } else {
                KeyState::Missing
            }
        }
        Err(_) => KeyState::Missing,
    }
}

fn wake(waker: &Option<rune::Waker>) {
    if let Some(waker) = waker {
        waker();
    }
}

fn spawn_load(s: &mut App) {
    let (ev_tx, rx) = mpsc::channel::<Msg>();
    let waker = (*s.waker).clone();
    let store = secrets::default_store();
    let spawned = std::thread::Builder::new()
        .name("skuycode-api-keys".into())
        .spawn(move || {
            let states = [read_state(&store, Provider::Exa), read_state(&store, Provider::SerpApi)];
            let _ = ev_tx.send(Msg::Loaded(states));
            wake(&waker);
        });
    let state = s.kernel.slots.get_mut(&STATE);
    match spawned {
        Ok(_) => state.phase = Phase::Loading { rx },
        Err(_) => {
            state.status = [KeyState::Missing; 2];
            state.error = Some(FormError {
                provider: None,
                message: "Could not check saved API keys.".to_owned(),
            });
        }
    }
}

fn save_key(s: &mut App, provider: Provider, tx: &mut Tx) {
    if s.kernel.slots.get(&STATE).phase.busy() {
        return;
    }
    let validated: Result<SecretValue, &'static str> = {
        let state = s.kernel.slots.get_mut(&STATE);
        match validate_key(&state.edit_mut(provider).text) {
            Ok(clean) => Ok(SecretValue::new(clean)),
            Err(message) => Err(message),
        }
    };
    let secret = match validated {
        Ok(secret) => secret,
        Err(message) => {
            let state = s.kernel.slots.get_mut(&STATE);
            state.notice = None;
            state.error = Some(FormError {
                provider: Some(provider),
                message: message.to_owned(),
            });
            tx.instant();
            return;
        }
    };
    let (ev_tx, rx) = mpsc::channel::<Msg>();
    let waker = (*s.waker).clone();
    let store = secrets::default_store();
    let spawned = std::thread::Builder::new()
        .name("skuycode-api-keys".into())
        .spawn(move || {
            let ok = secrets::set_in(&store, PLUGIN_ID, provider.key_id(), secret.as_str());
            drop(secret);
            let _ = ev_tx.send(Msg::Saved { provider, ok });
            wake(&waker);
        });
    let state = s.kernel.slots.get_mut(&STATE);
    match spawned {
        Ok(_) => {
            state.phase = Phase::Saving { rx, provider };
            state.error = None;
            state.notice = None;
            tx.instant();
        }
        Err(_) => {
            state.notice = None;
            state.error = Some(FormError {
                provider: Some(provider),
                message: "Could not start the keyring worker.".to_owned(),
            });
            tx.instant();
        }
    }
}

fn remove_key(s: &mut App, provider: Provider, tx: &mut Tx) {
    if s.kernel.slots.get(&STATE).phase.busy() {
        return;
    }
    let (ev_tx, rx) = mpsc::channel::<Msg>();
    let waker = (*s.waker).clone();
    let store = secrets::default_store();
    let spawned = std::thread::Builder::new()
        .name("skuycode-api-keys".into())
        .spawn(move || {
            let removed = secrets::delete_in(&store, PLUGIN_ID, provider.key_id());
            let state = read_state(&store, provider);
            let ok = removed || state != KeyState::Saved;
            let _ = ev_tx.send(Msg::Removed { provider, ok, state });
            wake(&waker);
        });
    let state = s.kernel.slots.get_mut(&STATE);
    match spawned {
        Ok(_) => {
            state.phase = Phase::Removing { rx, provider };
            state.error = None;
            state.notice = None;
            tx.instant();
        }
        Err(_) => {
            state.notice = None;
            state.error = Some(FormError {
                provider: Some(provider),
                message: "Could not start the keyring worker.".to_owned(),
            });
            tx.instant();
        }
    }
}

pub(crate) fn open(s: &mut App, tx: &mut Tx) {
    s.close_picker(false);
    s.composer.focused = false;
    let mut load = false;
    {
        let state = s.kernel.slots.get_mut(&STATE);
        state.open = true;
        state.exa_edit = TextEdit::new("");
        state.serpapi_edit = TextEdit::new("");
        state.visible = [false; 2];
        state.error = None;
        state.notice = None;
        if !state.phase.busy() {
            state.status = [KeyState::Checking; 2];
            load = true;
        }
    }
    if load {
        spawn_load(s);
    }
    AppOverlays::on_overlay_opened(s, ID, None);
    tx.instant();
}

fn close(s: &mut App, tx: &mut Tx) {
    {
        let state = s.kernel.slots.get_mut(&STATE);
        state.open = false;
        state.exa_edit = TextEdit::new("");
        state.serpapi_edit = TextEdit::new("");
        state.visible = [false; 2];
        state.error = None;
        state.notice = None;
    }
    AppOverlays::on_overlay_closed(s, ID);
    if crate::auto_focus_composer(tx) && s.has_composer() && !s.settings_open() {
        s.composer.focused = true;
    }
    tx.animated();
}

fn poll(s: &mut App, _now: f64, _tx: &mut Tx) -> bool {
    let mut changed = false;
    loop {
        let taken = {
            let state = s.kernel.slots.get(&STATE);
            match state.phase.rx() {
                None => Taken::Idle,
                Some(rx) => match rx.try_recv() {
                    Ok(msg) => Taken::Message(msg),
                    Err(TryRecvError::Empty) => Taken::Empty,
                    Err(TryRecvError::Disconnected) => Taken::Gone,
                },
            }
        };
        match taken {
            Taken::Idle | Taken::Empty => break,
            Taken::Gone => {
                let state = s.kernel.slots.get_mut(&STATE);
                let failed = match state.phase {
                    Phase::Idle => None,
                    Phase::Loading { .. } => None,
                    Phase::Saving { provider, .. } | Phase::Removing { provider, .. } => Some(provider),
                };
                state.phase = Phase::Idle;
                state.notice = None;
                state.error = Some(FormError {
                    provider: failed,
                    message: match failed {
                        Some(_) => "The keyring worker stopped unexpectedly.".to_owned(),
                        None => "Could not check saved API keys.".to_owned(),
                    },
                });
                changed = true;
                break;
            }
            Taken::Message(msg) => {
                let state = s.kernel.slots.get_mut(&STATE);
                state.phase = Phase::Idle;
                match msg {
                    Msg::Loaded(states) => {
                        state.status = states;
                    }
                    Msg::Saved { provider, ok } => {
                        if ok {
                            state.clear_edit(provider);
                            state.status[provider.index()] = KeyState::Saved;
                            state.error = None;
                            state.notice = Some(format!("{} key saved in the OS keyring.", provider.label()));
                        } else {
                            state.notice = None;
                            state.error = Some(FormError {
                                provider: Some(provider),
                                message: format!(
                                    "Could not save the {} key in the OS keyring. Check that the system keyring is available.",
                                    provider.label()
                                ),
                            });
                        }
                    }
                    Msg::Removed { provider, ok, state: next } => {
                        state.status[provider.index()] = next;
                        if ok {
                            state.error = None;
                            state.notice = Some(format!("{} key removed from the OS keyring.", provider.label()));
                        } else {
                            state.notice = None;
                            state.error = Some(FormError {
                                provider: Some(provider),
                                message: format!("Could not remove the {} key from the OS keyring.", provider.label()),
                            });
                        }
                    }
                }
                changed = true;
            }
        }
    }
    changed
}

fn card(s: &App, p: &Pal) -> El {
    let k = &kit(p);
    let state = s.kernel.slots.get(&STATE);
    let busy = state.phase.busy();
    let loading = matches!(state.phase, Phase::Loading { .. });
    let mut card = widgets::dialog_card(p, DialogKind::Form)
        .key("skuycode-api-keys")
        .label_static("API Keys")
        .px(22.0)
        .pt(22.0)
        .pb(18.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(text("API Keys").font(TITLE).color(p.text))
                .child(spacer())
                .child(text("OS keyring").font(NOTE).color(p.faint)),
        )
        .child(
            text("Paste an Exa or SerpApi key to store it in the system keyring. Keys are masked by default and only sent to that provider's MCP endpoint — never in config, environment variables, prompts, or model context.")
                .font(widgets::BODY)
                .color(p.muted)
                .wrap()
                .mb(2.0),
        );
    for provider in Provider::ALL {
        let idx = provider.index();
        let status = state.status[idx];
        let edit = state.edit(provider);
        let visible = state.visible[idx];
        let invalid = state.invalid_for(provider);
        let has_key = status == KeyState::Saved;
        let empty = edit.text.trim().is_empty();

        let input = TextInput::new(edit)
            .placeholder(format!("Paste {} API key", provider.label()))
            .label(format!("{} API key", provider.label()))
            .spellcheck(false)
            .width(None)
            .height(26.0)
            .plain()
            .text_style(KEY_INPUT)
            .disabled(busy)
            .invalid(invalid)
            .secure()
            .on_edit_opt(move |s: &mut App| Some(s.kernel.slots.get_mut(&STATE).edit_mut(provider)))
            .on_change(move |s: &mut App, tx: &mut Tx| {
                let state = s.kernel.slots.get_mut(&STATE);
                state.error = None;
                state.notice = None;
                tx.instant();
            })
            .on_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| {
                if ev.key == Key::Escape {
                    close(s, tx);
                    true
                } else {
                    false
                }
            })
            .on_submit(move |s: &mut App, tx: &mut Tx| save_key(s, provider, tx));
        let mut built = input
            .build(k)
            .key(format!("skuycode-api-keys-{}", provider.arg()))
            .grow(1.0)
            .shrink()
            .min_w(0.0);
        if provider == Provider::Exa {
            built = built.autofocus();
        }
        let toggle_label = if visible {
            format!("Hide {} key", provider.label())
        } else {
            format!("Show {} key", provider.label())
        };
        let eye = row()
            .key(format!("skuycode-api-keys-{}-toggle", provider.arg()))
            .role("button")
            .label(toggle_label)
            .size(24.0, 24.0)
            .center()
            .radius(5.0)
            .focus_default(p)
            .hover(p.hover)
            .press(p.pressed)
            .child(
                rune::icon(
                    if visible { &ic::OUTLINE_EYE_SLASH } else { &ic::OUTLINE_EYE },
                    14.0,
                )
                .color(p.icon_muted),
            )
            .on_press(move |s: &mut App, tx: &mut Tx| {
                let state = s.kernel.slots.get_mut(&STATE);
                let visible = !state.visible[idx];
                state.set_revealed(provider, visible);
                tx.instant();
            });

        let field_row = row()
            .key(format!("skuycode-api-keys-{}-row", provider.arg()))
            .w_full()
            .center_y()
            .gap(6.0)
            .child(
                row()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .center_y()
                    .gap(4.0)
                    .child(built)
                    .child(eye),
            )
            .child(
                widgets::button("Save", ButtonVariant::Ghost)
                    .disabled(busy || empty)
                    .on_press(move |s: &mut App, tx: &mut Tx| save_key(s, provider, tx))
                    .build(k)
                    .key(format!("skuycode-api-keys-{}-save", provider.arg())),
            )
            .child(
                widgets::button("Remove", ButtonVariant::Ghost)
                    .disabled(busy || !has_key)
                    .on_press(move |s: &mut App, tx: &mut Tx| remove_key(s, provider, tx))
                    .build(k)
                    .key(format!("skuycode-api-keys-{}-remove", provider.arg())),
            );

        card = card.child(
            col()
                .key(format!("skuycode-api-keys-{}", provider.arg()))
                .w_full()
                .gap(5.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(text(provider.label()).font(widgets::LABEL).color(p.text))
                        .child(spacer())
                        .child(text(status.summary(provider)).font(NOTE).color(status.color(p))),
                )
                .child(field_row),
        );
    }
    if let Some(error) = &state.error {
        card = card.child(
            text(error.message.clone())
                .font(NOTE)
                .color(p.danger)
                .wrap()
                .key("skuycode-api-keys-error"),
        );
    } else if let Some(notice) = &state.notice {
        card = card.child(
            text(notice.clone())
                .font(NOTE)
                .color(p.success)
                .wrap()
                .key("skuycode-api-keys-notice"),
        );
    } else {
        card = card.child(
            text(if loading {
                "Checking saved keys in the system keyring…"
            } else {
                "Without a saved key, EXA_API_KEY and SERPAPI_API_KEY in your environment are used when set."
            })
            .font(NOTE)
            .color(p.faint)
            .wrap(),
        );
    }
    card.child(
        row()
            .mt(4.0)
            .w_full()
            .center_y()
            .gap(8.0)
            .child(spacer())
            .child(
                widgets::button("Done", ButtonVariant::Contrast)
                    .on_press(|s: &mut App, tx: &mut Tx| close(s, tx))
                    .build(k)
                    .key("skuycode-api-keys-done"),
            ),
    )
}

pub(crate) struct ApiKeysFeature;

impl Feature<App> for ApiKeysFeature {
    fn id(&self) -> &'static str {
        "feature.skuycode.api_keys"
    }

    fn register(&self, b: &mut KernelBuilder<App>) {
        b.register_slot(&STATE);
        b.schedule(crate::tick::stage::INGEST_HYDRATE, "skuycode_api_keys.poll", poll);
        b.add_command(
            CommandEntry::<App>::new(
                "skuycode.api_keys",
                "API Keys",
                crate::commands::order::API_KEYS,
                |s, tx| open(s, tx),
            )
            .describe("Store Exa and SerpApi API keys in the OS keyring for the bundled MCP tools")
            .section("skuycode"),
        );
        b.register_overlay(
            OverlayRegistration::<App>::new(ID)
                .with_render(crate::overlays::layer::ELEVATED_DIALOG, |s, cx| {
                    if !s.kernel.slots.get(&STATE).open {
                        return Vec::new();
                    }
                    let p = &crate::palette::pal(s.dark(cx));
                    let panel = card(s, p).modal_tx(true, |s: &mut App, tx: &mut Tx| close(s, tx));
                    widgets::sized_modal(
                        "skuycode-api-keys",
                        p,
                        DialogSize::Normal,
                        Fit::Content,
                        widgets::dialog_window(cx, s.effective_zoom()),
                        panel,
                    )
                })
                .with_key(|s, ev, tx| {
                    if s.kernel.slots.get(&STATE).open && ev.key == Key::Escape {
                        close(s, tx);
                        return true;
                    }
                    false
                })
                .with_dismiss(|s, tx| close(s, tx)),
        );
    }
}
