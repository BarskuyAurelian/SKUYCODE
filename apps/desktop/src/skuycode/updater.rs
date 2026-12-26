//! SKUYCODE automatic updater backed by GitHub Releases.
//!
//! Checks `https://api.github.com/repos/BarskuyAurelian/SKUYCODE/releases/latest` in the
//! background shortly after launch and every few hours. When a strictly newer release ships a
//! `SKUYCODE-Setup-*.exe` asset, a compact modal notifies the user with a one-click **Update
//! SKUYCODE** button that downloads the installer, verifies its SHA-256 digest when published in
//! the release notes, runs the silent per-user Inno Setup upgrade, and relaunches SKUYCODE.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use crate::App;
use opencode_kernel::{AppOverlays, CommandEntry, Feature, KernelBuilder, OverlayRegistration, Slot};
use opencode_ui::{
    dialog::DialogSize,
    palette::{Pal, kit},
    widgets::{self, DialogKind, Fit},
};
use rune::{El, Key, TextStyle, Tx, col, el, row, spacer, text};
use rune_kit::ButtonVariant;
use serde_json::Value;
use sha2::{Digest, Sha256};

const ID: &str = "dialog.skuycode.updater";
const LATEST_API_URL: &str = "https://api.github.com/repos/BarskuyAurelian/SKUYCODE/releases/latest";
const INITIAL_DELAY_SECS: f64 = 4.0;
const CHECK_INTERVAL_SECS: f64 = 6.0 * 3600.0;
const ERROR_RETRY_SECS: f64 = 30.0 * 60.0;
const MAX_API_BYTES: u64 = 2 * 1024 * 1024;
const MAX_INSTALLER_BYTES: u64 = 1024 * 1024 * 1024;
const TITLE: TextStyle = TextStyle::new(18.0, 560.0).lh(26.0).tracking(-0.3);

#[derive(Clone, Debug, PartialEq, Eq)]
struct ReleaseInfo {
    version: String,
    tag: String,
    html_url: String,
    asset_name: String,
    asset_url: String,
    asset_size: Option<u64>,
    sha256: Option<String>,
    notes: String,
}

#[derive(Clone, Debug, PartialEq)]
enum State {
    Idle { next_check_at: f64 },
    Checking { manual: bool },
    Available { release: ReleaseInfo, dismissed: bool },
    Downloading { release: ReleaseInfo, downloaded: u64, total: Option<u64> },
    Installing { release: ReleaseInfo },
    Error { message: String, release: Option<ReleaseInfo>, dismissed: bool, next_check_at: f64 },
}

impl Default for State {
    fn default() -> Self {
        Self::Idle { next_check_at: -1.0 }
    }
}

impl State {
    fn shows_modal(&self) -> bool {
        match self {
            Self::Available { dismissed, .. } => !dismissed,
            Self::Downloading { .. } | Self::Installing { .. } => true,
            Self::Error { dismissed, .. } => !dismissed,
            Self::Idle { .. } | Self::Checking { .. } => false,
        }
    }
}

enum Event {
    CheckDone { manual: bool, result: Result<Option<ReleaseInfo>, String> },
    DownloadProgress { downloaded: u64, total: Option<u64> },
    DownloadDone { release: ReleaseInfo, result: Result<PathBuf, String> },
}

struct UpdaterSlot {
    state: State,
    rx: Option<Receiver<Event>>,
    modal_registered: bool,
}

impl Default for UpdaterSlot {
    fn default() -> Self {
        Self {
            state: State::default(),
            rx: None,
            modal_registered: false,
        }
    }
}

static UPDATER: Slot<UpdaterSlot> = Slot::new();

fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

fn extract_sha256(body: &str) -> Option<String> {
    for line in body.lines() {
        let lower = line.to_ascii_lowercase();
        if !lower.contains("sha-256") && !lower.contains("sha256") {
            continue;
        }
        for token in line.split(|c: char| !c.is_ascii_hexdigit()) {
            if token.len() == 64 {
                return Some(token.to_ascii_lowercase());
            }
        }
    }
    None
}

