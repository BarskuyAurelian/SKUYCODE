//! Verified HTTPS downloads and the streaming `.tgz` extractor used by first-run provisioning.
//!
//! Downloads are bounded and verified against a pinned SHA-256 before they replace their
//! destination. Extraction writes only relative archive entries and never leaves the destination
//! folder.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(60);
const BODY_TIMEOUT: Duration = Duration::from_secs(600);
const USER_AGENT: &str = "SKUYCODE";

fn agent() -> ureq::Agent {
    let config = net_trust::with_external_buffers(net_trust::agent_config())
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_recv_response(Some(RESPONSE_TIMEOUT))
        .timeout_recv_body(Some(BODY_TIMEOUT))
        .build();
    net_trust::build_agent(config)
}

fn get(url: &str) -> Result<ureq::http::Response<ureq::Body>, String> {
    let response = agent()
        .get(url)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|err| format!("GET {url}: {err}"))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("GET {url}: HTTP {status}"));
    }
    Ok(response)
}

fn content_length(response: &ureq::http::Response<ureq::Body>) -> Option<u64> {
    response
        .headers()
        .get("content-length")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Sends an authenticated POST to a loopback helper endpoint (the browse relay's `/shutdown`)
/// with a short timeout so maintenance never stalls the provisioning thread.
pub(super) fn post_local(url: &str, bearer: &str) -> Result<(), String> {
    const LOCAL_TIMEOUT: Duration = Duration::from_secs(3);
    let config = net_trust::with_external_buffers(net_trust::agent_config())
        .timeout_connect(Some(LOCAL_TIMEOUT))
        .timeout_recv_response(Some(LOCAL_TIMEOUT))
        .timeout_recv_body(Some(LOCAL_TIMEOUT))
        .build();
    let agent = net_trust::build_agent(config);
    let response = agent
        .post(url)
        .header("Authorization", &format!("Bearer {bearer}"))
        .send_empty()
        .map_err(|err| format!("POST {url}: {err}"))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("POST {url}: HTTP {status}"));
    }
    Ok(())
}

/// Fetches a small document (a release manifest) into memory with a hard size cap.
pub(super) fn fetch_bytes(url: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let mut response = get(url)?;
    if let Some(length) = content_length(&response)
        && length > max_bytes
    {
        return Err(format!("GET {url}: body is {length} bytes (limit {max_bytes})"));
    }
    response
        .body_mut()
        .with_config()
        .limit(max_bytes)
        .read_to_vec()
        .map_err(|err| format!("GET {url}: {err}"))
}

/// Streams `url` into `dest` after verifying its SHA-256. The destination is replaced only when
/// the complete download matches `expected_sha256`.
pub(super) fn download(url: &str, dest: &Path, expected_sha256: &str, max_bytes: u64) -> Result<(), String> {
    let parent = dest
        .parent()
        .ok_or_else(|| format!("invalid destination: {}", dest.display()))?;
    std::fs::create_dir_all(parent).map_err(|err| format!("could not create {}: {err}", parent.display()))?;
    let mut response = get(url)?;
    if let Some(length) = content_length(&response)
        && length > max_bytes
    {
        return Err(format!("GET {url}: body is {length} bytes (limit {max_bytes})"));
    }
    let name = dest.file_name().and_then(|name| name.to_str()).unwrap_or("download");
    let tmp = parent.join(format!(".{name}.{}.part", std::process::id()));
    if let Err(err) = write_body(&mut response, &tmp, expected_sha256, max_bytes, url) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if dest.exists()
        && let Err(err) = std::fs::remove_file(dest)
    {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("could not replace {}: {err}", dest.display()));
    }
    if let Err(err) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("could not move download to {}: {err}", dest.display()));
    }
    Ok(())
}

