//! Explicit state machine for the native Connectors modal.
//!
//! One background worker runs at a time, identified by a monotonically increasing sequence
//! number stored in `active`; replies carrying any other sequence are stale and ignored.

use rune::TextEdit;

use crate::model::Snapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Providers,
    CustomMcp,
    Activity,
}

impl Section {
    pub const ALL: [Section; 3] = [Section::Providers, Section::CustomMcp, Section::Activity];

    pub const fn label(self) -> &'static str {
        match self {
            Section::Providers => "Providers",
            Section::CustomMcp => "Custom MCP",
            Section::Activity => "Activity",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusyKind {
    Connect,
    Disconnect,
    SetReadTool,
    SetWriteAutoAllow,
    Check,
    ClearActivity,
    RemoteAdd,
    RemoteAuth,
    RemoteLogout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Closed,
    Loading,
    Idle,
    Busy { kind: BusyKind, provider: String, label: String },
    SigningIn { provider: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    LoadSnapshot,
    ConnectGithub { token: Option<String> },
    ConnectToken { provider: String, token: String },
    GoogleSignIn { provider: String, client_json: Option<String> },
    Disconnect { provider: String },
    SetReadTool { provider: String, tool: String, enabled: bool },
    SetWriteAutoAllow { provider: String, tool: String, enabled: bool },
    SetAllWriteAutoAllow { provider: String, enabled: bool },
    Check { provider: String },
    ClearActivity,
    RemoteAdd { name: String, url: String },
    RemoteAuth { name: String },
    RemoteLogout { name: String },
}

#[derive(Clone, Debug)]
pub enum Reply {
    Done { data: Option<Snapshot>, notice: String },
    Failed { data: Option<Snapshot>, message: String },
    GoogleStarted { url: String },
}

#[derive(Clone, Debug)]
pub enum Event {
    Open,
    Close,
    Section(Section),
    SelectProvider(String),
    DraftEdited,
    ConnectGithub,
    ConnectToken,
    GoogleSignIn,
    Disconnect,
    ToggleReadTool { provider: String, tool: String, enabled: bool },
    ToggleWriteAutoAllow { provider: String, tool: String, enabled: bool },
    ToggleAllWriteAutoAllow { provider: String, enabled: bool },
    Check,
    ClearActivity,
    AddCurated { id: String, url: String },
    AddRemote,
    RemoteAuth { name: String },
    RemoteLogout { name: String },
    Reply { seq: u64, reply: Reply },
    WorkerFailed { seq: u64, message: String },
    WorkerGone { seq: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Run(Action),
    OpenExternal(String),
    Close,
}

pub struct Connectors {
    pub section: Section,
    pub selected: String,
    pub phase: Phase,
    pub active: Option<u64>,
    pub data: Option<Snapshot>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub token_input: TextEdit,
    pub google_client_input: TextEdit,
    pub remote_name_input: TextEdit,
    pub remote_url_input: TextEdit,
    next_seq: u64,
}

impl Default for Connectors {
    fn default() -> Self {
        Self {
            section: Section::Providers,
            selected: "github".to_owned(),
            phase: Phase::Closed,
            active: None,
            data: None,
            error: None,
            notice: None,
            token_input: TextEdit::new(""),
            google_client_input: TextEdit::new(""),
            remote_name_input: TextEdit::new(""),
            remote_url_input: TextEdit::new(""),
            next_seq: 0,
        }
    }
}

impl Connectors {
    pub fn is_open(&self) -> bool {
        !matches!(self.phase, Phase::Closed)
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.phase, Phase::Loading)
    }

    /// A worker is running; all controls that could start another one are disabled.
    pub fn locked(&self) -> bool {
        matches!(self.phase, Phase::Busy { .. } | Phase::SigningIn { .. })
    }

    pub fn phase_label(&self) -> Option<String> {
        match &self.phase {
            Phase::Loading => Some("Loading connectors…".to_owned()),
            Phase::Busy { label, .. } => Some(label.clone()),
            Phase::SigningIn { .. } => Some("Waiting for browser sign-in…".to_owned()),
            Phase::Idle | Phase::Closed => None,
        }
    }

    pub fn provider(&self, id: &str) -> Option<&crate::model::ProviderSummary> {
        self.data
            .as_ref()
            .and_then(|data| data.providers.iter().find(|provider| provider.id == id))
    }

    pub fn selected_provider(&self) -> Option<&crate::model::ProviderSummary> {
        self.provider(&self.selected)
    }

    pub fn token_input_mut(&mut self) -> &mut TextEdit {
        &mut self.token_input
    }

    pub fn google_client_input_mut(&mut self) -> &mut TextEdit {
        &mut self.google_client_input
    }

    pub fn remote_name_input_mut(&mut self) -> &mut TextEdit {
        &mut self.remote_name_input
    }

    pub fn remote_url_input_mut(&mut self) -> &mut TextEdit {
        &mut self.remote_url_input
    }

    fn next_seq(&mut self) -> u64 {
        self.next_seq = self.next_seq.wrapping_add(1).max(1);
        self.next_seq
    }
}

fn clear_secrets(state: &mut Connectors) {
    state.token_input.replace_text("");
    state.token_input.set_revealed(false);
    state.google_client_input.replace_text("");
    state.google_client_input.set_revealed(false);
}

fn clear_remote_inputs(state: &mut Connectors) {
    state.remote_name_input.replace_text("");
    state.remote_url_input.replace_text("");
}

fn is_google_id(id: &str) -> bool {
    matches!(
        id,
        "gmail" | "drive" | "calendar" | "sheets" | "docs" | "slides" | "youtube"
    )
}

fn clean_secret(edit: &TextEdit) -> Option<String> {
    let clean = edit.text.trim();
    (!clean.is_empty()).then(|| clean.to_owned())
}

fn default_label(state: &Connectors, prefix: &str) -> String {
    let name = state.selected_provider().map(|p| p.name.clone()).unwrap_or_else(|| state.selected.clone());
    format!("{prefix} {}…", name)
}

fn start(state: &mut Connectors, action: Action, phase: Phase) -> Vec<Effect> {
    let seq = state.next_seq();
    state.active = Some(seq);
    state.phase = phase;
    state.error = None;
    state.notice = None;
    vec![Effect::Run(action)]
}

fn fail(state: &mut Connectors, message: impl Into<String>) -> Vec<Effect> {
    state.error = Some(message.into());
    state.notice = None;
    Vec::new()
}

/// Validates and normalizes the custom HTTPS MCP fields into `(name, url)`.
fn custom_remote_fields(state: &Connectors) -> Result<(String, String), String> {
    let raw_name = state.remote_name_input.text.trim();
    if raw_name.is_empty() {
        return Err("Enter a server name first.".to_owned());
    }
    let mut name = raw_name.to_owned();
    if !name.starts_with("custom_") {
        name = format!("custom_{name}");
    }
    if name.len() > 50 {
        return Err("Server names can be at most 50 characters, including custom_.".to_owned());
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err("Use only letters, numbers, underscores and hyphens in the server name.".to_owned());
    }
    let url = state.remote_url_input.text.trim().to_owned();
    if url.len() > 2048 || url.chars().any(char::is_whitespace) || !url.starts_with("https://") {
        return Err("Use a public HTTPS MCP endpoint starting with https://.".to_owned());
    }
    Ok((name, url))
}

pub fn step(state: &mut Connectors, event: Event) -> Vec<Effect> {
    match event {
        Event::Open => {
            if !matches!(state.phase, Phase::Closed) {
                return Vec::new();
            }
            state.section = Section::Providers;
            state.error = None;
            state.notice = None;
            clear_secrets(state);
            clear_remote_inputs(state);
            start(state, Action::LoadSnapshot, Phase::Loading)
        }
        Event::Close => {
            if matches!(state.phase, Phase::Closed) {
                return Vec::new();
            }
            state.phase = Phase::Closed;
            state.active = None;
            state.error = None;
            state.notice = None;
            clear_secrets(state);
            vec![Effect::Close]
        }
        Event::Reply { seq, reply } => {
            if state.active != Some(seq) {
                return Vec::new();
            }
            match reply {
                Reply::GoogleStarted { url } => {
                    let Phase::Busy { kind: BusyKind::Connect, provider, .. } = &state.phase else {
                        return Vec::new();
                    };
                    let provider = provider.clone();
                    state.phase = Phase::SigningIn { provider };
                    vec![Effect::OpenExternal(url)]
                }
                Reply::Done { data, notice } => {
                    let previous = std::mem::replace(&mut state.phase, Phase::Idle);
                    state.active = None;
                    if let Some(data) = data {
                        state.data = Some(data);
                    }
                    state.error = None;
                    state.notice = (!notice.is_empty()).then_some(notice);
                    match previous {
                        Phase::Busy { kind: BusyKind::Connect, .. }
                        | Phase::Busy { kind: BusyKind::Disconnect, .. }
                        | Phase::SigningIn { .. } => clear_secrets(state),
                        Phase::Busy { kind: BusyKind::RemoteAdd, .. } => clear_remote_inputs(state),
                        _ => {}
                    }
                    Vec::new()
                }
                Reply::Failed { data, message } => {
                    state.phase = Phase::Idle;
                    state.active = None;
                    if let Some(data) = data {
                        state.data = Some(data);
                    }
                    state.error = Some(message);
                    state.notice = None;
                    Vec::new()
                }
            }
        }
        Event::WorkerFailed { seq, message } => {
            if state.active != Some(seq) {
                return Vec::new();
            }
            state.active = None;
            state.phase = Phase::Idle;
            state.notice = None;
            state.error = Some(message);
            Vec::new()
        }
        Event::WorkerGone { seq } => {
            if state.active != Some(seq) || !state.is_open() {
                return Vec::new();
            }
            state.active = None;
            state.phase = Phase::Idle;
            state.notice = None;
            state.error = Some("The connector worker stopped unexpectedly.".to_owned());
            Vec::new()
        }
        Event::DraftEdited => {
            if state.is_open() {
                state.error = None;
                state.notice = None;
            }
            Vec::new()
        }
        Event::Section(section) => {
            if state.is_open() && !state.locked() {
                state.section = section;
            }
            Vec::new()
        }
        Event::SelectProvider(id) => {
            if state.is_open() && !state.locked() && state.selected != id {
                state.selected = id;
                state.error = None;
                state.notice = None;
                clear_secrets(state);
            }
            Vec::new()
        }
        Event::ConnectGithub => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            let token = clean_secret(&state.token_input);
            let label = if token.is_some() {
                "Connecting GitHub with token…".to_owned()
            } else {
                "Connecting GitHub with GitHub CLI…".to_owned()
            };
            start(
                state,
                Action::ConnectGithub { token },
                Phase::Busy { kind: BusyKind::Connect, provider: "github".to_owned(), label },
            )
        }
        Event::ConnectToken => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            let provider = state.selected.clone();
            if is_google_id(&provider) {
                return fail(state, "Use Google sign-in for this provider.");
            }
            let Some(token) = clean_secret(&state.token_input) else {
                return fail(state, "Paste a token first.");
            };
            let label = default_label(state, "Connecting");
            start(
                state,
                Action::ConnectToken { provider: provider.clone(), token },
                Phase::Busy { kind: BusyKind::Connect, provider, label },
            )
        }
        Event::GoogleSignIn => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            let provider = state.selected.clone();
            if !is_google_id(&provider) {
                return fail(state, "This provider does not use Google sign-in.");
            }
            let client_json = clean_secret(&state.google_client_input);
            let configured = state.data.as_ref().is_some_and(|d| d.google_client_configured);
            if client_json.is_none() && !configured {
                return fail(state, "Paste a Google Desktop OAuth client JSON first.");
            }
            let label = default_label(state, "Starting Google sign-in for");
            start(
                state,
                Action::GoogleSignIn { provider: provider.clone(), client_json },
                Phase::Busy { kind: BusyKind::Connect, provider, label },
            )
        }
        Event::Disconnect => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            let provider = state.selected.clone();
            let label = default_label(state, "Disconnecting");
            start(
                state,
                Action::Disconnect { provider: provider.clone() },
                Phase::Busy { kind: BusyKind::Disconnect, provider, label },
            )
        }
        Event::ToggleReadTool { provider, tool, enabled } => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            start(
                state,
                Action::SetReadTool { provider: provider.clone(), tool: tool.clone(), enabled },
                Phase::Busy {
                    kind: BusyKind::SetReadTool,
                    provider,
                    label: format!("Updating {tool}…"),
                },
            )
        }
        Event::ToggleWriteAutoAllow { provider, tool, enabled } => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            start(
                state,
                Action::SetWriteAutoAllow { provider: provider.clone(), tool: tool.clone(), enabled },
                Phase::Busy {
                    kind: BusyKind::SetWriteAutoAllow,
                    provider,
                    label: format!("Updating {tool}."),
                },
            )
        }
        Event::ToggleAllWriteAutoAllow { provider, enabled } => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            start(
                state,
                Action::SetAllWriteAutoAllow { provider: provider.clone(), enabled },
                Phase::Busy {
                    kind: BusyKind::SetWriteAutoAllow,
                    provider,
                    label: "Updating write permissions.".to_owned(),
                },
            )
        }
        Event::Check => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            let provider = state.selected.clone();
            let label = default_label(state, "Checking");
            start(
                state,
                Action::Check { provider: provider.clone() },
                Phase::Busy { kind: BusyKind::Check, provider, label },
            )
        }
        Event::ClearActivity => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            start(
                state,
                Action::ClearActivity,
                Phase::Busy {
                    kind: BusyKind::ClearActivity,
                    provider: String::new(),
                    label: "Clearing activity…".to_owned(),
                },
            )
        }
        Event::AddCurated { id, url } => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            if id.is_empty() {
                return fail(state, "Unknown curated server.");
            }
            let label = format!("Adding {id} MCP…");
            start(
                state,
                Action::RemoteAdd { name: id.clone(), url },
                Phase::Busy { kind: BusyKind::RemoteAdd, provider: id, label },
            )
        }
        Event::AddRemote => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            let (name, url) = match custom_remote_fields(state) {
                Ok(fields) => fields,
                Err(message) => return fail(state, message),
            };
            let label = format!("Adding {name}…");
            start(
                state,
                Action::RemoteAdd { name: name.clone(), url },
                Phase::Busy { kind: BusyKind::RemoteAdd, provider: name, label },
            )
        }
        Event::RemoteAuth { name } => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            let label = format!("Waiting for {name} sign-in…");
            start(
                state,
                Action::RemoteAuth { name: name.clone() },
                Phase::Busy { kind: BusyKind::RemoteAuth, provider: name, label },
            )
        }
        Event::RemoteLogout { name } => {
            if !matches!(state.phase, Phase::Idle) {
                return Vec::new();
            }
            let label = format!("Signing out of {name}…");
            start(
                state,
                Action::RemoteLogout { name: name.clone() },
                Phase::Busy { kind: BusyKind::RemoteLogout, provider: name, label },
            )
        }
    }
}
