//! Reset usage worker (`--usage-reset-worker <config>`) for Windows and Linux.
//!
//! Runs in its own console/session before the desktop runtime starts: waits for the app to close,
//! stops the bundled background engine, checks free usage with the bundled CLI on an isolated
//! profile, rotates Cloudflare WARP (reusing the Egress router's WARP/route helpers) when the
//! current address is still limited, clears only the saved free-tier sign-in after verified
//! success, then relaunches SKUYCODE and writes `usage-reset-result.json` next to the app database.

use std::ffi::OsStr;
#[cfg(windows)]
use std::fs::File;
use std::io::Write;
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
#[cfg(windows)]
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
#[cfg(windows)]
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AllocConsole, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    SetConsoleOutputCP, SetConsoleTextAttribute, SetConsoleTitleW, SetStdHandle,
};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};

use crate::rotation_guard;
use crate::usage::probe::{self as usage_probe, Usage};
use crate::skuycode::router::{self as skuycode_router, Route, WarpMode};

mod flow;
use flow::{relaunch, reset};

const WORKER_FLAG: &str = "--usage-reset-worker";
const APP_EXIT_TIMEOUT: Duration = Duration::from_secs(30);
const HOLD_CONSOLE: Duration = Duration::from_secs(20);
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

const ATTR_NORMAL: u16 = 7;
const ATTR_DARK_GRAY: u16 = 8;
const ATTR_GREEN: u16 = 10;
const ATTR_CYAN: u16 = 11;
const ATTR_RED: u16 = 12;

/// Early hook: when this process was started with `--usage-reset-worker <config>`, run the reset
/// worker and exit without starting the desktop runtime. Returns false for normal launches.
pub(crate) fn run_if_asked() -> bool {
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else { return false };
    if first.as_os_str() != OsStr::new(WORKER_FLAG) {
        return false;
    }
    let config = args.next().map(PathBuf::from);
    let mut con = Console::open();
    let code = match config {
        Some(path) => run(&mut con, &path),
        None => {
            con.bad("Reset usage worker: the configuration file was not given.");
            hold_console(15);
            2
        }
    };
    std::process::exit(code);
}

fn hold_console(secs: u64) {
    std::thread::sleep(Duration::from_secs(secs));
}

fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[cfg(windows)]
enum ConsoleOut {
    Con(File),
    Std,
}

#[cfg(windows)]
struct Console {
    out: ConsoleOut,
    colored: bool,
}

#[cfg(windows)]
impl Console {
    #[allow(unsafe_code)]
    fn open() -> Self {
        // SAFETY: only standard console APIs on this process; all failures fall back to stdio.
        let out = unsafe {
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                AllocConsole();
            }
            let title: Vec<u16> = "SKUYCODE - Reset usage\0".encode_utf16().collect();
            SetConsoleTitleW(title.as_ptr());
            SetConsoleOutputCP(65001);
            match std::fs::OpenOptions::new().write(true).open("CONOUT$") {
                Ok(file) => {
                    let handle = file.as_raw_handle() as HANDLE;
                    SetStdHandle(STD_OUTPUT_HANDLE, handle);
                    SetStdHandle(STD_ERROR_HANDLE, handle);
                    ConsoleOut::Con(file)
                }
                Err(_) => ConsoleOut::Std,
            }
        };
        let colored = matches!(out, ConsoleOut::Con(_));
        Self { out, colored }
    }

    fn write(&mut self, text: &str) {
        match &mut self.out {
            ConsoleOut::Con(file) => {
                let _ = file.write_all(text.as_bytes());
                let _ = file.flush();
            }
            ConsoleOut::Std => {
                let mut out = std::io::stdout().lock();
                let _ = out.write_all(text.as_bytes());
                let _ = out.flush();
            }
        }
    }

    fn color(&self, attr: u16) {
        if !self.colored {
            return;
        }
        #[allow(unsafe_code)]
        // SAFETY: reads this process's own console output handle and sets its text attribute;
        // failures (for example a redirected console) are harmless.
        unsafe {
            SetConsoleTextAttribute(GetStdHandle(STD_OUTPUT_HANDLE), attr);
        }
    }

    fn line(&mut self, text: &str) {
        self.write(text);
        self.write("\r\n");
    }

    fn line_col(&mut self, text: &str, attr: u16) {
        self.color(attr);
        self.line(text);
        self.color(ATTR_NORMAL);
    }

    fn blank(&mut self) {
        self.write("\r\n");
    }

    fn step(&mut self, text: impl AsRef<str>) {
        self.line_col(&format!("  > {}", text.as_ref()), ATTR_DARK_GRAY);
    }

    fn ok(&mut self, text: impl AsRef<str>) {
        self.line_col(&format!("  + {}", text.as_ref()), ATTR_GREEN);
    }

    fn bad(&mut self, text: impl AsRef<str>) {
        self.line_col(&format!("  x {}", text.as_ref()), ATTR_RED);
    }

    fn info(&mut self, text: impl AsRef<str>) {
        self.line_col(text.as_ref(), ATTR_NORMAL);
    }
}

