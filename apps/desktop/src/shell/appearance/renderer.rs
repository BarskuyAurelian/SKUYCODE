//! Launch renderer resolution (`--renderer`, `RUNE_CPU_FIRST`, saved `settings.renderer`),
//! `wasm32` `globalThis.RUNE_CPU_FIRST` parity, and crash-safe GPU startup recovery.

use std::sync::OnceLock;

use opencode_feature_settings::{Renderer, RendererOverride};

/// Explicit `--renderer auto|gpu|cpu` (or `--renderer=...`) CLI override, last flag wins.
pub fn explicit_renderer_arg() -> Option<Renderer> {
    let args = rune::extra_args();
    args.iter().enumerate().rev().find_map(|(i, arg)| {
        let raw = if arg == "--renderer" {
            args.get(i + 1).map(String::as_str)
        } else {
            arg.strip_prefix("--renderer=")
        }?;
        Renderer::parse_flag(raw)
    })
}

/// Recognized `RUNE_CPU_FIRST` override active for this session, cached once at launch
/// (matching Rune's `CpuFirst::parse_env`: process env on desktop, `globalThis.RUNE_CPU_FIRST`
/// on web).
fn env_renderer_override() -> Option<Renderer> {
    static OVERRIDE: OnceLock<Option<Renderer>> = OnceLock::new();
    *OVERRIDE.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        let raw = std::env::var_os("RUNE_CPU_FIRST").and_then(|v| v.into_string().ok());
        #[cfg(target_arch = "wasm32")]
        let raw = js_sys::Reflect::get(&js_sys::global(), &"RUNE_CPU_FIRST".into())
            .ok()
            .and_then(|v| v.as_string());
        raw.as_deref().and_then(Renderer::from_cpu_first_env)
    })
}

/// Active session override from `RUNE_CPU_FIRST` or `--renderer` (`RUNE_CPU_FIRST` takes
/// precedence, matching Rune's `CpuFirst::resolve`).
pub fn renderer_override() -> Option<RendererOverride> {
    env_renderer_override()
        .map(RendererOverride::Env)
        .or_else(|| explicit_renderer_arg().map(RendererOverride::Flag))
}

