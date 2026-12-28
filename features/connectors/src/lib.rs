//! Native Connectors modal for SKUYCODE: provider accounts, read-tool switches, custom HTTPS
//! MCP servers, activity and API-key setup without opening the local browser helper.
//!
//! The feature crate is wasm-compatible and independent of `skuycode-connect`: the desktop host
//! adapter owns the worker thread, the OS keyring / HTTP calls and snapshot conversion.

#![forbid(unsafe_code)]

mod machine;
pub mod model;
mod view;
mod views;

use opencode_kernel::{AppEnv, AppFeedback, AppOverlays};
use rune::{Key, KeyEvent, Tx};

pub use machine::{Action, BusyKind, Connectors, Effect, Event, Phase, Reply, Section};
pub use model::{ActivityEntry, CuratedMcp, ProviderSummary, RemoteSummary, Snapshot, ToolSummary};
pub use view::layer;

/// Overlay stack identifier for the Connectors modal (`opencode_kernel::OverlayStack`).
pub const OVERLAY_ID: &str = "dialog.connectors";

/// Object-safe host boundary for the native Connectors modal.
pub trait ConnectorsHost: AppEnv + AppFeedback + AppOverlays {
    fn connectors(&self) -> &Connectors;
    fn connectors_mut(&mut self) -> &mut Connectors;

    /// Runs `action` on a background worker and delivers its [`Reply`] under `seq`.
    fn spawn_action(&mut self, seq: u64, action: Action);

    /// Prepares the shell before the modal opens (closes pickers, blurs the composer).
    fn before_open(&mut self) {}

    /// Restores composer focus and announces the close after the modal closes.
    fn after_close(&mut self, tx: &mut Tx) {
        let _ = tx;
    }

    /// Opens `url` in the system browser.
    fn open_external_url(&mut self, url: &str, tx: &mut Tx) {
        harness_log::open_url(tx, url);
    }
}

fn run_effects<H: ConnectorsHost + ?Sized>(host: &mut H, effects: Vec<Effect>, tx: &mut Tx) {
    for effect in effects {
        match effect {
            Effect::Run(action) => {
                if let Some(seq) = host.connectors().active {
                    host.spawn_action(seq, action);
                }
            }
            Effect::OpenExternal(url) => host.open_external_url(&url, tx),
            Effect::Close => {
                AppOverlays::on_overlay_closed(host, OVERLAY_ID);
                host.after_close(tx);
            }
        }
    }
}

/// Steps the machine with `event` and executes the returned effects through `host`.
pub fn dispatch<H: ConnectorsHost + ?Sized>(host: &mut H, event: Event, tx: &mut Tx) {
    let effects = {
        let state = host.connectors_mut();
        machine::step(state, event)
    };
    run_effects(host, effects, tx);
    tx.instant();
}

/// Opens the native Connectors modal and starts loading a fresh snapshot.
pub fn open<H: ConnectorsHost + ?Sized>(host: &mut H, tx: &mut Tx) {
    if host.connectors().is_open() {
        return;
    }
    host.before_open();
    dispatch(host, Event::Open, tx);
    AppOverlays::on_overlay_opened(host, OVERLAY_ID, None);
    tx.instant();
}

/// Closes the modal; secrets are cleared and stale worker replies are ignored.
pub fn close<H: ConnectorsHost + ?Sized>(host: &mut H, tx: &mut Tx) {
    if !host.connectors().is_open() {
        return;
    }
    dispatch(host, Event::Close, tx);
}

/// Delivers one worker reply for `seq`.
pub fn reply<H: ConnectorsHost + ?Sized>(host: &mut H, seq: u64, reply: Reply, tx: &mut Tx) {
    dispatch(host, Event::Reply { seq, reply }, tx);
}

/// Reports that the worker for `seq` stopped before replying.
pub fn worker_failed<H: ConnectorsHost + ?Sized>(host: &mut H, seq: u64, message: String, tx: &mut Tx) {
    dispatch(host, Event::WorkerFailed { seq, message }, tx);
}

/// Reports that the worker channel for `seq` closed unexpectedly.
pub fn worker_gone<H: ConnectorsHost + ?Sized>(host: &mut H, seq: u64, tx: &mut Tx) {
    dispatch(host, Event::WorkerGone { seq }, tx);
}

/// Overlay Escape key: closes the modal while open.
pub fn key<H: ConnectorsHost + ?Sized>(host: &mut H, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if host.connectors().is_open() && ev.key == Key::Escape {
        close(host, tx);
        return true;
    }
    false
}
