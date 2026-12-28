//! Platform folders for Connect state and the legacy Go helper's `links.dat`.

use std::path::PathBuf;

/// `%APPDATA%\skuycode\connect` on Windows, `~/.local/share/skuycode/connect` on Linux.
pub fn state_dir() -> Result<PathBuf, String> {
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var_os("APPDATA").filter(|v| !v.is_empty()).ok_or_else(|| "APPDATA is not set.".to_owned())?;
        Ok(PathBuf::from(appdata).join("skuycode").join("connect"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(xdg).join("skuycode").join("connect"));
        }
        let home = std::env::var_os("HOME").filter(|v| !v.is_empty()).ok_or_else(|| "HOME is not set.".to_owned())?;
        Ok(PathBuf::from(home).join(".local").join("share").join("skuycode").join("connect"))
    }
}

pub fn state_file() -> Result<PathBuf, String> {
    Ok(state_dir()?.join("state.json"))
}

/// Legacy Go helper's encrypted `links.dat` location on Windows.
pub fn legacy_state_file() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
        Some(PathBuf::from(local).join("SKUYCODE").join("Connect").join("links.dat"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Local approval-broker endpoint pair: a Windows named pipe or a user-private Unix socket.
pub fn approval_pipe_name() -> &'static str {
    r"\\.\pipe\skuycode-connect-approval"
}

pub fn approval_socket() -> Result<PathBuf, String> {
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(runtime).join("skuycode-connect-approval.sock"));
        }
        let home = std::env::var_os("HOME").filter(|v| !v.is_empty()).ok_or_else(|| "HOME is not set.".to_owned())?;
        Ok(PathBuf::from(home).join(".cache").join("skuycode").join("connect-approval.sock"))
    }
    #[cfg(target_os = "windows")]
    {
        Err("Unix sockets are not used on Windows.".to_owned())
    }
}

/// Creates `dir` with owner-only permissions where the platform supports them.
pub fn secure_dir(dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("Could not protect {}: {e}", dir.display()))?;
    }
    Ok(())
}
