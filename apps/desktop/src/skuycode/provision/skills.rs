//! Seeding of the bundled skills into the engine's OpenCode skills folder.

use std::path::Path;

pub(super) fn seed(engine: &Path) -> Result<usize, String> {
    let Some(bundle) = super::bundle_dir("skills") else {
        return Err("no bundled skills folder beside the app".into());
    };
    let dest_root = engine.join("config").join("opencode").join("skills");
    std::fs::create_dir_all(&dest_root)
        .map_err(|err| format!("could not create {}: {err}", dest_root.display()))?;
    let entries = std::fs::read_dir(&bundle).map_err(|err| format!("could not read {}: {err}", bundle.display()))?;
    let mut copied = 0usize;
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let Ok(kind) = entry.file_type() else { continue };
        if !kind.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().into_string().ok() else { continue };
        // `rune-ui` is a generated system skill (`rune_parts::CATALOG`), not a bundled user skill.
        if name == "rune-ui" || name.starts_with('.') {
            continue;
        }
        copy_missing(&entry.path(), &dest_root.join(name), &mut copied)?;
    }
    Ok(copied)
}

fn copy_missing(src: &Path, dst: &Path, copied: &mut usize) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|err| format!("could not create {}: {err}", dst.display()))?;
    let entries = std::fs::read_dir(src).map_err(|err| format!("could not read {}: {err}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("could not read {}: {err}", src.display()))?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else { continue };
        if name_str == "__pycache__" || name_str == ".DS_Store" || name_str.ends_with(".pyc") {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        let kind = entry
            .file_type()
            .map_err(|err| format!("could not inspect {}: {err}", from.display()))?;
        if kind.is_dir() {
            copy_missing(&from, &to, copied)?;
        } else if kind.is_file() && !to.exists() {
            std::fs::copy(&from, &to)
                .map_err(|err| format!("could not copy {} to {}: {err}", from.display(), to.display()))?;
            *copied += 1;
        }
    }
    Ok(())
}
