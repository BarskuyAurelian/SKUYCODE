use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

use opencode_feature_settings::Renderer;

/// Tiny marker file in `dirs::data()` armed before opening a saved `Renderer::Gpu` window and
/// removed once a settled GPU (or final `RenderTier::SoftwareCpu` fallback) frame draws
/// cleanly, on orderly quit, or after a recovered `Auto` reset is confirmed flushed on disk.
const MARKER: &str = "renderer-gpu-probe";

/// Explicit startup-probe state machine guarding saved `Renderer::Gpu` (`CpuFirst::Gpu`)
/// launches against crashes before GPU handover (or final CPU fallback) settles.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    /// Not launched from a saved `Renderer::Gpu` preference (or arming fell back to `Auto`).
    #[default]
    Inactive = 0,
    /// Marker written to disk; cleared once a settled GPU (or final CPU fallback) frame draws
    /// or on orderly quit.
    Armed = 1,
    /// Previous saved `Renderer::Gpu` launch died before settling; fell back to `Auto` and
    /// keeping the marker on disk until the reset flushes durably to storage.
    Recovered = 2,
    /// Synchronously flushing the recovered `Auto` reset to on-disk storage.
    FlushingRecovery = 3,
    /// Flush of the recovered `Auto` reset timed out or reported write trouble; marker stays
    /// on disk so the next launch still recovers cleanly without spinning on the UI thread.
    RecoveryUnconfirmed = 4,
    /// Settled frame drew cleanly, app quit cleanly, or recovered reset flushed durably;
    /// marker was removed.
    Cleared = 5,
    /// Previous `Renderer::Auto` launch died before settling; fell back to CPU compatibility
    /// mode and kept the marker on disk until the reset flushes durably to storage.
    RecoveredCpu = 6,
    /// Synchronously flushing the recovered CPU compatibility reset to on-disk storage.
    FlushingCpuRecovery = 7,
    /// Flush of the CPU compatibility reset timed out or reported write trouble; marker stays
    /// on disk so the next launch still recovers cleanly.
    CpuRecoveryUnconfirmed = 8,
}

impl State {
    const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Armed,
            2 => Self::Recovered,
            3 => Self::FlushingRecovery,
            4 => Self::RecoveryUnconfirmed,
            5 => Self::Cleared,
            6 => Self::RecoveredCpu,
            7 => Self::FlushingCpuRecovery,
            8 => Self::CpuRecoveryUnconfirmed,
            _ => Self::Inactive,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    LaunchSavedGpu { previous_marker_present: bool },
    LaunchAuto { previous_marker_present: bool },
    ArmFailed,
    SettledFrameDrawn,
    OrderlyQuit,
    BeginRecoveryFlush,
    RecoveryFlushSucceeded,
    RecoveryFlushFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    None,
    ArmMarker,
    RecoverToAuto,
    RecoverToCpu,
    FlushRecovery,
    ClearMarker,
}

fn step(state: &mut State, event: Event) -> Effect {
    match (*state, event) {
        (
            State::Inactive,
            Event::LaunchSavedGpu {
                previous_marker_present: false,
            },
        ) => {
            *state = State::Armed;
            Effect::ArmMarker
        }
        (
            State::Inactive,
            Event::LaunchSavedGpu {
                previous_marker_present: true,
            },
        ) => {
            *state = State::Recovered;
            Effect::RecoverToAuto
        }
        (
            State::Inactive,
            Event::LaunchAuto {
                previous_marker_present: false,
            },
        ) => {
            *state = State::Armed;
            Effect::ArmMarker
        }
        (
            State::Inactive,
            Event::LaunchAuto {
                previous_marker_present: true,
            },
        ) => {
            *state = State::RecoveredCpu;
            Effect::RecoverToCpu
        }
        (State::Armed, Event::ArmFailed) => {
            *state = State::Inactive;
            Effect::None
        }
        (State::Armed, Event::SettledFrameDrawn | Event::OrderlyQuit) => {
            *state = State::Cleared;
            Effect::ClearMarker
        }
        (State::Recovered, Event::BeginRecoveryFlush) => {
            *state = State::FlushingRecovery;
            Effect::FlushRecovery
        }
        (State::FlushingRecovery, Event::RecoveryFlushSucceeded) => {
            *state = State::Cleared;
            Effect::ClearMarker
        }
        (State::FlushingRecovery, Event::RecoveryFlushFailed) => {
            *state = State::RecoveryUnconfirmed;
            Effect::None
        }
        (State::RecoveredCpu, Event::BeginRecoveryFlush) => {
            *state = State::FlushingCpuRecovery;
            Effect::FlushRecovery
        }
        (State::FlushingCpuRecovery, Event::RecoveryFlushSucceeded) => {
            *state = State::Cleared;
            Effect::ClearMarker
        }
        (State::FlushingCpuRecovery, Event::RecoveryFlushFailed) => {
            *state = State::CpuRecoveryUnconfirmed;
            Effect::None
        }
        _ => Effect::None,
    }
}

