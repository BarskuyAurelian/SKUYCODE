use super::*;

/// Fast non-spawning initial probe (packages/desktop/src/main/service/sidecar-probe.ts,
/// background-service.ts:44-50).
pub(super) fn probe_initial() -> Option<ConnectedService> {
    let (reuse, isolated) = server_flags();
    let file = registration_file(reuse, isolated, None)?;
    let required = if reuse || isolated { None } else { cli::bundled_probe_version() };
    let found = service::discover(&file, required.as_deref())?;
    let password = found.endpoint.password.filter(|p| !p.is_empty())?;
    let origin = service::normalize_origin(&found.endpoint.url)?;
    let bundled_version = if reuse { None } else { cli::resolve_version_fast(isolated) };
    let adopted = found.version.map(|version| version_notice::AdoptedService {
        pid: Some(found.pid),
        version,
    });
    Some(ConnectedService {
        http: HttpBase::new(origin).with_password(password),
        adopted,
        bundled_version,
    })
}

pub(super) fn server_flags() -> (bool, bool) {
    let packaged = !cfg!(debug_assertions);
    let flag = |k: &str| std::env::var_os(k).is_some_and(|v| v == "1");
    let reuse = !packaged && flag("OPENCODE_DESKTOP_REUSE_SERVER");
    let isolated = !packaged && !reuse && flag("OPENCODE_DESKTOP_ISOLATED_SERVER");
    (reuse, isolated)
}

/// Keeps OpenCode client discovery away from the shared global `service.json` registration: the
/// desktop adopts only the service its own sidecar launched in SKUYCODE's private engine state folder.
/// A debug launch that reuses a development server keeps upstream's public registration lookup.
pub(crate) fn configure_private_registration() {
    let (reuse, isolated) = server_flags();
    if reuse {
        return;
    }
    let Some(state) = private_state_dir(isolated) else {
        eprintln!("opencode-rune: could not resolve SKUYCODE's private OpenCode state folder");
        return;
    };
    opencode_kit::local_service::set_private_state_dir(state);
}

fn private_state_dir(isolated: bool) -> Option<PathBuf> {
    if isolated { crate::dirs::data() } else { crate::dirs::engine_root().map(|r| r.join("state")) }
}

pub(super) fn lookup_env(env: Option<&BTreeMap<String, String>>, key: &str) -> Option<std::ffi::OsString> {
    let Some(map) = env else {
        return std::env::var_os(key);
    };
    map.get(key)
        .or_else(|| {
            if cfg!(windows) {
                map.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)
            } else {
                None
            }
        })
        .map(std::ffi::OsString::from)
}

pub(super) fn registration_file(reuse: bool, isolated: bool, env: Option<&BTreeMap<String, String>>) -> Option<PathBuf> {
    let var = |k: &str| lookup_env(env, k);
    if reuse {
        if let Some(custom) = var("OPENCODE_DESKTOP_REUSE_SERVICE_FILE").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(custom));
        }
        return service::state_dir_with(var).map(|d| d.join("opencode").join("service.json"));
    }
    // Use the same private path even on the initial probe before service_env runs.
    let state = private_state_dir(isolated)?;
    let local = var("OPENCODE_DESKTOP_SERVER_CHANNEL").is_some_and(|v| v == "local");
    let name = if local { "service-local.json" } else { "service.json" };
    Some(state.join("opencode").join(name))
}
