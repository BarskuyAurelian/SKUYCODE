//! SkuyRouter: routes the bundled engine through Cloudflare WARP. Proxy support is backed up and
//! disabled. An enabled route fails closed through a dead loopback sentinel rather than silently
//! going direct, and is verified with a real Cloudflare trace plus a free-usage check before it
//! is turned on.

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
mod worker;

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use serde_json::{Value, json};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use skuycode_router::proxy::ProxySpec;

/// WARP "Trusted Networks" toggle bits SKUYCODE switched off so WARP could stay connected; remembered
/// in `skuyrouter.json` and restored when routing is turned off.
#[cfg(not(target_arch = "wasm32"))]
const TRUSTED_ETHERNET: u8 = 1;
#[cfg(not(target_arch = "wasm32"))]
const TRUSTED_WIFI: u8 = 2;

/// SkuyRouter backends. `Proxy` remains only for parsing legacy prefs: `load_prefs` backs up and
/// clears Proxy settings, and `Backend::ALL` exposes Cloudflare WARP only.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    Warp,
    Proxy,
}

#[cfg(not(target_arch = "wasm32"))]
impl Backend {
    /// Proxy is backed up and disabled; SkuyRouter exposes Cloudflare WARP only.
    pub(crate) const ALL: [Backend; 1] = [Backend::Warp];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Backend::Warp => "warp",
            Backend::Proxy => "proxy",
        }
    }

    pub(crate) fn from_key(key: &str) -> Option<Self> {
        match key {
            "warp" => Some(Backend::Warp),
            "proxy" => Some(Backend::Proxy),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Backend::Warp => "Cloudflare WARP",
            Backend::Proxy => "Proxy",
        }
    }
}

/// Persisted SkuyRouter preferences (`skuyrouter.json`). Proxy fields are legacy compatibility
/// only; `load_prefs` backs up and clears them. Proxy credentials never live here.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub(crate) struct Prefs {
    pub(crate) enabled: bool,
    /// Free-usage recovery auto-rotation through fresh Cloudflare WARP registrations.
    pub(crate) auto: bool,
    /// WARP local proxy port.
    pub(crate) port: u16,
    pub(crate) trusted_restore: u8,
    pub(crate) backend: Backend,
    /// Legacy Proxy URL without credentials; backed up and cleared by `load_prefs`.
    pub(crate) proxy: String,
    /// Legacy Proxy Pool mode; backed up and cleared by `load_prefs`.
    pub(crate) pool_auto: bool,
    /// Manual proxy list (credential-free URLs), max 15.
    pub(crate) pool_manual: Vec<String>,
    /// Last verified Auto pool (credential-free URLs), max 15.
    pub(crate) pool_cache: Vec<String>,
    /// Set when a saved route needs the user's attention (for example migrated old config or a
    /// dead route at startup); cleared once a route verifies.
    pub(crate) needs_attention: Option<String>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for Prefs {
    fn default() -> Self {
        Self {
            enabled: false,
            auto: true,
            port: 40000,
            trusted_restore: 0,
            backend: Backend::Warp,
            proxy: String::new(),
            pool_auto: true,
            pool_manual: Vec::new(),
            pool_cache: Vec::new(),
            needs_attention: None,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn prefs_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return Some(PathBuf::from(appdata).join("skuycode"));
    }
    crate::dirs::data()
}

#[cfg(not(target_arch = "wasm32"))]
fn prefs_path() -> Option<PathBuf> {
    prefs_dir().map(|d| d.join("skuyrouter.json"))
}

#[cfg(not(target_arch = "wasm32"))]
fn proxy_backup_path() -> Option<PathBuf> {
    prefs_dir().map(|d| d.join("skuyrouter-proxy-backup.json"))
}

/// Proxy support is disabled: SkuyRouter focuses on Cloudflare WARP only. Any previous proxy
/// configuration is backed up once to `skuyrouter-proxy-backup.json` (credentials stay in the OS
/// keyring and are never written to this file) and then cleared from the live prefs.
#[cfg(not(target_arch = "wasm32"))]
fn backup_and_disable_proxy(prefs: &mut Prefs) -> bool {
    let had_proxy = prefs.backend == Backend::Proxy
        || !prefs.proxy.trim().is_empty()
        || !prefs.pool_manual.is_empty()
        || !prefs.pool_cache.is_empty();
    if had_proxy && let Some(path) = proxy_backup_path() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let body = json!({
            "backend": prefs.backend.key(),
            "enabled": prefs.enabled,
            "proxy": prefs.proxy,
            "poolAuto": prefs.pool_auto,
            "poolManual": prefs.pool_manual,
            "poolCache": prefs.pool_cache,
        });
        let _ = std::fs::write(path, body.to_string());
    }
    let was_proxy_enabled = prefs.enabled && prefs.backend == Backend::Proxy;
    let changed = had_proxy
        || prefs.backend != Backend::Warp
        || !prefs.proxy.is_empty()
        || prefs.pool_auto
        || !prefs.pool_manual.is_empty()
        || !prefs.pool_cache.is_empty()
        || was_proxy_enabled;
    if was_proxy_enabled {
        prefs.enabled = false;
        if prefs.needs_attention.is_none() {
            prefs.needs_attention = Some(
                "Proxy routing was backed up and disabled. SkuyRouter now uses Cloudflare WARP only; turn routing on to connect through a fresh WARP exit."
                    .into(),
            );
        }
    }
    prefs.backend = Backend::Warp;
    prefs.proxy.clear();
    prefs.pool_auto = false;
    prefs.pool_manual.clear();
    prefs.pool_cache.clear();
    changed
}

