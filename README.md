<p align="center">
  <img src="skuycode/mark.svg" width="96" height="96" alt="SKUYCODE logo" />
</p>

<h1 align="center">SKUYCODE</h1>

<p align="center">
  Native AI coding agent desktop client for Windows and Linux — fast, self-updating, and built with Rust + Rune.
</p>

<p align="center">
  <strong>Latest release:</strong>
  <a href="https://github.com/BarskuyAurelian/SKUYCODE/releases/latest">SKUYCODE 2.0.0</a>
  — Cloudflare WARP-only SkuyRouter with verified free-usage recovery
</p>

<p align="center">
  <a href="https://github.com/BarskuyAurelian/SKUYCODE/releases/latest"><strong>Download Latest Release</strong></a>
  ·
  <a href="#whats-new-in-200">What's New</a>
  ·
  <a href="#features">Features</a>
  ·
  <a href="#commands--shortcuts">Commands</a>
  ·
  <a href="#installation">Installation</a>
  ·
  <a href="#build-from-source">Build from Source</a>
</p>

---

## Overview

**SKUYCODE** is a native desktop client powered by Rust, the Rune GPU UI framework, and the bundled OpenCode v2 service (`opencode-cli`). It provides a fast coding workspace with integrated file browsing, diffs, terminal, browser pane, connectors, custom task guides, SkuyRouter routing, and automatic GitHub Releases updates.

