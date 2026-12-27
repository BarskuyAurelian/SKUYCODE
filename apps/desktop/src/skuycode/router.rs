//! SkuyRouter: routes the bundled engine through Cloudflare WARP or a user-supplied
//! HTTP(S)/SOCKS proxy (single URL or the verified Proxy Pool). An enabled route fails closed
//! through a dead loopback sentinel rather than silently going direct, and is verified with a
//! real Cloudflare trace before it is turned on.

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

/// The two SkuyRouter backends.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    Warp,
    Proxy,
}

#[cfg(not(target_arch = "wasm32"))]
impl Backend {
    pub(crate) const ALL: [Backend; 2] = [Backend::Warp, Backend::Proxy];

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

/// Persisted SkuyRouter preferences (`skuyrouter.json`). Proxy credentials never live here:
/// `proxy` and the pool entry lists carry credential-free URLs, and credentials stay in the OS
/// keyring via `worker::pool` helpers.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub(crate) struct Prefs {
    pub(crate) enabled: bool,
    /// Free-usage recovery auto-rotation across the combined WARP + Proxy exit pool.
    pub(crate) auto: bool,
    /// WARP local proxy port.
    pub(crate) port: u16,
    pub(crate) trusted_restore: u8,
    pub(crate) backend: Backend,
    /// Active proxy URL without credentials (single URL or selected pool exit).
    pub(crate) proxy: String,
    /// Proxy Pool mode: `true` = Auto (fetch/refresh/replace), `false` = Manual (never overwritten).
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

/// Whether a Proxy Pool is configured for combined WARP + Proxy recovery: Auto public-list
/// refresh, or at least one saved Manual entry. A single saved proxy URL alone does not give a
/// rotation target, so it is not a Proxy Pool exit.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn proxy_pool_configured(prefs: &Prefs) -> bool {
    prefs.pool_auto || !prefs.pool_manual.is_empty()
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
                "Routing was turned off because Tor and WireGuard were removed in SKUYCODE 1.9.0. Choose Cloudflare WARP or Proxy and connect again."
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
                        "The saved proxy address from the old config could not be read. Enter it again and connect."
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
    if let Some(path) = prefs_path()
        && let Ok(text) = std::fs::read_to_string(path)
        && let Ok(value) = serde_json::from_str::<Value>(&text)
    {
        return parse_prefs_value(&value);
    }
    migrate_legacy_prefs().unwrap_or_default()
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

/// Turns SkuyRouter routing on for a verified Proxy exit after a reset success, persisting the
/// selected Pool exit, refreshed Auto cache (when provided) and clearing any attention flag.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn enable_proxy_routing_pref(selected: Option<&str>, pool_cache: &[String]) {
    let mut prefs = load_prefs();
    prefs.enabled = true;
    prefs.backend = Backend::Proxy;
    if let Some(selected) = selected.map(str::trim).filter(|s| !s.is_empty()) {
        prefs.proxy = selected.to_owned();
    }
    if !pool_cache.is_empty() {
        prefs.pool_cache = pool_cache.iter().take(15).cloned().collect();
    }
    prefs.needs_attention = None;
    save_prefs(&prefs);
}

/// Result of the combined WARP + Proxy Pool free-usage recovery shared by the in-app SkuyRouter
/// and the Reset usage worker.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct RecoveryResult {
    pub(crate) ok: bool,
    pub(crate) summary: String,
    /// Verified winning backend when `ok`.
    pub(crate) backend: Option<Backend>,
    /// Selected credential-free Proxy Pool exit when Proxy won.
    pub(crate) proxy_selected: Option<String>,
    /// Refreshed Auto Proxy Pool entries when Auto recovery ran.
    pub(crate) proxy_cache: Vec<String>,
    /// WARP trusted-network toggles switched off for WARP.
    pub(crate) trusted_changed: u8,
}