/// Unix console output: plain stdout with ANSI colors when it is a terminal (and `NO_COLOR` is
/// unset). The worker runs from the POSIX-shell supervisor, so its output follows the redirect.
#[cfg(not(windows))]
struct Console {
    colored: bool,
}

#[cfg(not(windows))]
impl Console {
    fn open() -> Self {
        use std::io::IsTerminal;
        let colored = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        Self { colored }
    }

    fn ansi(attr: u16) -> &'static str {
        match attr {
            ATTR_DARK_GRAY => "\x1b[90m",
            ATTR_GREEN => "\x1b[32m",
            ATTR_CYAN => "\x1b[36m",
            ATTR_RED => "\x1b[31m",
            _ => "\x1b[0m",
        }
    }

    fn write(&mut self, text: &str) {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(text.as_bytes());
        let _ = out.flush();
    }

    fn line(&mut self, text: &str) {
        self.write(text);
        self.write("\n");
    }

    fn line_col(&mut self, text: &str, attr: u16) {
        if self.colored && attr != ATTR_NORMAL {
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(Self::ansi(attr).as_bytes());
            let _ = out.write_all(text.as_bytes());
            let _ = out.write_all(b"\x1b[0m\n");
            let _ = out.flush();
        } else {
            self.line(text);
        }
    }

    fn blank(&mut self) {
        self.write("\n");
    }

    fn step(&mut self, text: impl AsRef<str>) {
        self.line_col(&format!("  > {}", text.as_ref()), ATTR_DARK_GRAY);
    }

    fn ok(&mut self, text: impl AsRef<str>) {
        self.line_col(&format!("  + {}", text.as_ref()), ATTR_GREEN);
    }

    fn bad(&mut self, text: impl AsRef<str>) {
        self.line_col(&format!("  x {}", text.as_ref()), ATTR_RED);
    }

    fn info(&mut self, text: impl AsRef<str>) {
        self.line_col(text.as_ref(), ATTR_NORMAL);
    }
}

fn banner(con: &mut Console) {
    con.line_col("  W A Z I   C O D E", ATTR_CYAN);
    con.line_col("  Reset usage", ATTR_NORMAL);
    con.blank();
    con.info("  Rotating the Cloudflare WARP address and checking whether free usage is available again.");
    con.blank();
}

struct Config {
    app_pid: u32,
    probe_cli: Option<PathBuf>,
    restart_exe: PathBuf,
    restart_args: Vec<String>,
    restart_cwd: PathBuf,
    result_path: PathBuf,
    warp_cli: Option<PathBuf>,
}