fn summarize_notes(body: &str) -> String {
    let mut out = String::new();
    for line in body.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.to_ascii_lowercase().contains("sha-256") || t.to_ascii_lowercase().contains("sha256") {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(t);
        if out.len() >= 280 {
            out.truncate(280);
            out.push('…');
            break;
        }
    }
    if out.is_empty() {
        "A newer version of SKUYCODE is ready to install.".to_owned()
    } else {
        out
    }
}

fn fetch_latest_release() -> Result<Option<ReleaseInfo>, String> {
    let agent = net_trust::build_agent(
        net_trust::agent_config()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .max_redirects(4)
            .build(),
    );
    let mut resp = agent
        .get(LATEST_API_URL)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", format!("SKUYCODE/{}", crate::skuycode::version::SKUYCODE_VERSION))
        .call()
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;
    let status = resp.status().as_u16();
    if status == 404 {
        return Ok(None);
    }
    if status != 200 {
        return Err(format!("GitHub returned HTTP {status}."));
    }
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_API_BYTES)
        .read_to_vec()
        .map_err(|e| format!("Could not read release metadata: {e}"))?;
    let json: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid release metadata: {e}"))?;
    if json["draft"].as_bool().unwrap_or(false) || json["prerelease"].as_bool().unwrap_or(false) {
        return Ok(None);
    }
    let tag = json["tag_name"].as_str().unwrap_or("").trim().to_owned();
    let version = tag.trim_start_matches(['v', 'V']).to_owned();
    if version.is_empty() || !is_newer(&version, crate::skuycode::version::SKUYCODE_VERSION) {
        return Ok(None);
    }
    let assets = json["assets"].as_array().ok_or_else(|| "Release has no downloadable assets.".to_owned())?;
    let asset = assets
        .iter()
        .find(|a| {
            let name = a["name"].as_str().unwrap_or("").to_ascii_lowercase();
            name.starts_with("skuycode-setup-") && name.ends_with(".exe")
        })
        .or_else(|| {
            assets.iter().find(|a| {
                a["name"].as_str().unwrap_or("").to_ascii_lowercase().ends_with(".exe")
            })
        })
        .ok_or_else(|| format!("Release {tag} does not include a Windows installer yet."))?;
    let asset_name = asset["name"].as_str().unwrap_or("").to_owned();
    let asset_url = asset["browser_download_url"].as_str().unwrap_or("").to_owned();
    if !asset_url.starts_with("https://") {
        return Err("Release download URL is invalid.".to_owned());
    }
    let asset_size = asset["size"].as_u64();
    let html_url = json["html_url"]
        .as_str()
        .unwrap_or(crate::skuycode::version::RELEASES_URL)
        .to_owned();
    let body = json["body"].as_str().unwrap_or("");
    Ok(Some(ReleaseInfo {
        version,
        tag,
        html_url,
        asset_name,
        asset_url,
        asset_size,
        sha256: extract_sha256(body),
        notes: summarize_notes(body),
    }))
}

