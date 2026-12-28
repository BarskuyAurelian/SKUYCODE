//! Local approval-broker server hosted by the running SKUYCODE app.
//! Windows: owner-only named pipe. Linux: `0600` Unix socket in the user runtime directory.

#[cfg(not(target_os = "windows"))]
use std::io::{Read, Write as _};
use std::time::Duration;

use crate::approval::{ApprovalDecision, ApprovalRequest, MAX_WIRE_BYTES};

static ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True once this process successfully started the approval broker.
pub fn is_active() -> bool {
    ACTIVE.load(std::sync::atomic::Ordering::Acquire)
}

/// Serves approval requests on a background thread. The handler blocks until the UI decides.
pub fn start<F>(handler: F) -> Result<(), String>
where
    F: Fn(ApprovalRequest) -> Result<ApprovalDecision, String> + Send + Sync + 'static,
{
    platform::start(handler)?;
    ACTIVE.store(true, std::sync::atomic::Ordering::Release);
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn read_line_blocking<R: Read>(mut reader: R) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.contains(&b'\n') || buf.len() > MAX_WIRE_BYTES {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    if buf.is_empty() {
        return None;
    }
    if let Some(pos) = buf.iter().position(|b| *b == b'\n') {
        buf.truncate(pos);
    }
    Some(buf)
}

fn handle_payload<F>(payload: &[u8], handler: &F) -> Vec<u8>
where
    F: Fn(ApprovalRequest) -> Result<ApprovalDecision, String>,
{
    let request: ApprovalRequest = match serde_json::from_slice(payload) {
        Ok(req) => req,
        Err(_) => return b"{}\n".to_vec(),
    };
    let id = request.id.clone();
    let decision = match handler(request) {
        Ok(decision) if decision.id == id => decision,
        Ok(_) => ApprovalDecision::deny(id, "Mismatched approval."),
        Err(reason) => ApprovalDecision::deny(id, reason),
    };
    let mut bytes = serde_json::to_vec(&decision).unwrap_or_else(|_| b"{}".to_vec());
    bytes.push(b'\n');
    bytes
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::*;
    use crate::paths;

    pub fn start<F>(handler: F) -> Result<(), String>
    where
        F: Fn(ApprovalRequest) -> Result<ApprovalDecision, String> + Send + Sync + 'static,
    {
        use std::os::unix::fs::PermissionsExt as _;
        use std::os::unix::net::{UnixListener, UnixStream};
        use std::sync::Arc;

        let path = paths::approval_socket()?;
        if let Some(parent) = path.parent() {
            paths::secure_dir(parent)?;
        }
        drop(std::fs::remove_file(&path));
        let listener = UnixListener::bind(&path).map_err(|e| format!("Could not open approval socket: {e}"))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Could not protect approval socket: {e}"))?;
        let handler = Arc::new(handler);
        std::thread::Builder::new()
            .name("skuycode-connect-approval".to_owned())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    let handler = Arc::clone(&handler);
                    drop(
                        std::thread::Builder::new()
                            .name("skuycode-connect-approval-conn".to_owned())
                            .spawn(move || serve_connection(stream, handler.as_ref())),
                    );
                }
                drop(std::fs::remove_file(&path));
            })
            .map_err(|e| format!("Could not start approval thread: {e}"))?;
        Ok(())
    }

    fn serve_connection<F>(mut stream: UnixStream, handler: &F)
    where
        F: Fn(ApprovalRequest) -> Result<ApprovalDecision, String>,
    {
        drop(stream.set_read_timeout(Some(Duration::from_secs(5))));
        drop(stream.set_write_timeout(Some(Duration::from_secs(5))));
        let Some(payload) = read_line_blocking(&mut stream) else { return };
        let reply = handle_payload(&payload, handler);
        drop(stream.write_all(&reply));
        drop(stream.flush());
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use crate::paths;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, FlushFileBuffers, ReadFile, WriteFile,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
        PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Security descriptor granting full control to the current user only (`OW` = owner).
    struct OwnerOnlySd {
        sd: PSECURITY_DESCRIPTOR,
    }

    // SAFETY: the security descriptor is only ever read by Win32 security APIs from the
    // broker thread that owns it, and is freed once in `Drop` on that same thread.
    unsafe impl Send for OwnerOnlySd {}

    impl Drop for OwnerOnlySd {
        fn drop(&mut self) {
            // SAFETY: the descriptor came from ConvertStringSecurityDescriptorToSecurityDescriptorW
            // and is released exactly once with LocalFree.
            unsafe {
                LocalFree(self.sd.cast());
            }
        }
    }

    struct PipeHandle(windows_sys::Win32::Foundation::HANDLE);

    // SAFETY: a connected pipe instance handle is owned exclusively by one thread at a time;
    // it is moved from the accept loop to a per-connection worker and dropped there.
    unsafe impl Send for PipeHandle {}

    impl Drop for PipeHandle {
        fn drop(&mut self) {
            // SAFETY: the handle was returned by CreateNamedPipeW and is closed once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    fn create_instance(sd: &OwnerOnlySd, first: bool) -> Option<PipeHandle> {
        let name = wide(paths::approval_pipe_name());
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.sd,
            bInheritHandle: 0,
        };
        let open_mode = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        // SAFETY: name is NUL-terminated UTF-16; `sa` is live for the call with a valid SD.
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                open_mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                &sa,
            )
        };
        (handle != INVALID_HANDLE_VALUE).then_some(PipeHandle(handle))
    }

    pub fn start<F>(handler: F) -> Result<(), String>
    where
        F: Fn(ApprovalRequest) -> Result<ApprovalDecision, String> + Send + Sync + 'static,
    {
        let sddl = wide("D:P(A;;GA;;;OW)");
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `sddl` is NUL-terminated UTF-16; `sd` is a valid out pointer.
        let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, std::ptr::null_mut()) };
        if ok == 0 || sd.is_null() {
            return Err("Could not create the approval pipe security descriptor.".to_owned());
        }
        let sd = OwnerOnlySd { sd };
        // The first instance claims the pipe name as the owner and is also the first listener.
        let Some(first) = create_instance(&sd, true) else {
            return Err("Could not create the approval pipe.".to_owned());
        };
        let handler = std::sync::Arc::new(handler);
        std::thread::Builder::new()
            .name("skuycode-connect-approval".to_owned())
            .spawn(move || {
                let _sd = sd;
                let mut next = Some(first);
                loop {
                    let pipe = match next.take() {
                        Some(pipe) => pipe,
                        None => match create_instance(&_sd, false) {
                            Some(pipe) => pipe,
                            None => {
                                std::thread::sleep(Duration::from_millis(200));
                                continue;
                            }
                        },
                    };
                    let handle = pipe.0;
                    // SAFETY: handle is a valid named pipe instance; null OVERLAPPED is synchronous.
                    let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
                    if connected == 0 {
                        let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
                        // ERROR_PIPE_CONNECTED (535) means a client connected before ConnectNamedPipe.
                        if err != 535 {
                            continue;
                        }
                    }
                    let handler = std::sync::Arc::clone(&handler);
                    drop(
                        std::thread::Builder::new()
                            .name("skuycode-connect-approval-conn".to_owned())
                            .spawn(move || serve_pipe(pipe, handler.as_ref())),
                    );
                }
            })
            .map_err(|e| format!("Could not start approval thread: {e}"))?;
        Ok(())
    }

    fn serve_pipe<F>(pipe: PipeHandle, handler: &F)
    where
        F: Fn(ApprovalRequest) -> Result<ApprovalDecision, String>,
    {
        let handle = pipe.0;
        let mut payload = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            let mut read = 0u32;
            // SAFETY: handle is valid; buf is writable; read is a valid out pointer.
            let ok = unsafe { ReadFile(handle, buf.as_mut_ptr(), buf.len() as u32, &mut read, std::ptr::null_mut()) };
            if ok == 0 || read == 0 {
                break;
            }
            payload.extend_from_slice(&buf[..read as usize]);
            if payload.contains(&b'\n') || payload.len() > MAX_WIRE_BYTES {
                break;
            }
        }
        if let Some(pos) = payload.iter().position(|b| *b == b'\n') {
            payload.truncate(pos);
        }
        if !payload.is_empty() {
            let reply = handle_payload(&payload, handler);
            let mut written = 0u32;
            // SAFETY: handle is valid; reply buffer is live.
            unsafe {
                WriteFile(handle, reply.as_ptr(), reply.len() as u32, &mut written, std::ptr::null_mut());
                FlushFileBuffers(handle);
            }
        }
        // SAFETY: handle is a connected pipe instance; disconnect is paired with each instance.
        unsafe {
            DisconnectNamedPipe(handle);
        }
        drop(pipe);
    }
}
