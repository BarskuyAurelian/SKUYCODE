use super::Backend;

/// Explicit SkuyRouter state machine (`Off / Checking / Enabling / On / Needs attention / Disabling`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum RouterMode {
    #[default]
    Off,
    Checking,
    Enabling,
    On { backend: Backend, verified_at: i64 },
    NeedsAttention { reason: String },
    Disabling,
}

pub(super) enum ModeEvent {
    CheckStarted,
    EnableStarted,
    DisableStarted,
    Verified { backend: Backend, at: i64 },
    Failed { reason: String },
    Off,
}

/// Single SkuyRouter transition function: every mode change goes through here.
pub(super) fn step_mode(state: &mut super::RouterState, event: ModeEvent) -> bool {
    use RouterMode::*;
    let next = match (&state.mode, event) {
        (_, ModeEvent::CheckStarted) => Checking,
        (Off | Checking | NeedsAttention { .. }, ModeEvent::EnableStarted) => Enabling,
        (Off | On { .. } | NeedsAttention { .. }, ModeEvent::DisableStarted) => Disabling,
        (Disabling, ModeEvent::Off) => Off,
        (_, ModeEvent::Off) => Off,
        (_, ModeEvent::Verified { backend, at }) => On { backend, verified_at: at },
        (_, ModeEvent::Failed { reason }) => NeedsAttention { reason },
        // Disabling ignores unrelated completions; terminal events above always win.
        (current, _) => current.clone(),
    };
    let changed = state.mode != next;
    state.mode = next;
    changed
}

pub(crate) fn mode_label(mode: &RouterMode) -> &'static str {
    match mode {
        RouterMode::Off => "Off",
        RouterMode::Checking => "Checking.",
        RouterMode::Enabling => "Enabling.",
        RouterMode::On { .. } => "On",
        RouterMode::NeedsAttention { .. } => "Needs attention",
        RouterMode::Disabling => "Disabling.",
    }
}

impl RouterMode {
    pub(crate) fn is_on(&self) -> bool {
        matches!(self, RouterMode::On { .. })
    }

    pub(crate) fn attention_reason(&self) -> Option<&str> {
        match self {
            RouterMode::NeedsAttention { reason } => Some(reason.as_str()),
            _ => None,
        }
    }
}