fn download_installer(release: &ReleaseInfo, tx_ev: &mpsc::Sender<Event>) -> Result<PathBuf, String> {
    use std::io::Write;

    let safe_version: String = release
        .version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let dest = std::env::temp_dir().join(format!("SKUYCODE-Setup-{safe_version}.exe"));
    let part = std::env::temp_dir().join(format!("SKUYCODE-Setup-{safe_version}.exe.part"));
    let _ = std::fs::remove_file(&part);

    let agent = net_trust::build_agent(
        net_trust::agent_config()
            .timeout_global(Some(Duration::from_secs(600)))
            .http_status_as_error(false)
            .max_redirects(8)
            .build(),
    );
    let mut resp = agent
        .get(&release.asset_url)
        .header("User-Agent", format!("SKUYCODE/{}", crate::skuycode::version::SKUYCODE_VERSION))
        .call()
        .map_err(|e| format!("Download failed: {e}"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("Download returned HTTP {status}."));
    }
    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .or(release.asset_size);

    let mut reader = resp.body_mut().as_reader();
    let mut file = std::fs::File::create(&part)
        .map_err(|e| format!("Could not create temp installer: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let mut last_reported = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| {
            let _ = std::fs::remove_file(&part);
            format!("Download interrupted: {e}")
        })?;
        if n == 0 {
            break;
        }
        downloaded = downloaded.saturating_add(n as u64);
        if downloaded > MAX_INSTALLER_BYTES {
            let _ = std::fs::remove_file(&part);
            return Err("Installer exceeds the maximum allowed size.".to_owned());
        }
        file.write_all(&buf[..n]).map_err(|e| {
            let _ = std::fs::remove_file(&part);
            format!("Could not write installer: {e}")
        })?;
        hasher.update(&buf[..n]);
        if downloaded.saturating_sub(last_reported) >= 256 * 1024 || total.is_some_and(|t| downloaded >= t) {
            last_reported = downloaded;
            let _ = tx_ev.send(Event::DownloadProgress { downloaded, total });
        }
    }
    file.flush().map_err(|e| format!("Could not flush installer: {e}"))?;
    drop(file);

    if let Some(expected) = &release.sha256 {
        let actual = format!("{:x}", hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = std::fs::remove_file(&part);
            return Err("Checksum verification failed. Please retry or download from GitHub.".to_owned());
        }
    }
    let _ = std::fs::remove_file(&dest);
    std::fs::rename(&part, &dest)
        .map_err(|e| format!("Could not finalize installer file: {e}"))?;
    Ok(dest)
}

#[cfg(target_os = "windows")]
fn launch_installer_and_relaunch(installer: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let current_exe = std::env::current_exe().ok();
    let restart_exe = crate::skuycode::version::default_install_exe()
        .filter(|p| p.parent().is_some_and(|d| d.exists()))
        .or(current_exe)
        .ok_or_else(|| "Could not determine SKUYCODE executable path.".to_owned())?;
    let installer_str = installer.to_string_lossy().replace('\'', "''");
    let restart_str = restart_exe.to_string_lossy().replace('\'', "''");
    let pid = std::process::id();
    let script = format!(
        "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; \
         $p = Start-Process -FilePath '{installer_str}' -ArgumentList '/SP-','/SILENT','/CLOSEAPPLICATIONS','/NORESTART' -Wait -PassThru; \
         if ($p.ExitCode -eq 0 -and (Test-Path -LiteralPath '{restart_str}')) {{ Start-Process -FilePath '{restart_str}' }}; \
         Remove-Item -LiteralPath '{installer_str}' -Force -ErrorAction SilentlyContinue"
    );
    Command::new("powershell.exe")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start installer helper: {e}"))?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn launch_installer_and_relaunch(_installer: &Path) -> Result<(), String> {
    Err("Automatic installer upgrade is available on Windows.".to_owned())
}

fn spawn_check(s: &mut App, manual: bool) {
    let slot = s.kernel.slots.get_mut(&UPDATER);
    if matches!(slot.state, State::Checking { .. } | State::Downloading { .. } | State::Installing { .. }) {
        return;
    }
    let (ev_tx, ev_rx) = mpsc::channel();
    slot.rx = Some(ev_rx);
    slot.state = State::Checking { manual };
    let _ = std::thread::Builder::new()
        .name("skuycode-updater-check".to_owned())
        .spawn(move || {
            let result = fetch_latest_release();
            let _ = ev_tx.send(Event::CheckDone { manual, result });
        });
}