fn load_config(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Could not read the reset configuration: {e}"))?;
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("The reset configuration is not valid: {e}"))?;
    let app_pid = value["appPid"]
        .as_u64()
        .filter(|pid| *pid > 0 && *pid <= u64::from(u32::MAX))
        .ok_or_else(|| "The reset configuration has no app process id.".to_owned())? as u32;
    let required = |key: &str| -> Result<PathBuf, String> {
        value[key]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| format!("The reset configuration is missing {key}."))
    };
    let optional = |key: &str| value[key].as_str().filter(|s| !s.is_empty()).map(PathBuf::from);
    let restart_args = value["restartArgs"]
        .as_array()
        .map(|items| items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    Ok(Config {
        app_pid,
        probe_cli: optional("probeCli"),
        restart_exe: required("restartExe")?,
        restart_args,
        restart_cwd: required("restartCwd")?,
        result_path: required("resultPath")?,
        warp_cli: optional("warpCli"),
    })
}

fn resolve_probe(cfg: &Config) -> Option<PathBuf> {
    if let Some(path) = &cfg.probe_cli
        && path.is_file()
    {
        return Some(path.clone());
    }
    crate::servers::sidecar::probe_binary().filter(|path| path.is_file())
}

fn write_result(path: &Path, ok: bool, message: &str) {
    let finished = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let payload = serde_json::json!({ "ok": ok, "message": message, "finishedAt": finished }).to_string();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, &payload).is_ok() && std::fs::rename(&tmp, path).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::write(path, payload);
}

struct ResetOutcome {
    result: Result<(), String>,
    /// The local WARP proxy port, when WARP is left connected in local proxy mode.
    proxy_port: Option<u16>,
    /// WARP trusted-network toggles SKUYCODE switched off so WARP stays connected during the reset.
    trusted_changed: u8,
}

fn run(con: &mut Console, config_path: &Path) -> i32 {
    banner(con);
    let cfg = match load_config(config_path) {
        Ok(cfg) => cfg,
        Err(err) => {
            let _ = std::fs::remove_file(config_path);
            con.bad(&err);
            hold_console(15);
            return 2;
        }
    };
    let _ = std::fs::remove_file(config_path);

    con.step("closing SKUYCODE...");
    if !wait_for_exit(cfg.app_pid, APP_EXIT_TIMEOUT) {
        let message = "SKUYCODE did not close within 30 seconds.";
        con.bad(message);
        write_result(&cfg.result_path, false, message);
        // The app is still open; leave it alone rather than starting a second window.
        hold_console(15);
        return 1;
    }
    sleep_ms(400);

    con.step("stopping the background engine so the fresh session starts clean...");
    stop_engine();
    sleep_ms(600);

    let outcome = match resolve_probe(&cfg) {
        Some(probe) => reset(con, &cfg, &probe),
        None => ResetOutcome {
            result: Err("the bundled OpenCode CLI was not found, so free usage cannot be verified.".into()),
            proxy_port: None,
            trusted_changed: 0,
        },
    };

    let ok = outcome.result.is_ok();
    let message = outcome.result.as_ref().err().cloned().unwrap_or_default();
    con.blank();
    if ok {
        con.ok("done. SKUYCODE is starting again.");
    } else {
        con.bad(&message);
        con.info("  SKUYCODE reopens; the free-limit panel stays until a reset succeeds.");
        con.info("  OpenCode Zen counts free usage per network address (IP) per UTC day; it resets at 00:00 UTC.");
        con.info("  Shared Cloudflare WARP addresses are often already used up; another rotation may not help today.");
        con.info("  Wait for 00:00 UTC, switch to another network (for example a phone hotspot), or connect a paid provider.");
    }
    write_result(&cfg.result_path, ok, &message);
    if ok {
        match outcome.proxy_port {
            Some(port) => {
                // Keep the relaunched app's engine on the fresh WARP address even if Egress
                // routing was off before the reset.
                skuycode_router::enable_routing_pref(port, outcome.trusted_changed);
                con.step(format!("engine routing is on for the new address (127.0.0.1:{port})."));
            }
            None => {
                skuycode_router::remember_trusted_restore(outcome.trusted_changed);
                if outcome.trusted_changed != 0 {
                    con.step("WARP trusted-network auto-off is recorded for later restore.");
                }
            }
        }
    }

    con.blank();
    con.step("starting SKUYCODE again...");
    match relaunch(&cfg, outcome.proxy_port) {
        Ok(()) => con.ok("SKUYCODE launch requested."),
        Err(err) => {
            con.bad(format!("Launch failed: {err}"));
            write_result(
                &cfg.result_path,
                ok,
                &format!("SKUYCODE could not be reopened automatically ({err}). Open SKUYCODE manually."),
            );
        }
    }

    con.blank();
    con.line_col("========================================", ATTR_CYAN);
    con.line_col(" Finished. This window closes in 20 seconds.", ATTR_CYAN);
    con.line_col("========================================", ATTR_CYAN);
    hold_console(HOLD_CONSOLE.as_secs());
    if ok { 0 } else { 1 }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
    // SAFETY: opens a synchronize handle for the given PID (a handle that fails to open means the
    // process already exited or cannot be observed) and waits on it for at most `timeout`.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return true;
        }
        let ms = timeout.as_millis().min(u128::from(u32::MAX)) as u32;
        let wait = WaitForSingleObject(handle, ms);
        CloseHandle(handle);
        wait != WAIT_TIMEOUT
    }
}

