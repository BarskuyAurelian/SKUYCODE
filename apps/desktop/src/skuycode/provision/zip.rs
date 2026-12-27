//! Minimal streaming ZIP extractor for the pinned Node.js and uv Windows archives.
//!
//! Supports stored and deflate entries, rejects ZIP64/encrypted entries, and skips directories
//! (parents are created for each file). Entry data is streamed so large archives never sit in
//! memory.

use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use flate2::read::DeflateDecoder;

const EOCD_SIGNATURE: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const CENTRAL_SIGNATURE: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const LOCAL_SIGNATURE: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];
const ZIP64_MARKER: u64 = 0xffff_ffff;

struct Entry {
    name: String,
    method: u16,
    compressed: u64,
    uncompressed: u64,
    offset: u64,
}

pub(super) fn extract(archive: &Path, dest: &Path) -> Result<(), String> {
    let label = archive.display().to_string();
    std::fs::create_dir_all(dest).map_err(|err| format!("could not create {}: {err}", dest.display()))?;
    let mut file = File::open(archive).map_err(|err| format!("could not open {label}: {err}"))?;
    let file_len = file
        .metadata()
        .map_err(|err| format!("could not inspect {label}: {err}"))?
        .len();
    if file_len < 22 {
        return Err(format!("{label}: not a ZIP archive"));
    }
    let tail_len = file_len.min(22 + u64::from(u16::MAX));
    let mut tail = vec![0u8; usize::try_from(tail_len).map_err(|_| format!("{label}: archive is too large"))?];
    file.seek(SeekFrom::Start(file_len - tail_len))
        .map_err(|err| format!("could not read {label}: {err}"))?;
    file.read_exact(&mut tail).map_err(|err| format!("could not read {label}: {err}"))?;
    let eocd = find_eocd(&tail).ok_or_else(|| format!("{label}: not a ZIP archive"))?;
    let eocd = &tail[eocd..];
    if eocd.len() < 22 {
        return Err(format!("{label}: truncated ZIP directory"));
    }
    let total = usize::from(le_u16(eocd, 10));
    let cd_size = u64::from(le_u32(eocd, 12));
    let cd_offset = u64::from(le_u32(eocd, 16));
    if total == usize::from(u16::MAX) || cd_size == ZIP64_MARKER || cd_offset == ZIP64_MARKER {
        return Err(format!("{label}: ZIP64 archives are not supported"));
    }
    if cd_offset.saturating_add(cd_size) > file_len {
        return Err(format!("{label}: central directory is out of range"));
    }
    let length = usize::try_from(cd_size).map_err(|_| format!("{label}: central directory is too large"))?;
    let mut directory = vec![0u8; length];
    file.seek(SeekFrom::Start(cd_offset))
        .map_err(|err| format!("could not read {label}: {err}"))?;
    file.read_exact(&mut directory)
        .map_err(|err| format!("could not read {label}: {err}"))?;
    let entries = parse_central(&directory, total, &label)?;
    for entry in &entries {
        extract_entry(&mut file, entry, dest, &label)?;
    }
    Ok(())
}

fn find_eocd(tail: &[u8]) -> Option<usize> {
    tail.windows(EOCD_SIGNATURE.len())
        .rposition(|window| window == EOCD_SIGNATURE)
}

fn le_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn le_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
}