fn write_body(
    response: &mut ureq::http::Response<ureq::Body>,
    tmp: &Path,
    expected_sha256: &str,
    max_bytes: u64,
    url: &str,
) -> Result<(), String> {
    let mut file = File::create(tmp).map_err(|err| format!("could not create {}: {err}", tmp.display()))?;
    let mut reader = response.body_mut().as_reader();
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let read = reader.read(&mut buffer).map_err(|err| format!("GET {url}: {err}"))?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > max_bytes {
            return Err(format!("GET {url}: body exceeds {max_bytes} bytes"));
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .map_err(|err| format!("could not write {}: {err}", tmp.display()))?;
    }
    file.flush()
        .map_err(|err| format!("could not write {}: {err}", tmp.display()))?;
    drop(file);
    let digest = hasher.finalize();
    let actual = hex_digest(&digest);
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        return Err(format!(
            "{url}: SHA-256 mismatch (expected {expected_sha256}, got {actual})"
        ));
    }
    Ok(())
}

fn hex_digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    out
}

/// Joins an archive entry name under `root`, rejecting absolute paths and `..` components.
pub(super) fn safe_join(root: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty() {
        return Err("archive entry has an empty name".into());
    }
    if name.starts_with('/') || name.starts_with('\\') {
        return Err(format!("archive entry uses an absolute path: {name}"));
    }
    let mut path = root.to_path_buf();
    for part in name.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') || part.contains('\0') {
            return Err(format!("archive entry escapes its folder: {name}"));
        }
        path.push(part);
    }
    if path == root {
        return Err(format!("archive entry has no file name: {name}"));
    }
    Ok(path)
}

/// Extracts a gzip-compressed tar archive, creating directories and regular files only.
pub(super) fn extract_tgz(archive: &Path, dest: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|err| format!("could not create {}: {err}", dest.display()))?;
    let file = File::open(archive).map_err(|err| format!("could not open {}: {err}", archive.display()))?;
    let label = archive.display().to_string();
    let mut tar = GzDecoder::new(file);
    let mut header = [0u8; 512];
    let mut pending_name: Option<String> = None;
    loop {
        if !read_block(&mut tar, &mut header).map_err(|err| format!("{label}: {err}"))? {
            break;
        }
        if header.iter().all(|&byte| byte == 0) {
            break;
        }
        let raw_size = parse_octal(&header[124..136]).map_err(|err| format!("{label}: {err}"))?;
        let typeflag = header[156];
        if matches!(typeflag, b'x' | b'g') {
            let data = read_metadata(&mut tar, raw_size, &label)?;
            if typeflag == b'x'
                && let Some(path) = pax_path(&data)
            {
                pending_name = Some(path);
            }
            continue;
        }
        if typeflag == b'L' {
            let data = read_metadata(&mut tar, raw_size, &label)?;
            let long = String::from_utf8_lossy(&data);
            pending_name = Some(long.trim_end_matches('\0').to_owned());
            continue;
        }
        if typeflag == b'K' {
            skip_exact(&mut tar, raw_size + pad_for(raw_size), &label)?;
            continue;
        }
        let mode = parse_octal(&header[100..108]).unwrap_or(0);
        let name = entry_name(&header, typeflag);
        let name = pending_name.take().unwrap_or(name);
        let target = safe_join(dest, &name).map_err(|err| format!("{label}: {err}"))?;
        match typeflag {
            b'5' => {
                std::fs::create_dir_all(&target).map_err(|err| format!("could not create {}: {err}", target.display()))?;
                skip_exact(&mut tar, raw_size + pad_for(raw_size), &label)?;
            }
            0 | b'0' | b'7' => {
                let parent = target
                    .parent()
                    .ok_or_else(|| format!("{label}: invalid entry path {name}"))?;
                std::fs::create_dir_all(parent).map_err(|err| format!("could not create {}: {err}", parent.display()))?;
                let out = File::create(&target)
                    .map_err(|err| format!("could not create {}: {err}", target.display()))?;
                let mut writer = io::BufWriter::new(out);
                copy_exact(&mut tar, &mut writer, raw_size, &label, &name)?;
                writer
                    .flush()
                    .map_err(|err| format!("could not write {}: {err}", target.display()))?;
                drop(writer);
                set_mode(&target, mode)?;
                skip_exact(&mut tar, pad_for(raw_size), &label)?;
            }
            _ => skip_exact(&mut tar, raw_size + pad_for(raw_size), &label)?,
        }
    }
    Ok(())
}

