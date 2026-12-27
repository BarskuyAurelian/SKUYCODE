<p align="center">
  <img src="skuycode/mark.svg" width="96" height="96" alt="SKUYCODE logo" />
</p>

<h1 align="center">SKUYCODE</h1>

<p align="center">
  Native AI coding agent desktop client for Windows and Linux — fast, self-updating, and built with Rust + Rune.
</p>

<p align="center">
  <a href="https://github.com/BarskuyAurelian/SKUYCODE/releases/latest"><strong>Download Latest Release</strong></a>
  ·
  <a href="#features">Features</a>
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

## Features

### Workspace & Coding Agent
- **Native GPU UI** — smooth, low-memory Rust desktop interface (`opencode-desktop`) built on Rune with dark and light themes.
- **Bundled OpenCode v2 Engine** — runs an isolated local engine instance (`opencode-cli 2.6.3`) for tool execution, file edits, permissions, diffs, and session history without interfering with other OpenCode apps.
- **Integrated Tools** — file explorer, side-by-side diffs/review, integrated terminal, session search, tabs, and command palette.
- **Starter Shelf & Task Guides** — quick-start prompts (`Explore project`, `Review changes`, `Run checks`) plus reusable one-task skills and per-window profiles (`SKUYCODE.profile.md`).
- **Bundled Defaults** — fresh installs ship 23 user skills, default MCP servers (`exa`, `serpapi`, `browse`, plus Office COM and Word on Windows) and the Superpowers plugin. The first launch seeds skills and merges missing entries into the engine's `opencode.json` without overwriting existing settings; see [Bundled Defaults](#bundled-defaults).
- **API Keys Dialog** — paste Exa and SerpApi keys into the OS keyring with masked fields and a show/hide eye toggle; keys never enter `opencode.json`, environment variables, prompts, or model context.
- **Built-in Browser Pane** — inspect live web apps, capture screenshots, and let the agent test workflows directly inside Windows sessions (`Ctrl+Alt+B`).
- **Connectors (`SKUYCODE Connect`)** — optional local helper (`SKUYCODE Connect.exe`) for read-only GitHub, Gmail, Google Drive, Google Calendar, and third-party MCP integrations with DPAPI credential protection on Windows.

### Automatic Updates
- **In-App GitHub Releases Updater** — SKUYCODE automatically checks `https://github.com/BarskuyAurelian/SKUYCODE/releases/latest` shortly after launch and every 6 hours.
- **One-Click Update Modal** — when a newer release (`v1.8.0`, `v1.9.0`, etc.) is published, a compact modal appears with release notes and an **Update SKUYCODE** button.
- **Verified Silent Upgrade** — downloads `SKUYCODE-Setup-<version>.exe` with live progress, verifies its SHA-256 checksum when listed in the release notes, upgrades in place, and restarts SKUYCODE automatically.
- **Manual Check Anytime** — run **Check for SKUYCODE updates** from the Command Palette or click **Check updates** in the SkuyRouter dialog footer.