#[cfg(not(windows))]
fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: signal 0 only probes whether the process exists; it sends nothing.
        let alive = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
        if !alive {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep_ms(150);
    }
}

/// Stops only SKUYCODE's own private bundled engine: reads the PID from SKUYCODE's isolated engine
/// registration, confirms the process image is an engine binary, and kills that process tree.
/// Other apps' OpenCode engines (shared global registration) are never touched.
fn engine_pid() -> Option<u32> {
    let root = crate::dirs::engine_root()?;
    let service = root.join("state").join("opencode").join("service.json");
    let text = std::fs::read_to_string(&service).ok()?;
    let value = serde_json::from_str::<Value>(&text).ok()?;
    value
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|pid| *pid != 0 && *pid != std::process::id())
}

fn engine_image_allowed(name: &str) -> bool {
    matches!(
        name,
        "opencode-cli" | "opencode" | "bun" | "opencode-cli.exe" | "opencode.exe" | "bun.exe"
    )
}

fn stop_engine() -> bool {
    let Some(pid) = engine_pid() else { return false };
    let Some(image) = process_image(pid) else { return false };
    let name = image.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    if !engine_image_allowed(&name) {
        return false;
    }
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill.exe");
        cmd.args(["/F", "/T", "/PID", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        cmd.status().is_ok_and(|status| status.success())
    }
    #[cfg(not(windows))]
    {
        // SAFETY: signals only the verified private engine process.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            // SAFETY: signal 0 only probes whether the process still exists.
            if unsafe { libc::kill(pid as libc::pid_t, 0) } != 0 {
                return true;
            }
            sleep_ms(100);
        }
        // SAFETY: escalates to SIGKILL for the same verified private engine process.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGKILL);
        }
        sleep_ms(100);
        // SAFETY: signal 0 only probes whether the process still exists.
        unsafe { libc::kill(pid as libc::pid_t, 0) != 0 }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn process_image(pid: u32) -> Option<String> {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: opens a query handle for the given PID, asks Windows to write the image path into
    // the stack buffer with its length, and closes the handle.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

#[cfg(target_os = "linux")]
fn process_image(pid: u32) -> Option<String> {
    if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/exe")) {
        return Some(path.to_string_lossy().into_owned());
    }
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let name = comm.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}

#[cfg(all(not(windows), not(target_os = "linux")))]
fn process_image(pid: u32) -> Option<String> {
    let out = Command::new("ps")
        .args(["-o", "comm=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}
