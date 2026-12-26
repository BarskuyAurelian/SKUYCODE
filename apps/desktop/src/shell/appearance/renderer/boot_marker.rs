use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

use opencode_feature_settings::Renderer;

const MARKER: &str = "renderer-boot";
const UNKNOWN: u8 = 0;

static CACHED: AtomicU8 = AtomicU8::new(UNKNOWN);
static PENDING_SYNC: AtomicU8 = AtomicU8::new(UNKNOWN);

fn path() -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join(MARKER))
}

const fn encode(renderer: Renderer) -> u8 {
    match renderer {
        Renderer::Auto => b'a',
        Renderer::Gpu => b'g',
        Renderer::Cpu => b'c',
    }
}

const fn decode(byte: u8) -> Option<Renderer> {
    match byte {
        b'a' => Some(Renderer::Auto),
        b'g' => Some(Renderer::Gpu),
        b'c' => Some(Renderer::Cpu),
        _ => None,
    }
}

pub(super) fn read() -> Option<Renderer> {
    if let Some(cached) = decode(CACHED.load(Ordering::Acquire)) {
        return Some(cached);
    }
    let path = path()?;
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() != 1 {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let renderer = decode(*bytes.first()?)?;
    CACHED.store(encode(renderer), Ordering::Release);
    Some(renderer)
}

pub(super) fn sync(renderer: Renderer, persists: bool) {
    if !persists {
        return;
    }
    let byte = encode(renderer);
    if CACHED.load(Ordering::Acquire) == byte {
        return;
    }
    let Some(path) = path() else {
        return;
    };
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() {
            return;
        }
        if meta.is_file()
            && meta.len() == 1
            && std::fs::read(&path).is_ok_and(|b| b.as_slice() == [byte].as_slice())
        {
            CACHED.store(byte, Ordering::Release);
            return;
        }
    }
    if let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    if std::fs::write(&tmp, [byte]).is_ok() {
        if std::fs::rename(&tmp, &path).is_ok() {
            CACHED.store(byte, Ordering::Release);
        } else {
            drop(std::fs::remove_file(&tmp));
        }
    } else {
        drop(std::fs::remove_file(&tmp));
    }
}

pub(super) fn sync_hydrated(renderer: Renderer, persists: bool) {
    PENDING_SYNC.store(UNKNOWN, Ordering::Release);
    sync(renderer, persists);
}

pub(super) fn sync_on_save(renderer: Renderer) {
    let byte = encode(renderer);
    if CACHED.load(Ordering::Acquire) == byte {
        PENDING_SYNC.store(UNKNOWN, Ordering::Release);
        return;
    }
    if crate::storage::flush_confirmed(opencode_storage::FlushReason::Close) {
        PENDING_SYNC.store(UNKNOWN, Ordering::Release);
        sync(renderer, true);
    } else {
        PENDING_SYNC.store(byte, Ordering::Release);
    }
}

pub(super) fn poll_pending() {
    let Some(renderer) = decode(PENDING_SYNC.load(Ordering::Acquire)) else {
        return;
    };
    if !crate::storage::on_disk() || !crate::storage::boot_writes_drained() {
        return;
    }
    if crate::storage::flush_confirmed(opencode_storage::FlushReason::Close) {
        let byte = encode(renderer);
        if PENDING_SYNC.compare_exchange(byte, UNKNOWN, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            sync(renderer, true);
        }
    }
}