/// The renderer preference resolved once at launch: `--renderer auto|gpu|cpu` when passed,
/// otherwise the saved setting (defaulting to [`Renderer::Auto`] in fixture, demo, and non-live
/// headless runs). Cached in a [`OnceLock`] so Settings can compare against what this session
/// launched with and offer an inline restart action.
///
/// When a real attended launch resolves to a saved [`Renderer::Gpu`] (`CpuFirst::Gpu`, which
/// opens on the CPU renderer and hands over to the GPU in the background), an explicit startup
/// probe guard (`gpu_probe`) still protects against startup crashes: if the previous saved-GPU
/// launch exited before presenting a settled GPU (or final CPU fallback) frame, this launch
/// automatically recovers to [`Renderer::Auto`] and persists the reset before clearing the guard.
pub fn launch_renderer() -> Renderer {
    static LAUNCH: OnceLock<Renderer> = OnceLock::new();
    *LAUNCH.get_or_init(|| {
        crate::init_features();
        if let Some(renderer) = explicit_renderer_arg() {
            return renderer;
        }
        if crate::arg("--fixture").is_some()
            || crate::demo::requested()
            || (crate::headless() && !crate::flag("--live") && !crate::launch::deferred())
        {
            return Renderer::default();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let saved = match boot_marker::read() {
            Some(renderer) => renderer,
            None => {
                let renderer = super::load_cached_settings().renderer;
                boot_marker::sync(renderer, crate::attended());
                renderer
            }
        };
        #[cfg(target_arch = "wasm32")]
        let saved = super::load_cached_settings().renderer;
        #[cfg(not(target_arch = "wasm32"))]
        if env_renderer_override().is_none() && crate::attended() {
            if saved == Renderer::Cpu {
                gpu_probe::on_launch_cpu();
                return saved;
            }
            // A fatal graphics-stack fault (D3D11/DXGI/driver or RivaTuner/MSI Afterburner overlay
            // hook) in the previous session forces the CPU compatibility renderer until the user
            // explicitly picks another renderer in Settings.
            if crash_guard::force_for_graphics_fault() {
                gpu_probe::on_launch_cpu();
                return Renderer::Cpu;
            }
            if saved == Renderer::Gpu {
                return gpu_probe::on_launch_saved_gpu();
            }
            // `Renderer::Auto` can also die during background GPU handover; guard it the same way
            // (falls back to CPU compatibility mode if the previous Automatic launch never settled).
            return gpu_probe::on_launch_auto();
        }
        saved
    })
}

/// Reconciles hydrated `Settings::renderer` with any pending GPU startup recovery and the
/// 1-byte launch renderer marker (`renderer-boot`).
pub fn reconcile_settings_renderer(settings: &mut opencode_feature_settings::Settings, persists: bool) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(target) = gpu_probe::recovery_renderer() {
        settings.renderer = target;
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if crash_guard::forced_cpu() {
        settings.renderer = Renderer::Cpu;
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    boot_marker::sync_hydrated(settings.renderer, persists);
    #[cfg(target_arch = "wasm32")]
    let _ = (settings, persists);
}

/// Synchronizes the 1-byte launch renderer marker (`renderer-boot`) only after the changed
/// `Settings::renderer` is confirmed durable in SQLite, preventing marker/SQLite divergence on a
/// crash before write-behind commits.
pub fn sync_renderer_boot_marker_on_save(renderer: Renderer, persists: bool) {
    #[cfg(not(target_arch = "wasm32"))]
    if persists {
        let cancelled = gpu_probe::on_user_saved_renderer(renderer);
        crash_guard::on_user_saved_renderer(renderer);
        if cancelled || !gpu_probe::recovery_pending() {
            boot_marker::sync_on_save(renderer);
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (renderer, persists);
}

/// Effective renderer driving this launch after applying `RUNE_CPU_FIRST` over [`launch_renderer`].
pub fn effective_launch_renderer() -> Renderer {
    env_renderer_override().unwrap_or_else(launch_renderer)
}

/// Speculative effect-pipeline prewarm for a new window (`App::prewarm_effects`).
///
/// Requests `BACKDROP_BLUR | ISOLATION | LAYER_BLUR` unless this launch is explicitly CPU-only
/// (`Renderer::Cpu` / `CpuFirst::Only`). Under `Auto`, Rune only compiles prewarmed effects once a
/// window actually commits a GPU renderer, so `SoftwareDeferred` windows do zero speculative
/// effect prewarming while the first hardware window still prewarms the full pipeline mask with
/// no cross-window state.
pub fn launch_prewarm_effects() -> rune::PrewarmEffects {
    if effective_launch_renderer() == Renderer::Cpu {
        rune::PrewarmEffects::NONE
    } else {
        rune::PrewarmEffects::BACKDROP_BLUR
            | rune::PrewarmEffects::ISOLATION
            | rune::PrewarmEffects::LAYER_BLUR
    }
}

/// Rune's [`rune::CpuFirst`] startup policy for this launch, derived from [`launch_renderer`].
///
/// [`Renderer::Gpu`] passes [`rune::CpuFirst::Gpu`] so startup opens on the CPU renderer until
/// the GPU is ready in the background. `RUNE_CPU_FIRST` overrides this value inside Rune's
/// `CpuFirst::resolve`, preserving `0`/`off` as the explicit [`rune::CpuFirst::Off`] debug
/// opt-out alongside `gpu`/`prefer-gpu`, `auto`, and `only`.
pub fn launch_cpu_first() -> rune::CpuFirst {
    launch_renderer().cpu_first()
}

/// Marks that a window frame drew cleanly with `active_renderer` and `render_tier`, clearing an
/// armed GPU startup probe guard once the renderer settles on GPU (or falls back permanently to
/// [`rune::RenderTier::SoftwareCpu`]) and finalizing a recovered `Auto` reset once storage is
/// ready.
#[cfg(not(target_arch = "wasm32"))]
pub fn confirm_renderer_frame(
    active_renderer: rune::RendererKind,
    render_tier: Option<rune::RenderTier>,
) {
    gpu_probe::confirm_frame(active_renderer, render_tier);
}

/// Finalizes a recovered `Auto` reset (or any deferred durable renderer-marker sync) once backing
/// storage finishes joining, flushing durably before updating the on-disk markers.
pub fn poll_renderer_recovery() {
    #[cfg(not(target_arch = "wasm32"))]
    {
        gpu_probe::poll_recovered();
        crash_guard::poll_forced();
        boot_marker::poll_pending();
    }
}

/// One-shot non-modal notice when this launch fell back to the CPU compatibility renderer
/// (previous graphics-stack fatal fault or an Automatic/GPU launch that never settled).
pub fn take_safety_notice() -> Option<(&'static str, &'static str)> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crash_guard::take_notice()
    }
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
}

/// Clears an armed GPU startup probe marker on orderly shutdown so quitting cleanly while
/// background GPU init is still pending is not misclassified as a crash on the next launch.
/// Retains any recovery marker until its `Auto` settings reset is confirmed flushed on disk.
pub fn disarm_gpu_probe_on_quit() {
    #[cfg(not(target_arch = "wasm32"))]
    gpu_probe::disarm_on_quit();
}

#[cfg(not(target_arch = "wasm32"))]
mod boot_marker;
#[cfg(not(target_arch = "wasm32"))]
mod gpu_probe;
#[cfg(not(target_arch = "wasm32"))]
mod crash_guard;
