//! Bounded per-server reconnect/latency counters exported in `servers.json`.
//!
//! Derived from the same `Link` transitions the header uses (`reconnect::step_link`), so the
//! diagnostics never probe the network and never touch the UI thread with disk I/O.

use opencode_kit::servers::link::{Event, Link};
use serde_json::{Value, json};

/// What triggered the latest link trouble, as a stable anonymized tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cause {
    StreamDown,
    Unreachable,
    Unanswered,
    CallFailed,
    CallIntercepted,
    Unauthorized,
    Incompatible,
    NetworkChanged,
}

impl Cause {
    fn as_str(self) -> &'static str {
        match self {
            Self::StreamDown => "stream_down",
            Self::Unreachable => "unreachable",
            Self::Unanswered => "unanswered",
            Self::CallFailed => "call_failed",
            Self::CallIntercepted => "call_intercepted",
            Self::Unauthorized => "unauthorized",
            Self::Incompatible => "incompatible",
            Self::NetworkChanged => "network_changed",
        }
    }
}

/// Maps a link event to the anonymized trouble cause used in diagnostics.
pub(crate) fn cause_of(event: &Event) -> Option<Cause> {
    match event {
        Event::StreamDown { .. } => Some(Cause::StreamDown),
        Event::Unreachable { .. } => Some(Cause::Unreachable),
        Event::Unanswered { .. } => Some(Cause::Unanswered),
        Event::CallFailed { .. } => Some(Cause::CallFailed),
        Event::CallIntercepted { .. } => Some(Cause::CallIntercepted),
        Event::Unauthorized => Some(Cause::Unauthorized),
        Event::Healthy { compatible: false } => Some(Cause::Incompatible),
        Event::NetworkChanged => Some(Cause::NetworkChanged),
        _ => None,
    }
}

/// Reconnect diagnostics for one server; all timestamps use the app clock (seconds).
#[derive(Clone, Debug, Default)]
pub(crate) struct LinkMetrics {
    down_events: u32,
    reconnects: u32,
    recoveries: u32,
    nudges: u32,
    last_down_cause: Option<Cause>,
    last_down_at: Option<f64>,
    outage_since: Option<f64>,
    last_recovery_ms: Option<u64>,
    max_recovery_ms: u64,
}

impl LinkMetrics {
    /// Records one `Link` transition observed by `step_link`.
    pub(crate) fn observe(
        &mut self,
        before: &Link,
        after: &Link,
        cause: Option<Cause>,
        reconnect_effect: bool,
        now: f64,
    ) {
        let was_online = matches!(before, Link::Online);
        let is_online = matches!(after, Link::Online);
        if let Some(cause) = cause {
            self.last_down_cause = Some(cause);
            self.last_down_at = Some(now);
            self.down_events = self.down_events.saturating_add(1);
        }
        if !is_online && cause.is_some() && self.outage_since.is_none() {
            self.outage_since = Some(now);
        }
        if reconnect_effect {
            self.nudges = self.nudges.saturating_add(1);
        }
        if matches!(after, Link::Reopening { .. }) && before != after {
            self.reconnects = self.reconnects.saturating_add(1);
        }
        if !was_online
            && is_online
            && let Some(start) = self.outage_since.take()
        {
            let latency = now - start;
            let ms = if latency.is_finite() && latency >= 0.0 {
                (latency * 1000.0).round().min(u64::MAX as f64) as u64
            } else {
                0
            };
            self.recoveries = self.recoveries.saturating_add(1);
            self.last_recovery_ms = Some(ms);
            self.max_recovery_ms = self.max_recovery_ms.max(ms);
        }
    }

    pub(crate) fn snapshot(&self, state: &Link, now: f64) -> Value {
        let current_outage_ms = self.outage_since.map(|since| {
            let latency = (now - since).max(0.0);
            (latency * 1000.0).round().min(u64::MAX as f64) as u64
        });
        let state = match state {
            Link::Connecting => "connecting",
            Link::Online => "online",
            Link::Reopening { .. } => "reopening",
            Link::Suspect { .. } => "suspect",
            Link::Slow { .. } => "slow",
            Link::Offline { why, .. } => match why {
                opencode_kit::servers::link::Offline::Refused => "offline_refused",
                opencode_kit::servers::link::Offline::Silent => "offline_silent",
            },
            Link::Intercepted { .. } => "intercepted",
            Link::SignedOut => "signed_out",
            Link::Incompatible => "incompatible",
        };
        json!({
            "state": state,
            "downEvents": self.down_events,
            "reconnectRequests": self.reconnects,
            "recoveries": self.recoveries,
            "reconnectNudges": self.nudges,
            "lastDownCause": self.last_down_cause.map(Cause::as_str),
            "lastDownAt": self.last_down_at,
            "outageActive": self.outage_since.is_some(),
            "currentOutageMs": current_outage_ms,
            "lastRecoveryMs": self.last_recovery_ms,
            "maxRecoveryMs": self.max_recovery_ms,
        })
    }
}
