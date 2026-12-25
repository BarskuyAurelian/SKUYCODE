//! SKUYCODE release identity: the version this source tree ships, links for the user, and a
//! check that warns when the running executable is not the copy in the default install folder
//! (so updating one copy while launching another is visible instead of silent).

use std::path::{Path, PathBuf};

/// The SKUYCODE version in this source tree.
pub(crate) const SKUYCODE_VERSION: &str = "0.8.0";
pub(crate) const GITHUB_URL: &str = "https://github.com/BarskuyAurelian/SKUYCODE";
pub(crate) const RELEASES_URL: &str = "https://github.com/BarskuyAurelian/SKUYCODE/releases/latest";

/// The version compiled into this executable (`OPENCODE_RUNE_VERSION` or the crate version).
pub(crate) fn running_version() -> String {
    crate::updater::build_version().to_owned()
}

/// The default per-user install path for the Windows app.
pub(crate) fn default_install_exe() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    if local.is_empty() {
        return None;
    }
    Some(install_path_in(Path::new(&local)))
}

fn install_path_in(local_appdata: &Path) -> PathBuf {
    local_appdata.join("Programs").join("SKUYCODE").join("SKUYCODE.exe")
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn same_path(a: &Path, b: &Path) -> bool {
    let (a, b) = (canonical(a), canonical(b));
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// `Some(description)` when SKUYCODE is installed in the default folder but this executable is
/// running from somewhere else (for example an old copy or a build output folder). Updating the
/// default install then does not change the copy the user is actually launching until they open
/// the installed shortcut.
pub(crate) fn install_mismatch() -> Option<String> {
    let installed = default_install_exe()?;
    if !installed.is_file() {
        return None;
    }
    let current = std::env::current_exe().ok()?;
    if same_path(&current, &installed) {
        return None;
    }
    Some(format!(
        "this is {}, while the default install is {}. Updates apply to the installed copy; open SKUYCODE from the Start menu shortcut or install this build over it.",
        current.display(),
        installed.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::{install_path_in, same_path, SKUYCODE_VERSION, install_mismatch};

    #[test]
    fn default_install_path_is_under_local_appdata() {
        #[cfg(windows)]
        let local = std::path::Path::new(r"C:\Users\me\AppData\Local");
        #[cfg(not(windows))]
        let local = std::path::Path::new("/home/me/.local/share");
        assert_eq!(
            install_path_in(local),
            local.join("Programs").join("SKUYCODE").join("SKUYCODE.exe")
        );
    }

    #[test]
    fn path_comparison_ignores_case() {
        let dir = std::env::temp_dir().join("skuycode-version-test");
        let _ = std::fs::create_dir_all(&dir);
        assert!(same_path(&dir.join("SKUYCODE.exe"), &dir.join("skuycode.exe")));
        assert!(!same_path(&dir.join("a.exe"), &dir.join("b.exe")));
    }

    #[test]
    fn version_is_present() {
        assert_eq!(SKUYCODE_VERSION, "0.8.0");
        let _ = install_mismatch();
    }
}