fn start_download(s: &mut App, tx: &mut Tx) {
    let release = match &s.kernel.slots.get(&UPDATER).state {
        State::Available { release, .. } | State::Error { release: Some(release), .. } => release.clone(),
        _ => return,
    };
    let (ev_tx, ev_rx) = mpsc::channel();
    let slot = s.kernel.slots.get_mut(&UPDATER);
    slot.rx = Some(ev_rx);
    slot.state = State::Downloading {
        downloaded: 0,
        total: release.asset_size,
        release: release.clone(),
    };
    let _ = std::thread::Builder::new()
        .name("skuycode-updater-download".to_owned())
        .spawn(move || {
            let result = download_installer(&release, &ev_tx);
            let _ = ev_tx.send(Event::DownloadDone { release, result });
        });
    tx.animated();
}

pub(crate) fn check_now(s: &mut App, tx: &mut Tx) {
    crate::status_toast::say(s, "Updates", "Checking GitHub Releases for a newer SKUYCODE…");
    spawn_check(s, true);
    tx.instant();
}

fn dismiss(s: &mut App, tx: &mut Tx) {
    let slot = s.kernel.slots.get_mut(&UPDATER);
    match &mut slot.state {
        State::Available { dismissed, .. } | State::Error { dismissed, .. } => *dismissed = true,
        _ => {}
    }
    if slot.modal_registered {
        slot.modal_registered = false;
        AppOverlays::on_overlay_closed(s, ID);
    }
    tx.animated();
}

fn sync_modal_registration(s: &mut App) {
    let (wants, registered) = {
        let slot = s.kernel.slots.get(&UPDATER);
        (slot.state.shows_modal(), slot.modal_registered)
    };
    if wants && !registered {
        s.kernel.slots.get_mut(&UPDATER).modal_registered = true;
        AppOverlays::on_overlay_opened(s, ID, None);
    } else if !wants && registered {
        s.kernel.slots.get_mut(&UPDATER).modal_registered = false;
        AppOverlays::on_overlay_closed(s, ID);
    }
}

fn poll(s: &mut App, now: f64, tx: &mut Tx) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let mut events = Vec::new();
    let mut channel_done = false;
    {
        let slot = s.kernel.slots.get(&UPDATER);
        if let Some(rx) = &slot.rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
            }
            if matches!(events.last(), Some(Event::CheckDone { .. } | Event::DownloadDone { .. })) {
                channel_done = true;
            }
        }
    }
    if channel_done {
        s.kernel.slots.get_mut(&UPDATER).rx = None;
    }
    let mut toast: Option<(&'static str, String)> = None;
    let mut changed = false;
    for ev in events {
        changed = true;
        match ev {
            Event::CheckDone { manual, result } => {
                let slot = s.kernel.slots.get_mut(&UPDATER);
                match result {
                    Ok(Some(release)) => {
                        slot.state = State::Available { release, dismissed: false };
                    }
                    Ok(None) => {
                        slot.state = State::Idle { next_check_at: now + CHECK_INTERVAL_SECS };
                        if manual {
                            toast = Some((
                                "Up to date",
                                format!("SKUYCODE {} is the latest version.", crate::skuycode::version::SKUYCODE_VERSION),
                            ));
                        }
                    }
                    Err(err) => {
                        slot.state = State::Idle { next_check_at: now + ERROR_RETRY_SECS };
                        if manual {
                            toast = Some(("Update check failed", err));
                        }
                    }
                }
            }
            Event::DownloadProgress { downloaded, total } => {
                let slot = s.kernel.slots.get_mut(&UPDATER);
                if let State::Downloading { downloaded: cur, total: tot, .. } = &mut slot.state {
                    *cur = downloaded;
                    *tot = total.or(*tot);
                }
            }
            Event::DownloadDone { release, result } => match result {
                Ok(path) => match launch_installer_and_relaunch(&path) {
                    Ok(()) => {
                        s.kernel.slots.get_mut(&UPDATER).state = State::Installing { release };
                        tx.quit();
                        return true;
                    }
                    Err(message) => {
                        s.kernel.slots.get_mut(&UPDATER).state = State::Error {
                            message,
                            release: Some(release),
                            dismissed: false,
                            next_check_at: now + ERROR_RETRY_SECS,
                        };
                    }
                },
                Err(message) => {
                    s.kernel.slots.get_mut(&UPDATER).state = State::Error {
                        message,
                        release: Some(release),
                        dismissed: false,
                        next_check_at: now + ERROR_RETRY_SECS,
                    };
                }
            },
        }
    }
    if let Some((title, body)) = toast {
        crate::status_toast::say(s, title, body);
    }
    let due = {
        let slot = s.kernel.slots.get_mut(&UPDATER);
        match &mut slot.state {
            State::Idle { next_check_at } if *next_check_at < 0.0 => {
                *next_check_at = now + INITIAL_DELAY_SECS;
                false
            }
            State::Idle { next_check_at } => now >= *next_check_at,
            _ => false,
        }
    };
    if due {
        spawn_check(s, false);
    }
    sync_modal_registration(s);
    if changed {
        tx.animated();
    }
    let busy = matches!(
        s.kernel.slots.get(&UPDATER).state,
        State::Checking { .. } | State::Downloading { .. } | State::Installing { .. }
    );
    changed || busy
}

fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn modal(s: &App, p: &Pal) -> El {
    let k = kit(p);
    let state = &s.kernel.slots.get(&UPDATER).state;
    let mut card = widgets::dialog_card(p, DialogKind::Form)
        .key("skuycode-updater-card")
        .label_static("SKUYCODE update")
        .px(22.0)
        .pt(22.0)
        .pb(18.0)
        .gap(10.0);

    match state {
        State::Available { release, .. } => {
            let current = crate::skuycode::version::SKUYCODE_VERSION;
            let size_note = release
                .asset_size
                .map(|b| format!(" · {}", format_mb(b)))
                .unwrap_or_default();
            card = card
                .child(text(format!("SKUYCODE {} is available", release.version)).font(TITLE).color(p.text))
                .child(
                    text(format!("You are running {current}{size_note}. Click Update SKUYCODE to download and install automatically."))
                        .font(widgets::BODY)
                        .color(p.muted)
                        .wrap(),
                )
                .child(
                    col()
                        .w_full()
                        .px(12.0)
                        .py(10.0)
                        .radius(8.0)
                        .fill(p.layer1)
                        .child(text(release.notes.clone()).font(widgets::BODY).color(p.text).wrap()),
                );
            let url = release.html_url.clone();
            card.child(
                row()
                    .mt(4.0)
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(
                        widgets::button("Release notes", ButtonVariant::Ghost)
                            .on_press(move |_: &mut App, tx: &mut Tx| {
                                crate::open_in::open_external(tx, &url);
                            })
                            .build(&k)
                            .key("skuycode-updater-notes"),
                    )
                    .child(spacer())
                    .child(
                        widgets::button("Later", ButtonVariant::Ghost)
                            .on_press(|s: &mut App, tx: &mut Tx| dismiss(s, tx))
                            .build(&k)
                            .key("skuycode-updater-later"),
                    )
                    .child(
                        widgets::button("Update SKUYCODE", ButtonVariant::Contrast)
                            .on_press(|s: &mut App, tx: &mut Tx| start_download(s, tx))
                            .build(&k)
                            .key("skuycode-updater-install")
                            .autofocus(),
                    ),
            )
        }
        State::Downloading { release, downloaded, total } => {
            let ratio = total
                .filter(|t| *t > 0)
                .map(|t| (*downloaded as f32 / t as f32).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            let label = match total {
                Some(t) if *t > 0 => format!("{} / {} ({:.0}%)", format_mb(*downloaded), format_mb(*t), ratio * 100.0),
                _ => format_mb(*downloaded),
            };
            card = card
                .child(text(format!("Downloading SKUYCODE {}…", release.version)).font(TITLE).color(p.text))
                .child(text(label).font(widgets::BODY).color(p.muted))
                .child(
                    el()
                        .w_full()
                        .h(6.0)
                        .radius(3.0)
                        .fill(p.layer1)
                        .child(el().w_frac(ratio).h(6.0).radius(3.0).fill(p.accent)),
                )
                .child(
                    text("SKUYCODE will close, install the update, and restart automatically when the download finishes.")
                        .font(widgets::BODY)
                        .color(p.faint)
                        .wrap(),
                );
            card
        }
        State::Installing { release } => card
            .child(text(format!("Installing SKUYCODE {}…", release.version)).font(TITLE).color(p.text))
            .child(text("Restarting in a moment.").font(widgets::BODY).color(p.muted)),
        State::Error { message, release, .. } => {
            card = card
                .child(text("Update failed").font(TITLE).color(p.text))
                .child(text(message.clone()).font(widgets::BODY).color(p.danger).wrap());
            let mut actions = row().mt(4.0).w_full().center_y().gap(8.0);
            if let Some(rel) = release {
                let url = rel.html_url.clone();
                actions = actions.child(
                    widgets::button("Open GitHub", ButtonVariant::Ghost)
                        .on_press(move |_: &mut App, tx: &mut Tx| {
                            crate::open_in::open_external(tx, &url);
                        })
                        .build(&k)
                        .key("skuycode-updater-github"),
                );
            }
            actions = actions.child(spacer()).child(
                widgets::button("Close", ButtonVariant::Ghost)
                    .on_press(|s: &mut App, tx: &mut Tx| dismiss(s, tx))
                    .build(&k)
                    .key("skuycode-updater-close"),
            );
            if release.is_some() {
                actions = actions.child(
                    widgets::button("Retry", ButtonVariant::Contrast)
                        .on_press(|s: &mut App, tx: &mut Tx| start_download(s, tx))
                        .build(&k)
                        .key("skuycode-updater-retry")
                        .autofocus(),
                );
            }
            card.child(actions)
        }
        _ => card,
    }
}

pub(crate) struct UpdaterFeature;
impl Feature<App> for UpdaterFeature {
    fn id(&self) -> &'static str {
        "feature.skuycode.updater"
    }

    fn register(&self, b: &mut KernelBuilder<App>) {
        b.register_slot(&UPDATER);
        b.schedule(crate::tick::stage::INGEST_HYDRATE, "skuycode_updater.poll", poll);
        b.add_command(
            CommandEntry::<App>::new(
                "skuycode.check_updates",
                "Check for SKUYCODE updates",
                crate::commands::order::CHECK_UPDATES,
                |s, tx| check_now(s, tx),
            )
            .describe("Check GitHub Releases for a newer SKUYCODE installer and update automatically")
            .section("skuycode"),
        );
        b.register_overlay(
            OverlayRegistration::<App>::new(ID)
                .with_render(crate::overlays::layer::ELEVATED_DIALOG, |s, cx| {
                    if !s.kernel.slots.get(&UPDATER).state.shows_modal() {
                        return Vec::new();
                    }
                    let p = &crate::palette::pal(s.dark(cx));
                    let can_dismiss = matches!(
                        s.kernel.slots.get(&UPDATER).state,
                        State::Available { .. } | State::Error { .. }
                    );
                    let panel = modal(s, p).modal_tx(can_dismiss, |s: &mut App, tx: &mut Tx| dismiss(s, tx));
                    widgets::sized_modal(
                        "skuycode-updater",
                        p,
                        DialogSize::Normal,
                        Fit::Content,
                        widgets::dialog_window(cx, s.effective_zoom()),
                        panel,
                    )
                })
                .with_key(|s, ev, tx| {
                    let can_dismiss = matches!(
                        s.kernel.slots.get(&UPDATER).state,
                        State::Available { .. } | State::Error { .. }
                    );
                    if can_dismiss && ev.key == Key::Escape {
                        dismiss(s, tx);
                        return true;
                    }
                    false
                })
                .with_dismiss(|s, tx| dismiss(s, tx)),
        );
    }
}