/// Runs one combined recovery pass (prefs backend first, then the other backend; WARP
/// registration skipped only while its cooldown is active; Proxy Pool exits still tried).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn recover_free_usage(prefs: &Prefs, step: &dyn Fn(String)) -> RecoveryResult {
    let pool = std::cell::RefCell::new(None::<worker::PoolReport>);
    let sink = |msg: Msg| match msg {
        Msg::Step(line) => step(line),
        Msg::Pool(report) => {
            let selected = report.selected.clone();
            *pool.borrow_mut() = Some(*report);
            if let Some(selected) = selected {
                step(format!("Proxy Pool selected {selected}."));
            }
        }
        Msg::Done(_) => {}
    };
    let outcome = worker::job_rotate(prefs.clone(), &sink);
    let pool = pool.into_inner();
    let backend = if outcome.ok {
        outcome.report.as_ref().and_then(|report| match report.backend.as_str() {
            "warp" => Some(Backend::Warp),
            "proxy" => Some(Backend::Proxy),
            _ => None,
        })
    } else {
        None
    };
    let proxy_selected = pool.as_ref().and_then(|report| report.selected.clone());
    let proxy_cache = match (prefs.pool_auto, pool.as_ref()) {
        (true, Some(report)) => report.working.iter().take(15).map(|item| item.bare.clone()).collect(),
        _ => Vec::new(),
    };
    RecoveryResult {
        ok: outcome.ok,
        summary: outcome.summary,
        backend,
        proxy_selected,
        proxy_cache,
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

/// Whether `host:port` accepts a TCP connection (resolves hostnames; use from worker threads).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn address_listening(host: &str, port: u16) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::Duration;
    let host = host.trim();
    if host.is_empty() {
        return false;
    }
    let Ok(addrs) = (host, port).to_socket_addrs() else { return false };
    for addr in addrs {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(400)).is_ok() {
            return true;
        }
    }
    false
}

/// Loopback bridge registry: at most one HTTP->SOCKS5 bridge for the active SOCKS proxy.
#[cfg(not(target_arch = "wasm32"))]
struct BridgeEntry {
    key: String,
    bridge: skuycode_router::bridge::SocksBridge,
}

#[cfg(not(target_arch = "wasm32"))]
static SOCKS_BRIDGE: std::sync::Mutex<Option<BridgeEntry>> = std::sync::Mutex::new(None);

#[cfg(not(target_arch = "wasm32"))]
fn ensure_bridge(
    key: &str,
    host: &str,
    port: u16,
    username: Option<&str>,
    password: Option<&str>,
) -> Result<u16, String> {
    let mut guard = SOCKS_BRIDGE
        .lock()
        .map_err(|_| "The local router bridge is unavailable.".to_owned())?;
    if let Some(entry) = guard.as_ref()
        && entry.key == key
        && entry.bridge.is_running()
    {
        return Ok(entry.bridge.port());
    }
    *guard = None;
    let bridge = skuycode_router::bridge::SocksBridge::start(host, port, username, password)?;
    let bridge_port = bridge.port();
    *guard = Some(BridgeEntry { key: key.to_owned(), bridge });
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
    if let Ok(mut guard) = SOCKS_BRIDGE.lock() {
        *guard = None;
    }
}

/// Shared WARP / route / identity helpers used by the usage guard, UI and reset worker.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use worker::{
    Route, active_proxy_url, purge_free_identity, resolve_cli, warp_managed,
};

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
pub fn apply_env(env: &mut BTreeMap<String, String>) {
    let prefs = load_prefs();
    if !prefs.enabled {
        clear_router_env(env);
        return;
    }
    if prefs.needs_attention.is_some() {
        fail_closed_env(env);
        return;
    }
    match prefs.backend {
        Backend::Warp => {
            if proxy_listening(prefs.port) {
                set_proxy_env(env, format!("http://127.0.0.1:{}", prefs.port));
            } else {
                fail_closed_env(env);
            }
        }
        Backend::Proxy => {
            let raw = worker::pool::active_proxy_url(&prefs.proxy);
            match ProxySpec::parse(&raw) {
                Ok(spec) if spec.is_http() => {
                    if address_listening(&spec.host, spec.port) {
                        set_proxy_env(env, spec.url());
                    } else {
                        fail_closed_env(env);
                    }
                }
                Ok(spec) if spec.is_socks() => match ensure_socks_proxy_bridge(&spec) {
                    Ok(port) => set_proxy_env(env, format!("http://127.0.0.1:{port}")),
                    Err(_) => fail_closed_env(env),
                },
                _ => fail_closed_env(env),
            }
        }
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
}

#[cfg(not(target_arch = "wasm32"))]
enum Msg {
    Step(String),
    Pool(Box<worker::PoolReport>),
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
    Rotate { auto: bool },
    Install,
    Repair,
    Enable,
    PoolVerify { text: String },
    PoolFetch,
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