/// Whether the in-app automatic recovery orchestrator has an exit source it can try: an
/// installed Cloudflare WARP client that is not organization-managed.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn auto_source_available(_prefs: &Prefs) -> bool {
    worker::warp_auto_allowed()
}

#[cfg(not(target_arch = "wasm32"))]
fn legacy_prefs_path() -> Option<PathBuf> {
    prefs_dir().map(|d| d.join("egress.json"))
}

#[cfg(not(target_arch = "wasm32"))]
fn string_list(value: &Value, key: &str, limit: usize) -> Vec<String> {
    value[key]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(limit)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_prefs_value(value: &Value) -> Prefs {
    let mut prefs = Prefs::default();
    prefs.enabled = value["enabled"].as_bool().unwrap_or(false);
    prefs.auto = value["auto"].as_bool().unwrap_or(true);
    if let Some(port) = value["port"].as_u64()
        && (1..=65535).contains(&port)
    {
        prefs.port = port as u16;
    }
    if let Some(kinds) = value["trustedRestore"].as_array() {
        for kind in kinds.iter().filter_map(Value::as_str) {
            match kind {
                "ethernet" => prefs.trusted_restore |= TRUSTED_ETHERNET,
                "wifi" => prefs.trusted_restore |= TRUSTED_WIFI,
                _ => {}
            }
        }
    }
    if let Some(backend) = value["backend"].as_str().and_then(Backend::from_key) {
        prefs.backend = backend;
    }
    if let Some(proxy) = value["proxy"].as_str() {
        prefs.proxy = proxy.trim().to_owned();
    }
    prefs.pool_auto = value["poolAuto"].as_bool().unwrap_or(true);
    prefs.pool_manual = string_list(value, "poolManual", 15);
    prefs.pool_cache = string_list(value, "poolCache", 15);
    prefs.needs_attention = value["needsAttention"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    prefs
}

/// One-time migration from the old `egress.json` schema (with Tor/WireGuard fields) to
/// `skuyrouter.json`. Old Tor/WireGuard routes are never silently carried over: SkuyRouter stays
/// off and asks for attention. Proxy credentials found in the old file move to the OS keyring.
#[cfg(not(target_arch = "wasm32"))]
fn migrate_legacy_prefs() -> Option<Prefs> {
    let legacy = legacy_prefs_path()?;
    let text = std::fs::read_to_string(&legacy).ok()?;
    let value = serde_json::from_str::<Value>(&text).ok()?;
    let mut prefs = parse_prefs_value(&value);
    let legacy_backend = value["backend"].as_str().unwrap_or("warp");
    match legacy_backend {
        "tor" | "wireguard" => {
            prefs.enabled = false;
            prefs.backend = Backend::Warp;
            prefs.needs_attention = Some(
                "Routing was turned off because Tor and WireGuard were removed in SKUYCODE 1.9.0. SkuyRouter now uses Cloudflare WARP only; connect WARP again."
                    .into(),
            );
        }
        _ => {
            prefs.backend = Backend::from_key(legacy_backend).unwrap_or(Backend::Warp);
        }
    }
    if !prefs.proxy.is_empty() {
        match ProxySpec::parse(&prefs.proxy) {
            Ok(spec) => {
                if spec.has_credentials() {
                    // Move credentials out of plaintext JSON into the OS keyring.
                    let bare = spec.bare_url();
                    worker::pool::remember_credentials(&bare, &spec.url());
                    prefs.proxy = bare;
                } else {
                    prefs.proxy = spec.bare_url();
                }
            }
            Err(_) => {
                prefs.proxy.clear();
                if prefs.enabled && prefs.backend == Backend::Proxy {
                    prefs.enabled = false;
                    prefs.needs_attention = Some(
                        "The saved proxy address from the old config could not be read. Proxy support is disabled; SkuyRouter now uses Cloudflare WARP only."
                            .into(),
                    );
                }
            }
        }
    }
    save_prefs(&prefs);
    let _ = std::fs::remove_file(&legacy);
    Some(prefs)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn load_prefs() -> Prefs {
    let mut prefs = if let Some(path) = prefs_path()
        && let Ok(text) = std::fs::read_to_string(path)
        && let Ok(value) = serde_json::from_str::<Value>(&text)
    {
        parse_prefs_value(&value)
    } else {
        migrate_legacy_prefs().unwrap_or_default()
    };
    if backup_and_disable_proxy(&mut prefs) {
        save_prefs(&prefs);
    }
    prefs
}

#[cfg(not(target_arch = "wasm32"))]
fn trusted_restore_json(mask: u8) -> Value {
    let mut kinds = Vec::new();
    if mask & TRUSTED_ETHERNET != 0 {
        kinds.push("ethernet");
    }
    if mask & TRUSTED_WIFI != 0 {
        kinds.push("wifi");
    }
    Value::Array(kinds.into_iter().map(Value::from).collect())
}

#[cfg(not(target_arch = "wasm32"))]
fn save_prefs(prefs: &Prefs) {
    let Some(path) = prefs_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let body = json!({
        "enabled": prefs.enabled,
        "auto": prefs.auto,
        "port": prefs.port,
        "trustedRestore": trusted_restore_json(prefs.trusted_restore),
        "backend": prefs.backend.key(),
        "proxy": prefs.proxy,
        "poolAuto": prefs.pool_auto,
        "poolManual": prefs.pool_manual,
        "poolCache": prefs.pool_cache,
        "needsAttention": prefs.needs_attention,
    });
    let _ = std::fs::write(path, body.to_string());
}

/// Turns SkuyRouter routing on and records the WARP proxy port plus any trusted-network toggles
/// SKUYCODE switched off for WARP. Used after a verified restore so the relaunched app's engine
/// keeps using the rotated WARP address.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn enable_routing_pref(port: u16, trusted_mask: u8) {
    let mut prefs = load_prefs();
    prefs.enabled = true;
    prefs.backend = Backend::Warp;
    prefs.port = port;
    prefs.trusted_restore |= trusted_mask;
    prefs.needs_attention = None;
    save_prefs(&prefs);
}

/// Result of the Cloudflare WARP free-usage recovery shared by the in-app SkuyRouter and the
/// Reset usage worker.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct RecoveryResult {
    pub(crate) ok: bool,
    pub(crate) summary: String,
    /// WARP trusted-network toggles switched off for WARP.
    pub(crate) trusted_changed: u8,
}

/// Runs one Cloudflare WARP free-usage recovery pass; rotation is skipped while the shared
/// registration cooldown is active.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn recover_free_usage(prefs: &Prefs, step: &dyn Fn(String)) -> RecoveryResult {
    let sink = |msg: Msg| match msg {
        Msg::Step(line) => step(line),
        Msg::Done(_) => {}
    };
    let outcome = worker::job_rotate(prefs.clone(), &sink);
    RecoveryResult {
        ok: outcome.ok,
        summary: outcome.summary,
        trusted_changed: outcome.trusted_changed,
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn trusted_mask_label(mask: u8) -> String {
    match (mask & TRUSTED_ETHERNET != 0, mask & TRUSTED_WIFI != 0) {
        (true, true) => "Ethernet and Wi-Fi".into(),
        (true, false) => "Ethernet".into(),
        (false, true) => "Wi-Fi".into(),
        (false, false) => String::new(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn proxy_listening(port: u16) -> bool {
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok()
}

/// Loopback bridge registry keyed per SOCKS upstream (host, port, credentials) so verification
/// of several candidates, the active route and recovery never tear down each other's bridge.
/// Entries are bounded and dead bridges are pruned on every lookup.
#[cfg(not(target_arch = "wasm32"))]
struct BridgeEntry {
    key: String,
    bridge: skuycode_router::bridge::SocksBridge,
}

#[cfg(not(target_arch = "wasm32"))]
const BRIDGE_MAX: usize = 24;

#[cfg(not(target_arch = "wasm32"))]
static SOCKS_BRIDGES: std::sync::Mutex<Vec<BridgeEntry>> = std::sync::Mutex::new(Vec::new());

#[cfg(not(target_arch = "wasm32"))]
fn ensure_bridge(
    key: &str,
    host: &str,
    port: u16,
    username: Option<&str>,
    password: Option<&str>,
) -> Result<u16, String> {
    let mut guard = SOCKS_BRIDGES
        .lock()
        .map_err(|_| "The local router bridge is unavailable.".to_owned())?;
    guard.retain(|entry| entry.bridge.is_running());
    if let Some(entry) = guard.iter().find(|entry| entry.key == key) {
        return Ok(entry.bridge.port());
    }
    let bridge = skuycode_router::bridge::SocksBridge::start(host, port, username, password)?;
    let bridge_port = bridge.port();
    if guard.len() >= BRIDGE_MAX {
        guard.remove(0);
    }
    guard.push(BridgeEntry { key: key.to_owned(), bridge });
    Ok(bridge_port)
}

/// Ensures the loopback bridge forwarding plain HTTP and CONNECT through a SOCKS5 proxy.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn ensure_socks_proxy_bridge(spec: &ProxySpec) -> Result<u16, String> {
    // The key is compared in memory only and never logged or persisted.
    let key = format!(
        "socks|{}|{}|{}|{}",
        spec.host,
        spec.port,
        spec.username.as_deref().unwrap_or(""),
        spec.password.as_deref().unwrap_or("")
    );
    ensure_bridge(&key, &spec.host, spec.port, spec.username.as_deref(), spec.password.as_deref())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn stop_bridges() {
    if let Ok(mut guard) = SOCKS_BRIDGES.lock() {
        guard.clear();
    }
    route_proxy_clear();
}

/// The one stable loopback proxy the bundled engine is pointed at while routing is on. Its
/// listener stays alive for the app session; WARP rotation swaps the upstream generation behind
/// it so the running engine never has to be restarted for a route change.
#[cfg(not(target_arch = "wasm32"))]
static ROUTE_PROXY: std::sync::Mutex<Option<std::sync::Arc<skuycode_router::bridge::FixedProxy>>> =
    std::sync::Mutex::new(None);

#[cfg(not(target_arch = "wasm32"))]
fn ensure_route_proxy() -> Result<std::sync::Arc<skuycode_router::bridge::FixedProxy>, String> {
    let mut guard = ROUTE_PROXY
        .lock()
        .map_err(|_| "The local router proxy is unavailable.".to_owned())?;
    if let Some(proxy) = guard.as_ref()
        && proxy.is_running()
    {
        return Ok(std::sync::Arc::clone(proxy));
    }
    let proxy = std::sync::Arc::new(skuycode_router::bridge::FixedProxy::start(0)?);
    *guard = Some(std::sync::Arc::clone(&proxy));
    Ok(proxy)
}

/// Points the fixed local proxy at Cloudflare WARP's local proxy port. Called only after a real
/// WARP trace confirmed the tunnel is healthy.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn route_proxy_set_warp(port: u16) {
    if let Ok(proxy) = ensure_route_proxy() {
        proxy.set_http_upstream("127.0.0.1", port);
    }
}

/// Clears the fixed local proxy's upstream so all engine connections fail closed with HTTP 502.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn route_proxy_clear() {
    if let Ok(guard) = ROUTE_PROXY.lock()
        && let Some(proxy) = guard.as_ref()
    {
        proxy.clear_upstream();
    }
}

/// Fixed loopback proxy state for diagnostics, when the proxy has been started:
/// `(port, generation, has_upstream)`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn route_proxy_state() -> Option<(u16, u64, bool)> {
    let guard = ROUTE_PROXY.lock().ok()?;
    guard
        .as_ref()
        .filter(|proxy| proxy.is_running())
        .map(|proxy| (proxy.port(), proxy.generation(), proxy.has_upstream()))
}

/// Shared WARP / route / identity helpers used by the usage guard, UI and reset worker.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use worker::Route;

/// `NO_PROXY`/`no_proxy` entries that keep loopback direct while dropping any `*` wildcard, which
/// would otherwise make the bundled engine bypass the proxy entirely.
#[cfg(not(target_arch = "wasm32"))]
fn routed_no_proxy(env: &BTreeMap<String, String>) -> String {
    let mut parts: Vec<String> = Vec::new();
    for key in ["NO_PROXY", "no_proxy"] {
        if let Some(value) = env.get(key) {
            for piece in value.split(',') {
                let piece = piece.trim();
                if !piece.is_empty()
                    && piece != "*"
                    && !parts.iter().any(|part| part.eq_ignore_ascii_case(piece))
                {
                    parts.push(piece.to_owned());
                }
            }
        }
    }
    for loopback in ["127.0.0.1", "localhost", "::1"] {
        if !parts.iter().any(|part| part.eq_ignore_ascii_case(loopback)) {
            parts.push(loopback.to_owned());
        }
    }
    parts.join(",")
}

#[cfg(not(target_arch = "wasm32"))]
const ENV_MARKER: &str = "SKUYCODE_ROUTER_PROXY";
#[cfg(not(target_arch = "wasm32"))]
const LEGACY_ENV_MARKER: &str = "SKUYCODE_PROXY";
/// Dead loopback endpoint used to fail closed when the enabled route is not ready: the engine's
/// requests fail instead of silently going direct.
#[cfg(not(target_arch = "wasm32"))]
const DEAD_SENTINEL: &str = "http://127.0.0.1:9";

#[cfg(not(target_arch = "wasm32"))]
fn set_proxy_env(env: &mut BTreeMap<String, String>, proxy: String) {
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
        env.insert(key.into(), proxy.clone());
    }
    env.insert(ENV_MARKER.into(), proxy);
    env.remove(LEGACY_ENV_MARKER);
    // An inherited ALL_PROXY (or NO_PROXY=*) from another tool would route engine traffic
    // around the configured proxy. The router owns the proxy keys while routing is on.
    env.remove("ALL_PROXY");
    env.remove("all_proxy");
    let no_proxy = routed_no_proxy(env);
    env.insert("NO_PROXY".into(), no_proxy.clone());
    env.insert("no_proxy".into(), no_proxy);
}

#[cfg(not(target_arch = "wasm32"))]
fn clear_router_env(env: &mut BTreeMap<String, String>) {
    // A nested launch can inherit the router marker and the proxy keys from an outer SKUYCODE
    // engine. When routing is off, drop only keys that still match that marker so the inner
    // engine goes direct without touching an unrelated user-set proxy.
    let markers = [env.get(ENV_MARKER).cloned(), env.get(LEGACY_ENV_MARKER).cloned()];
    env.remove(ENV_MARKER);
    env.remove(LEGACY_ENV_MARKER);
    for proxy in markers.into_iter().flatten() {
        for key in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
            if env.get(key).is_some_and(|value| value.eq_ignore_ascii_case(&proxy)) {
                env.remove(key);
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn fail_closed_env(env: &mut BTreeMap<String, String>) {
    set_proxy_env(env, DEAD_SENTINEL.into());
}

/// Applies routing env vars to the engine service environment for the enabled backend. Called
/// from `sidecar::shell_env::apply_service_overrides` at engine spawn and again after
/// `saved_service_env` overrides so saved env cannot bypass an enabled route. An enabled route
/// that is dead or not ready fails closed through a dead loopback sentinel.
#[cfg(not(target_arch = "wasm32"))]
pub fn apply_env(env: &mut BTreeMap<String, String>) {
    let prefs = load_prefs();
    if !prefs.enabled || prefs.backend != Backend::Warp {
        clear_router_env(env);
        route_proxy_clear();
        return;
    }
    // Cloudflare WARP only; any stored Proxy backend is backed up and disabled by `load_prefs`.
    // The engine always talks to the fixed SkuyRouter local proxy. Its upstream is set only when
    // the WARP route is ready; otherwise it fails closed with HTTP 502 and never goes direct.
    match ensure_route_proxy() {
        Ok(proxy) => {
            if prefs.needs_attention.is_none() && proxy_listening(prefs.port) {
                proxy.set_http_upstream("127.0.0.1", prefs.port);
            } else {
                proxy.clear_upstream();
            }
            set_proxy_env(env, format!("http://127.0.0.1:{}", proxy.port()));
        }
        Err(_) => fail_closed_env(env),
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Default)]
struct Report {
    backend: String,
    cli: Option<String>,
    version: String,
    mode: String,
    port: u16,
    connected: bool,
    managed: bool,
    /// WARP only: the local proxy port is accepting TCP connections.
    listening: bool,
    /// WARP only: proxy mode + connected + listening + a real trace through the proxy says warp=on.
    tunnel_ok: bool,
    /// WARP only: short tunnel health line (`OK` or `DOWN · reason`).
    tunnel: String,
    /// WARP only: the process listening on the proxy port, when it can be identified.
    port_owner: String,
    ip: String,
    warp: String,
    /// Why the route check failed or what it saw, shown under the status in the SkuyRouter dialog.
    detail: String,
    /// Legacy Proxy backend only; disabled and unreachable from the WARP-only UI and recovery.
    proxy_bare: String,
}

#[cfg(not(target_arch = "wasm32"))]
enum Msg {
    Step(String),
    Done(Box<Outcome>),
}

#[cfg(not(target_arch = "wasm32"))]
struct Outcome {
    ok: bool,
    summary: String,
    report: Option<Report>,
    restart_engine: bool,
    enable_routing: bool,
    /// WARP trusted-network toggles SKUYCODE switched off so WARP could connect; the UI records
    /// them in `skuyrouter.json` and restores them when routing is turned off.
    trusted_changed: u8,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, PartialEq, Eq)]
enum Job {
    Status,
    /// Cloudflare WARP recovery rotation. `auto` allows automatic continuation/retry; `manual`
    /// marks an explicit Retry recovery from the free-limit panel (failures surface immediately).
    Rotate { auto: bool, manual: bool },
    Install,
    Repair,
    Enable,
    Deactivate { restore_trusted: u8 },
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::{
    RouterFeature, auto_recover_enabled, button, recovery_running, stamp, state_loaded,
    titlebar_button, try_recovery,
};

#[cfg(target_arch = "wasm32")]
mod stub {
    use std::collections::BTreeMap;

    use opencode_kernel::{Feature, KernelBuilder};
    use opencode_ui::palette::Pal;
    use rune::El;

    use crate::App;

    pub fn apply_env(_env: &mut BTreeMap<String, String>) {}

    pub fn button(_s: &App, _p: &Pal) -> El {
        rune::el().key("skuycode-router-button")
    }

    pub fn titlebar_button(_s: &App, _p: &Pal, _compact: bool) -> El {
        rune::el().key("skuycode-router-titlebar")
    }

    pub fn stamp(_s: &App) -> u64 {
        0
    }

    pub struct RouterFeature;

    impl Feature<App> for RouterFeature {
        fn id(&self) -> &'static str {
            "feature.skuycode.router"
        }

        fn register(&self, _b: &mut KernelBuilder<App>) {}
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) use stub::{RouterFeature, apply_env, button, stamp, titlebar_button};