### SkuyRouter Routing & Connectivity
- **Two Backends, One Combined Recovery Pool** — route the bundled engine's traffic through **Cloudflare WARP** (local proxy `127.0.0.1:40000`) or the **Proxy Pool** (your own HTTP(S) / SOCKS5 list or Auto Proxy Pool fetched and verified on demand, via the zero-dependency `crates/skuycode-router` loopback bridge). Manual Proxy credentials are stored in the OS keyring, never in JSON or logs. WARP and Proxy work together for free-usage recovery: when one exit is exhausted or rate-limited, SkuyRouter tries the other without replacing your composer while a recovery exit remains.
- **Explicit State Machine & Fail-Closed Routing** — SkuyRouter verifies the selected route with a real Cloudflare trace before turning routing on, falls back to a loopback sentinel (`127.0.0.1:9`) instead of silently going direct when a route dies, and offers Repair / Reconnect actions with redacted one-click diagnostics copy.
- **Strict Free-Usage Probe & Combined Usage Reset** — checks the default free models through the bundled CLI on a throwaway profile, honors the shared 45-minute Cloudflare WARP registration cooldown while Proxy Pool exits keep rotating, and clears only the saved free-tier sign-in after verified success (other providers stay signed in; backups are kept under `%APPDATA%\skuycode\backups\`).

### Prompt Profiles (`/jailbreak`)
- Applies to every model: writes a model-matched prompt from `https://github.com/BarskuyAurelian/Jailbreak-SKUYCODE.git` to the engine's global `AGENTS.md` (`<data>/engine/config/opencode/AGENTS.md`) and updates it automatically when the active model changes.
- Selection order: manual per-model choice, longest model-ID prefix, provider fallback, then the generic `DeepSeek/Deepseek.md` prompt.
- Prompts are fetched on demand from upstream and cached locally under `<data>/jailbreaks/prompts/`. An existing `AGENTS.md` is backed up to `<data>/jailbreaks/AGENTS.original.md` and restored when the switch is off.
- Commands: `/jailbreak`, `/jailbreak on|off`, `/jailbreak auto [all]`, `/jailbreak sync`, `/jailbreak apply <name>`, `/jailbreak status`.

---

## Installation

### Windows x64 (Recommended)
1. Download **`SKUYCODE-Setup-1.9.0.exe`** from the [Releases page](https://github.com/BarskuyAurelian/SKUYCODE/releases/latest).
2. Run the installer and follow the prompts (no administrator rights required; installs to `%LOCALAPPDATA%\Programs\SKUYCODE`).
3. Launch **SKUYCODE** from the Start menu or Desktop shortcut.

### Portable Install (Windows x64)
If using a portable package, extract the entire folder and run `Install.bat` to copy files to `%LOCALAPPDATA%\Programs\SKUYCODE`, clear download marks, and create shortcuts.

### Linux (x64 / arm64)
Linux packages (`.tar.zst`, `.deb`, `.rpm`, `.AppImage`) can be built with `Build-SKUYCODE-Linux.sh` or downloaded from tagged GitHub releases when published.

```bash
# Example: extract portable XDG tarball
tar -I zstd -xf SKUYCODE-1.9.0-linux-x64.tar.zst -C ~/.local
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
| SkuyRouter Config | `%APPDATA%\skuycode\skuyrouter.json` (legacy `egress.json` is migrated once; proxy credentials stay in the OS keyring) |
| Connectors Credentials | `%LOCALAPPDATA%\SKUYCODE\Connect\` |
| Desktop Logs | `%LOCALAPPDATA%\skuycode\Logs\` |
| Custom Instructions | `SKUYCODE.profile.md` (next to `SKUYCODE.exe`, UTF-8, ≤ 16 KiB) |
| Engine Config & Skills | `%APPDATA%\skuycode\engine\config\opencode\` (`opencode.json`, `skills\`, `AGENTS.md`) |
| Engine Runtimes | `%APPDATA%\skuycode\engine\runtime\` (`browse`, `node`, `uv`, `word`, `office`, `cache`) |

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
- [Go](https://go.dev/) 1.24.5+ (builds `SKUYCODE Connect.exe`)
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
Output is written to `userdesktop\SKUYCODE-Setup-1.9.0.exe`.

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
2. Rebuild with `.\Build-SKUYCODE.ps1 -Optimized` and compile `skuycode-setup.iss`.
3. Create a GitHub Release tagged `v<version>` (e.g., `v1.9.0`), upload `SKUYCODE-Setup-<version>.exe`, and include `SHA-256: <hash>` in the release notes.
4. Installed copies automatically detect the new release, show the **SKUYCODE Update** modal, download & verify the installer, upgrade in place, and restart.

---

## Project Layout

```text
apps/desktop/             Main Rust desktop application (`opencode-desktop`)
apps/desktop/src/skuycode/   Home shelf, wordmark, SkuyRouter, version & auto-updater
apps/desktop/src/skuycode/provision/   First-run skills, MCP servers, runtimes and Superpowers setup
apps/desktop/src/skuycode/router/worker/   WARP / Proxy Pool / recovery / route / probe worker modules
apps/desktop/src/usage/    Usage probe and Reset usage worker modules
apps/desktop/src/jailbreak/   Prompt library panel, matching, AGENTS.md sync and state
crates/skuycode-router/   Zero-dependency proxy/SOCKS5 URL parsing, loopback bridge and validation helper crate
crates/opencode-*/        Core runtime, UI, storage, i18n, and plugin crates
features/                 Modular UI/feature crates (settings, review, files, terminal, ...)
skuycode/                 SKUYCODE Connect (Go), skills, bundled Word/Office sources, profile template, SVG mark, docs
packaging/                Linux packaging scripts and Arch PKGBUILD
skuycode-setup.iss        Inno Setup installer script for Windows
```

---

## License

SKUYCODE is released under the **MIT License** — see [`LICENSE`](LICENSE) and [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) for full copyright and attribution notices.
Built on [OpenCode Rune](https://github.com/anomalyco/opencode-rune).
