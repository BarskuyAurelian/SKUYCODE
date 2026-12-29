//! Wire types and client for per-call CRUD approval.
//!
//! The MCP helper sends one JSON line over a local endpoint to the running SKUYCODE app and waits
//! for a decision. Missing app, broken pipe, malformed reply, Escape and timeout all deny.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::paths;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ApprovalField {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: String,
    #[serde(default)]
    pub provider_id: String,
    pub provider: String,
    pub tool: String,
    pub summary: String,
    pub fields: Vec<ApprovalField>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ApprovalDecision {
    pub id: String,
    pub approved: bool,
    #[serde(default)]
    pub reason: String,
}

impl ApprovalDecision {
    pub fn deny(id: impl Into<String>, reason: impl Into<String>) -> Self {
        Self { id: id.into(), approved: false, reason: reason.into() }
    }

    pub fn allow(id: impl Into<String>) -> Self {
        Self { id: id.into(), approved: true, reason: String::new() }
    }
}

pub const MAX_WIRE_BYTES: usize = 64 * 1024;

/// Asks the running SKUYCODE app for approval. Any failure is a denial.
pub fn request_approval(request: &ApprovalRequest, timeout: Duration) -> Result<(), String> {
    let mut line = serde_json::to_vec(request).map_err(|_| "Request declined.".to_owned())?;
    if line.len() > MAX_WIRE_BYTES {
        return Err("Request declined: too much data for approval.".to_owned());
    }
    line.push(b'\n');
    let deadline = Instant::now() + timeout;
    let reply = transport::exchange(&line, deadline)?;
    let decision: ApprovalDecision = serde_json::from_slice(&reply)
        .map_err(|_| "Request declined: unreadable approval response.".to_owned())?;
    if decision.id != request.id {
        return Err("Request declined: mismatched approval response.".to_owned());
    }
    if decision.approved {
        Ok(())
    } else if decision.reason.is_empty() {
        Err("Request declined.".to_owned())
    } else {
        Err(format!("Request declined: {}", decision.reason))
    }
}

pub fn new_request_id() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        return String::new();
    }
    let mut out = String::with_capacity(32);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

mod transport {
    use super::*;

    #[cfg(target_os = "windows")]
    pub fn exchange(request: &[u8], deadline: Instant) -> Result<Vec<u8>, String> {
        windows::exchange(request, deadline)
    }

    #[cfg(not(target_os = "windows"))]
    pub fn exchange(request: &[u8], deadline: Instant) -> Result<Vec<u8>, String> {
        use std::io::{Read as _, Write as _};
        let path = paths::approval_socket()?;
        let mut stream = std::os::unix::net::UnixStream::connect(&path)
            .map_err(|_| "Approval needed: open SKUYCODE and try again.".to_owned())?;
        stream
            .write_all(request)
            .map_err(|_| "Request declined.".to_owned())?;
        drop(stream.flush());
        let mut reply = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err("Request declined: approval timed out.".to_owned());
            }
            let remaining = deadline.saturating_duration_since(now).min(Duration::from_millis(200));
            drop(stream.set_read_timeout(Some(remaining.max(Duration::from_millis(20)))));
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    reply.extend_from_slice(&buf[..n]);
                    if reply.contains(&b'\n') || reply.len() > MAX_WIRE_BYTES {
                        break;
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(_) => return Err("Request declined.".to_owned()),
            }
        }
        if let Some(pos) = reply.iter().position(|b| *b == b'\n') {
            reply.truncate(pos);
        }
        if reply.is_empty() {
            return Err("Request declined: SKUYCODE closed the approval channel.".to_owned());
        }
        Ok(reply)
    }

    #[cfg(target_os = "windows")]
    mod windows {
        use super::*;
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt as _;
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Storage::FileSystem::{CreateFileW, OPEN_EXISTING, ReadFile, WriteFile};
        use windows_sys::Win32::System::Pipes::PeekNamedPipe;

        fn wide(value: &str) -> Vec<u16> {
            OsStr::new(value).encode_wide().chain(std::iter::once(0)).collect()
        }

        pub fn exchange(request: &[u8], deadline: Instant) -> Result<Vec<u8>, String> {
            let name = wide(paths::approval_pipe_name());
            let mut handle = INVALID_HANDLE_VALUE;
            for _ in 0..5 {
                // SAFETY: `name` is NUL-terminated UTF-16 and live for the call.
                let h = unsafe {
                    CreateFileW(
                        name.as_ptr(),
                        GENERIC_READ | GENERIC_WRITE,
                        0,
                        std::ptr::null(),
                        OPEN_EXISTING,
                        0,
                        std::ptr::null_mut(),
                    )
                };
                if h != INVALID_HANDLE_VALUE {
                    handle = h;
                    break;
                }
                let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
                if err == ERROR_FILE_NOT_FOUND {
                    return Err("Approval needed: open SKUYCODE and try again.".to_owned());
                }
                if err == ERROR_PIPE_BUSY {
                    std::thread::sleep(Duration::from_millis(60));
                    continue;
                }
                return Err("Request declined.".to_owned());
            }
            if handle == INVALID_HANDLE_VALUE {
                return Err("Approval needed: open SKUYCODE and try again.".to_owned());
            }
            let result = (|| -> Result<Vec<u8>, String> {
                let mut written = 0u32;
                // SAFETY: handle is valid; request slice is live; written is a valid out pointer.
                let ok = unsafe { WriteFile(handle, request.as_ptr(), request.len() as u32, &mut written, std::ptr::null_mut()) };
                if ok == 0 || written as usize != request.len() {
                    return Err("Request declined.".to_owned());
                }
                let mut reply = Vec::new();
                let mut buf = [0u8; 1024];
                loop {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err("Request declined: approval timed out.".to_owned());
                    }
                    let mut available = 0u32;
                    // SAFETY: handle is valid; available is a valid out pointer; other out params are optional.
                    let peek = unsafe {
                        PeekNamedPipe(handle, std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut available, std::ptr::null_mut())
                    };
                    if peek == 0 {
                        return Err("Request declined: SKUYCODE closed the approval channel.".to_owned());
                    }
                    if available == 0 {
                        std::thread::sleep(Duration::from_millis(40));
                        continue;
                    }
                    let mut read = 0u32;
                    let want = buf.len().min(available as usize) as u32;
                    // SAFETY: handle is valid; buf is a live writable buffer of `want` bytes.
                    let ok = unsafe { ReadFile(handle, buf.as_mut_ptr(), want, &mut read, std::ptr::null_mut()) };
                    if ok == 0 || read == 0 {
                        return Err("Request declined: SKUYCODE closed the approval channel.".to_owned());
                    }
                    reply.extend_from_slice(&buf[..read as usize]);
                    if reply.contains(&b'\n') || reply.len() > MAX_WIRE_BYTES {
                        break;
                    }
                }
                if let Some(pos) = reply.iter().position(|b| *b == b'\n') {
                    reply.truncate(pos);
                }
                if reply.is_empty() {
                    return Err("Request declined: SKUYCODE closed the approval channel.".to_owned());
                }
                Ok(reply)
            })();
            // SAFETY: handle was created by CreateFileW above and is closed once.
            unsafe {
                CloseHandle(handle);
            }
            result
        }
    }
}