fn parse_central(directory: &[u8], total: usize, label: &str) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::with_capacity(total);
    let mut pos = 0usize;
    for _ in 0..total {
        if pos + 46 > directory.len() {
            return Err(format!("{label}: truncated central directory"));
        }
        if directory[pos..pos + 4] != CENTRAL_SIGNATURE {
            return Err(format!("{label}: invalid central directory entry"));
        }
        let flags = le_u16(directory, pos + 8);
        let method = le_u16(directory, pos + 10);
        let compressed = u64::from(le_u32(directory, pos + 20));
        let uncompressed = u64::from(le_u32(directory, pos + 24));
        let name_len = usize::from(le_u16(directory, pos + 28));
        let extra_len = usize::from(le_u16(directory, pos + 30));
        let comment_len = usize::from(le_u16(directory, pos + 32));
        let offset = u64::from(le_u32(directory, pos + 42));
        if compressed == ZIP64_MARKER || uncompressed == ZIP64_MARKER || offset == ZIP64_MARKER {
            return Err(format!("{label}: ZIP64 entries are not supported"));
        }
        let name_start = pos + 46;
        let name_end = name_start
            .checked_add(name_len)
            .filter(|end| *end <= directory.len())
            .ok_or_else(|| format!("{label}: truncated entry name"))?;
        let name = String::from_utf8_lossy(&directory[name_start..name_end]).into_owned();
        if flags & 1 != 0 {
            return Err(format!("{label}: encrypted entry {name}"));
        }
        let next = name_end
            .checked_add(extra_len)
            .and_then(|end| end.checked_add(comment_len))
            .filter(|end| *end <= directory.len())
            .ok_or_else(|| format!("{label}: truncated central directory"))?;
        pos = next;
        entries.push(Entry {
            name,
            method,
            compressed,
            uncompressed,
            offset,
        });
    }
    Ok(entries)
}

fn extract_entry(file: &mut File, entry: &Entry, dest: &Path, label: &str) -> Result<(), String> {
    let target = super::download::safe_join(dest, &entry.name).map_err(|err| format!("{label}: {err}"))?;
    let parent = target
        .parent()
        .ok_or_else(|| format!("{label}: invalid entry path {}", entry.name))?;
    std::fs::create_dir_all(parent).map_err(|err| format!("could not create {}: {err}", parent.display()))?;
    if entry.name.ends_with('/') {
        std::fs::create_dir_all(&target).map_err(|err| format!("could not create {}: {err}", target.display()))?;
        return Ok(());
    }
    file.seek(SeekFrom::Start(entry.offset))
        .map_err(|err| format!("{label}: {err}"))?;
    let mut local = [0u8; 30];
    file.read_exact(&mut local).map_err(|err| format!("{label}: {err}"))?;
    if local[..4] != LOCAL_SIGNATURE {
        return Err(format!("{label}: invalid local header for {}", entry.name));
    }
    let name_len = u64::from(le_u16(&local, 26));
    let extra_len = u64::from(le_u16(&local, 28));
    let data_offset = entry
        .offset
        .checked_add(30)
        .and_then(|value| value.checked_add(name_len))
        .and_then(|value| value.checked_add(extra_len))
        .ok_or_else(|| format!("{label}: invalid local header offset for {}", entry.name))?;
    file.seek(SeekFrom::Start(data_offset))
        .map_err(|err| format!("{label}: {err}"))?;
    let out = File::create(&target).map_err(|err| format!("could not create {}: {err}", target.display()))?;
    let mut writer = BufWriter::new(out);
    let copied = match entry.method {
        0 => {
            if entry.compressed != entry.uncompressed {
                return Err(format!("{label}: stored entry size mismatch for {}", entry.name));
            }
            let copied = io::copy(&mut (&mut *file).take(entry.compressed), &mut writer)
                .map_err(|err| format!("{label}: {err}"))?;
            if copied != entry.compressed {
                return Err(format!("{label}: truncated entry {}", entry.name));
            }
            copied
        }
        8 => {
            let limited = (&mut *file).take(entry.compressed);
            let mut decoder = DeflateDecoder::new(limited);
            let copied = io::copy(&mut decoder, &mut writer).map_err(|err| format!("{label}: {err}"))?;
            if copied != entry.uncompressed {
                return Err(format!("{label}: inflated size mismatch for {}", entry.name));
            }
            copied
        }
        other => return Err(format!("{label}: unsupported compression method {other} for {}", entry.name)),
    };
    let _ = copied;
    writer
        .flush()
        .map_err(|err| format!("could not write {}: {err}", target.display()))?;
    Ok(())
}