Maintained by **BarskuyAurelian** — [github.com/BarskuyAurelian/SKUYCODE](https://github.com/BarskuyAurelian/SKUYCODE).

---

## What's New in 2.0.0

**SKUYCODE 2.0.0** is the native Connectors release. Connector setup now lives inside SKUYCODE in a native **Connectors** modal, and `SKUYCODE Connect` is a Rust helper shared by Windows and Linux.

| Area | What changed in 2.0.0 |
| --- | --- |
| **Native Connectors modal** | Clicking **Connectors** opens an in-app modal (`DialogSize::XLarge`) with Providers, Custom MCP, and Activity sections. No local browser setup page is opened; only provider OAuth sign-in opens the default browser. |
| **Native providers** | GitHub (GitHub CLI or personal access token), Gmail, Google Drive, Google Calendar, Google Sheets, Google Docs, Google Slides, YouTube (Desktop OAuth client JSON with PKCE loopback), Notion, Linear, Slack, and Figma (integration/API/bot tokens). Secrets are stored in the OS keyring only. |
| **Read tools vs. CRUD approvals** | Read tools run without a prompt once an account is connected and can be toggled per tool. Write actions ask for approval by default in a native SKUYCODE dialog: **Allow once** runs that call, **Always allow** runs this tool automatically from then on, and **Deny**, Escape, timeout, or an unavailable app rejects it. Always allow can be turned on per tool or for all writes of a connector, and turned off anytime in Connectors; automatic runs are logged as auto-approved. |
| **Local approval broker** | The helper requests CRUD approval over a user-only local IPC channel (Windows named pipe, Linux `0600` Unix socket). Requests fail closed when SKUYCODE is not running. |
| **Custom HTTPS MCP** | Curated remote MCPs (Notion, Linear, Sentry, Slack, Figma) and custom public HTTPS endpoints are added to global OpenCode MCP settings from the modal, with sign-in, sign-out, and live status. |
| **Rust helper (Windows + Linux)** | The Go helper and its browser management UI were removed. `SKUYCODE Connect` (`skuycode-connect`) is a Rust workspace crate (`crates/skuycode-connect`) built for both Windows and Linux and registered with OpenCode as MCP server `skuycode_connect`. |
| **Migration & compatibility** | The original twelve read-only tool names keep their names and arguments. The legacy Windows `links.dat` store is migrated once, and connector state lives in `%APPDATA%\skuycode\connect\state.json` on Windows or `${XDG_DATA_HOME:-~/.local/share}/skuycode/connect/state.json` on Linux. |
| **Platform & packaging** | Version, Windows installer, README, `START-HERE.txt`, Linux packaging scripts, and the Arch `PKGBUILD` are updated for 2.0.0. Windows and Linux packages both ship the native Connect helper. |

Existing users on **SKUYCODE 1.9.0 or earlier** receive the update through the built-in GitHub Releases updater once the non-draft `v2.0.0` release includes the refreshed `SKUYCODE-Setup-2.0.0.exe` and its matching SHA-256 in the release notes. See [Publishing a New Update](#publishing-a-new-update-auto-updater) for the release checklist.

---

## Features

### Workspace & Coding Agent
- **Native GPU UI** — smooth, low-memory Rust desktop interface (`opencode-desktop`) built on Rune with dark and light themes.
- **Bundled OpenCode v2 Engine** — runs an isolated local engine instance (`opencode-cli 2.6.3`) for tool execution, file edits, permissions, diffs, and session history without interfering with other OpenCode apps.
- **Integrated Tools** — file explorer, side-by-side diffs/review, integrated terminal, session search, tabs, and command palette.
- **Starter Shelf & Task Guides** — quick-start prompts (`Explore project`, `Review changes`, `Run checks`) plus reusable one-task skills and per-window profiles (`SKUYCODE.profile.md`).
- **Bundled Defaults** — fresh installs ship 23 user skills, default MCP servers (`exa`, `serpapi`, `browse`, plus Office COM and Word on Windows) and the Superpowers plugin. The first launch seeds skills and merges missing entries into the engine's `opencode.json` without overwriting existing settings; see [Bundled Defaults](#bundled-defaults).
- **API Keys Dialog** — paste Exa and SerpApi keys into the OS keyring with masked fields and a show/hide eye toggle; keys never enter `opencode.json`, environment variables, prompts, or model context.
- **Built-in Browser Pane** — inspect live web apps, capture screenshots, and let the agent test workflows directly inside Windows sessions (`Ctrl+Alt+B`).
- **Connectors (`SKUYCODE Connect`)** - native in-app Connectors modal for GitHub, Gmail, Google Drive, Google Calendar, Google Sheets, Google Docs, Google Slides, YouTube, Notion, Linear, Slack, Figma, and custom HTTPS MCP servers. Connector tools are selected automatically from ordinary requests (for example “Ringkas 5 email terbaru”) without naming a tool or connector; read tools run without approval, while write actions ask first unless you enable **Always allow** for that tool or connector in Connectors. Secrets live in the OS keyring; the Rust helper runs on Windows and Linux.

### Automatic Updates
- **In-App GitHub Releases Updater** — SKUYCODE automatically checks `https://github.com/BarskuyAurelian/SKUYCODE/releases/latest` shortly after launch and every 6 hours.
- **One-Click Update Modal** — when a newer release (`v1.8.0`, `v2.0.0`, etc.) is published, a compact modal appears with release notes and an **Update SKUYCODE** button.
- **Verified Silent Upgrade** — downloads `SKUYCODE-Setup-<version>.exe` with live progress, verifies its SHA-256 checksum when listed in the release notes, upgrades in place, and restarts SKUYCODE automatically.
- **Manual Check Anytime** — run **Check for SKUYCODE updates** from the Command Palette or click **Check updates** in the SkuyRouter dialog footer.

### SkuyRouter Routing, Connectivity & Usage Recovery

SkuyRouter routes only the bundled engine's traffic; the rest of the PC is unaffected. It uses **Cloudflare WARP only**:

- **Cloudflare WARP** — uses WARP's local proxy on `127.0.0.1:40000`. Routing turns on only after SKUYCODE verifies real traffic passes through WARP (`warp=on`) with a trace latency of at most 2500 ms and the free-usage probe confirms the current exit works. Slow WARP candidates are rejected before they can win verification or rotation. The engine talks to one fixed SkuyRouter loopback proxy; WARP rotation swaps the upstream behind it without restarting the engine or app, and a route that is not verified fails closed with HTTP 502. If WARP reports Connected but the route does not answer, SKUYCODE shows the concrete reason and offers **Repair WARP** / **Reconnect**. Declining changes nothing.
- **Install Cloudflare WARP** — uses a local installer when available (`SKUYCODE_WARP_MSI`, `SKUYCODE_WARP_INSTALLER`, or the `warp-installer` folder under SKUYCODE's app-data directories), otherwise downloads Cloudflare's official installer inside SKUYCODE with progress and retries, verifies Cloudflare's Authenticode signature, and installs it after the Windows administrator prompt. If installed, WARP is configured for local proxy mode on port `40000`.
- **Legacy Proxy backup** — existing Proxy preferences are copied to `%APPDATA%\skuycode\skuyrouter-proxy-backup.json` and removed from the live configuration. Proxy routing is disabled: it is not shown in the UI and is never used by recovery. If routing was enabled through Proxy, routing is turned off and marked for attention rather than silently rerouted.

**Routing safety**
- **Explicit state machine** — `Off` / `Checking` / `Enabling` / `On` (verified) / `Needs attention` / `Disabling`. Turning Routing on or off restarts the local engine so new requests use the new route; **Rotate IP** registers a fresh WARP exit, verifies it, and swaps the fixed proxy's upstream without restarting a routed engine. An engine restart requested by a router job is deferred while sessions or streams are active instead of interrupting remote work.
- **Verification and fail-closed behavior** — SkuyRouter verifies the active route before enabling it and again after every router job. The engine always points at the fixed SkuyRouter loopback proxy; when the route is dead or unready at engine start, the proxy fails closed with HTTP 502 instead of silently going direct. The sidebar and titlebar show a warning dot, and the dialog explains why with **Repair** / **Reconnect** actions and redacted one-click diagnostics copy. Exported diagnostics include sanitized crash and fault evidence, continuous-animation event-loop stalls, per-server reconnect metrics, and fixed proxy state.
- **No silent bypass or migration** — inherited `ALL_PROXY` values are ignored and `*` is removed from `NO_PROXY` while routing. WARP's Ethernet/Wi-Fi Trusted Networks settings are switched off while WARP routing is on and restored when Routing is off. Preferences live in `%APPDATA%\skuycode\skuyrouter.json`; legacy `egress.json` is migrated once, and old Tor/WireGuard routes are never silently carried over to a direct connection.
- **Failed enable or rotation returns to direct** — if enabling, installing with auto-enable, or rotating WARP cannot confirm a working free-usage exit, SkuyRouter turns routing off, restores WARP Trusted Networks toggles, clears the proxy upstream, and restarts the engine on the direct connection instead of leaving it pinned to a limited exit; the restart is deferred while sessions or streams are active.
- **WARP registration cooldown** — if Cloudflare refuses a new WARP registration, SkuyRouter pauses new registrations for 45 minutes and shows the remaining cooldown, then retries after it expires.

**How Cloudflare WARP free-usage recovery works**
1. When the free limit is hit, the usage guard enters `Recovering` and keeps your composer and draft mounted while Auto-recover is on and Cloudflare WARP is available.
2. SkuyRouter checks the current WARP exit with the strict probe through the bundled CLI on a throwaway profile, so an exit is not treated as recovered on a false positive. Results are cached per exit and UTC day. If the current exit is limited, SkuyRouter registers a fresh WARP exit and verifies it again.
3. On a verified working exit, SKUYCODE swaps the fixed proxy's upstream to it and clears the saved free-tier limit. A routed engine is not restarted. Only the saved free-tier sign-in is cleared after verified success — other providers stay signed in, and a backup is kept under `%APPDATA%\skuycode\backups\`.
4. If an enable or rotation attempt fails, routing is returned to direct and the composer stays mounted for the bounded automatic-recovery budget (four attempts per hold in `router-auto.json`, with growing backoff). Automatic recovery and rotation are deferred while sessions or streams are active so they never cut live work. The guard enters `Exhausted` and replaces the composer only when no recovery is possible, showing the reset time plus **Retry recovery**, **Reset usage**, and **Connect** actions. While Auto-recover is off, the panel explains why no recovery exit was tried.
5. **Reset usage** is never automatic: it runs only after you press the button and confirm a dialog warning that SKUYCODE closes and active, remote, or Android sessions disconnect. It closes and reopens SKUYCODE under a console running its built-in reset worker, which stops the bundled engine, checks the current WARP exit, and runs the same WARP-only recovery. Each exit must pass two successful CLI checks out of three before it counts. SKUYCODE reopens afterwards and sends `continue` in the same chat. If reset fails, the saved sign-in and recovery panel remain. Reset usage offers to install Cloudflare WARP when missing and keeps the engine routed through the fixed proxy when available.

### Prompt Profiles (`/jailbreak`)
- Applies to every model: writes a model-matched prompt from `https://github.com/BarskuyAurelian/Jailbreak-SKUYCODE.git` to the engine's global `AGENTS.md` (`<data>/engine/config/opencode/AGENTS.md`) and updates it automatically when the active model changes.
- Selection order: manual per-model choice, longest model-ID prefix, provider fallback, then the generic `DeepSeek/Deepseek.md` prompt.
- Prompts are fetched on demand from upstream and cached locally under `<data>/jailbreaks/prompts/`. An existing `AGENTS.md` is backed up to `<data>/jailbreaks/AGENTS.original.md` and restored when the switch is off.
- Commands: `/jailbreak`, `/jailbreak on|off`, `/jailbreak auto [all]`, `/jailbreak sync`, `/jailbreak apply <name>`, `/jailbreak status`.

---

## Commands & Shortcuts

| Action | How to open / run |
| --- | --- |
| **SkuyRouter** | Click the **SkuyRouter** button in the sidebar footer, or the compact SkuyRouter button in the titlebar when the sidebar is hidden. |
| **API Keys** | Run **API Keys** (`skuycode.api_keys`) from the Command Palette. Exa and SerpApi keys are stored in the OS keyring. |
| **Check for updates** | Run **Check for SKUYCODE updates** from the Command Palette, or click **Check updates** in the SkuyRouter dialog footer. |
| **Browser pane** (Windows) | Press `Ctrl+Alt+B` in a project chat, or click **Browser**. |
| **Prompt profiles** | Type `/jailbreak` in the composer, or open the jailbreak panel from the composer or starter shelf. |

Prompt profile commands:

| Command | Effect |
| --- | --- |
| `/jailbreak on` / `/jailbreak off` | Master switch for writing the active prompt to the engine's global `AGENTS.md`. |
| `/jailbreak auto [all]` | Clear the manual prompt choice for the active model, or for all models. |
| `/jailbreak sync` | Download or refresh prompts from the upstream prompt repository. |
| `/jailbreak apply <name>` | Assign a prompt to the selected model (wins over the automatic choice). |
| `/jailbreak status` | Show what applies to the selected model. |

---

## Installation

### Windows x64 (Recommended)
1. Download **`SKUYCODE-Setup-2.0.0.exe`** from the [Releases page](https://github.com/BarskuyAurelian/SKUYCODE/releases/latest).
2. Verify the download against the `SHA-256` published in that release's notes:

   ~~~powershell
   Get-FileHash .\SKUYCODE-Setup-2.0.0.exe -Algorithm SHA256
   ~~~

3. Run the installer and follow the prompts (no administrator rights required; installs to `%LOCALAPPDATA%\Programs\SKUYCODE`).
4. Launch **SKUYCODE** from the Start menu or Desktop shortcut.

> SKUYCODE installers are self-published and not code-signed. Only bypass a Windows SmartScreen prompt (**More info** → **Run anyway**) after the SHA-256 matches the release notes and you downloaded the file from the official repository.

### Updating from an Older Version
- **Automatic:** SKUYCODE 0.9.0 and later check GitHub Releases shortly after launch and every 6 hours. When `v2.0.0` is published, an update modal appears with release notes and an **Update SKUYCODE** button; the installer is downloaded, its SHA-256 is verified when present in the release notes, and the upgrade runs silently before relaunching.
- **Manual:** run `SKUYCODE-Setup-2.0.0.exe` from the release page. Existing data in `%APPDATA%\skuycode\` (sessions, engine configuration, SkuyRouter preferences, and skills) stays in place, and saved API keys remain in the OS keyring. Existing Proxy preferences are backed up to `skuyrouter-proxy-backup.json` and disabled on first load.

### Portable Install (Windows x64)
If using a portable package, extract the entire folder and run `Install.bat` to copy files to `%LOCALAPPDATA%\Programs\SKUYCODE`, clear download marks, and create shortcuts.

### Linux (x64 / arm64)
Linux packages (`.tar.zst`, `.deb`, `.rpm`, `.AppImage`) can be built with `Build-SKUYCODE-Linux.sh` or downloaded from tagged GitHub releases when published.

```bash
# Example: extract portable XDG tarball
tar -I zstd -xf SKUYCODE-2.0.0-linux-x64.tar.zst -C ~/.local
~/.local/bin/skuycode
```

Arch Linux users can build/install using [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD):

```bash
cd packaging/arch
makepkg -si
```

---

## Setup & Configuration

| Item | Windows Path |
| --- | --- |
| App Install | `%LOCALAPPDATA%\Programs\SKUYCODE\SKUYCODE.exe` |
| App Data & Database | `%APPDATA%\skuycode\` |
| SkuyRouter Config | `%APPDATA%\skuycode\skuyrouter.json` (legacy `egress.json` is migrated once; legacy Proxy settings are backed up to `skuyrouter-proxy-backup.json` and disabled) |
| Connectors State | `%APPDATA%\skuycode\connect\state.json` (legacy `%LOCALAPPDATA%\SKUYCODE\Connect\links.dat` is migrated once; tokens live in the OS keyring) |
| Desktop Logs | `%LOCALAPPDATA%\skuycode\Logs\` |
| Custom Instructions | `SKUYCODE.profile.md` (next to `SKUYCODE.exe`, UTF-8, ≤ 16 KiB) |
| Engine Config & Skills | `%APPDATA%\skuycode\engine\config\opencode\` (`opencode.json`, `skills\`, `AGENTS.md`) |
| Engine Runtimes | `%APPDATA%\skuycode\engine\runtime\` (`browse`, `node`, `uv`, `word`, `office`, `cache`) |
| Free-Tier Reset Backups | `%APPDATA%\skuycode\backups\` (created before a verified reset clears the saved free-tier sign-in) |

API keys (Exa, SerpApi) are stored in the OS keyring — Windows Credential Manager, macOS Keychain, or Linux Secret Service — never in `opencode.json`, `skuyrouter.json`, logs, prompts, or model context.

### Bundled Defaults

The package ships a `Bundled\` folder beside `SKUYCODE.exe` (Linux packages use `/usr/share/opencode-rune/Bundled`). On launch, before the bundled engine starts, SKUYCODE seeds missing defaults and then finishes the slower downloads and installs on a background thread. Existing skill files, plugin entries, MCP servers and credentials in `opencode.json` are preserved; an existing entry always wins, and invalid JSON is left untouched.

| Default | Where it goes | Details |
| --- | --- | --- |
| 23 user skills | `engine\config\opencode\skills\<name>\` | Copied only when absent. `rune-ui` is the generated system skill and stays separate. |
| Exa MCP | `opencode.json` → `mcp.servers.exa` | Local `SKUYCODE.exe mcp-bridge exa` bridge to `https://mcp.exa.ai/mcp`; reads the Exa key from the OS keyring (entered in **API Keys**) or falls back to `EXA_API_KEY`. |
| SerpApi MCP | `opencode.json` → `mcp.servers.serpapi` | Local `SKUYCODE.exe mcp-bridge serpapi` bridge to `https://mcp.serpapi.com/mcp`; reads the SerpApi key from the OS keyring (entered in **API Keys**) or falls back to `SERPAPI_API_KEY`. |
| Browse MCP | `opencode.json` → `mcp.servers.browse` | Fetches the pinned stable `browse` CLI manifest (~5 MB), verifies its SHA-256, installs it under `engine\runtime\bin` and runs `browse install --agent opencode`. |
| Office COM MCP (Windows) | `opencode.json` → `mcp.servers.office` | First run downloads `uv` 0.14.0, installs a managed Python 3.12 and syncs `office-com` into `engine\runtime\office`. |
| Word MCP (Windows) | `opencode.json` → `mcp.servers.word` | First run downloads Node.js 26.7.0, runs `npm ci` for the bundled Word server and copies the prebuilt WinAx addon. |
| Superpowers plugin | `opencode.json` → `plugins` | Appends `superpowers@git+https://github.com/obra/superpowers.git`. |

The first run therefore needs internet access once (to download `browse`, plus Node.js, `uv` and Python packages on Windows). Local MCP processes are added only after their runtime is ready, and a failed download/install is logged and retried on the next launch. The `word` and `office` entries default their allowed-directory variables to the user's home folder; edit those entries in `opencode.json` to narrow access. Linux packages ship the skills and set up Exa, SerpApi, browse and Superpowers, while the Windows-only Office/Word runtimes are skipped.

Open **API Keys** in the app (`skuycode.api_keys` command) to paste Exa and SerpApi keys. They are stored in the OS keyring (Windows Credential Manager, macOS Keychain, Linux Secret Service), masked by default with a show/hide eye toggle, and never written to `opencode.json`, environment variables, prompts, or model context. The local stdio bridge reads the saved key only for that provider's outbound MCP request; earlier exact legacy remote `exa`/`serpapi` entries are migrated to the bridge while customized entries and legacy top-level `mcp.<name>` entries are preserved. Without a saved key the bridge falls back to `EXA_API_KEY` / `SERPAPI_API_KEY` when set, and keyless Exa search/fetch and SerpApi tool discovery still work.

---

## Build from Source

### Prerequisites (Windows x64)
- [Rust](https://rustup.rs/) stable toolchain (`x86_64-pc-windows-msvc`) + Visual Studio Build Tools (C++ workload)
- [Node.js](https://nodejs.org/) 18+
- [Inno Setup 6](https://jrsoftware.org/isinfo.php) (optional, builds `SKUYCODE-Setup-<version>.exe`)

### Build Windows Binary & Package
```powershell
# Build optimized SKUYCODE.exe, SKUYCODE Connect.exe, and stage target\SKUYCODE\
.\Build-SKUYCODE.ps1 -Optimized
```

Or double-click **`Run-SKUYCODE.cmd`** to build (if needed) and launch automatically.

To compile the Windows setup installer:
```powershell
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" .\skuycode-setup.iss
```
Output is written to `userdesktop\SKUYCODE-Setup-2.0.0.exe`.

### Build Linux Packages
Install the native dependencies (`clang`, `cmake`, `pkg-config`, `nasm`, `libfontconfig1-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libx11-dev`, `libxcb1-dev`, `libdbus-1-dev`, `libudev-dev`, `libssl-dev`, `rpm`, `squashfs-tools`, `zstd`, `binutils`), then run:

```bash
bash scripts/setup-linux-zig-cc.sh --glibc 2.31 --mode desktop
bash Build-SKUYCODE-Linux.sh
```

Output artifacts are written to `target/SKUYCODE-Linux/`.

---

## Publishing a New Update (Auto-Updater)

To ship an update to every installed SKUYCODE user:

1. Bump `SKUYCODE_VERSION` in [`apps/desktop/src/skuycode/version.rs`](apps/desktop/src/skuycode/version.rs), `OPENCODE_RUNE_VERSION` in [`Build-SKUYCODE.ps1`](Build-SKUYCODE.ps1), and `AppVersion` / `OutputBaseFilename` in [`skuycode-setup.iss`](skuycode-setup.iss).
2. Rebuild with `.\Build-SKUYCODE.ps1 -Optimized` and compile `skuycode-setup.iss`. Record the installer size and SHA-256 (`Get-FileHash <installer> -Algorithm SHA256`).
3. Verify the build, create the release tag `v<version>` at the tested commit on `main`, and push the commit and tag to GitHub.
4. Create a **draft** GitHub Release for that tag. Attach `SKUYCODE-Setup-<version>.exe` and include the user-facing changes, installer name, size, and a line such as `SHA-256: <64-hex-digest>` in the notes. The in-app updater reads the first 64-character hex token on a line containing `SHA-256` or `SHA256` and verifies the downloaded installer against it. The updater prefers asset names that start with `SKUYCODE-Setup-` and end with `.exe`.
5. Publish the release once the Windows installer is attached. Drafts and prereleases are ignored by `/releases/latest`. Installed copies then detect the strictly newer semantic version shortly after launch (and every 6 hours), show the **SKUYCODE Update** modal with notes, download the installer with live progress, verify the SHA-256, install silently, and relaunch. Users can also trigger **Check for SKUYCODE updates** manually.

When refreshing an already-published same-version build (for example, rebuilding `2.0.0`), keep the version at `2.0.0`, re-point the `v2.0.0` tag to the tested commit, delete the old `SKUYCODE-Setup-2.0.0.exe` asset before uploading the new one, and update the asset size and `SHA-256` in the release notes together with the asset.

---

## Troubleshooting

- **The update modal does not appear** — Confirm the newest GitHub Release is published (not a draft or prerelease), uses a strictly newer semantic version tag than the running app (`v2.0.0`), and includes a `SKUYCODE-Setup-*.exe` asset. Run **Check for SKUYCODE updates** from the Command Palette. The app checks shortly after launch and every 6 hours; drafts and prereleases are ignored by `/releases/latest`.
- **Checksum verification failed** — The downloaded installer does not match the `SHA-256` in the release notes. Retry the update, or download `SKUYCODE-Setup-2.0.0.exe` manually from the official [Releases page](https://github.com/BarskuyAurelian/SKUYCODE/releases) and verify it with `Get-FileHash`. Maintainers should confirm the notes hash matches the attached installer before publishing.
- **SkuyRouter says Needs attention** - Open the SkuyRouter dialog for the concrete reason and use **Repair WARP** / **Reconnect**. The fixed local proxy stays fail-closed with HTTP 502 instead of silently going direct; export diagnostics if further help is needed. If a previously enabled Proxy route was disabled during migration, turn routing on again after configuring Cloudflare WARP.
- **Free usage is exhausted** - Use **Retry recovery**, **Reset usage**, or **Connect** from the panel. **Reset usage** is never automatic; it asks for confirmation and warns that SKUYCODE closes and active, remote, or Android sessions disconnect. After you confirm, it runs the reset worker and sends `continue` in the same chat. A failed reset keeps your saved sign-in and leaves the recovery panel available. A refused Cloudflare WARP registration pauses new registrations for 45 minutes; automatic recovery waits for the cooldown to expire and for active sessions or streams to finish before trying again. Failed enable/rotate attempts return routing to direct instead of staying on a limited exit.
- **A bundled MCP server is not available yet** — The first launch needs internet access once to download the `browse` CLI (and, on Windows, Node.js, `uv`, Python packages, and Word/Office runtimes). Each MCP entry is added only after its runtime is ready; failures are logged and retried on the next launch. Check `%LOCALAPPDATA%\skuycode\Logs\`. Existing skills, MCP servers, plugins, and credentials are never overwritten.
- **Browser pane on Linux** — Linux packages ship no bundled browser engine, so the browser pane is Windows-only; the rest of the workspace, SkuyRouter, and bundled skills are available on Linux.
- **Proxy settings are gone** — SkuyRouter now uses Cloudflare WARP only. Existing Proxy configuration is backed up to `%APPDATA%\skuycode\skuyrouter-proxy-backup.json` and cleared from live preferences; the Proxy tab is no longer shown and recovery never uses it.
- **API keys** — Exa/SerpApi keys live in the OS keyring, not in JSON files, environment variables, logs, prompts, or model context. Enter them from **API Keys**; if no saved API key exists, the MCP bridge falls back to `EXA_API_KEY` / `SERPAPI_API_KEY`.

---

## Project Layout

```text
apps/desktop/             Main Rust desktop application (`opencode-desktop`)
apps/desktop/src/skuycode/   Home shelf, wordmark, API Keys, MCP bridge, SkuyRouter, version & auto-updater
apps/desktop/src/skuycode/provision/   First-run skills, MCP servers, runtimes and Superpowers setup
apps/desktop/src/skuycode/router/worker/   WARP / recovery / route / probe worker modules
apps/desktop/src/usage/    Usage probe and Reset usage worker modules
apps/desktop/src/jailbreak/   Prompt library panel, matching, AGENTS.md sync and state
crates/skuycode-router/   Loopback routing, URL parsing/redaction and legacy Proxy helper crate
crates/opencode-*/        Core runtime, UI, storage, i18n, and plugin crates
features/                 Modular UI/feature crates (settings, review, files, terminal, ...)
crates/skuycode-connect/  Native Rust SKUYCODE Connect helper, MCP server, provider tools and approval broker
features/connectors/      Native in-app Connectors modal feature crate
skuycode/                 skills, bundled Word/Office sources, profile template, SVG mark, START-HERE guide
packaging/                Linux packaging scripts and Arch PKGBUILD
skuycode-setup.iss        Inno Setup installer script for Windows
```

---

## License

SKUYCODE is released under the **MIT License** — see [`LICENSE`](LICENSE) and [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) for full copyright and attribution notices.
Built on [OpenCode Rune](https://github.com/anomalyco/opencode-rune).