fn read_block(reader: &mut impl Read, block: &mut [u8; 512]) -> io::Result<bool> {
    let mut filled = 0usize;
    while filled < block.len() {
        let read = reader.read(&mut block[filled..])?;
        if read == 0 {
            if filled == 0 {
                return Ok(false);
            }
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated tar header"));
        }
        filled += read;
    }
    Ok(true)
}

fn parse_octal(field: &[u8]) -> Result<u64, String> {
    let mut value: u64 = 0;
    let mut saw_digit = false;
    for &byte in field {
        if byte == 0 || byte == b' ' {
            if saw_digit {
                break;
            }
            continue;
        }
        if !(b'0'..=b'7').contains(&byte) {
            return Err("invalid tar numeric field".into());
        }
        saw_digit = true;
        value = value
            .checked_mul(8)
            .and_then(|value| value.checked_add(u64::from(byte - b'0')))
            .ok_or_else(|| "tar numeric field overflow".to_owned())?;
    }
    Ok(value)
}

fn field_text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn entry_name(header: &[u8; 512], typeflag: u8) -> String {
    let name = field_text(&header[..100]);
    // USTAR prefix field (only for POSIX archives; POSIX also uses it for regular entries).
    if matches!(typeflag, 0 | b'0' | b'7' | b'5') && header.get(257..263).is_some_and(|magic| magic.starts_with(b"ustar")) {
        let prefix = field_text(&header[345..500]);
        if !prefix.is_empty() {
            return format!("{prefix}/{name}");
        }
    }
    name
}

fn pax_path(data: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(data);
    for line in text.lines() {
        let (_, pair) = line.split_once(' ')?;
        let (key, value) = pair.split_once('=')?;
        if key == "path" && !value.is_empty() {
            return Some(value.to_owned());
        }
    }
    None
}

fn pad_for(size: u64) -> u64 {
    (512 - (size % 512)) % 512
}

fn skip_exact(reader: &mut impl Read, count: u64, label: &str) -> Result<(), String> {
    if count == 0 {
        return Ok(());
    }
    let copied = io::copy(&mut reader.take(count), &mut io::sink()).map_err(|err| format!("{label}: {err}"))?;
    if copied != count {
        return Err(format!("{label}: truncated archive"));
    }
    Ok(())
}

fn copy_exact(reader: &mut impl Read, out: &mut impl Write, count: u64, label: &str, name: &str) -> Result<(), String> {
    let copied = io::copy(&mut reader.take(count), out).map_err(|err| format!("{label}: {err}"))?;
    if copied != count {
        return Err(format!("{label}: truncated entry {name}"));
    }
    Ok(())
}

fn read_metadata(reader: &mut impl Read, size: u64, label: &str) -> Result<Vec<u8>, String> {
    if size > (1 << 20) {
        return Err(format!("{label}: extended header is too large"));
    }
    let length = usize::try_from(size).map_err(|_| format!("{label}: extended header is too large"))?;
    let mut data = vec![0u8; length];
    reader
        .read_exact(&mut data)
        .map_err(|err| format!("{label}: {err}"))?;
    skip_exact(reader, pad_for(size), label)?;
    Ok(data)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u64) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if mode == 0 {
        return Ok(());
    }
    let permissions = std::fs::Permissions::from_mode((mode & 0o777) as u32);
    std::fs::set_permissions(path, permissions).map_err(|err| format!("could not set permissions on {}: {err}", path.display()))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u64) -> Result<(), String> {
    Ok(())
}