static PROBE: AtomicU8 = AtomicU8::new(State::Inactive as u8);

fn marker_path() -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join(MARKER))
}

fn marker_exists() -> bool {
    marker_path().is_some_and(|p| std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()))
}

fn write_marker() -> bool {
    let Some(path) = marker_path() else {
        return false;
    };
    if let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    // `create_new(true)` uses O_CREAT|O_EXCL so an existing symlink is never followed.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .is_ok()
}

fn remove_marker() {
    if let Some(path) = marker_path() {
        drop(std::fs::remove_file(&path));
    }
}

pub(super) fn on_launch_saved_gpu() -> Renderer {
    let previous_marker_present = marker_exists();
    let mut state = State::from_u8(PROBE.load(Ordering::Acquire));
    let effect = step(
        &mut state,
        Event::LaunchSavedGpu {
            previous_marker_present,
        },
    );
    PROBE.store(state as u8, Ordering::Release);
    match effect {
        Effect::ArmMarker => {
            if write_marker() {
                Renderer::Gpu
            } else {
                let mut failed = state;
                let _arm_effect = step(&mut failed, Event::ArmFailed);
                debug_assert_eq!(_arm_effect, Effect::None);
                PROBE.store(failed as u8, Ordering::Release);
                eprintln!(
                    "renderer: could not arm GPU startup guard; falling back to Automatic"
                );
                Renderer::Auto
            }
        }
        Effect::RecoverToAuto => {
            // Return `Auto` immediately without calling `settings::load()` synchronously so
            // `prewarm_gpu` never blocks on `Opening::boot()`. `State::Recovered` defers
            // persisting the `Auto` reset and updating `renderer-boot` to `poll_recovered()`
            // once backing storage finishes joining.
            eprintln!(
                "renderer: previous GPU launch did not settle; fell back to Automatic"
            );
            Renderer::Auto
        }
        Effect::None | Effect::RecoverToCpu | Effect::FlushRecovery | Effect::ClearMarker => {
            Renderer::Gpu
        }
    }
}

/// Startup guard for a saved [`Renderer::Auto`] launch: arms the marker so a crash during
/// background GPU init/handover recovers to CPU compatibility mode next launch instead of
/// looping on the same crash.
pub(super) fn on_launch_auto() -> Renderer {
    let previous_marker_present = marker_exists();
    let mut state = State::from_u8(PROBE.load(Ordering::Acquire));
    let effect = step(
        &mut state,
        Event::LaunchAuto {
            previous_marker_present,
        },
    );
    PROBE.store(state as u8, Ordering::Release);
    match effect {
        Effect::ArmMarker => {
            if write_marker() {
                Renderer::Auto
            } else {
                let mut failed = state;
                let _arm_effect = step(&mut failed, Event::ArmFailed);
                debug_assert_eq!(_arm_effect, Effect::None);
                PROBE.store(failed as u8, Ordering::Release);
                eprintln!(
                    "renderer: could not arm GPU startup guard; continuing with Automatic"
                );
                Renderer::Auto
            }
        }
        Effect::RecoverToCpu => {
            eprintln!(
                "renderer: previous Automatic GPU launch did not settle; fell back to CPU compatibility mode"
            );
            super::crash_guard::note_cpu_recovery();
            Renderer::Cpu
        }
        Effect::None | Effect::RecoverToAuto | Effect::FlushRecovery | Effect::ClearMarker => {
            Renderer::Auto
        }
    }
}

/// Launched on the CPU renderer (saved preference or forced compatibility mode): clear any
/// stale startup-probe marker left by an earlier launch.
pub(super) fn on_launch_cpu() {
    if marker_exists() {
        remove_marker();
    }
}

