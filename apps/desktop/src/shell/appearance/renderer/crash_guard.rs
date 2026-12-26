use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use opencode_feature_settings::Renderer;

const LATCH: &str = "renderer-safe-mode";
const MAX_FAULT_BYTES: u64 = 256 * 1024;
const MAX_ACKS: usize = 16;

/// DLL / module tokens in `<logs>/last-fault.txt` that mark a graphics-stack fault.
const GRAPHICS_MODULES: &[&str] = &[
    "d3d11.dll",
    "d3d10.dll",
    "d3d12.dll",
    "dxgi.dll",
    "d3d9.dll",
    "vulkan-1.dll",
    "rtsshooks",
    "nvwgf2um",
    "nvoglv",
    "nvldumd",
    "atiumd",
    "atio6axx",
    "amdvlk",
    "igxelpg",
    "igd10iumd",
    "igd12umd",
    "igddx",
];

const NOTICE_NONE: u8 = 0;
const NOTICE_GRAPHICS_FAULT: u8 = 1;
const NOTICE_GPU_RECOVERY: u8 = 2;

const PERSIST_IDLE: u8 = 0;
const PERSIST_PENDING: u8 = 1;
const PERSIST_FLUSHING: u8 = 2;
const PERSIST_DONE: u8 = 3;
const PERSIST_UNCONFIRMED: u8 = 4;

static FORCED: AtomicBool = AtomicBool::new(false);
static PERSIST: AtomicU8 = AtomicU8::new(PERSIST_IDLE);
static NOTICE: AtomicU8 = AtomicU8::new(NOTICE_NONE);

fn fault_path() -> Option<PathBuf> {
    crate::dirs::logs().map(|d| d.join("last-fault.txt"))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    h
}

/// Fingerprint of `<logs>/last-fault.txt` when it records a fatal graphics-stack fault.
fn graphics_fault_fingerprint() -> Option<u64> {
    let path = fault_path()?;
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink()
        || !meta.is_file()
        || meta.len() == 0
        || meta.len() > MAX_FAULT_BYTES
    {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let lower = String::from_utf8_lossy(&bytes).to_ascii_lowercase();
    if !GRAPHICS_MODULES.iter().any(|m| lower.contains(m)) {
        return None;
    }
    Some(fnv1a(&bytes))
}

fn latch_path() -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join(LATCH))
}

fn valid_token(line: &str) -> bool {
    !line.is_empty()
        && line.len() <= 64
        && line
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b':' || b == b'_' || b == b'-')
}

fn read_acks() -> Vec<String> {
    let Some(path) = latch_path() else {
        return Vec::new();
    };
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return Vec::new();
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 4096 {
        return Vec::new();
    }
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|l| valid_token(l))
        .map(str::to_owned)
        .take(MAX_ACKS)
        .collect()
}

fn write_acks(acks: &[String]) {
    let Some(path) = latch_path() else {
        return;
    };
    if let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let body: String = acks.iter().take(MAX_ACKS).map(|a| format!("{a}\n")).collect();
    if std::fs::write(&tmp, body).is_ok() {
        if std::fs::rename(&tmp, &path).is_err() {
            drop(std::fs::remove_file(&tmp));
        }
    } else {
        drop(std::fs::remove_file(&tmp));
    }
}

fn ack_token(fp: u64) -> String {
    format!("fault:{fp:016x}")
}

fn acknowledge(fp: u64) {
    let token = ack_token(fp);
    let mut acks = read_acks();
    if acks.iter().any(|a| a == &token) {
        return;
    }
    acks.push(token);
    if acks.len() > MAX_ACKS {
        let drop = acks.len() - MAX_ACKS;
        acks.drain(..drop);
    }
    write_acks(&acks);
}

/// True when this attended launch must stay on the CPU renderer because the previous
/// session's fatal fault implicates the graphics stack and has not been acknowledged.
pub(super) fn force_for_graphics_fault() -> bool {
    let Some(fp) = graphics_fault_fingerprint() else {
        return false;
    };
    let token = ack_token(fp);
    if read_acks().iter().any(|a| a == &token) {
        return false;
    }
    FORCED.store(true, Ordering::Release);
    PERSIST.store(PERSIST_PENDING, Ordering::Release);
    if NOTICE.load(Ordering::Acquire) == NOTICE_NONE {
        NOTICE.store(NOTICE_GRAPHICS_FAULT, Ordering::Release);
    }
    true
}

pub(super) fn forced_cpu() -> bool {
    FORCED.load(Ordering::Acquire)
}

/// Called by the GPU startup probe when an Automatic launch died before settling.
pub(super) fn note_cpu_recovery() {
    if NOTICE.load(Ordering::Acquire) == NOTICE_NONE {
        NOTICE.store(NOTICE_GPU_RECOVERY, Ordering::Release);
    }
}

/// The user explicitly saved a renderer in Settings. Choosing anything other than CPU
/// acknowledges the recorded graphics fault so the choice is honored on the next launch, and
/// cancels this session's pending forced-CPU persistence.
pub(super) fn on_user_saved_renderer(renderer: Renderer) {
    if renderer == Renderer::Cpu {
        return;
    }
    FORCED.store(false, Ordering::Release);
    PERSIST.store(PERSIST_DONE, Ordering::Release);
    if let Some(fp) = graphics_fault_fingerprint() {
        acknowledge(fp);
    }
}

/// Persists the CPU compatibility renderer once backing storage joins and flushes durably.
pub(super) fn poll_forced() {
    if PERSIST.load(Ordering::Acquire) != PERSIST_PENDING {
        return;
    }
    if !crate::storage::on_disk() || !crate::storage::boot_writes_drained() {
        return;
    }
    if PERSIST
        .compare_exchange(
            PERSIST_PENDING,
            PERSIST_FLUSHING,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_err()
    {
        return;
    }
    let mut saved = crate::appearance::load_cached_settings();
    if saved.renderer != Renderer::Cpu {
        saved.renderer = Renderer::Cpu;
        crate::settings::save(&saved);
        crate::appearance::invalidate_settings_cache();
    }
    let confirmed = crate::storage::flush_confirmed(opencode_storage::FlushReason::Close);
    if confirmed {
        super::boot_marker::sync(Renderer::Cpu, true);
        PERSIST.store(PERSIST_DONE, Ordering::Release);
    } else {
        eprintln!("renderer: could not confirm CPU compatibility fallback on disk");
        PERSIST.store(PERSIST_UNCONFIRMED, Ordering::Release);
    }
}

pub(super) fn take_notice() -> Option<(&'static str, &'static str)> {
    match NOTICE.swap(NOTICE_NONE, Ordering::AcqRel) {
        NOTICE_GRAPHICS_FAULT => Some((
            "Graphics crash protection",
            "The last session crashed in the graphics driver or an overlay (such as RivaTuner / MSI Afterburner), so SKUYCODE started in CPU compatibility mode. Switch back anytime in Settings › Appearance.",
        )),
        NOTICE_GPU_RECOVERY => Some((
            "Graphics crash protection",
            "The last GPU launch closed before it finished starting, so SKUYCODE started in CPU compatibility mode. Switch back anytime in Settings › Appearance.",
        )),
        _ => None,
    }
}