pub(super) fn confirm_frame(
    active_renderer: rune::RendererKind,
    render_tier: Option<rune::RenderTier>,
) {
    match State::from_u8(PROBE.load(Ordering::Acquire)) {
        State::Armed => {
            // Under `CpuFirst::Gpu`, frame 1 paints on `CpuPainter` with `render_tier == None`
            // while background GPU init runs. Keep the guard armed until either a GPU frame
            // presents or `render_tier` settles (such as permanent `RenderTier::SoftwareCpu`
            // fallback, so a clean no-GPU run does not falsely trip recovery on next launch).
            if active_renderer.is_cpu() && render_tier.is_none() {
                return;
            }
            let mut next = State::Armed;
            let effect = step(&mut next, Event::SettledFrameDrawn);
            if PROBE
                .compare_exchange(
                    State::Armed as u8,
                    next as u8,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
                && effect == Effect::ClearMarker
            {
                remove_marker();
            }
        }
        State::Recovered | State::RecoveredCpu => poll_recovered(),
        State::Inactive
        | State::FlushingRecovery
        | State::RecoveryUnconfirmed
        | State::FlushingCpuRecovery
        | State::CpuRecoveryUnconfirmed
        | State::Cleared => {}
    }
}

pub(super) fn disarm_on_quit() {
    let mut next = State::Armed;
    let effect = step(&mut next, Event::OrderlyQuit);
    if PROBE
        .compare_exchange(
            State::Armed as u8,
            next as u8,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_ok()
        && effect == Effect::ClearMarker
    {
        remove_marker();
    }
}

/// Renderer the pending startup-probe recovery will persist, or `None` when no recovery is
/// pending. Saved-GPU launches recover to `Auto`; `Auto` launches recover to `Cpu`.
pub(super) fn recovery_renderer() -> Option<Renderer> {
    match State::from_u8(PROBE.load(Ordering::Acquire)) {
        State::Recovered | State::FlushingRecovery | State::RecoveryUnconfirmed => {
            Some(Renderer::Auto)
        }
        State::RecoveredCpu
        | State::FlushingCpuRecovery
        | State::CpuRecoveryUnconfirmed => Some(Renderer::Cpu),
        _ => None,
    }
}

pub(super) fn recovery_pending() -> bool {
    recovery_renderer().is_some()
}

/// The user explicitly saved a renderer in Settings. An explicit choice made while a startup
/// recovery is still pending honors that choice and clears the pending guard, so the deferred
/// recovery cannot overwrite it when storage finishes flushing.
pub(super) fn on_user_saved_renderer(renderer: Renderer) -> bool {
    let state = State::from_u8(PROBE.load(Ordering::Acquire));
    let supersedes = match state {
        State::Recovered | State::FlushingRecovery | State::RecoveryUnconfirmed => true,
        State::RecoveredCpu | State::FlushingCpuRecovery | State::CpuRecoveryUnconfirmed => {
            renderer != Renderer::Cpu
        }
        State::Inactive | State::Armed | State::Cleared => false,
    };
    if supersedes {
        PROBE.store(State::Cleared as u8, Ordering::Release);
        remove_marker();
    }
    supersedes
}

pub(super) fn poll_recovered() {
    let probe = State::from_u8(PROBE.load(Ordering::Acquire));
    let (mut flushing, target) = match probe {
        State::Recovered => (State::FlushingRecovery, Renderer::Auto),
        State::RecoveredCpu => (State::FlushingCpuRecovery, Renderer::Cpu),
        _ => return,
    };
    if !crate::storage::on_disk() || !crate::storage::boot_writes_drained() {
        return;
    }
    if step(&mut flushing, Event::BeginRecoveryFlush) != Effect::FlushRecovery {
        return;
    }
    if PROBE
        .compare_exchange(
            probe as u8,
            flushing as u8,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_err()
    {
        return;
    }
    let mut saved = crate::appearance::load_cached_settings();
    if saved.renderer != target {
        saved.renderer = target;
        crate::settings::save(&saved);
        crate::appearance::invalidate_settings_cache();
    }
    let confirmed = crate::storage::flush_confirmed(opencode_storage::FlushReason::Close);
    let mut next = flushing;
    let finish_effect = step(
        &mut next,
        if confirmed {
            Event::RecoveryFlushSucceeded
        } else {
            Event::RecoveryFlushFailed
        },
    );
    PROBE.store(next as u8, Ordering::Release);
    if finish_effect == Effect::ClearMarker {
        super::boot_marker::sync(target, true);
        remove_marker();
    } else {
        eprintln!(
            "renderer: could not confirm {} reset on disk; keeping GPU startup guard",
            if target == Renderer::Cpu {
                "CPU compatibility"
            } else {
                "Automatic"
            }
        );
    }
}
